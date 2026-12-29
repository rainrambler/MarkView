//! 应用状态与主循环。
//!
//! 交互分两步走：UI 代码只往一个 `Vec<Action>` 里塞"用户想干什么"，
//! 等所有面板画完之后再统一执行。好处是菜单项和快捷键可以共用同一套处理逻辑，
//! 而且不会在画 UI 的时候和借用检查器打架。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Context, Key, KeyboardShortcut, Modifiers, ViewportCommand};
use egui_commonmark::CommonMarkCache;
use egui_extras::syntax_highlighting::CodeTheme;

use crate::beautify::{
    ArticleExportOptions, ImageMode, MathMode, Notice, Platform, RewriteOptions, RewriteResult,
};
use crate::document::{DiskConflict, DocError, Document};
use crate::docx;
use crate::edition::Edition;
use crate::fonts;
use crate::i18n::{Language, fill};
use crate::insert::TableAlign;
use crate::markdown::{self, Heading, Stats, byte_to_char};
use crate::math;
use crate::mermaid;
use crate::prefs::{ArticleTheme, Preferences, ViewMode};
use crate::shortcuts::keys;
use crate::ui;
use crate::ui::find::FindState;

/// 产品名。窗口标题、`About` 弹窗都引它，改名字只需要动这一处。
///
/// 它同时也是 eframe 存偏好设置用的目录名，改了会让老用户的设置"失效"一次。
pub const APP_NAME: &str = "LiteSee";

/// 偏好设置在 eframe storage 里的键。
const PREFS_KEY: &str = "litesee.preferences.v1";

/// 外部文件改动的巡检间隔。原先每画一帧都 `fs::metadata`，大文档滚动 / 输入时
/// 每帧多一次系统调用；改成节流后空闲时也靠它定时唤醒检查。
const DISK_POLL_INTERVAL: Duration = Duration::from_millis(750);

/// 分栏时编辑区的最小宽度，按"分栏可用宽度"（扣掉大纲、状态栏之后）的比例算。
/// 用比例而不是固定值，是为了窄窗口还能把编辑区拖窄，宽窗口又不会留一条挤到看不见的缝。
const EDITOR_MIN_RATIO: f32 = 0.15;
/// 比例的换算结果仍要夹在这个区间里：窗口最小内宽 760 时 15% 太小，超宽屏时又太大。
const EDITOR_MIN_FLOOR: f32 = 160.0;
const EDITOR_MIN_CEIL: f32 = 420.0;

/// 分栏时编辑区的初始宽度占"分栏可用宽度"的比例。
/// 0.6 正好对上默认 1280 窗口下的老布局（620 / 1050），换到别的窗口尺寸也保持同样的视觉比例。
const EDITOR_DEFAULT_RATIO: f32 = 0.60;

/// 编辑面板的宽度上限，同时也给初始宽度封顶。
const EDITOR_MAX_SIZE: f32 = 1400.0;

/// 分栏里编辑面板的最小宽度，`available` 是扣掉大纲/状态栏之后剩下的宽度。
fn editor_min_size(available: f32) -> f32 {
    (available * EDITOR_MIN_RATIO).clamp(EDITOR_MIN_FLOOR, EDITOR_MIN_CEIL)
}

/// 分栏里编辑面板的初始宽度。只有还没有记住的分栏宽度时才用得上（首次启动、清空设置）。
fn editor_default_size(available: f32) -> f32 {
    (available * EDITOR_DEFAULT_RATIO).clamp(editor_min_size(available), EDITOR_MAX_SIZE)
}

/// 编辑区 TextEdit 的稳定 Id。查找跳转、加粗等操作都要靠它读写光标状态。
pub fn editor_id() -> egui::Id {
    egui::Id::unique("litesee.editor.text")
}

/// 平台名用当前界面语言显示，菜单、文件名后缀、toast 共用一处。
fn platform_label(platform: Platform, s: &crate::i18n::Strings) -> &'static str {
    match platform {
        Platform::WeChat => s.article_platform_wechat,
        Platform::Zhihu => s.article_platform_zhihu,
    }
}

/// 一个待跳转的位置，字符序号（不是字节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reveal {
    pub char_start: usize,
    pub char_end: usize,
}

/// 被"未保存改动"挡住的那件事，用户确认放弃后继续执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterDiscard {
    NewFile,
    OpenDialog,
    OpenPath(PathBuf),
    Quit,
}

impl AfterDiscard {
    /// 用户已经确认放弃修改后要执行的动作。
    pub(crate) fn force_action(&self) -> Action {
        match self {
            Self::NewFile => Action::ForceNew,
            Self::OpenDialog => Action::ForceOpen,
            Self::OpenPath(path) => Action::ForceOpenPath(path.clone()),
            Self::Quit => Action::ForceQuit,
        }
    }
}

/// 外部文件变化提示里用户做的选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalChoice {
    /// 丢弃内存中的内容，从磁盘重新加载。
    Reload,
    /// 用编辑器里的内容覆盖磁盘上的外部修改。
    Overwrite,
    /// 什么都不改，继续编辑（冲突保留，下次保存会再问）。
    Keep,
    /// 文件已被删掉：另存为一个新路径。
    SaveAs,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Dialog {
    #[default]
    None,
    About,
    Shortcuts,
    Discard {
        then: AfterDiscard,
    },
    /// 已打开的文件在磁盘上被外部改动 / 删除。
    /// `saving` 表示这次是保存动作触发的，提示重点变成"要不要覆盖"。
    ExternalChange {
        conflict: DiskConflict,
        saving: bool,
    },
    /// 「插入表格」弹窗的当前设置，每帧回写，关掉前一直留着。
    InsertTable(InsertTableState),
    /// 「导出为文章 HTML」弹窗的当前设置。
    ExportArticle(ExportArticleState),
    /// 「适配为文章源码」弹窗的当前设置。
    AdaptSource(AdaptSourceState),
}

/// 源码适配弹窗里的规则开关。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdaptSourceState {
    pub options: RewriteOptions,
}

impl AdaptSourceState {
    pub fn new(platform: Platform) -> Self {
        Self {
            options: RewriteOptions::for_platform(platform),
        }
    }
}

/// 文章导出弹窗里的选项。平台切换时公式模式跟着换默认值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportArticleState {
    pub platform: Platform,
    pub image_mode: ImageMode,
    pub image_prefix: String,
    pub math_mode: MathMode,
    pub keep_raw_html: bool,
}

impl Default for ExportArticleState {
    fn default() -> Self {
        let platform = Platform::default();
        Self {
            platform,
            image_mode: ImageMode::default(),
            image_prefix: String::new(),
            math_mode: platform.default_math_mode(),
            keep_raw_html: false,
        }
    }
}

impl ExportArticleState {
    pub fn set_platform(&mut self, platform: Platform) {
        self.platform = platform;
        self.math_mode = platform.default_math_mode();
    }

    pub fn options(&self, base_dir: Option<PathBuf>, render_math: bool) -> ArticleExportOptions {
        ArticleExportOptions {
            platform: self.platform,
            image_mode: self.image_mode,
            image_prefix: self.image_prefix.clone(),
            math_mode: self.math_mode,
            keep_raw_html: self.keep_raw_html,
            render_math,
            base_dir,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertTableState {
    pub rows: usize,
    pub cols: usize,
    pub align: TableAlign,
}

/// 「导出文章 HTML」弹窗的风险预扫描缓存。正文或影响扫描结果的两项选项没变就不重跑解析。
pub(crate) struct AnalyzeCache {
    version: u64,
    platform: Platform,
    render_math: bool,
    notices: Vec<Notice>,
}

/// 「适配为文章源码」弹窗的改写结果缓存，避免弹窗开着时每帧重写整篇正文。
pub(crate) struct AdaptCache {
    version: u64,
    options: RewriteOptions,
    result: RewriteResult,
}

impl Default for InsertTableState {
    fn default() -> Self {
        Self {
            rows: 3,
            cols: 3,
            align: TableAlign::Left,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    New,
    Open,
    OpenPath(PathBuf),
    ClearRecent,
    Save,
    SaveAs,
    /// 先保存，成功则继续执行原本被拦下的那件事。
    SaveAndProceed(AfterDiscard),
    /// 外部文件变化的提示框里选了怎么办。
    ResolveExternal(ExternalChoice),
    ExportHtml,
    ExportDocx,
    /// 打开「导出为文章 HTML」弹窗。
    ExportArticleHtml,
    /// 把当前选项生成的 HTML 写进剪贴板（html flavor + 纯文本 alt）。
    CopyArticleHtml,
    /// 保存成 `.html` 文件。
    SaveArticleHtml,
    /// 打开「适配为文章源码」弹窗。
    OpenAdaptSource(Platform),
    /// 按弹窗里的规则改写正文。
    AdaptSource,
    Quit,

    // 「已确认放弃修改」之后强制执行，不再问第二遍
    ForceNew,
    ForceOpen,
    ForceOpenPath(PathBuf),
    ForceQuit,

    SetView(ViewMode),
    /// 切预览区的文章阅读主题（默认 / 公众号体 / 知乎体）。
    SetArticleTheme(ArticleTheme),
    /// 切界面语言。同时把"最近打开"之类不受影响的东西原样留下。
    SetLanguage(Language),
    ToggleOutline,
    ToggleLineNumbers,
    ToggleWrap,
    ToggleMath,
    /// 切换 Word 导出的注释落点（脚注 / 尾注）。
    ToggleWordEndnotes,
    CycleTheme,
    ZoomIn,
    ZoomOut,
    ZoomReset,

    OpenFind,
    OpenReplace,
    CloseFind,
    FindStep(isize),
    ReplaceOne,
    ReplaceAll,

    About,
    Shortcuts,

    WrapSelection(&'static str, &'static str),
    ToggleLinePrefix(&'static str),
    SetHeading(u8),

    OpenInsertTable,
    InsertTable(usize, usize, TableAlign),
    InsertImage,
    InsertFootnote,
}

impl Action {
    /// 是否属于只在中文版提供的文章美化功能（源码适配 / 文章 HTML 导出 / 阅读主题）。
    fn is_article_beautify(&self) -> bool {
        matches!(
            self,
            Self::ExportArticleHtml
                | Self::CopyArticleHtml
                | Self::SaveArticleHtml
                | Self::OpenAdaptSource(_)
                | Self::AdaptSource
                | Self::SetArticleTheme(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    pub until: Instant,
}

/// 开发/验证用的截图钩子。
///
/// 用法：`LITESEE_SCREENSHOT=/tmp/a.png litesee demo.md`
/// 程序会在界面稳定几帧后把窗口内容写成 PNG 然后自己退出。
/// 存在的意义是在没有"屏幕录制"权限的机器上也能验收渲染效果
/// （egui 的截图走的是应用自己的帧缓冲，不依赖系统截屏）。
///
/// 等几帧是可以用 `LITESEE_SCREENSHOT_FRAMES` 调的：图片是异步解码的，
/// 文档里挂了张大图时默认的帧数可能不够，截出来就是空的（默认 30 帧约 0.5 秒）。
///
/// 旧名字 `MARKVIEW_SCREENSHOT` / `MDVIEWER_SCREENSHOT` 仍然认，免得老脚本突然失灵。
struct ScreenshotJob {
    path: PathBuf,
    /// 还要再等几帧，让 Markdown 缓存、图片加载都稳定下来。
    frames_left: u32,
    requested: bool,
    /// 截图由 egui 的异步回调送来，主循环下一帧从这里取。
    captured: Option<std::sync::mpsc::Receiver<Arc<egui::ColorImage>>>,
}

/// 截图钩子写到哪里去，从环境变量读。新名字优先，
/// 老名字（`MARKVIEW_SCREENSHOT` / `MDVIEWER_SCREENSHOT`）留给已经写好脚本的人。
fn screenshot_path() -> Option<PathBuf> {
    ["LITESEE_SCREENSHOT", "MARKVIEW_SCREENSHOT", "MDVIEWER_SCREENSHOT"]
        .into_iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
}

/// 截图前等几帧。给图片解码留时间，别把预览截成一片空白。
fn screenshot_frames() -> u32 {
    std::env::var("LITESEE_SCREENSHOT_FRAMES")
        .or_else(|_| std::env::var("MARKVIEW_SCREENSHOT_FRAMES"))
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(30)
}

impl Toast {
    fn new(kind: ToastKind, text: impl Into<String>, secs: u64) -> Self {
        Self {
            kind,
            text: text.into(),
            until: Instant::now() + Duration::from_secs(secs),
        }
    }

    fn info(text: impl Into<String>) -> Self {
        Self::new(ToastKind::Info, text, 4)
    }

    fn error(text: impl Into<String>) -> Self {
        Self::new(ToastKind::Error, text, 9)
    }
}

pub struct App {
    /// 当前可执行程序的版本（英文 / 国际版或中文版），决定可用语言和功能集。
    pub edition: Edition,
    pub doc: Document,
    pub prefs: Preferences,
    pub cache: CommonMarkCache,
    /// Mermaid 位图缓存，见 [`crate::mermaid`]。
    pub mermaid: mermaid::MermaidCache,
    /// 公式贴图缓存，见 [`crate::math`]。`Rc<RefCell<..>>` 是被
    /// `egui_commonmark` 逼出来的：它的公式回调要求 `'static`，只能由闭包自己持有。
    pub math: Rc<RefCell<math::MathCache>>,
    /// 预览渲染副本缓存（围栏别名、脚注搬移、Mermaid 分段判断），按 `text_version` 失效。
    pub preview_source: ui::preview::PreviewSource,
    /// 弹窗里按需重算的派生结果，见 [`AnalyzeCache`] / [`AdaptCache`]。
    pub(crate) analyze_cache: Option<AnalyzeCache>,
    pub(crate) adapt_cache: Option<AdaptCache>,
    pub code_theme: CodeTheme,
    pub dialog: Dialog,
    pub find: FindState,
    pub headings: Vec<Heading>,
    pub stats: Stats,
    /// 行首字符偏移索引，和 `headings` / `stats` 同寿命，编辑器与大利用它做 O(log n) 换算。
    pub line_index: markdown::LineIndex,
    pub cursor_line: usize,
    pub cursor_col: usize,
    /// 正文版本号。变了才重算大纲/统计/查找结果，避免每帧扫全文。
    pub text_version: u64,
    derived_version: u64,
    pub toast: Option<Toast>,
    /// 下一帧把键盘焦点交给编辑器。
    pub focus_editor: bool,
    /// 下一帧把光标移到这个位置并滚动过去。
    pub reveal: Option<Reveal>,
    /// 用户已经在确认框里点过"放弃/保存"，别再拦一次。
    bypass_guard: bool,
    /// 缓存标题，只有变了才发给窗口系统。
    last_title: Option<String>,
    /// 启动时选中的中文字体路径，"关于"弹窗里会提一句。
    pub font_path: Option<&'static str>,
    /// 上一次检查磁盘外部改动的时间，见 [`Self::poll_external_change`]。
    last_disk_poll: Option<Instant>,
    /// 见 [`ScreenshotJob`]。
    screenshot: Option<ScreenshotJob>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, edition: Edition) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let font_path = fonts::install(&cc.egui_ctx);

        let mut prefs = cc
            .storage
            .and_then(|storage| eframe::get_value::<Preferences>(storage, PREFS_KEY))
            .unwrap_or_default();
        // 偏好里的语言必须属于当前可执行程序。中文版和英文 / 国际版各用独立存储，
        // 这里再兜一层，避免旧配置或手工改文件把另一版本的语言带进来。
        if !edition.allows_language(prefs.language) {
            prefs.language = edition.default_language();
        }
        prefs.prune_recent();
        prefs.zoom = prefs.zoom.clamp(
            *Preferences::ZOOM_RANGE.start(),
            *Preferences::ZOOM_RANGE.end(),
        );

        let mut app = Self {
            edition,
            doc: Document::untitled(),
            prefs,
            cache: CommonMarkCache::default(),
            mermaid: mermaid::MermaidCache::default(),
            math: Rc::new(RefCell::new(math::MathCache::default())),
            preview_source: ui::preview::PreviewSource::default(),
            analyze_cache: None,
            adapt_cache: None,
            code_theme: CodeTheme::from_style(&cc.egui_ctx.style_of(cc.egui_ctx.theme())),
            dialog: Dialog::None,
            find: FindState::default(),
            headings: Vec::new(),
            stats: Stats::default(),
            line_index: markdown::LineIndex::default(),
            cursor_line: 0,
            cursor_col: 0,
            text_version: 1,
            derived_version: 0,
            toast: None,
            focus_editor: true,
            reveal: None,
            bypass_guard: false,
            last_title: None,
            font_path,
            last_disk_poll: None,
            screenshot: screenshot_path().map(|path| ScreenshotJob {
                path,
                frames_left: screenshot_frames(),
                requested: false,
                captured: None,
            }),
        };
        app.rebuild_derived();

        // 把持久化的缩放系数推给 egui（之后由 egui 的 zoom_factor 当唯一事实来源）
        app.prefs.push_zoom_to(&cc.egui_ctx);

        // 支持 `litesee 笔记.md`
        if let Some(arg) = std::env::args_os().nth(1) {
            let path = PathBuf::from(arg);
            if path.is_file() {
                app.load_path(path);
            } else {
                app.set_toast_error(fill(
                    app.prefs.language.strings().toast_file_not_found,
                    &[("path", &path.display().to_string())],
                ));
            }
        }
        app
    }

    // ---------------------------------------------------------------- 状态

    /// 正文被改动了：置脏、版本号 +1（下游据此重算派生数据）。
    pub fn touch(&mut self) {
        self.doc.dirty = true;
        self.text_version = self.text_version.wrapping_add(1);
        self.find.mark_dirty();
    }

    pub fn set_toast_info(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast::info(message));
    }

    pub fn set_toast_error(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast::error(message));
    }

    /// 需要时把大纲 / 统计 / 查找结果算一遍。
    fn rebuild_derived(&mut self) {
        if self.text_version != self.derived_version {
            self.derived_version = self.text_version;
            self.line_index = markdown::LineIndex::new(&self.doc.text);
            self.headings = markdown::outline(&self.doc.text);
            self.stats = markdown::stats(&self.doc.text);
        }

        // 查找栏没开时不必每帧为保留的旧查询重扫全文；打开查找时会重新标脏。
        if self.find.open {
            // 拆开借用：find 要可变、正文要不可变，直接写 self.find.rebuild(&self.doc.text)
            // 会让借用检查器看到两个指向 self 的借用，虽然字段其实是分开的
            let Self { find, doc, .. } = self;
            find.rebuild(&doc.text);
        }
    }

    /// 「导出文章」弹窗的风险预扫描，按正文版本与平台 / 公式开关缓存。
    pub(crate) fn cached_article_notices(&mut self, opts: &ArticleExportOptions) -> Vec<Notice> {
        let version = self.text_version;
        let stale = match &self.analyze_cache {
            Some(cached) => {
                cached.version != version
                    || cached.platform != opts.platform
                    || cached.render_math != opts.render_math
            }
            None => true,
        };
        if stale {
            let notices = crate::beautify::analyze(&self.doc.text, opts);
            self.analyze_cache = Some(AnalyzeCache {
                version,
                platform: opts.platform,
                render_math: opts.render_math,
                notices,
            });
        }
        self.analyze_cache
            .as_ref()
            .map(|cached| cached.notices.clone())
            .unwrap_or_default()
    }

    /// 「适配源码」弹窗的改写结果，按正文版本与规则缓存。
    pub(crate) fn cached_rewrite(&mut self, options: &RewriteOptions) -> &RewriteResult {
        let version = self.text_version;
        let stale = match &self.adapt_cache {
            Some(cached) => cached.version != version || &cached.options != options,
            None => true,
        };
        if stale {
            let result = crate::beautify::rewrite_source(&self.doc.text, options);
            self.adapt_cache = Some(AdaptCache {
                version,
                options: options.clone(),
                result,
            });
        }
        &self.adapt_cache.as_ref().expect("刚刚填充").result
    }

    // ---------------------------------------------------------------- 文件

    /// 装进一份新文档：清掉与旧正文绑定的缓存，让派生数据下一帧重算。
    fn install_document(&mut self, document: Document) {
        self.doc = document;
        // 换了正文，预览缓存必须清掉，否则会显示上一个文件的渲染结果
        self.cache = CommonMarkCache::default();
        self.mermaid.clear();
        self.math.borrow_mut().clear();
        self.preview_source.clear();
        self.analyze_cache = None;
        self.adapt_cache = None;
        self.find.mark_dirty();
        self.text_version = self.text_version.wrapping_add(1);
        self.reveal = Some(Reveal {
            char_start: 0,
            char_end: 0,
        });
        self.focus_editor = true;
    }

    fn load_path(&mut self, path: PathBuf) {
        // 转成绝对路径：命令行传 `demo.md` 时 cwd 一变，最近文件列表就失效了
        let path = path.canonicalize().unwrap_or(path);
        let s = self.prefs.language.strings();

        match Document::open(&path) {
            Ok(document) => {
                let lossy = document.lossy;
                self.install_document(document);
                self.prefs.touch_recent(&path);

                let shown = path.display().to_string();
                if lossy {
                    self.set_toast_error(fill(s.toast_lossy_open, &[("path", &shown)]));
                } else {
                    self.set_toast_info(fill(s.toast_opened, &[("path", &shown)]));
                }
            }
            Err(err) => self.set_toast_error(err.message(s)),
        }
    }

    /// 外部改动提示里选了「从磁盘重新加载」：丢弃内存版本，重新读盘。
    fn reload_from_disk(&mut self) {
        let Some(path) = self.doc.path.clone() else {
            return;
        };
        let s = self.prefs.language.strings();
        let mut fresh = self.doc.clone();
        match fresh.reload() {
            Ok(()) => {
                let lossy = fresh.lossy;
                self.install_document(fresh);
                let shown = path.display().to_string();
                if lossy {
                    self.set_toast_error(fill(s.toast_lossy_open, &[("path", &shown)]));
                } else {
                    self.set_toast_info(fill(s.toast_reloaded, &[("path", &shown)]));
                }
            }
            Err(err) => {
                // 重新加载失败（文件可能又被删了）：冲突还在，下一帧再提示一次
                self.doc.conflict_shown = false;
                self.set_toast_error(err.message(s));
            }
        }
    }

    /// 每帧看一眼磁盘：发现外部改动且当前没有别的弹窗时，提示用户处理。
    ///
    /// 文件元数据检查按 [`DISK_POLL_INTERVAL`] 节流，不再每画一帧就做一次
    /// `stat`；定时 `request_repaint_after` 保证程序空闲时也能及时看到外部改动。
    fn poll_external_change(&mut self, ctx: &Context) {
        let should_poll = self.doc.path.is_some() && self.doc.conflict.is_none();
        if should_poll {
            let now = Instant::now();
            let due = self
                .last_disk_poll
                .is_none_or(|last| now.duration_since(last) >= DISK_POLL_INTERVAL);
            if due {
                self.last_disk_poll = Some(now);
                self.doc.poll_disk();
            }
            ctx.request_repaint_after(DISK_POLL_INTERVAL);
        }
        if self.dialog == Dialog::None {
            if let Some(conflict) = self.doc.conflict {
                if !self.doc.conflict_shown {
                    self.doc.conflict_shown = true;
                    self.dialog = Dialog::ExternalChange {
                        conflict,
                        saving: false,
                    };
                }
            }
        }
    }

    fn do_new(&mut self) {
        let s = self.prefs.language.strings();
        self.install_document(Document::untitled());
        self.set_toast_info(s.toast_new_doc);
    }

    fn do_open_dialog(&mut self) {
        let s = self.prefs.language.strings();
        let mut dialog = rfd::FileDialog::new()
            .set_title(s.dialog_open_title)
            .add_filter(s.filter_markdown, crate::document::MARKDOWN_EXTENSIONS)
            .add_filter(s.filter_all_files, &["*"]);
        if let Some(dir) = self.prefs.last_dir.clone() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.load_path(path);
        }
    }

    /// 选一张本地图片，写成 Markdown 图片语法插到光标处。
    ///
    /// 图片文件本身不会被复制 —— 链接优先写成相对文档目录的路径，这样连同文档
    /// 一起搬走时图还在。文档未保存时以当前目录为基准（和预览的回退规则一致）。
    fn insert_image(&mut self, ctx: &Context) {
        let s = self.prefs.language.strings();
        let mut dialog = rfd::FileDialog::new()
            .set_title(s.dialog_insert_image_title)
            .add_filter(s.filter_images, crate::insert::IMAGE_EXTENSIONS);
        if let Some(dir) = self.prefs.last_dir.clone() {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        if let Some(dir) = path.parent() {
            self.prefs.last_dir = Some(dir.to_path_buf());
        }

        // 未保存的文档没有目录，退回当前目录，和预览的回退规则保持一致
        let base = self.doc.dir().or_else(|| std::env::current_dir().ok());
        ui::editor::insert_image(ctx, self, &path, base.as_deref());
        self.set_toast_info(fill(
            s.toast_image_inserted,
            &[("path", &path.display().to_string())],
        ));
    }

    /// 保存入口：磁盘上有未处理的外部改动时先问清楚，别悄悄覆盖掉别人的内容。
    fn request_save(&mut self) {
        if let Some(conflict) = self.doc.conflict {
            self.doc.conflict_shown = true;
            self.dialog = Dialog::ExternalChange {
                conflict,
                saving: true,
            };
        } else {
            self.save(false);
        }
    }

    pub fn save(&mut self, force_dialog: bool) {
        let s = self.prefs.language.strings();
        if force_dialog || self.doc.path.is_none() {
            let mut dialog = rfd::FileDialog::new()
                .set_title(if force_dialog {
                    s.dialog_save_as_title
                } else {
                    s.dialog_save_title
                })
                .add_filter(s.filter_markdown, crate::document::MARKDOWN_EXTENSIONS)
                .set_file_name(self.doc.display_name(s));
            if let Some(dir) = self.prefs.last_dir.clone() {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.save_file() {
                let result = self.doc.save_as(&path);
                self.finish_write(result, path);
            }
        } else {
            let result = self.doc.save();
            let path = self.doc.path.clone().unwrap_or_default();
            self.finish_write(result, path);
        }
    }

    fn finish_write(&mut self, result: Result<(), DocError>, path: PathBuf) {
        let s = self.prefs.language.strings();
        match result {
            Ok(()) => {
                // 文件此时已经存在，canonicalize 能成功
                let path = path.canonicalize().unwrap_or(path);
                self.prefs.touch_recent(&path);
                let shown = path.display().to_string();
                self.set_toast_info(fill(s.toast_saved, &[("path", &shown)]));
            }
            Err(err) => self.set_toast_error(err.message(s)),
        }
    }

    fn export_html(&mut self) {
        let s = self.prefs.language.strings();
        let stem = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| s.untitled_stem.to_owned());

        let mut dialog = rfd::FileDialog::new()
            .set_title(s.dialog_export_title)
            .add_filter(s.filter_html, &["html", "htm"])
            .set_file_name(format!("{stem}.html"));
        if let Some(dir) = self.prefs.last_dir.clone() {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };

        // 导出跟着预览的公式开关走：关掉的人多半是想让 `$` 留在文字里
        let html = markdown::to_html(&self.doc.text, &stem, s.html_lang, self.prefs.render_math);
        match std::fs::write(&path, html.as_bytes()) {
            Ok(()) => {
                if let Some(dir) = path.parent() {
                    self.prefs.last_dir = Some(dir.to_path_buf());
                }
                let shown = path.display().to_string();
                self.set_toast_info(fill(s.toast_exported, &[("path", &shown)]));
            }
            Err(err) => {
                self.set_toast_error(fill(s.toast_export_failed, &[("err", &err.to_string())]))
            }
        }
    }

    /// 导出真正的 Word 文档。和 HTML 导出一样，未保存的改动也原样写出去。
    fn export_docx(&mut self) {
        let s = self.prefs.language.strings();
        let stem = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| s.untitled_stem.to_owned());

        let mut dialog = rfd::FileDialog::new()
            .set_title(s.dialog_export_docx_title)
            .add_filter(s.filter_docx, &["docx"])
            .set_file_name(format!("{stem}.docx"));
        if let Some(dir) = self.prefs.last_dir.clone() {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };

        // 图片按文档所在目录解析；公式跟着同一个「数学公式」开关走。
        let base_dir = self.doc.dir();
        let placement = if self.prefs.word_endnotes {
            docx::NotePlacement::Endnote
        } else {
            docx::NotePlacement::Footnote
        };
        let result = docx::to_docx(
            &self.doc.text,
            &stem,
            base_dir.as_deref(),
            self.prefs.render_math,
            placement,
        )
        .and_then(|bytes| std::fs::write(&path, bytes).map_err(|err| err.to_string()));
        match result {
            Ok(()) => {
                if let Some(dir) = path.parent() {
                    self.prefs.last_dir = Some(dir.to_path_buf());
                }
                let shown = path.display().to_string();
                self.set_toast_info(fill(s.toast_exported, &[("path", &shown)]));
            }
            Err(err) => self.set_toast_error(fill(s.toast_export_failed, &[("err", &err)])),
        }
    }

    /// 文章导出弹窗里的选项，补上当前文档目录和「数学公式」开关。
    fn article_options(&self) -> ArticleExportOptions {
        let state = match &self.dialog {
            Dialog::ExportArticle(state) => state.clone(),
            _ => ExportArticleState::default(),
        };
        state.options(self.doc.dir(), self.prefs.render_math)
    }

    /// 把文章 HTML 写进剪贴板：HTML flavor 给编辑器，纯文本 alternative 兜底。
    fn copy_article_html(&mut self, ctx: &Context) {
        let s = self.prefs.language.strings();
        let opts = self.article_options();
        let platform = opts.platform;
        let article = crate::beautify::to_article_html(&self.doc.text, &opts);

        let note = if article.notices.is_empty() {
            String::new()
        } else {
            format!(
                " {}",
                fill(
                    s.article_notice_count,
                    &[("n", &article.notices.len().to_string())]
                )
            )
        };
        let message = fill(
            s.toast_article_copied,
            &[
                ("platform", platform_label(platform, s)),
                ("note", &note),
            ],
        );

        let copied = arboard::Clipboard::new().and_then(|mut clip| {
            clip.set_html(article.html.clone(), Some(article.plain.clone()))
        });
        match copied {
            Ok(()) => {
                self.dialog = Dialog::None;
                self.set_toast_info(message);
            }
            Err(_) => {
                // 剪贴板可能被别的进程占着：至少把纯文本放进去，并说明怎么办
                ctx.copy_text(article.plain);
                self.set_toast_error(s.toast_clipboard_failed);
            }
        }
    }

    /// 保存成 `.html`。HTML 只在用户选好路径之后才渲染，取消不花 rendering 的钱。
    fn save_article_html(&mut self) {
        let s = self.prefs.language.strings();
        let opts = self.article_options();
        let stem = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| s.untitled_stem.to_owned());
        let suffix = platform_label(opts.platform, s);

        let mut dialog = rfd::FileDialog::new()
            .set_title(s.dialog_export_title)
            .add_filter(s.filter_html, &["html", "htm"])
            .set_file_name(format!("{stem}-{suffix}.html"));
        if let Some(dir) = self.prefs.last_dir.clone() {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };

        let article = crate::beautify::to_article_html(&self.doc.text, &opts);
        match std::fs::write(&path, article.html.as_bytes()) {
            Ok(()) => {
                if let Some(dir) = path.parent() {
                    self.prefs.last_dir = Some(dir.to_path_buf());
                }
                self.dialog = Dialog::None;
                self.set_toast_info(fill(s.toast_exported, &[("path", &path.display().to_string())]));
            }
            Err(err) => {
                self.set_toast_error(fill(s.toast_export_failed, &[("err", &err.to_string())]))
            }
        }
    }

    /// 有未保存改动时先弹确认框；返回 true 表示可以立刻继续。
    fn guard(&mut self, then: AfterDiscard) -> bool {
        if !self.doc.dirty || self.bypass_guard {
            return true;
        }
        self.dialog = Dialog::Discard { then };
        false
    }

    // ---------------------------------------------------------------- 事件

    fn handle_actions(&mut self, ctx: &Context, mut actions: Vec<Action>) {
        // 边处理边追加：例如 SaveAndProceed 会往队尾塞一个 Force* 动作
        let mut index = 0usize;
        while index < actions.len() {
            let action = actions[index].clone();
            index += 1;

            // 版本功能分开：只有中文版提供文章美化。菜单里已经隐藏，这里再兜一层，
            // 保证排队的动作（或测试 / 旧脚本路径）在英文 / 国际版下也不会生效。
            if !self.edition.has_article_beautify() && action.is_article_beautify() {
                continue;
            }

            match action {
                Action::New => {
                    if self.guard(AfterDiscard::NewFile) {
                        self.do_new();
                    }
                }
                Action::Open => {
                    if self.guard(AfterDiscard::OpenDialog) {
                        self.do_open_dialog();
                    }
                }
                Action::OpenPath(path) => {
                    if self.guard(AfterDiscard::OpenPath(path.clone())) {
                        self.load_path(path);
                    }
                }
                Action::ClearRecent => self.prefs.recent.clear(),
                Action::Save => self.request_save(),
                Action::SaveAs => self.save(true),
                Action::SaveAndProceed(then) => {
                    if self.doc.conflict.is_some() {
                        // 外部改动还没解决：先让用户决定，原先"保存后继续"的动作暂停。
                        self.request_save();
                    } else {
                        self.save(false);
                        if !self.doc.dirty {
                            // 保存成功才关掉确认框；取消保存或写入失败时留在原地，
                            // 让用户还能改选「放弃改动 / 取消」。
                            self.dialog = Dialog::None;
                            actions.push(then.force_action());
                        }
                    }
                }
                Action::ResolveExternal(choice) => match choice {
                    ExternalChoice::Reload => {
                        self.dialog = Dialog::None;
                        self.reload_from_disk();
                    }
                    ExternalChoice::Overwrite => {
                        self.dialog = Dialog::None;
                        // 允许重新提示：写入成功会清掉冲突，失败则下一帧再问
                        self.doc.conflict_shown = false;
                        self.save(false);
                    }
                    ExternalChoice::Keep => {
                        // 冲突留在 doc 里：下次保存还会问，避免不知不觉覆盖外部内容
                        self.dialog = Dialog::None;
                    }
                    ExternalChoice::SaveAs => {
                        self.dialog = Dialog::None;
                        self.doc.conflict_shown = false;
                        self.save(true);
                    }
                },
                Action::ExportHtml => self.export_html(),
                Action::ExportDocx => self.export_docx(),
                Action::ExportArticleHtml => {
                    self.dialog = Dialog::ExportArticle(ExportArticleState::default());
                }
                Action::CopyArticleHtml => self.copy_article_html(&ctx),
                Action::SaveArticleHtml => self.save_article_html(),
                Action::OpenAdaptSource(platform) => {
                    self.dialog = Dialog::AdaptSource(AdaptSourceState::new(platform));
                }
                Action::AdaptSource => {
                    let options = match &self.dialog {
                        Dialog::AdaptSource(state) => state.options.clone(),
                        _ => continue,
                    };
                    let result = crate::beautify::rewrite_source(&self.doc.text, &options);
                    let s = self.prefs.language.strings();
                    if result.changes == 0 {
                        self.dialog = Dialog::None;
                        self.set_toast_info(s.adapt_no_changes);
                    } else {
                        let message = fill(
                            s.toast_adapted,
                            &[
                                ("platform", platform_label(options.platform, s)),
                                ("n", &result.changes.to_string()),
                            ],
                        );
                        ui::editor::replace_all(&ctx, self, result.text);
                        self.dialog = Dialog::None;
                        self.set_toast_info(message);
                    }
                }
                Action::Quit => {
                    if self.guard(AfterDiscard::Quit) {
                        self.bypass_guard = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                Action::ForceNew => self.do_new(),
                Action::ForceOpen => self.do_open_dialog(),
                Action::ForceOpenPath(path) => self.load_path(path),
                Action::ForceQuit => {
                    self.bypass_guard = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }

                Action::SetView(mode) => {
                    self.prefs.view_mode = mode;
                    if matches!(mode, ViewMode::Editor | ViewMode::Split) {
                        self.focus_editor = true;
                    }
                }
                Action::SetArticleTheme(theme) => self.prefs.article_theme = theme,
                Action::SetLanguage(language) => {
                    // 只接受当前可执行程序允许的语言；英文 / 国际版后续扩语言也只改 Edition。
                    if self.edition.allows_language(language) {
                        self.prefs.language = language;
                    }
                }
                Action::ToggleOutline => self.prefs.show_outline = !self.prefs.show_outline,
                Action::ToggleLineNumbers => {
                    self.prefs.show_line_numbers = !self.prefs.show_line_numbers;
                }
                Action::ToggleWrap => self.prefs.editor_wrap = !self.prefs.editor_wrap,
                Action::ToggleMath => self.prefs.render_math = !self.prefs.render_math,
                Action::ToggleWordEndnotes => {
                    self.prefs.word_endnotes = !self.prefs.word_endnotes;
                }
                Action::CycleTheme => self.prefs.theme = self.prefs.theme.next(),
                Action::ZoomIn => crate::prefs::apply_zoom(ctx, 1.1),
                Action::ZoomOut => crate::prefs::apply_zoom(ctx, 1.0 / 1.1),
                Action::ZoomReset => ctx.set_zoom_factor(1.0),

                Action::OpenFind => self.find.open(),
                Action::OpenReplace => self.find.open_replace(),
                Action::CloseFind => {
                    self.find.close();
                    self.focus_editor = true;
                }
                Action::FindStep(delta) => {
                    // 查找栏关着时 rebuild_derived 不再每帧重扫，这里先把匹配刷新到最新正文
                    {
                        let Self { find, doc, .. } = self;
                        find.rebuild(&doc.text);
                    }
                    self.find.step(delta);
                    self.reveal_current_match(ctx);
                }
                Action::ReplaceOne => ui::editor::find_replace_one(self, ctx),
                Action::ReplaceAll => {
                    let count = ui::editor::find_replace_all(self, ctx);
                    if count > 0 {
                        let s = self.prefs.language.strings();
                        self.set_toast_info(fill(s.toast_replaced, &[("n", &count.to_string())]));
                    }
                }

                Action::About => self.dialog = Dialog::About,
                Action::Shortcuts => self.dialog = Dialog::Shortcuts,

                Action::WrapSelection(prefix, suffix) => {
                    ui::editor::wrap_selection(ctx, self, prefix, suffix);
                }
                Action::ToggleLinePrefix(prefix) => {
                    ui::editor::toggle_line_prefix(ctx, self, prefix);
                }
                Action::SetHeading(level) => ui::editor::set_heading(ctx, self, level),

                Action::OpenInsertTable => {
                    self.dialog = Dialog::InsertTable(InsertTableState::default());
                }
                Action::InsertTable(rows, cols, align) => {
                    let s = self.prefs.language.strings();
                    let (markdown, first_cell) =
                        crate::insert::table(rows, cols, align, s.insert_table_header_prefix);
                    ui::editor::insert_table(ctx, self, &markdown, first_cell);
                }
                Action::InsertImage => self.insert_image(ctx),
                Action::InsertFootnote => ui::editor::insert_footnote(ctx, self),
            }
        }
    }

    /// 把当前查找匹配换算成字符序号，交给编辑器去跳转。
    fn reveal_current_match(&mut self, ctx: &Context) {
        let Some(found) = self.find.current_match() else {
            return;
        };
        self.reveal = Some(Reveal {
            char_start: byte_to_char(&self.doc.text, found.start),
            char_end: byte_to_char(&self.doc.text, found.end),
        });
        self.focus_editor = true;
        // 这次改动发生在面板画完之后，得主动要一帧才看得见
        ctx.request_repaint();
    }

    fn handle_shortcuts(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let mut pressed: Vec<Action> = Vec::new();
        ctx.input_mut(|input| {
            for (shortcut, action) in SHORTCUTS.iter() {
                if input.consume_shortcut(shortcut) {
                    pressed.push(action.clone());
                }
            }
        });

        // Esc 只在查找栏开着时被消费，免得抢走别的用途
        let escape = self.find.open
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));

        actions.append(&mut pressed);
        if escape {
            actions.push(Action::CloseFind);
        }
    }

    fn poll_dropped_files(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        for path in dropped {
            if path.is_file() {
                actions.push(Action::OpenPath(path));
            }
        }
    }

    fn handle_close_request(&mut self, ctx: &Context) {
        if !ctx.input(|input| input.viewport().close_requested()) {
            return;
        }
        if self.doc.dirty && !self.bypass_guard {
            // 先拦下这次关闭，问清楚再说
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Dialog::Discard {
                then: AfterDiscard::Quit,
            };
        }
    }

    /// 缩放以 egui 的 `zoom_factor` 为准（⌘+滚轮也由 egui 处理），
    /// 这里只负责每帧回读进偏好设置以便持久化。
    fn sync_zoom(&mut self, ctx: &Context) {
        self.prefs.zoom = ctx.zoom_factor().clamp(
            *Preferences::ZOOM_RANGE.start(),
            *Preferences::ZOOM_RANGE.end(),
        );
    }

    fn sync_code_theme(&mut self, ctx: &Context) {
        // 0.36 里 `Context::style()` 没了，要指明是哪个主题的样式
        let style = ctx.style_of(ctx.theme());
        if self.code_theme.is_dark() != style.visuals.dark_mode {
            self.code_theme = CodeTheme::from_style(&style);
        }
    }

    fn update_window_title(&mut self, ctx: &Context) {
        let s = self.prefs.language.strings();
        let title = format!(
            "{}{} · {APP_NAME}",
            if self.doc.dirty { "● " } else { "" },
            self.doc.display_name(s)
        );
        if self.last_title.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = Some(title);
        }
    }

    // ---------------------------------------------------------------- 提示

    fn draw_toast(&mut self, ctx: &Context) {
        let Some(toast) = self.toast.as_ref() else {
            return;
        };
        let remaining = toast
            .until
            .saturating_duration_since(Instant::now())
            .as_secs_f32();
        if remaining <= 0.0 {
            self.toast = None;
            return;
        }
        // 最后 0.4 秒淡出
        let alpha = (remaining / 0.4).min(1.0);
        ctx.request_repaint_after(Duration::from_millis(80));

        let visuals = ctx.style_of(ctx.theme()).visuals.clone();
        let fg = match toast.kind {
            ToastKind::Info => visuals.text_color(),
            ToastKind::Error => visuals.error_fg_color,
        };

        egui::Area::new(egui::Id::unique("litesee.toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -46.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(visuals.window_fill.gamma_multiply(alpha))
                    .stroke(visuals.window_stroke)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .shadow(visuals.window_shadow)
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(&toast.text).color(fg.gamma_multiply(alpha)));
                    });
            });
    }

    /// 见 [`ScreenshotJob`]。每帧推进一点点：等若干帧 -> 请求截图 -> 收到图后存盘退出。
    fn tick_screenshot(&mut self, ctx: &Context) {
        if self.screenshot.is_none() {
            return;
        }

        // 截图结果由 egui 的回调在下一帧前后送到这里
        let captured = self
            .screenshot
            .as_ref()
            .and_then(|job| job.captured.as_ref())
            .and_then(|rx| rx.try_recv().ok());

        if let Some(image) = captured {
            if let Some(job) = self.screenshot.as_ref() {
                let path = job.path.clone();
                let (width, height) = (image.width() as u32, image.height() as u32);
                let bytes: Vec<u8> = image
                    .pixels()
                    .iter()
                    .flat_map(|pixel| pixel.to_array())
                    .collect();

                match image::RgbaImage::from_raw(width, height, bytes) {
                    Some(buffer) => match buffer.save(&path) {
                        // 日志是给开发者看的，不跟着界面语言走
                        Ok(()) => eprintln!("[litesee] screenshot written to {}", path.display()),
                        Err(err) => eprintln!("[litesee] could not save screenshot: {err}"),
                    },
                    None => eprintln!("[litesee] screenshot dimensions do not match pixel count"),
                }
            }
            self.screenshot = None;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }

        let job = self.screenshot.as_mut().expect("上面已确认 Some");
        if job.frames_left > 0 {
            job.frames_left -= 1;
            ctx.request_repaint();
        } else if !job.requested {
            job.requested = true;
            let (tx, rx) = std::sync::mpsc::channel();
            job.captured = Some(rx);
            let ctx_for_cb: Context = (*ctx).clone();
            ctx.request_screenshot(move |image| {
                let _ = tx.send(image);
                ctx_for_cb.request_repaint();
            });
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    // egui 0.36 起 `App` 的入口是 `ui`（而不是老版本的 `update(ctx, frame)`）：
    // 框架直接把根 `Ui` 交给我们，面板都基于它来切分。
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Context 内部是 Arc，clone 一下最省事，免得和 `ui` 的可变借用打架
        let ctx = ui.ctx().clone();
        let mut actions: Vec<Action> = Vec::new();

        ui::install_theme(&ctx, &self.prefs);
        self.sync_zoom(&ctx);
        self.sync_code_theme(&ctx);
        self.poll_dropped_files(&ctx, &mut actions);
        self.poll_external_change(&ctx);
        self.handle_shortcuts(&ctx, &mut actions);
        self.handle_close_request(&ctx);
        self.rebuild_derived();
        self.update_window_title(&ctx);

        // 面板顺序决定嵌套关系：菜单栏和状态栏横跨整窗，
        // 大纲和编辑区依次从左侧切走空间，剩下的给预览。
        ui::menu::show(self, ui, &mut actions);

        egui::Panel::bottom("litesee.status.bar")
            .show(ui, |ui| ui::status::show(self, ui, &mut actions));

        let show_outline =
            self.prefs.show_outline && !matches!(self.prefs.view_mode, ViewMode::Preview);
        if show_outline {
            egui::Panel::left("litesee.outline.panel")
                .resizable(true)
                .default_size(230.0)
                .min_size(160.0)
                .max_size(420.0)
                .show(ui, |ui| ui::outline::show(self, ui, &mut actions));
        }

        match self.prefs.view_mode {
            ViewMode::Editor => {
                egui::CentralPanel::default_margins()
                    .show(ui, |ui| ui::editor::show(self, ui, &mut actions));
            }
            ViewMode::Preview => {
                // 只看预览时没有编辑面板，查找栏单独占顶部一行，否则 ⌘F 毫无反应
                if self.find.open {
                    egui::Panel::top("litesee.find.panel").show(ui, |ui| {
                        ui::editor::find_bar(self, ui, &mut actions);
                    });
                }
                egui::CentralPanel::default_margins()
                    .show(ui, |ui| ui::preview::show(self, ui, &mut actions));
            }
            ViewMode::Split => {
                // 每帧按当前分栏宽度重算：窗口缩放、大纲开关都会改变这两个值。
                // 已记住的分栏宽度由 egui 的 PanelState 决定，这里的默认值只在没有记录时生效。
                let available = ui.available_width();
                egui::Panel::left("litesee.editor.panel")
                    .resizable(true)
                    .default_size(editor_default_size(available))
                    .min_size(editor_min_size(available))
                    .max_size(EDITOR_MAX_SIZE)
                    .show(ui, |ui| ui::editor::show(self, ui, &mut actions));
                egui::CentralPanel::default_margins()
                    .show(ui, |ui| ui::preview::show(self, ui, &mut actions));
            }
        }

        self.handle_actions(&ctx, actions);

        // 弹窗可能产生新动作（保存后继续、放弃修改后继续…），再走一遍
        let mut dialog_actions: Vec<Action> = Vec::new();
        ui::dialogs::show(self, &ctx, &mut dialog_actions);
        if !dialog_actions.is_empty() {
            self.handle_actions(&ctx, dialog_actions);
        }

        self.draw_toast(&ctx);
        self.tick_screenshot(&ctx);
    }

    /// 退出时把偏好设置写进 eframe 的持久化存储。
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, PREFS_KEY, &self.prefs);
    }
}

/// 快捷键表：按键常量 → 要执行的动作。
///
/// 按键本身定义在 [`crate::shortcuts::keys`]，界面标签也从同一批常量生成，
/// 所以 macOS 的 ⌘ 和 Windows 的 Ctrl 不会各写一份（也不会写歪）。
static SHORTCUTS: &[(KeyboardShortcut, Action)] = &[
    // 文件
    (keys::NEW, Action::New),
    (keys::OPEN, Action::Open),
    (keys::SAVE, Action::Save),
    (keys::SAVE_AS, Action::SaveAs),
    (keys::EXPORT_HTML, Action::ExportHtml),
    (keys::EXPORT_DOCX, Action::ExportDocx),
    (keys::QUIT, Action::Quit),
    // 视图
    (keys::VIEW_EDITOR, Action::SetView(ViewMode::Editor)),
    (keys::VIEW_SPLIT, Action::SetView(ViewMode::Split)),
    (keys::VIEW_PREVIEW, Action::SetView(ViewMode::Preview)),
    (keys::TOGGLE_OUTLINE, Action::ToggleOutline),
    (keys::TOGGLE_LINE_NUMBERS, Action::ToggleLineNumbers),
    (keys::CYCLE_THEME, Action::CycleTheme),
    (keys::ZOOM_IN, Action::ZoomIn),
    // 主键盘上的 "+" 得按 Shift+"="，所以 "=" 也收
    (keys::ZOOM_IN_EQUALS, Action::ZoomIn),
    (keys::ZOOM_OUT, Action::ZoomOut),
    (keys::ZOOM_RESET, Action::ZoomReset),
    // 查找 / 替换
    (keys::FIND, Action::OpenFind),
    (keys::REPLACE, Action::OpenReplace),
    (keys::FIND_NEXT, Action::FindStep(1)),
    (keys::FIND_PREV, Action::FindStep(-1)),
    // Markdown 格式化
    (keys::BOLD, Action::WrapSelection("**", "**")),
    (keys::ITALIC, Action::WrapSelection("*", "*")),
    (keys::STRIKETHROUGH, Action::WrapSelection("~~", "~~")),
    (keys::LINK, Action::WrapSelection("[", "](url)")),
    (keys::INLINE_CODE, Action::WrapSelection("`", "`")),
    (keys::BULLET_LIST, Action::ToggleLinePrefix("- ")),
    (keys::BLOCKQUOTE, Action::ToggleLinePrefix("> ")),
    (keys::HEADING1, Action::SetHeading(1)),
    (keys::HEADING2, Action::SetHeading(2)),
    (keys::HEADING3, Action::SetHeading(3)),
    (keys::INSERT_TABLE, Action::OpenInsertTable),
    (keys::INSERT_IMAGE, Action::InsertImage),
    (keys::INSERT_FOOTNOTE, Action::InsertFootnote),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn article_beautify_actions_are_language_gated() {
        // 英文界面下这些动作会被 handle_actions 统一跳过；普通导出不受影响。
        let gated = [
            Action::ExportArticleHtml,
            Action::CopyArticleHtml,
            Action::SaveArticleHtml,
            Action::OpenAdaptSource(Platform::WeChat),
            Action::OpenAdaptSource(Platform::Zhihu),
            Action::AdaptSource,
            Action::SetArticleTheme(ArticleTheme::WeChat),
            Action::SetArticleTheme(ArticleTheme::Zhihu),
        ];
        assert!(gated.iter().all(Action::is_article_beautify));
        assert!(!Action::ExportHtml.is_article_beautify());
        assert!(!Action::ExportDocx.is_article_beautify());
        assert!(!Action::SetLanguage(Language::En).is_article_beautify());
    }

    /// 同一个按键绑两个动作时，`consume_shortcut` 只会轮到第一个 —— 第二个静默失效。
    #[test]
    fn no_duplicate_bindings() {
        for (i, (keys, action)) in SHORTCUTS.iter().enumerate() {
            for (other_keys, other_action) in &SHORTCUTS[i + 1..] {
                assert_ne!(
                    keys, other_keys,
                    "{keys:?} 同时绑给了 {action:?} 和 {other_action:?}"
                );
            }
        }
    }

    /// 编辑区下限跟着分栏宽度走，但两头都要夹住。
    #[test]
    fn editor_min_size_scales_within_bounds() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;

        assert!(close(editor_min_size(530.0), 160.0)); // 760 宽窗口：15% 太小 → 下限
        assert!(close(editor_min_size(1280.0), 192.0)); // 按比例
        assert!(close(editor_min_size(2560.0), 384.0));
        assert!(close(editor_min_size(4000.0), 420.0)); // 超宽屏：封顶
    }

    /// 初始分栏同样按比例：默认 1280 窗口保持 620，窄窗口把省下的宽度让给预览，超宽屏封顶。
    #[test]
    fn editor_default_size_scales_within_bounds() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;

        assert!(close(editor_default_size(530.0), 318.0)); // 760 宽窗口：预览还剩 212
        assert!(close(editor_default_size(1050.0), 630.0)); // 默认 1280 窗口 ≈ 原来的 620
        assert!(close(editor_default_size(2330.0), 1398.0));
        assert!(close(editor_default_size(4000.0), EDITOR_MAX_SIZE)); // 超宽屏：封顶

        // 任何宽度下初始值都不能低于下限，否则首帧就会被夹回下限
        for available in [0.0, 100.0, 530.0, 1050.0, 4000.0] {
            assert!(editor_default_size(available) >= editor_min_size(available));
        }
    }

    /// 回归测试：菜单里的子菜单必须用 `SubMenuButton`。
    ///
    /// 曾经这里用的是给顶层菜单栏用的 `MenuButton`：点一下「Open Recent」会触发父菜单的
    /// CloseOnClick，整个 File 菜单直接关掉，最近文件列表根本出不来。这里用真实指针
    /// 事件走一遍菜单 → 子菜单 → 文件项，钉住这条链路。
    #[test]
    fn open_recent_submenu_sends_open_path() {
        use egui::{Event, PointerButton, RawInput};

        fn text_rect(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<egui::Rect> {
            fn walk(shape: &egui::epaint::Shape, needle: &str, out: &mut Vec<egui::Rect>) {
                match shape {
                    egui::epaint::Shape::Text(text) if text.galley.job.text.contains(needle) => {
                        out.push(egui::Rect::from_min_size(text.pos, text.galley.size()));
                    }
                    egui::epaint::Shape::Vec(shapes) => {
                        for shape in shapes {
                            walk(shape, needle, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut found = Vec::new();
            for clipped in shapes {
                walk(&clipped.shape, needle, &mut found);
            }
            found.into_iter().next()
        }

        fn pointer(pos: egui::Pos2, pressed: bool) -> RawInput {
            let mut events = Vec::new();
            if pressed {
                events.push(Event::PointerMoved(pos));
            }
            events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            RawInput {
                events,
                ..Default::default()
            }
        }

        fn click(
            screen: egui::Rect,
            pos: egui::Pos2,
            draw: &mut impl FnMut(RawInput) -> Vec<egui::epaint::ClippedShape>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let mut down = pointer(pos, true);
            down.screen_rect = Some(screen);
            let _ = draw(down);
            let mut up = pointer(pos, false);
            up.screen_rect = Some(screen);
            let _ = draw(up);
            // Popup / SubMenu 的 open 状态在帧末才写入，下一帧才画得出来
            draw(RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            })
        }

        let ctx = Context::default();
        let file = std::env::temp_dir().join(format!("litesee-recent-{}.md", std::process::id()));
        std::fs::write(&file, "hello").expect("临时文件应当写成功");

        let mut app = App {
            edition: Edition::International,
            doc: Document::untitled(),
            prefs: Preferences {
                recent: vec![file.clone()],
                ..Default::default()
            },
            cache: CommonMarkCache::default(),
            mermaid: mermaid::MermaidCache::default(),
            math: Rc::new(RefCell::new(math::MathCache::default())),
            preview_source: ui::preview::PreviewSource::default(),
            analyze_cache: None,
            adapt_cache: None,
            code_theme: CodeTheme::from_style(&ctx.style_of(ctx.theme())),
            dialog: Dialog::None,
            find: FindState::default(),
            headings: Vec::new(),
            stats: Stats::default(),
            line_index: markdown::LineIndex::default(),
            cursor_line: 0,
            cursor_col: 0,
            text_version: 1,
            derived_version: 0,
            toast: None,
            focus_editor: false,
            reveal: None,
            bypass_guard: false,
            last_title: None,
            font_path: None,
            last_disk_poll: None,
            screenshot: None,
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let idle = || RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut actions: Vec<Action> = Vec::new();
        let mut draw = |input: RawInput| {
            let mut out = ctx.run_ui(input, |ui| {
                crate::ui::menu::show(&mut app, ui, &mut actions)
            });
            out.textures_delta.clear();
            out.shapes
        };
        let shapes = draw(idle());
        let file_btn = text_rect(&shapes, "File").expect("File 菜单按钮");
        let shapes = click(screen, file_btn.center(), &mut draw);
        let recent = text_rect(&shapes, "Open Recent").expect("Open Recent 菜单项");
        let shapes = click(screen, recent.center(), &mut draw);
        assert!(
            text_rect(&shapes, "Clear list").is_some(),
            "点「Open Recent」应当展开子菜单，而不是关掉整个菜单"
        );

        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let item = text_rect(&shapes, &name).expect("最近文件菜单项");
        let _ = click(screen, item.center(), &mut draw);
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, Action::OpenPath(path) if path == &file)),
            "点击最近文件后应当发出 OpenPath：{actions:?}"
        );
        let _ = std::fs::remove_file(&file);
    }

    /// 回归测试：「保存并继续」成功后必须关掉确认框，否则下一帧又弹出来。
    #[test]
    fn save_and_continue_dismisses_dialog_after_save() {
        let ctx = Context::default();
        let file = std::env::temp_dir().join(format!(
            "litesee-save-continue-{}.md",
            std::process::id()
        ));
        std::fs::write(&file, "before").expect("临时文件应当写成功");

        let mut doc = Document::open(&file).expect("临时文件应当能打开");
        doc.text.push_str(" edited");
        doc.dirty = true;

        let mut app = App {
            edition: Edition::International,
            doc,
            prefs: Preferences::default(),
            cache: CommonMarkCache::default(),
            mermaid: mermaid::MermaidCache::default(),
            math: Rc::new(RefCell::new(math::MathCache::default())),
            preview_source: ui::preview::PreviewSource::default(),
            analyze_cache: None,
            adapt_cache: None,
            code_theme: CodeTheme::from_style(&ctx.style_of(ctx.theme())),
            dialog: Dialog::Discard {
                then: AfterDiscard::NewFile,
            },
            find: FindState::default(),
            headings: Vec::new(),
            stats: Stats::default(),
            line_index: markdown::LineIndex::default(),
            cursor_line: 0,
            cursor_col: 0,
            text_version: 1,
            derived_version: 0,
            toast: None,
            focus_editor: false,
            reveal: None,
            bypass_guard: false,
            last_title: None,
            font_path: None,
            last_disk_poll: None,
            screenshot: None,
        };

        app.handle_actions(&ctx, vec![Action::SaveAndProceed(AfterDiscard::NewFile)]);

        assert_eq!(app.dialog, Dialog::None, "保存成功后确认框应当关掉");
        assert!(app.doc.path.is_none(), "关掉后应继续新建空白文档");
        assert!(!app.doc.dirty);
        assert_eq!(
            std::fs::read_to_string(&file).expect("保存后的文件应当能读回"),
            "before edited"
        );

        let _ = std::fs::remove_file(&file);
    }

    fn app_with(doc: Document, ctx: &Context) -> App {
        App {
            edition: Edition::International,
            doc,
            prefs: Preferences::default(),
            cache: CommonMarkCache::default(),
            mermaid: mermaid::MermaidCache::default(),
            math: Rc::new(RefCell::new(math::MathCache::default())),
            preview_source: ui::preview::PreviewSource::default(),
            analyze_cache: None,
            adapt_cache: None,
            code_theme: CodeTheme::from_style(&ctx.style_of(ctx.theme())),
            dialog: Dialog::None,
            find: FindState::default(),
            headings: Vec::new(),
            stats: Stats::default(),
            line_index: markdown::LineIndex::default(),
            cursor_line: 0,
            cursor_col: 0,
            text_version: 1,
            derived_version: 0,
            toast: None,
            focus_editor: false,
            reveal: None,
            bypass_guard: false,
            last_title: None,
            font_path: None,
            last_disk_poll: None,
            screenshot: None,
        }
    }

    /// 回归测试：大纲里的长标题不能把左侧栏越撑越宽（否则看起来像有最小宽度、拖不窄）。
    #[test]
    fn long_outline_title_does_not_widen_panel() {
        let ctx = Context::default();
        let mut app = app_with(Document::untitled(), &ctx);
        app.doc.text = format!("# {}\n", "很长的标题".repeat(20));
        app.rebuild_derived();
        assert!(!app.headings.is_empty());

        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        let mut width = 0.0;
        for _ in 0..4 {
            let mut out = ctx.run_ui(input(), |ui| {
                let panel = egui::Panel::left("litesee.outline.panel")
                    .resizable(true)
                    .default_size(230.0)
                    .min_size(160.0)
                    .max_size(420.0)
                    .show(ui, |ui| {
                        let mut actions = Vec::new();
                        crate::ui::outline::show(&mut app, ui, &mut actions);
                    });
                width = panel.response.rect.width();
            });
            out.textures_delta.clear();
        }
        assert!(
            width <= 231.0,
            "长标题把大纲栏撑到了 {width}，应当保持默认宽度"
        );
    }

    /// 外部改动还没处理时保存，必须先问用户，不能悄悄覆盖磁盘内容。
    #[test]
    fn save_with_pending_conflict_asks_before_overwriting() {
        let ctx = Context::default();
        let file =
            std::env::temp_dir().join(format!("litesee-external-save-{}.md", std::process::id()));
        std::fs::write(&file, "before").unwrap();
        let mut doc = Document::open(&file).unwrap();
        std::fs::write(&file, "external change").unwrap();
        assert_eq!(doc.poll_disk(), Some(DiskConflict::Modified));

        let mut app = app_with(doc, &ctx);
        app.handle_actions(&ctx, vec![Action::Save]);
        assert_eq!(
            app.dialog,
            Dialog::ExternalChange {
                conflict: DiskConflict::Modified,
                saving: true
            }
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "external change",
            "用户还没选，磁盘内容不能被覆盖"
        );

        app.handle_actions(
            &ctx,
            vec![Action::ResolveExternal(ExternalChoice::Overwrite)],
        );
        assert_eq!(app.dialog, Dialog::None);
        assert_eq!(app.doc.conflict, None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
        let _ = std::fs::remove_file(&file);
    }

    /// 选「重新加载」：丢弃内存版本，正文换成磁盘上的新内容。
    #[test]
    fn reload_resolution_replaces_document_text() {
        let ctx = Context::default();
        let file = std::env::temp_dir().join(format!(
            "litesee-external-reload-{}.md",
            std::process::id()
        ));
        std::fs::write(&file, "before").unwrap();
        let mut doc = Document::open(&file).unwrap();
        doc.text.push_str(" unsaved");
        doc.dirty = true;
        std::fs::write(&file, "external change").unwrap();
        assert_eq!(doc.poll_disk(), Some(DiskConflict::Modified));

        let mut app = app_with(doc, &ctx);
        app.handle_actions(&ctx, vec![Action::ResolveExternal(ExternalChoice::Reload)]);
        assert_eq!(app.dialog, Dialog::None);
        assert_eq!(app.doc.text, "external change");
        assert!(!app.doc.dirty);
        assert_eq!(app.doc.conflict, None);
        let _ = std::fs::remove_file(&file);
    }
}
