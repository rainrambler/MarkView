//! 文章美化：把 Markdown 转成能直接粘进公众号 / 知乎编辑器的 HTML。
//!
//! 这两个平台的编辑器都会清洗 HTML：`<style>`、`class`、外链、本地图片都活不下来，
//! 所以这里走的不是 `markdown::to_html` 那条"自包含网页"的路，而是
//! **每个标签都带内联 style** 的片段。剪贴板由 app 层用 `arboard` 写成
//! `text/html` flavor（egui 自己的 `copy_text` 只能写纯文本）。
//!
//! 本模块只处理文本 + 规则，不碰 UI，方便单独测试。公式和 Mermaid 复用
//! `crate::math` / `crate::mermaid` 的纯 Rust 渲染，失败时退回源码并记一条 Notice，
//! 不让整篇导出失败。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use base64::Engine;
use egui::Color32;
use pulldown_cmark::{Alignment, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd, html};

use crate::markdown::escape_html;
use crate::{math, mermaid};

/// 目标平台。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Platform {
    #[default]
    WeChat,
    Zhihu,
}

impl Platform {
    /// 公众号会清洗内联 SVG，所以默认烘成 PNG；知乎对 SVG 更宽容。
    pub fn default_math_mode(self) -> MathMode {
        match self {
            Self::WeChat => MathMode::Png,
            Self::Zhihu => MathMode::Svg,
        }
    }

    /// 平台对应的样式常量。P0/P1 不开放自定义，只有这两套。
    pub fn tokens(self) -> StyleTokens {
        match self {
            Self::WeChat => StyleTokens {
                fg: "#3F3F3F",
                fg_dark: "#D6D6D6",
                muted: "#888888",
                muted_dark: "#9E9E9E",
                accent: "#07C160",
                link: "#576B95",
                border: "#E5E5E5",
                code_bg: "#F7F7F7",
                code_bg_dark: "#242424",
                body_px: 15,
                heading_px: 18,
                line_height: "1.75",
                letter_spacing: ".5px",
                column_px: 677,
            },
            Self::Zhihu => StyleTokens {
                fg: "#121212",
                fg_dark: "#E4E4E4",
                muted: "#8590A6",
                muted_dark: "#9AA5B5",
                accent: "#0066FF",
                link: "#0066FF",
                border: "#EBEBEB",
                code_bg: "#F6F6F6",
                code_bg_dark: "#252525",
                body_px: 15,
                heading_px: 20,
                line_height: "1.67",
                letter_spacing: "normal",
                column_px: 690,
            },
        }
    }
}

/// 一份平台样式 token。全部写成 CSS 字面量 —— 平台会剥掉 `<style>` 和 `class`。
#[derive(Debug, Clone, Copy)]
pub struct StyleTokens {
    pub fg: &'static str,
    /// 深色界面下的正文色（预览主题用；HTML 导出始终是浅色平台样式）。
    pub fg_dark: &'static str,
    pub muted: &'static str,
    pub muted_dark: &'static str,
    pub accent: &'static str,
    pub link: &'static str,
    pub border: &'static str,
    pub code_bg: &'static str,
    pub code_bg_dark: &'static str,
    pub body_px: u8,
    pub heading_px: u8,
    pub line_height: &'static str,
    pub letter_spacing: &'static str,
    /// 预览主题用的内容栏宽（px）。P1 的阅读主题会用到。
    #[allow(dead_code)]
    pub column_px: u16,
}

/// 公式的烘焙方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MathMode {
    /// 内联 `<svg>`，颜色写死（不用 `currentColor`）。
    Svg,
    /// PNG `data:` URI。公众号默认。
    #[default]
    Png,
}

/// 图片路径的处理方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageMode {
    /// 保留原路径并告警：平台会丢掉本地路径。
    #[default]
    KeepPath,
    /// 读文件烘成 base64 `data:` URI（部分编辑器会清掉，尽力而为）。
    InlineBase64,
    /// 把相对路径拼到用户填的图床前缀后。
    PrefixWith,
}

/// 导出选项。在 Modal 里编辑，复制 / 保存时才真正生效。
#[derive(Debug, Clone)]
pub struct ArticleExportOptions {
    pub platform: Platform,
    pub image_mode: ImageMode,
    /// `ImageMode::PrefixWith` 时用的公网前缀。
    pub image_prefix: String,
    pub math_mode: MathMode,
    pub keep_raw_html: bool,
    /// 与预览区「数学公式」开关保持一致：关掉则 `$...$` 原样留着。
    pub render_math: bool,
    /// 图片按文档所在目录解析。
    pub base_dir: Option<PathBuf>,
}

impl Default for ArticleExportOptions {
    fn default() -> Self {
        let platform = Platform::default();
        Self {
            platform,
            image_mode: ImageMode::default(),
            image_prefix: String::new(),
            math_mode: platform.default_math_mode(),
            keep_raw_html: false,
            render_math: true,
            base_dir: None,
        }
    }
}

/// 一条风险 / 提示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// 外链在公众号正文里不可点，已改成可见 URL。
    ExternalLink,
    /// 本地图片路径会被平台丢掉。
    LocalImage,
    /// `data:` 图片可能被清掉。
    DataUriImage,
    /// 脚注已内联化。
    Footnote,
    /// 原始 HTML 被丢弃。
    RawHtml,
    /// 公式已烘成图片（信息项）。
    Math,
    /// Mermaid 已烘成图片（信息项）。
    Mermaid,
    /// 公式渲染失败，保留源码。
    MathFailed,
    /// Mermaid 渲染失败，保留源码。
    MermaidFailed,
}

/// 剪贴板 / 文件要的东西：HTML flavor、纯文本 alternative、告警清单。
#[derive(Debug, Clone)]
pub struct ArticleHtml {
    pub html: String,
    pub plain: String,
    pub notices: Vec<Notice>,
}

fn parser_options(render_math: bool) -> Options {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_SMART_PUNCTUATION);
    if render_math {
        opts.insert(Options::ENABLE_MATH);
    }
    opts
}

/// 便宜的预扫描：只跑一遍事件流，不渲染公式 / 图，供 Modal 每帧显示。
pub fn analyze(text: &str, opts: &ArticleExportOptions) -> Vec<Notice> {
    let mut counts = [0usize; 9];
    let idx = |kind: NoticeKind| -> usize {
        match kind {
            NoticeKind::ExternalLink => 0,
            NoticeKind::LocalImage => 1,
            NoticeKind::DataUriImage => 2,
            NoticeKind::Footnote => 3,
            NoticeKind::RawHtml => 4,
            NoticeKind::Math => 5,
            NoticeKind::Mermaid => 6,
            NoticeKind::MathFailed => 7,
            NoticeKind::MermaidFailed => 8,
        }
    };

    for event in Parser::new_ext(text, parser_options(opts.render_math)) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                if opts.platform == Platform::WeChat && is_external(&dest_url) {
                    counts[idx(NoticeKind::ExternalLink)] += 1;
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                if dest_url.starts_with("data:") {
                    counts[idx(NoticeKind::DataUriImage)] += 1;
                } else if !is_external(&dest_url) {
                    counts[idx(NoticeKind::LocalImage)] += 1;
                }
            }
            Event::FootnoteReference(_) => counts[idx(NoticeKind::Footnote)] += 1,
            Event::Html(_) | Event::InlineHtml(_) => counts[idx(NoticeKind::RawHtml)] += 1,
            Event::InlineMath(_) | Event::DisplayMath(_) => counts[idx(NoticeKind::Math)] += 1,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang)))
                if lang.trim().eq_ignore_ascii_case("mermaid") =>
            {
                counts[idx(NoticeKind::Mermaid)] += 1;
            }
            _ => {}
        }
    }

    let kinds = [
        NoticeKind::ExternalLink,
        NoticeKind::LocalImage,
        NoticeKind::DataUriImage,
        NoticeKind::Footnote,
        NoticeKind::RawHtml,
        NoticeKind::Math,
        NoticeKind::Mermaid,
        NoticeKind::MathFailed,
        NoticeKind::MermaidFailed,
    ];
    kinds
        .into_iter()
        .zip(counts)
        .filter(|(_, count)| *count > 0)
        .map(|(kind, count)| Notice { kind, count })
        .collect()
}

fn is_external(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// 把 Markdown 转成带内联样式的 HTML。
pub fn to_article_html(text: &str, opts: &ArticleExportOptions) -> ArticleHtml {
    let mut notices = analyze(text, opts);
    let footnotes = collect_footnotes(text, opts.render_math);

    let mut conv = Converter::new(opts, &footnotes, false);
    for event in Parser::new_ext(text, parser_options(opts.render_math)) {
        conv.push(event);
    }
    conv.append_footnote_section();

    // 渲染阶段的失败合并进预扫描结果（同一类失败只记一次，count 累加）
    for extra in conv.extra_notices {
        if let Some(existing) = notices.iter_mut().find(|n| n.kind == extra.kind) {
            existing.count += extra.count;
        } else {
            notices.push(extra);
        }
    }

    ArticleHtml {
        html: conv.out,
        plain: plain_text(text, opts.render_math),
        notices,
    }
}

/// 第一遍：把脚注定义里的事件收起来。平台没有原生脚注，引用处替换成上标，
/// 文末再补一段注释区。事件是 borrowed 的，`into_static` 后才能跨两遍使用。
fn collect_footnotes(text: &str, render_math: bool) -> HashMap<String, Vec<Event<'static>>> {
    let mut out: HashMap<String, Vec<Event<'static>>> = HashMap::new();
    let mut events = Parser::new_ext(text, parser_options(render_math));
    while let Some(event) = events.next() {
        let Event::Start(Tag::FootnoteDefinition(label)) = event else {
            continue;
        };
        let label = label.into_string();
        let mut body = Vec::new();
        let mut depth = 1usize;
        for event in events.by_ref() {
            match &event {
                Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                Event::End(TagEnd::FootnoteDefinition) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            body.push(event.into_static());
        }
        out.insert(label, body);
    }
    out
}

/// 纯文本 alternative：剪贴板里同时放一份，贴到不支持 HTML 的地方不至于露标签。
fn plain_text(text: &str, render_math: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for event in Parser::new_ext(text, parser_options(render_math)) {
        match event {
            Event::Text(s) | Event::Code(s) => out.push_str(&s),
            Event::InlineMath(s) => out.push_str(&format!("${s}$")),
            Event::DisplayMath(s) => out.push_str(&format!("$${s}$$")),
            Event::FootnoteReference(s) => out.push_str(&format!("[{s}]")),
            Event::TaskListMarker(checked) => out.push_str(if checked { "☑ " } else { "☐ " }),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::End(TagEnd::Paragraph) => out.push_str("\n\n"),
            _ => {}
        }
    }
    out
}

/// 事件 → HTML 的转换器。只维护"当前在什么标签里"这点状态。
struct Converter<'a> {
    out: String,
    opts: &'a ArticleExportOptions,
    tokens: StyleTokens,
    footnotes: &'a HashMap<String, Vec<Event<'static>>>,
    /// 引用出现的顺序，决定上标编号和文末注释的顺序。
    used: Vec<String>,
    /// 外链的目的地栈，用来在 `</a>` 时补上可见 URL。
    links: Vec<String>,
    /// 图片的 alt / src，等到 `End(Image)` 才一起输出。
    image_alt: Option<String>,
    image_src: Option<String>,
    /// 代码块缓冲区：(语言, 正文)。
    code: Option<(String, String)>,
    /// 当前标题的标签名（知乎按原级别，公众号统一 h2）。
    heading_tag: String,
    /// 表格当前列对齐方式和列号。
    aligns: Vec<Alignment>,
    cell: usize,
    in_head: bool,
    /// 脚注定义内部是独立的片段，不再追加注释区。
    fragment: bool,
    extra_notices: Vec<Notice>,
}

impl<'a> Converter<'a> {
    fn new(
        opts: &'a ArticleExportOptions,
        footnotes: &'a HashMap<String, Vec<Event<'static>>>,
        fragment: bool,
    ) -> Self {
        Self {
            out: String::with_capacity(256),
            opts,
            tokens: opts.platform.tokens(),
            footnotes,
            used: Vec::new(),
            links: Vec::new(),
            image_alt: None,
            image_src: None,
            code: None,
            heading_tag: String::new(),
            aligns: Vec::new(),
            cell: 0,
            in_head: false,
            fragment,
            extra_notices: Vec::new(),
        }
    }

    fn raw(&mut self, html: &str) {
        self.out.push_str(html);
    }

    /// 文字走 `push_html`，让它负责 `&`、`<` 的转义。
    fn text(&mut self, s: &str) {
        html::push_html(&mut self.out, std::iter::once(Event::Text(CowStr::Borrowed(s))));
    }

    fn notice(&mut self, kind: NoticeKind) {
        if let Some(existing) = self.extra_notices.iter_mut().find(|n| n.kind == kind) {
            existing.count += 1;
        } else {
            self.extra_notices.push(Notice { kind, count: 1 });
        }
    }

    fn push(&mut self, event: Event<'_>) {
        // 代码块 / 图片内部的 Text 不当正文渲染，先收集起来
        if self.code.is_some() {
            if let Event::Text(s) = &event {
                self.code.as_mut().expect("刚确认 Some").1.push_str(s);
                return;
            }
        }
        if self.image_alt.is_some() {
            if let Event::Text(s) = &event {
                self.image_alt.as_mut().expect("刚确认 Some").push_str(s);
                return;
            }
        }

        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(end) => self.end(end),
            Event::Text(s) => self.text(&s),
            Event::Code(s) => {
                self.raw(&format!(
                    "<code style=\"background:{};padding:2px 5px;border-radius:3px;font-size:13px;\">",
                    self.tokens.code_bg
                ));
                self.text(&s);
                self.raw("</code>");
            }
            Event::InlineMath(tex) => self.math(&tex, false),
            Event::DisplayMath(tex) => self.math(&tex, true),
            Event::FootnoteReference(label) => self.footnote_ref(&label),
            Event::TaskListMarker(checked) => {
                let (glyph, color) = if checked {
                    ("☑", self.tokens.accent)
                } else {
                    ("☐", self.tokens.muted)
                };
                self.raw(&format!(
                    "<span style=\"color:{color};font-size:15px;\">{glyph}</span>&nbsp;"
                ));
            }
            Event::HardBreak => self.raw("<br>"),
            Event::SoftBreak => self.raw("\n"),
            Event::Rule => self.raw(&format!(
                "<hr style=\"border:0;border-top:1px solid {};margin:2em 0;\">",
                self.tokens.border
            )),
            Event::Html(_) | Event::InlineHtml(_) => {
                if self.opts.keep_raw_html {
                    if let Event::Html(s) = event {
                        self.raw(&s);
                    } else if let Event::InlineHtml(s) = event {
                        self.raw(&s);
                    }
                }
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        let t = self.tokens;
        match tag {
            Tag::Paragraph => self.raw(&format!(
                "<p style=\"font-size:{p}px;line-height:{lh};color:{fg};letter-spacing:{ls};margin:0 0 1em;\">",
                p = t.body_px,
                lh = t.line_height,
                fg = t.fg,
                ls = t.letter_spacing
            )),
            Tag::Heading { level, .. } => {
                let size = heading_size(t, level as u8);
                let style = if self.opts.platform == Platform::WeChat {
                    format!(
                        "font-size:{size}px;font-weight:bold;color:{};border-left:4px solid {};padding-left:8px;margin:1.6em 0 .6em;line-height:1.4;",
                        t.fg, t.accent
                    )
                } else {
                    format!(
                        "font-size:{size}px;font-weight:bold;color:{};border-bottom:1px solid {};padding-bottom:.3em;margin:1.6em 0 .6em;line-height:1.4;",
                        t.fg, t.border
                    )
                };
                // 公众号正文里的 H1 常被平台样式接管，统一降一级
                let name = if self.opts.platform == Platform::WeChat {
                    "h2"
                } else {
                    match level {
                        pulldown_cmark::HeadingLevel::H1 => "h1",
                        pulldown_cmark::HeadingLevel::H2 => "h2",
                        pulldown_cmark::HeadingLevel::H3 => "h3",
                        pulldown_cmark::HeadingLevel::H4 => "h4",
                        pulldown_cmark::HeadingLevel::H5 => "h5",
                        pulldown_cmark::HeadingLevel::H6 => "h6",
                    }
                };
                self.heading_tag = name.to_owned();
                self.raw(&format!("<{name} style=\"{style}\">"));
            }
            Tag::Emphasis => self.raw("<em>"),
            Tag::Strong => self.raw("<strong>"),
            Tag::Strikethrough => self.raw(&format!("<del style=\"color:{};\">", t.muted)),
            Tag::BlockQuote(kind) => {
                self.raw(&format!(
                    "<blockquote style=\"border-left:4px solid {};padding:0 12px;margin:1em 0;color:{};background:{};\">",
                    t.border, t.muted, t.code_bg
                ));
                if kind.is_some() {
                    self.raw(&format!(
                        "<strong style=\"color:{};\">提示：</strong>",
                        t.accent
                    ));
                }
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.into_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(start) => {
                if start.is_some() {
                    self.raw(&format!(
                        "<ol style=\"padding-left:1.6em;margin:0 0 1em;font-size:{}px;line-height:{};\">",
                        t.body_px, t.line_height
                    ));
                } else {
                    self.raw(&format!(
                        "<ul style=\"padding-left:1.6em;margin:0 0 1em;font-size:{}px;line-height:{};\">",
                        t.body_px, t.line_height
                    ));
                }
            }
            Tag::Item => self.raw("<li style=\"margin:.25em 0;\">"),
            Tag::FootnoteDefinition(_) => {}
            Tag::Table(aligns) => {
                self.aligns = aligns;
                self.cell = 0;
                self.raw(&format!(
                    "<table style=\"border-collapse:collapse;width:100%;font-size:14px;margin:0 0 1em;\">"
                ));
            }
            Tag::TableHead => {
                self.in_head = true;
                self.raw(&format!(
                    "<thead style=\"background:{};\">",
                    t.code_bg
                ));
            }
            Tag::TableRow => {
                self.cell = 0;
                self.raw("<tr>");
            }
            Tag::TableCell => {
                let align = self
                    .aligns
                    .get(self.cell)
                    .copied()
                    .unwrap_or(Alignment::None);
                self.cell += 1;
                let align_css = match align {
                    Alignment::Left => "text-align:left;",
                    Alignment::Center => "text-align:center;",
                    Alignment::Right => "text-align:right;",
                    Alignment::None => "",
                };
                let tag = if self.in_head { "th" } else { "td" };
                self.raw(&format!(
                    "<{tag} style=\"border:1px solid {};padding:6px 10px;{align_css}\">",
                    t.border
                ));
            }
            Tag::Link { dest_url, .. } => {
                let url = dest_url.into_string();
                self.links.push(url.clone());
                if self.opts.platform == Platform::WeChat {
                    self.raw(&format!("<span style=\"color:{};\">", t.link));
                } else {
                    self.raw(&format!(
                        "<a href=\"{}\" style=\"color:{};text-decoration:none;\">",
                        escape_html(&url),
                        t.link
                    ));
                }
            }
            Tag::Image { dest_url, .. } => {
                let src = resolve_image(&dest_url, self.opts);
                self.image_src = Some(src);
                self.image_alt = Some(String::new());
            }
            Tag::HtmlBlock => {}
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_)
            | Tag::Superscript
            | Tag::Subscript => {}
        }
    }

    fn end(&mut self, end: TagEnd) {
        let t = self.tokens;
        match end {
            TagEnd::Paragraph => self.raw("</p>"),
            TagEnd::Heading { .. } => {
                let tag = std::mem::take(&mut self.heading_tag);
                let tag = if tag.is_empty() { "h2" } else { &tag };
                self.raw(&format!("</{tag}>"));
            }
            TagEnd::Emphasis => self.raw("</em>"),
            TagEnd::Strong => self.raw("</strong>"),
            TagEnd::Strikethrough => self.raw("</del>"),
            TagEnd::BlockQuote(_) => self.raw("</blockquote>"),
            TagEnd::CodeBlock => self.finish_code(),
            TagEnd::List(ordered) => {
                self.raw(if ordered { "</ol>" } else { "</ul>" });
            }
            TagEnd::Item => self.raw("</li>"),
            TagEnd::FootnoteDefinition => {}
            TagEnd::Table => {
                self.raw("</table>");
                self.aligns.clear();
            }
            TagEnd::TableHead => {
                self.in_head = false;
                self.raw("</thead>");
            }
            TagEnd::TableRow => self.raw("</tr>"),
            TagEnd::TableCell => {
                let tag = if self.in_head { "th" } else { "td" };
                self.raw(&format!("</{tag}>"));
            }
            TagEnd::Link => {
                let url = self.links.pop().unwrap_or_default();
                if self.opts.platform == Platform::WeChat {
                    if is_external(&url) {
                        self.raw(&format!(
                            "</span><span style=\"font-size:12px;color:{};\">（{}）</span>",
                            t.muted,
                            escape_html(&url)
                        ));
                    } else {
                        self.raw("</span>");
                    }
                } else {
                    self.raw("</a>");
                }
            }
            TagEnd::Image => self.finish_image(),
            TagEnd::HtmlBlock
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_)
            | TagEnd::Superscript
            | TagEnd::Subscript => {}
        }
    }

    fn footnote_ref(&mut self, label: &str) {
        let number = match self.used.iter().position(|item| item == label) {
            Some(index) => index + 1,
            None => {
                self.used.push(label.to_owned());
                self.used.len()
            }
        };
        self.raw(&format!(
            "<sup style=\"color:{};font-size:12px;\">{}</sup>",
            self.tokens.link, number
        ));
    }

    fn math(&mut self, tex: &str, display: bool) {
        let t = self.tokens;
        if !self.opts.render_math {
            let wrapped = if display {
                format!("$${tex}$$")
            } else {
                format!("${tex}$")
            };
            self.text(&wrapped);
            return;
        }

        match self.opts.math_mode {
            MathMode::Svg => match math::to_html(tex, display) {
                Some(svg) => {
                    let mut html = svg.replace("currentColor", t.fg);
                    html = html.replace(
                        "class=\"math math-inline\"",
                        "style=\"display:inline-block;\"",
                    );
                    html = html.replace(
                        "class=\"math math-display\"",
                        "style=\"display:block;margin:1.2em 0;text-align:center;\"",
                    );
                    self.raw(&html);
                }
                None => self.math_fallback(tex, display),
            },
            MathMode::Png => match math::to_png(tex, display, hex_color(t.fg), 24.0) {
                Some(png) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&png.bytes);
                    let align = if !display && png.depth_px > 0.5 {
                        format!("vertical-align:-{}px;", png.depth_px.round())
                    } else if display {
                        "display:block;margin:1.2em auto;".to_owned()
                    } else {
                        "vertical-align:middle;".to_owned()
                    };
                    self.raw(&format!(
                        "<img src=\"data:image/png;base64,{data}\" width=\"{}\" height=\"{}\" style=\"{align}\" alt=\"{}\">",
                        png.width,
                        png.height,
                        escape_html(tex.trim())
                    ));
                }
                None => self.math_fallback(tex, display),
            },
        }
    }

    fn math_fallback(&mut self, tex: &str, display: bool) {
        self.notice(NoticeKind::MathFailed);
        let source = if display {
            format!("$${tex}$$")
        } else {
            format!("${tex}$")
        };
        self.text(&source);
    }

    fn finish_code(&mut self) {
        let Some((lang, code)) = self.code.take() else {
            return;
        };
        let t = self.tokens;
        let pre_open = format!(
            "<pre style=\"background:{};border:1px solid {};border-radius:4px;padding:12px;overflow:auto;font-size:13px;line-height:1.5;\"><code>",
            t.code_bg, t.border
        );

        if lang.trim().eq_ignore_ascii_case("mermaid") {
            match mermaid::to_png(&code) {
                Ok(png) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&png);
                    self.raw(&format!(
                        "<figure style=\"margin:1.2em 0;\"><img src=\"data:image/png;base64,{data}\" style=\"width:100%;max-width:100%;height:auto;display:block;margin:auto;\"><figcaption style=\"font-size:12px;color:{};text-align:center;\">Mermaid 图</figcaption></figure>",
                        t.muted
                    ));
                }
                Err(_) => {
                    self.notice(NoticeKind::MermaidFailed);
                    self.raw(&pre_open);
                    self.text(&code);
                    self.raw("</code></pre>");
                }
            }
            return;
        }

        let syntax_set = syntax_set();
        let syntax = if lang.is_empty() {
            syntax_set.find_syntax_plain_text()
        } else {
            syntax_set
                .find_syntax_by_token(&lang)
                .or_else(|| syntax_set.find_syntax_by_extension(&lang))
                .unwrap_or_else(|| syntax_set.find_syntax_plain_text())
        };
        let highlighted = syntect::html::highlighted_html_for_string(&code, syntax_set, syntax, code_theme());
        match highlighted {
            Ok(html) => {
                // syntect 自带一个 `<pre style=...>`，剥掉外壳只留内联 span
                let inner = html
                    .find('>')
                    .map(|at| html[at + 1..].trim_end())
                    .unwrap_or("");
                let inner = inner.strip_suffix("</pre>").unwrap_or(inner);
                self.raw(&pre_open);
                self.raw(inner);
                self.raw("</code></pre>");
            }
            Err(_) => {
                self.raw(&pre_open);
                self.text(&code);
                self.raw("</code></pre>");
            }
        }
    }

    fn finish_image(&mut self) {
        let src = self.image_src.take().unwrap_or_default();
        let alt = self.image_alt.take().unwrap_or_default();
        self.image_src = None;
        self.image_alt = None;
        let t = self.tokens;
        self.raw(&format!(
            "<figure style=\"margin:1.2em 0;\"><img src=\"{}\" alt=\"{}\" style=\"width:100%;max-width:100%;height:auto;display:block;margin:auto;\"><figcaption style=\"font-size:12px;color:{};text-align:center;\">{}</figcaption></figure>",
            escape_html(&src),
            escape_html(&alt),
            t.muted,
            escape_html(&alt)
        ));
    }

    fn append_footnote_section(&mut self) {
        if self.fragment || self.used.is_empty() {
            return;
        }
        let t = self.tokens;
        self.raw(&format!(
            "<section style=\"border-top:1px solid {};padding-top:8px;margin-top:2em;font-size:12px;color:{};\">",
            t.border, t.muted
        ));
        let used = self.used.clone();
        for (index, label) in used.iter().enumerate() {
            self.raw(&format!("<p style=\"margin:0 0 .4em;\">{}. ", index + 1));
            if let Some(events) = self.footnotes.get(label) {
                let mut sub = Converter::new(self.opts, self.footnotes, true);
                for event in events {
                    sub.push(event.clone());
                }
                self.raw(&sub.out);
                self.extra_notices.extend(sub.extra_notices);
            }
            self.raw("</p>");
        }
        self.raw("</section>");
    }
}

/// `#121212` -> `Color32`。token 是 CSS 串，公式光栅化要的是颜色值。
pub(crate) fn hex_color(hex: &str) -> Color32 {
    let hex = hex.trim_start_matches('#');
    let byte = |range: std::ops::Range<usize>| {
        u8::from_str_radix(hex.get(range).unwrap_or("0"), 16).unwrap_or(0)
    };
    Color32::from_rgb(byte(0..2), byte(2..4), byte(4..6))
}

/// 标题字号：H1 用 token 里的大字号，往下按 0.82 / 0.68 / … 递减，
/// 和 `egui_commonmark` 的插值观感接近。
fn heading_size(tokens: StyleTokens, level: u8) -> u8 {
    let base = tokens.body_px as f32;
    let top = tokens.heading_px as f32;
    let ratio = match level {
        1 => 1.0,
        2 => 0.86,
        3 => 0.72,
        4 => 0.62,
        5 => 0.55,
        _ => 0.5,
    };
    (base + (top - base) * ratio).round() as u8
}

fn syntax_set() -> &'static syntect::parsing::SyntaxSet {
    static SET: OnceLock<syntect::parsing::SyntaxSet> = OnceLock::new();
    SET.get_or_init(syntect::parsing::SyntaxSet::load_defaults_newlines)
}

fn code_theme() -> &'static syntect::highlighting::Theme {
    static THEME: OnceLock<syntect::highlighting::Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let set = syntect::highlighting::ThemeSet::load_defaults();
        set.themes
            .get("InspiredGitHub")
            .cloned()
            .or_else(|| set.themes.values().next().cloned())
            .expect("syntect 至少带一套主题")
    })
}

/// 图片目的地处理。绝对路径、http(s)、data URI 原样留下，其余按选项转换。
fn resolve_image(dest: &str, opts: &ArticleExportOptions) -> String {
    if is_external(dest) || dest.starts_with("data:") {
        return dest.to_owned();
    }
    match opts.image_mode {
        ImageMode::KeepPath => dest.to_owned(),
        ImageMode::InlineBase64 => {
            let path = local_path(dest, opts.base_dir.as_deref());
            match std::fs::read(&path) {
                Ok(bytes) => format!(
                    "data:{};base64,{}",
                    mime_of(&path),
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                ),
                Err(_) => dest.to_owned(),
            }
        }
        ImageMode::PrefixWith => {
            if opts.image_prefix.trim().is_empty() {
                return dest.to_owned();
            }
            format!(
                "{}/{}",
                opts.image_prefix.trim_end_matches('/'),
                dest.trim_start_matches("./")
            )
        }
    }
}

fn local_path(dest: &str, base_dir: Option<&Path>) -> PathBuf {
    let unescaped = dest.strip_prefix("file://").unwrap_or(dest);
    let path = Path::new(unescaped);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    let base = base_dir
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    base.join(path)
}

fn mime_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

// ---------------------------------------------------------------- 源码改写

/// 源码改写的开关。默认值按平台给（公众号激进一些，知乎保守一些）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteOptions {
    pub platform: Platform,
    /// 压缩连续空行、给标题/代码块/表格补空行。
    pub normalize_blank_lines: bool,
    /// 把链接写成"文字（URL）"（公众号默认开；知乎保留链接）。
    pub inline_links: bool,
    /// 脚注改成"正文（注N）+ 文末注释区"。
    pub inline_footnotes: bool,
    /// GFM 告警框降级成带"提示："前缀的普通引用。
    pub downgrade_alerts: bool,
    /// `# 标题` -> `## 标题`。
    pub demote_h1: bool,
    /// `==高亮==` -> `**加粗**`（非标准语法，默认关）。
    pub highlight_to_strong: bool,
}

impl RewriteOptions {
    pub fn for_platform(platform: Platform) -> Self {
        let wechat = platform == Platform::WeChat;
        Self {
            platform,
            normalize_blank_lines: true,
            inline_links: wechat,
            inline_footnotes: true,
            downgrade_alerts: wechat,
            demote_h1: wechat,
            highlight_to_strong: false,
        }
    }
}

/// 一条改动的 before/after，给弹窗做前几行预览。
#[derive(Debug, Clone)]
pub struct ChangeSample {
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone)]
pub struct RewriteResult {
    pub text: String,
    /// 命中了多少条规则（含补/删空行），用于弹窗展示。
    pub changes: usize,
    pub samples: Vec<ChangeSample>,
    pub notices: Vec<Notice>,
}

/// 把 Markdown 源码改写成更适合在目标平台发布的样子。
///
/// 围栏代码块、行内代码、URL 内部和 HTML 注释都不会被改写；换行风格由
/// `Document` 层负责（内存里统一是 LF，保存时再恢复 CRLF / BOM）。
pub fn rewrite_source(text: &str, opts: &RewriteOptions) -> RewriteResult {
    let trailing_newline = text.ends_with('\n');
    let mut changes = 0usize;
    let mut samples: Vec<ChangeSample> = Vec::new();
    let footnotes = collect_footnote_defs(text);
    let mut used: Vec<String> = Vec::new();

    let mut lines: Vec<String> = Vec::with_capacity(text.lines().count() + 4);
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;

    for raw in text.lines() {
        let trimmed = raw.trim();

        if let Some((ch, len)) = fence {
            lines.push(raw.to_owned());
            if fence_close(trimmed, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some((ch, len)) = fence_open(trimmed) {
            fence = Some((ch, len));
            lines.push(raw.to_owned());
            continue;
        }

        if in_comment {
            lines.push(raw.to_owned());
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.contains("<!--") {
            in_comment = !trimmed.contains("-->");
            lines.push(raw.to_owned());
            continue;
        }

        // 脚注定义行整行删掉；引用会在正文里替换成（注N），定义挪到文末
        if footnote_def(trimmed).is_some() {
            changes += 1;
            record(&mut samples, raw, "");
            continue;
        }

        let rewritten = rewrite_inline(raw, opts, &footnotes, &mut used, &mut changes);
        if rewritten != raw {
            record(&mut samples, raw, &rewritten);
        }
        let mut line = rewritten;

        if opts.downgrade_alerts {
            if let Some(replaced) = downgrade_alert(&line) {
                record(&mut samples, &line, &replaced);
                line = replaced;
                changes += 1;
            }
        }
        if opts.demote_h1 && line.starts_with("# ") {
            let replaced = format!("#{line}");
            record(&mut samples, &line, &replaced);
            line = replaced;
            changes += 1;
        }

        lines.push(line);
    }

    if opts.normalize_blank_lines {
        lines = normalize_blanks(lines, &mut changes);
    }

    // 文末注释区。编号按引用第一次出现的顺序，和 HTML 导出一致。
    if opts.inline_footnotes && !used.is_empty() {
        if !lines.is_empty() && !lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.push(String::new());
        }
        for (index, label) in used.iter().enumerate() {
            let content = footnotes
                .get(label)
                .map(String::as_str)
                .unwrap_or(label.as_str());
            lines.push(format!("注{}：{content}", index + 1));
        }
    }

    // `lines()` 丢掉了原文末尾的换行，补回去（Document 在内存里统一用 LF）
    let mut out = lines.join("\n");
    if trailing_newline {
        out.push('\n');
    }

    RewriteResult {
        text: out,
        changes,
        samples,
        notices: rewrite_notices(text, opts),
    }
}

fn record(samples: &mut Vec<ChangeSample>, before: &str, after: &str) {
    if samples.len() < 8 && before != after {
        samples.push(ChangeSample {
            before: before.to_owned(),
            after: after.to_owned(),
        });
    }
}

/// 围栏开头/结尾共用的判定：同类字符、至少 3 个。
fn fence_open(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

fn fence_close(trimmed: &str, ch: char, len: usize) -> bool {
    let run = trimmed.chars().take_while(|c| *c == ch).count();
    run >= len && trimmed[run..].trim().is_empty()
}

fn is_heading(trimmed: &str) -> bool {
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return false;
    }
    trimmed[hashes..].starts_with(' ') || trimmed.len() == hashes
}

/// 行首脚注定义 `[^label]: 内容`。
fn footnote_def(trimmed: &str) -> Option<(String, String)> {
    let rest = trimmed.strip_prefix("[^")?;
    let at = rest.find("]:")?;
    let label = &rest[..at];
    if label.is_empty() {
        return None;
    }
    Some((label.to_owned(), rest[at + 2..].trim().to_owned()))
}

fn collect_footnote_defs(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((ch, len)) = fence {
            if fence_close(trimmed, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some((ch, len)) = fence_open(trimmed) {
            fence = Some((ch, len));
            continue;
        }
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.contains("<!--") {
            in_comment = !trimmed.contains("-->");
            continue;
        }
        if let Some((label, content)) = footnote_def(trimmed) {
            out.insert(label, content);
        }
    }
    out
}

/// 改写一行，但把反引号包裹的行内代码原样留下。
fn rewrite_inline(
    line: &str,
    opts: &RewriteOptions,
    footnotes: &HashMap<String, String>,
    used: &mut Vec<String>,
    changes: &mut usize,
) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        let Some(tick) = rest.find('`') else {
            out.push_str(&rewrite_segment(rest, opts, footnotes, used, changes));
            break;
        };
        out.push_str(&rewrite_segment(
            &rest[..tick],
            opts,
            footnotes,
            used,
            changes,
        ));
        let run = rest[tick..].chars().take_while(|c| *c == '`').count();
        let marker = "`".repeat(run);
        let Some(end) = rest[tick + run..].find(&marker) else {
            out.push_str(&rest[tick..]);
            break;
        };
        let code_end = tick + run + end + run;
        out.push_str(&rest[tick..code_end]);
        rest = &rest[code_end..];
    }
    out
}

/// 改写一段普通文字：外链、锚点、脚注引用、非标准高亮。
fn rewrite_segment(
    seg: &str,
    opts: &RewriteOptions,
    footnotes: &HashMap<String, String>,
    used: &mut Vec<String>,
    changes: &mut usize,
) -> String {
    let chars: Vec<char> = seg.chars().collect();
    let mut out = String::with_capacity(seg.len());
    let mut i = 0usize;
    while i < chars.len() {
        // 脚注引用 ->（注N）
        if opts.inline_footnotes && chars[i] == '[' && chars.get(i + 1) == Some(&'^') {
            if let Some(end) = find_close(&chars, i, '[', ']') {
                let label: String = chars[i + 2..end].iter().collect();
                if footnotes.contains_key(&label) {
                    let number = match used.iter().position(|item| item == &label) {
                        Some(index) => index + 1,
                        None => {
                            used.push(label);
                            used.len()
                        }
                    };
                    out.push_str(&format!("（注{number}）"));
                    *changes += 1;
                    i = end + 1;
                    continue;
                }
            }
        }

        // `==高亮==` -> `**加粗**`
        if opts.highlight_to_strong && chars.get(i) == Some(&'=') && chars.get(i + 1) == Some(&'=') {
            // 按字符找闭合的 `==`：`String::find` 返回的是字节偏移，中文会让切片越界
            let end = chars[i + 2..]
                .windows(2)
                .position(|pair| pair[0] == '=' && pair[1] == '=');
            if let Some(end) = end {
                let inner: String = chars[i + 2..i + 2 + end].iter().collect();
                if !inner.is_empty() {
                    out.push_str(&format!("**{inner}**"));
                    *changes += 1;
                    i += 4 + end;
                    continue;
                }
            }
        }

        // 链接：图片前面的 `[` 不算；只降级 http(s) 外链和 # 锚点
        if chars[i] == '[' && (i == 0 || chars[i - 1] != '!') {
            if let Some(close_bracket) = find_close(&chars, i, '[', ']') {
                if chars.get(close_bracket + 1) == Some(&'(') {
                    if let Some(close_paren) = find_close(&chars, close_bracket + 1, '(', ')') {
                        let text: String = chars[i + 1..close_bracket].iter().collect();
                        let dest: String =
                            chars[close_bracket + 2..close_paren].iter().collect();
                        let dest = dest.split_whitespace().next().unwrap_or("").trim_matches('<').trim_matches('>');
                        if opts.platform == Platform::WeChat && opts.inline_links {
                            if is_external(dest) {
                                out.push_str(&text);
                                out.push('（');
                                out.push_str(dest);
                                out.push('）');
                                *changes += 1;
                                i = close_paren + 1;
                                continue;
                            }
                            if dest.starts_with('#') {
                                out.push_str(&text);
                                *changes += 1;
                                i = close_paren + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }

        out.push(chars[i]);
        i += 1;
    }
    out
}

fn find_close(chars: &[char], at: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (index, c) in chars.iter().enumerate().skip(at) {
        if *c == open {
            depth += 1;
        } else if *c == close {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// GFM 告警框 -> 普通引用 + 加粗标签。
fn downgrade_alert(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix("> ")?;
    let kind = rest.strip_prefix("[!")?;
    let end = kind.find(']')?;
    let name = &kind[..end];
    if !matches!(
        name.to_ascii_uppercase().as_str(),
        "NOTE" | "TIP" | "IMPORTANT" | "WARNING" | "CAUTION"
    ) {
        return None;
    }
    let label = match name.to_ascii_uppercase().as_str() {
        "TIP" => "技巧",
        "IMPORTANT" => "重要",
        "WARNING" => "警告",
        "CAUTION" => "注意",
        _ => "提示",
    };
    Some(format!("> **{label}：**"))
}

/// 空行规范化：连续空行压成一个，标题 / 围栏 / 表格前后留一个空行。
fn normalize_blanks(lines: Vec<String>, changes: &mut usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut need_blank_after = false;
    let mut prev_table = false;

    for line in lines {
        let trimmed = line.trim();
        let blank = trimmed.is_empty();

        if let Some((ch, len)) = fence {
            let closes = fence_close(trimmed, ch, len);
            out.push(line);
            if closes {
                fence = None;
                need_blank_after = true;
            }
            prev_table = false;
            continue;
        }
        if let Some((ch, len)) = fence_open(trimmed) {
            if !blank && out.last().is_some_and(|p| !p.trim().is_empty()) {
                out.push(String::new());
                *changes += 1;
            }
            out.push(line);
            fence = Some((ch, len));
            need_blank_after = false;
            prev_table = false;
            continue;
        }

        if blank {
            if out.is_empty() || out.last().is_some_and(|p| p.trim().is_empty()) {
                *changes += 1;
                continue;
            }
            out.push(String::new());
            need_blank_after = false;
            prev_table = false;
            continue;
        }

        let heading = is_heading(trimmed);
        let table = trimmed.starts_with('|');
        if (need_blank_after || (heading && !prev_table) || (table && !prev_table))
            && out.last().is_some_and(|p| !p.trim().is_empty())
        {
            out.push(String::new());
            *changes += 1;
        }
        out.push(line);
        need_blank_after = heading || (prev_table && !table);
        prev_table = table;
    }

    while out.last().is_some_and(|p| p.trim().is_empty()) {
        out.pop();
        *changes += 1;
    }
    out
}

fn rewrite_notices(text: &str, opts: &RewriteOptions) -> Vec<Notice> {
    let export_opts = ArticleExportOptions {
        platform: opts.platform,
        render_math: true,
        ..ArticleExportOptions::default()
    };
    let mut notices = analyze(text, &export_opts);
    // 知乎保留外链，没必要提示"不可点击"
    if !opts.inline_links {
        notices.retain(|notice| notice.kind != NoticeKind::ExternalLink);
    }
    if opts.inline_footnotes {
        notices.retain(|notice| notice.kind != NoticeKind::Footnote);
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> ArticleExportOptions {
        ArticleExportOptions::default()
    }

    fn html_of(md: &str, opts: &ArticleExportOptions) -> String {
        to_article_html(md, opts).html
    }

    #[test]
    fn wechat_uses_inline_styles_and_no_class() {
        let html = html_of("正文 **加粗**\n\n## 小节\n", &opts());
        assert!(html.contains("style=\"font-size:15px"), "{html}");
        assert!(html.contains("<h2 style="), "{html}");
        assert!(html.contains("<strong>"), "{html}");
        assert!(!html.contains("class="), "{html}");
        assert!(!html.contains("<style"), "{html}");
    }

    #[test]
    fn zhihu_keeps_heading_level_and_href() {
        let mut o = opts();
        o.platform = Platform::Zhihu;
        let html = html_of("# 标题\n\n[站外](https://example.com)\n", &o);
        assert!(html.contains("<h1 style="), "{html}");
        assert!(html.contains("href=\"https://example.com\""), "{html}");
    }

    #[test]
    fn wechat_external_link_becomes_visible_url() {
        let html = html_of("[站外](https://example.com)\n", &opts());
        assert!(!html.contains("href="), "{html}");
        assert!(html.contains("https://example.com"), "{html}");
    }

    #[test]
    fn footnote_is_flattened_into_a_section() {
        let md = "正文[^1]\n\n[^1]: 注释内容\n";
        let html = html_of(md, &opts());
        assert!(html.contains("<sup"), "{html}");
        assert!(html.contains("注释内容"), "{html}");
        assert!(!html.contains("[^1]"), "{html}");
    }

    #[test]
    fn task_list_marker_is_a_glyph() {
        let html = html_of("- [x] 完成\n- [ ] 待办\n", &opts());
        assert!(html.contains("☑"), "{html}");
        assert!(html.contains("☐"), "{html}");
    }

    #[test]
    fn code_block_has_inline_colors() {
        let html = html_of("```rust\nlet x = 1;\n```\n", &opts());
        assert!(html.contains("style=\"color:"), "{html}");
        assert!(!html.contains("class="), "{html}");
    }

    #[test]
    fn table_carries_alignment() {
        let html = html_of("| a | b |\n| :- | -: |\n| 1 | 2 |\n", &opts());
        assert!(html.contains("text-align:left"), "{html}");
        assert!(html.contains("text-align:right"), "{html}");
    }

    #[test]
    fn image_modes() {
        let mut keep = opts();
        keep.image_mode = ImageMode::KeepPath;
        assert!(html_of("![图](./a.png)\n", &keep).contains("./a.png"));

        let mut prefix = opts();
        prefix.image_mode = ImageMode::PrefixWith;
        prefix.image_prefix = "https://cdn.example.com/img".to_owned();
        assert!(html_of("![图](./a.png)\n", &prefix).contains("https://cdn.example.com/img/a.png"));
    }

    #[test]
    fn math_off_keeps_source() {
        let mut o = opts();
        o.render_math = false;
        assert!(html_of("$x^2$\n", &o).contains("$x^2$"));
    }

    #[test]
    fn raw_html_is_dropped_by_default() {
        assert!(!html_of("<span>hi</span>\n", &opts()).contains("<span>hi</span>"));
        let mut o = opts();
        o.keep_raw_html = true;
        assert!(html_of("<span>hi</span>\n", &o).contains("<span>hi</span>"));
    }

    #[test]
    fn notices_report_risks() {
        let md = "[外链](https://a.com)\n\n![图](./a.png)\n\n脚注[^1]\n\n[^1]: 注\n";
        let article = to_article_html(md, &opts());
        let kinds: Vec<_> = article.notices.iter().map(|n| n.kind).collect();
        assert!(kinds.contains(&NoticeKind::ExternalLink), "{:?}", article.notices);
        assert!(kinds.contains(&NoticeKind::LocalImage), "{:?}", article.notices);
        assert!(kinds.contains(&NoticeKind::Footnote), "{:?}", article.notices);
    }

    #[test]
    fn math_svg_uses_concrete_color() {
        let mut o = opts();
        o.math_mode = MathMode::Svg;
        let html = html_of("$x^2$\n", &o);
        assert!(html.contains("<svg"), "{html}");
        assert!(!html.contains("currentColor"), "{html}");
    }

    #[test]
    fn math_png_is_a_data_uri() {
        let html = html_of("$x^2$\n", &opts());
        assert!(html.contains("data:image/png;base64,"), "{html}");
    }

    #[test]
    fn broken_math_keeps_source_and_adds_notice() {
        let article = to_article_html("坏公式 $x^$\n", &opts());
        assert!(article.notices.iter().any(|n| n.kind == NoticeKind::MathFailed));
        assert!(article.html.contains("x^"), "{:?}", article.html);
    }

    #[test]
    fn plain_text_has_no_html_tags() {
        let article = to_article_html("**粗** [链](https://a.com)\n", &opts());
        assert!(!article.plain.contains('<'), "{:?}", article.plain);
        assert!(article.plain.contains("粗"), "{:?}", article.plain);
    }

    // ---------------------------------------------------------------- 源码改写

    #[test]
    fn wechat_rewrite_inlines_links_and_footnotes() {
        let md = "正文[^1] [站外](https://a.com) [内部](#sec)\n\n[^1]: 注释内容\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::WeChat));
        assert!(result.text.contains("（注1）"), "{:?}", result.text);
        assert!(result.text.contains("站外（https://a.com）"), "{:?}", result.text);
        assert!(result.text.contains("内部"), "{:?}", result.text);
        assert!(!result.text.contains("](#sec)"), "{:?}", result.text);
        assert!(!result.text.contains("[^1]:"), "{:?}", result.text);
        assert!(result.text.contains("注1：注释内容"), "{:?}", result.text);
        assert!(result.changes >= 4, "{}", result.changes);
        assert!(!result.samples.is_empty());
    }

    #[test]
    fn zhihu_rewrite_keeps_links_and_heading_level() {
        let md = "# 标题\n\n[站外](https://a.com)\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::Zhihu));
        assert!(result.text.starts_with("# 标题"), "{:?}", result.text);
        assert!(result.text.contains("[站外](https://a.com)"), "{:?}", result.text);
    }

    #[test]
    fn wechat_rewrite_demotes_h1_and_alerts() {
        let md = "# 标题\n\n> [!NOTE]\n> 说明\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::WeChat));
        assert!(result.text.contains("## 标题"), "{:?}", result.text);
        assert!(result.text.contains("> **提示：**"), "{:?}", result.text);
    }

    #[test]
    fn fenced_and_inline_code_are_untouched() {
        let md = "```rust\n# not a heading\n[链](https://a.com)\n```\n\n行内 `# 标题` 和 `[链](https://a.com)`\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::WeChat));
        assert!(result.text.contains("# not a heading"), "{:?}", result.text);
        assert!(result.text.contains("`# 标题`"), "{:?}", result.text);
        assert!(result.text.contains("`[链](https://a.com)`"), "{:?}", result.text);
    }

    #[test]
    fn blank_lines_are_normalised_without_splitting_tables() {
        let md = "前\n\n\n\n# 标题\n正文\n| a | b |\n| - | - |\n| 1 | 2 |\n\n\n后\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::Zhihu));
        assert!(!result.text.contains("\n\n\n"), "{:?}", result.text);
        assert!(result.text.contains("\n\n# 标题\n\n正文"), "{:?}", result.text);
        assert!(
            result.text.contains("| a | b |\n| - | - |\n| 1 | 2 |"),
            "表格行之间不该被插空行：{:?}",
            result.text
        );
    }

    #[test]
    fn highlight_is_off_by_default_but_can_be_enabled() {
        let md = "这是 ==重点==。\n";
        let plain = rewrite_source(md, &RewriteOptions::for_platform(Platform::WeChat));
        assert!(plain.text.contains("==重点=="));
        let mut options = RewriteOptions::for_platform(Platform::WeChat);
        options.highlight_to_strong = true;
        let strong = rewrite_source(md, &options);
        assert!(strong.text.contains("**重点**"), "{:?}", strong.text);
    }

    #[test]
    fn trailing_newline_is_preserved() {
        let md = "正文\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::Zhihu));
        assert!(result.text.ends_with('\n'), "{:?}", result.text);
    }

    #[test]
    fn html_comments_are_left_alone() {
        let md = "<!-- [链](https://a.com)\n# 标题 -->\n\n正文\n";
        let result = rewrite_source(md, &RewriteOptions::for_platform(Platform::WeChat));
        assert!(result.text.contains("<!-- [链](https://a.com)"), "{:?}", result.text);
        assert!(result.text.contains("# 标题 -->"), "{:?}", result.text);
    }
}
