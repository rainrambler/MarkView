//! 版本（Edition）：中英文版是两个独立可执行程序，功能集和可用语言在这里分开。
//!
//! - 英文 / 国际版：`litesee.exe`（`src/main.rs`）
//! - 简体中文版：`litesee-zh.exe`（`src/bin/litesee_zh.rs`）
//!
//! 两个可执行程序共用同一套库代码（`src/lib.rs`）；区别只在启动时传入的 `Edition`。
//! 给英文 / 国际版追加其他西方语言时，在 `i18n.rs` 里加好语言条目，再把语言加进
//! [`Edition::languages`] 的 `International` 分支即可 —— 菜单、默认识别和偏好回退都读这里。

use std::path::PathBuf;

use crate::i18n::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    /// 英文 / 国际版：核心编辑、预览、HTML / Word 导出；不含中文平台文章美化。
    International,
    /// 简体中文版：完整功能，包括源码适配、文章 HTML 导出和公众号 / 知乎阅读主题。
    Chinese,
}

impl Edition {
    pub const ALL: [Self; 2] = [Self::International, Self::Chinese];

    /// 该版本可选的界面语言。
    ///
    /// 英文 / 国际版目前只有 English；后续加入其他西方语言时把对应 `Language`
    /// 追加到这里，语言菜单会自动列出（多于一种语言时才显示）。
    pub const fn languages(self) -> &'static [Language] {
        match self {
            Self::International => &[Language::En],
            Self::Chinese => &[Language::Zh],
        }
    }

    /// 首次启动（或偏好里的语言不属于当前版本时）使用的语言。
    pub fn default_language(self) -> Language {
        self.languages()[0]
    }

    pub fn allows_language(self, language: Language) -> bool {
        self.languages().contains(&language)
    }

    /// 是否提供中文平台文章美化：源码适配、文章 HTML 导出、公众号 / 知乎阅读主题。
    /// 只有中文版提供；英文 / 国际版的菜单、预览和动作分发都以这里为准。
    pub const fn has_article_beautify(self) -> bool {
        matches!(self, Self::Chinese)
    }

    /// 独立的偏好存储文件：两个可执行程序各用一份设置，互不覆盖。
    ///
    /// 英文 / 国际版沿用 eframe 的默认目录（`<data>/LiteSee/.../app.ron`）；
    /// 中文版放在同一数据目录下的 `zh/app.ron`。返回 `None` 时交给 eframe 默认处理。
    pub fn persistence_file(self) -> Option<PathBuf> {
        match self {
            Self::International => None,
            Self::Chinese => {
                eframe::storage_dir("LiteSee").map(|dir| dir.join("zh").join("app.ron"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions_have_separate_languages() {
        assert_eq!(Edition::International.languages(), &[Language::En]);
        assert_eq!(Edition::Chinese.languages(), &[Language::Zh]);

        assert!(Edition::International.allows_language(Language::En));
        assert!(!Edition::International.allows_language(Language::Zh));
        assert!(Edition::Chinese.allows_language(Language::Zh));
        assert!(!Edition::Chinese.allows_language(Language::En));

        assert_eq!(Edition::International.default_language(), Language::En);
        assert_eq!(Edition::Chinese.default_language(), Language::Zh);
    }

    #[test]
    fn article_beautify_is_chinese_edition_only() {
        assert!(!Edition::International.has_article_beautify());
        assert!(Edition::Chinese.has_article_beautify());
    }

    #[test]
    fn chinese_edition_uses_a_separate_persistence_file() {
        assert_eq!(Edition::International.persistence_file(), None);
        // 在能确定数据目录的平台上，中文版必须写到独立的 zh/app.ron。
        if let Some(default_dir) = eframe::storage_dir("LiteSee") {
            let zh = Edition::Chinese.persistence_file().expect("中文版存储路径");
            assert!(zh.starts_with(&default_dir));
            assert_ne!(zh, default_dir.join("app.ron"));
            assert_eq!(zh.file_name().and_then(|n| n.to_str()), Some("app.ron"));
        }
    }
}
