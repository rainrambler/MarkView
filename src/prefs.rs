//! 用户偏好设置。整个结构体会被 serde 序列化进 eframe 的 storage
//! （macOS 上是 `~/Library/Application Support/litesee/`），
//! 所以**新增字段必须给它默认值**，否则老配置文件会反序列化失败。

use std::path::{Path, PathBuf};

use egui::Context;
use serde::{Deserialize, Serialize};

use crate::i18n::{Language, Strings};

/// 最近文件列表最多保留多少条。
const MAX_RECENT: usize = 12;

/// 窗口布局：分栏 / 只看编辑 / 只看预览。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    Split,
    Editor,
    Preview,
}

impl ViewMode {
    pub const ALL: [Self; 3] = [Self::Split, Self::Editor, Self::Preview];

    pub fn label(self, s: &Strings) -> &'static str {
        match self {
            Self::Split => s.view_split,
            Self::Editor => s.view_editor,
            Self::Preview => s.view_preview,
        }
    }
}

/// 配色主题。System 表示跟随系统深浅色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppTheme {
    System,
    Light,
    Dark,
}

/// 预览区文章阅读主题。和 `AppTheme`（深浅色）正交：这里只改排版观感。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ArticleTheme {
    #[default]
    Default,
    WeChat,
    Zhihu,
}

impl ArticleTheme {
    pub const ALL: [Self; 3] = [Self::Default, Self::WeChat, Self::Zhihu];

    pub fn label(self, s: &Strings) -> &'static str {
        match self {
            Self::Default => s.article_theme_default,
            Self::WeChat => s.article_platform_wechat,
            Self::Zhihu => s.article_platform_zhihu,
        }
    }
}

impl AppTheme {
    pub fn label(self, s: &Strings) -> &'static str {
        match self {
            Self::System => s.theme_system,
            Self::Light => s.theme_light,
            Self::Dark => s.theme_dark,
        }
    }

    pub fn to_egui(self) -> egui::ThemePreference {
        match self {
            Self::System => egui::ThemePreference::System,
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
        }
    }

    /// 菜单里点一下就轮换到下一个。
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub view_mode: ViewMode,
    pub theme: AppTheme,
    /// 界面语言。老配置文件里没有这个字段，会落到 `Language::default()`。
    pub language: Language,
    pub show_outline: bool,
    pub show_line_numbers: bool,
    /// 编辑器是否自动换行。关闭后长行改为横向滚动。
    pub editor_wrap: bool,
    /// 预览区是否显示行内 HTML 的原始文本（默认按纯文本渲染）。
    pub show_syntax_themes: bool,
    /// 预览区是否把 `$...$` / `$$...$$` 渲染成公式。
    pub render_math: bool,
    /// Word 导出时把 GFM 脚注写成文末尾注（默认写成页脚脚注）。
    pub word_endnotes: bool,
    /// 预览区文章阅读主题（默认 / 公众号体 / 知乎体）。
    pub article_theme: ArticleTheme,
    /// 界面缩放系数，1.0 为 100%。
    pub zoom: f32,
    /// 最近打开过的文件，最新的在前。
    pub recent: Vec<PathBuf>,
    /// 打开/保存对话框的起始目录。
    pub last_dir: Option<PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            view_mode: ViewMode::Split,
            theme: AppTheme::System,
            language: Language::default(),
            show_outline: true,
            show_line_numbers: true,
            editor_wrap: true,
            show_syntax_themes: false,
            render_math: true,
            word_endnotes: false,
            article_theme: ArticleTheme::default(),
            zoom: 1.0,
            recent: Vec::new(),
            last_dir: None,
        }
    }
}

impl Preferences {
    /// 缩放系数的合法区间，避免用户把界面缩到看不见。
    pub const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

    /// 把某个文件提到最近列表最前面（去重 + 截断）。
    pub fn touch_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(MAX_RECENT);

        // 注意：相对路径（比如 `litesee foo.md`）的 parent() 是空路径而不是 None，
        // 直接存进去会让下次的"打开"对话框落在奇怪的地方。
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            self.last_dir = Some(dir.to_path_buf());
        }
    }

    /// 丢掉已经不存在的最近文件（外接盘拔掉、文件被删等）。
    pub fn prune_recent(&mut self) {
        self.recent.retain(|p| p.exists());
        if self
            .last_dir
            .as_ref()
            .is_some_and(|dir| dir.as_os_str().is_empty())
        {
            self.last_dir = None;
        }
    }

    /// 把持久化的缩放系数推给 egui。启动时调用一次即可。
    pub fn push_zoom_to(&self, ctx: &Context) {
        ctx.set_zoom_factor(
            self.zoom
                .clamp(*Self::ZOOM_RANGE.start(), *Self::ZOOM_RANGE.end()),
        );
    }
}

/// 作用在 egui 的缩放系数上。
///
/// 之所以不直接改 [`Preferences::zoom`]：egui 自己也会处理 ⌘+滚轮缩放，
/// 两边各推一次就会互相覆盖。让 egui 的 `zoom_factor` 当唯一事实来源，
/// 每帧再回读进偏好设置持久化，这样两种输入方式都自然生效。
pub fn apply_zoom(ctx: &Context, factor: f32) {
    let range = Preferences::ZOOM_RANGE;
    let next = (ctx.zoom_factor() * factor).clamp(*range.start(), *range.end());
    ctx.set_zoom_factor(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 老配置文件里没有这个字段，必须安全落到 Default（见文件头注释）。
    #[test]
    fn missing_article_theme_defaults_to_default() {
        let prefs: Preferences = serde_json::from_str("{}").expect("老配置应当能反序列化");
        assert_eq!(prefs.article_theme, ArticleTheme::Default);
        assert!(!prefs.word_endnotes);
    }

    #[test]
    fn article_theme_round_trips() {
        let mut prefs = Preferences::default();
        prefs.article_theme = ArticleTheme::Zhihu;
        let json = serde_json::to_string(&prefs).expect("序列化应当成功");
        let back: Preferences = serde_json::from_str(&json).expect("反序列化应当成功");
        assert_eq!(back.article_theme, ArticleTheme::Zhihu);
    }
}
