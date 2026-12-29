//! 预览区：用 egui_commonmark 渲染 Markdown。
//!
//! 这里用 `show_mut` 而不是 `show`，于是预览里的任务列表复选框是可以点的，
//! 点了会直接改回源文本（也就是"所见即所得"的那一点点）。
//!
//! 正文里出现 `mermaid` 围栏时走另一条路：`egui_commonmark` 没有自定义代码块渲染的钩子，
//! 所以按围栏把正文切成若干段 —— Markdown 段照旧交给它，Mermaid 段交给
//! `crate::mermaid` 渲染成贴图。没有 Mermaid 的文档仍然整篇一次渲染。
//!
//! 渲染的从来不是 `doc.text` 本身，而是 [`RenderSource`] 造的一份副本：它把围栏语言
//! 标签换成高亮器认得的写法（见那里的注释），渲染完再还原回原文。

use std::ops::Range;

use egui::{FontId, Margin, ScrollArea, TextStyle, Ui};
use egui_commonmark::CommonMarkViewer;
use pulldown_cmark::{Event, Options, Parser, Tag};

use crate::app::{Action, App};
use crate::beautify::{self, Platform};
use crate::edition::Edition;
use crate::i18n::fill;
use crate::math;
use crate::mermaid::{self, Segment};
use crate::prefs::ArticleTheme;
use crate::uri::base_uri;

/// 预览内容左右各留多少内边距，图片最大宽度据此计算。
const PAD_X: f32 = 28.0;

/// 文章阅读主题落到 egui 上的那几个值。
///
/// `egui_commonmark 0.26` 没有主题 API，但它的后端按 `TextStyle::Heading` 与
/// `[Body]` 两端值插值出 H1–H6 的字号，代码块底色读 `Visuals::code_bg_color`，
/// 所以只要覆盖这四处就能把预览调成目标平台的观感。
#[derive(Debug, Clone, Copy, PartialEq)]
struct PreviewStyle {
    body_px: f32,
    heading_px: f32,
    fg: egui::Color32,
    muted: egui::Color32,
    code_bg: egui::Color32,
    /// 阅读栏宽，超过就居中收窄。
    column_px: f32,
}

/// `Default` 表示完全沿用现有预览样式。
fn preview_style(theme: ArticleTheme, dark: bool) -> Option<PreviewStyle> {
    let platform = match theme {
        ArticleTheme::Default => return None,
        ArticleTheme::WeChat => Platform::WeChat,
        ArticleTheme::Zhihu => Platform::Zhihu,
    };
    let t = platform.tokens();
    Some(PreviewStyle {
        body_px: t.body_px as f32,
        heading_px: t.heading_px as f32,
        fg: beautify::hex_color(if dark { t.fg_dark } else { t.fg }),
        muted: beautify::hex_color(if dark { t.muted_dark } else { t.muted }),
        code_bg: beautify::hex_color(if dark { t.code_bg_dark } else { t.code_bg }),
        column_px: t.column_px as f32,
    })
}

/// 当前可执行程序下实际生效的文章阅读主题。
///
/// 版本功能分开：只有中文版提供公众号 / 知乎阅读主题；英文 / 国际版即使偏好设置里
/// 还留着中文版选过的主题，也按默认样式渲染。
fn effective_article_theme(edition: Edition, theme: ArticleTheme) -> ArticleTheme {
    if edition.has_article_beautify() {
        theme
    } else {
        ArticleTheme::Default
    }
}

/// 把主题应用到当前 `Ui`（含子控件）。调用方负责套 `ui.scope` 限制影响范围。
fn apply_preview_style(ui: &mut Ui, style: PreviewStyle) {
    {
        let visuals = &mut ui.style_mut().visuals;
        // 0.38 里 `text_color()` 是方法，真正能改的是 override_text_color；
        // 代码块底色挪到了 `visuals.code` 里
        visuals.override_text_color = Some(style.fg);
        visuals.weak_text_color = Some(style.muted);
        visuals.code.bg_color = style.code_bg;
    }
    let text_styles = &mut ui.style_mut().text_styles;
    text_styles.insert(TextStyle::Body, FontId::proportional(style.body_px));
    text_styles.insert(TextStyle::Heading, FontId::proportional(style.heading_px));
}

pub fn show(app: &mut App, ui: &mut Ui, _actions: &mut Vec<Action>) {
    let App {
        doc,
        cache,
        prefs,
        mermaid,
        math,
        edition,
        preview_source,
        text_version,
        ..
    } = app;
    let version = *text_version;

    // 标记这一帧：公式 / Mermaid 缓存据此保护本帧正在显示的贴图不被淘汰
    math.borrow_mut().begin_frame();
    mermaid.begin_frame();

    let strings = prefs.language.strings();
    let mut changed = false;
    // 阅读主题：只影响预览这一块 ui，编辑器和其它面板不受牵连。
    // 版本功能分开：英文 / 国际版忽略公众号 / 知乎阅读主题，按默认样式渲染。
    let article_theme = effective_article_theme(*edition, prefs.article_theme);
    let article_style = preview_style(article_theme, ui.visuals().dark_mode);
    let available = ui.available_width();
    let natural_width = (available - PAD_X * 2.0).max(160.0);
    let content_width = article_style
        .map(|style| natural_width.min(style.column_px))
        .unwrap_or(natural_width);
    // 栏宽被收窄时把多出来的空间平分到两侧，模拟公众号/知乎的居中正文栏
    let side_margin = match article_style {
        Some(_) => ((available - content_width) / 2.0)
            .clamp(0.0, i8::MAX as f32) as i8,
        None => PAD_X as i8,
    };
    // 提前算好基地址：闭包里就只借用 prefs，下面才能同时可变借用渲染副本
    let base_uri = base_uri(doc.dir().as_deref());

    // 公式回调要求 `'static`（`RenderMathFn` 是 `dyn Fn + 'static`），
    // 所以闭包自己拎一份缓存句柄，而不是借用 `app.math`
    let math = math.clone();
    let render_math =
        move |ui: &mut Ui, tex: &str, inline: bool| math::show(&math, ui, tex, !inline);
    let render_math: Option<&egui_commonmark::RenderMathFn> =
        prefs.render_math.then_some(&render_math);

    // 渲染副本只跟正文版本走：缓存命中时不再每帧拷贝全文、重扫围栏 / 脚注。
    let cached = preview_source.get_mut(version, &doc.text);
    let has_mermaid = cached.has_mermaid;

    ui.scope(|ui| {
        if let Some(style) = article_style {
            apply_preview_style(ui, style);
        }
        egui::Frame::new()
            .inner_margin(Margin {
                left: side_margin,
                right: side_margin,
                top: 16,
                bottom: 16,
            })
            .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("litesee.preview.scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let viewer = || {
                        CommonMarkViewer::new()
                            // 相对路径的图片按文档所在目录解析；没有路径时退化成当前目录
                            .default_implicit_uri_scheme(base_uri.clone())
                            .max_image_width(Some(content_width as usize))
                            .default_width(Some(content_width as usize))
                            .enable_scroll_to_heading(true)
                            // `$...$` / `$$...$$` 交给 `crate::math` 画成贴图；
                            // 关掉开关时传 None，公式就按纯文本留在原地
                            .render_math_fn(render_math)
                    };

                    // 绝大多数文档没有 Mermaid：整篇渲染，任务列表的复选框能直接改回渲染副本
                    if !has_mermaid {
                        let response = viewer().show_mut(ui, cache, &mut cached.source.text);
                        changed = response.response.changed();
                        return;
                    }

                    // 有 Mermaid：逐段渲染，再把（可能被复选框改过的）文本重新拼起来。
                    // 拼装而不是原地改，是因为分段之后各处偏移都会变，重拼一遍最省心。
                    {
                        let text = cached.source.text.as_str();
                        let mut rebuilt = String::with_capacity(text.len());
                        // Mermaid 块的序号：渲染缓存和防抖都按它排队
                        let mut block = 0usize;
                        for (index, segment) in mermaid::split(text).into_iter().enumerate() {
                            match segment {
                                Segment::Markdown(src) => {
                                    // 纯空白段没有可渲染的东西，原样留下
                                    if src.trim().is_empty() {
                                        rebuilt.push_str(src);
                                        continue;
                                    }
                                    // 段是借来的，渲染要可变借用，先拷一份出来
                                    let mut scratch = src.to_owned();
                                    show_segment(ui, index, |ui| {
                                        viewer().show_mut(ui, cache, &mut scratch);
                                    });
                                    if scratch != src {
                                        changed = true;
                                    }
                                    rebuilt.push_str(&scratch);
                                }
                                Segment::Mermaid { raw, source: tex } => {
                                    rebuilt.push_str(raw);
                                    if let Err(err) = mermaid.show(ui, block, tex, content_width) {
                                        // 语法还没写对（打字到一半就是这种状态）：先按代码块显示，
                                        // 顺便把原因摆出来，别让这块地方凭空消失
                                        show_segment(ui, index, |ui| {
                                            viewer().show_mut(ui, cache, &mut raw.to_owned());
                                        });
                                        ui.colored_label(
                                            ui.visuals().warn_fg_color,
                                            fill(
                                                strings.mermaid_prefix,
                                                &[("err", &err.message(strings))],
                                            ),
                                        );
                                    }
                                    block += 1;
                                }
                            }
                        }

                        if changed {
                            cached.source.text = rebuilt;
                        }
                    }
                });
            });
        });

    if changed {
        // 复选框被点 -> 副本和原文只差那几个字节，还原标签后写回正文
        if let Some(source) = preview_source.take_source() {
            doc.text = source.into_document_text();
        }
        // 走正常的"已修改"流程
        app.touch();
    }
}

/// 渲染用的正文副本：围栏语言标签被换成高亮器认得的写法，脚注定义搬到文末。
///
/// `egui_commonmark` 关掉 `better_syntax_highlighting`（原因见 `Cargo.toml`）之后，
/// 代码块高亮走 `egui_extras`，而它解析语言标签用的是 `find_syntax_by_name`
/// （区分大小写）和 `find_syntax_by_extension`，**不认别名**：`find_syntax_by_token`
/// 认得的 ```rust / ```python，它认不得，整块直接退化成纯文本。
///
/// 所以渲染前先造一份副本，把这类标签换成 syntect 的规范名。表里的替换**只改大小写、
/// 字节数不变**，于是副本和原文的偏移一一对应：视图层改的只有复选框那一个字节，
/// 渲染完用 [`RenderSource::into_document_text`] 把标签换回去，就是用户的原文。
///
/// 脚注定义也在这份副本里搬到文末（预览按文末注释区展示）。原位置用等长的空格和
/// 保留的换行盖住，正文偏移不变；搬走的定义块另外记下起止偏移，还原时把（可能被
/// 复选框改过的）文末副本贴回原位。
/// 预览渲染副本的跨帧缓存。
///
/// [`RenderSource::new`] 要拷贝正文、用 pulldown-cmark 扫脚注定义、再逐行改写围栏标签，
/// 对长文档来说是大头开销；它只依赖正文文本，所以按 `text_version` 缓存，正文没变时
/// 每帧直接复用。是否含 Mermaid 块也顺带缓存，免得每帧再扫一遍全文。
#[derive(Default)]
pub struct PreviewSource {
    cached: Option<CachedPreview>,
}

struct CachedPreview {
    version: u64,
    source: RenderSource,
    has_mermaid: bool,
}

impl PreviewSource {
    /// 换文档时释放旧副本。
    pub fn clear(&mut self) {
        self.cached = None;
    }

    fn get_mut(&mut self, version: u64, text: &str) -> &mut CachedPreview {
        let stale = self
            .cached
            .as_ref()
            .is_none_or(|cached| cached.version != version);
        if stale {
            let source = RenderSource::new(text);
            let has_mermaid = mermaid::has_mermaid(&source.text);
            self.cached = Some(CachedPreview {
                version,
                source,
                has_mermaid,
            });
        }
        self.cached.as_mut().expect("刚刚填充")
    }

    fn take_source(&mut self) -> Option<RenderSource> {
        self.cached.take().map(|cached| cached.source)
    }
}

struct RenderSource {
    text: String,
    /// (副本里的字节偏移, 原文标签)，按偏移升序。
    aliases: Vec<(usize, &'static str)>,
    /// 原文正文的字节数；副本里 `..body_len` 与原文等长（脚注定义处被空格盖住）。
    body_len: usize,
    /// 搬到文末的脚注定义块；没有脚注时为空。
    moved: Vec<MovedNote>,
}

/// 一条被搬到文末的脚注定义。
struct MovedNote {
    /// 定义块在副本末尾的起始偏移。
    rendered_start: usize,
    /// 定义块在原文里的起始偏移。
    original_start: usize,
    /// 定义块字节数；搬移与别名替换都不改变长度。
    len: usize,
}

/// 小写全名 -> syntect 的规范名。只有大小写不同的才收，长度必须一致。
///
/// 这张表是 syntect 默认语法集里"`find_syntax_by_token` 认得、`find_syntax_by_name`
/// 认不得"的那一批；`tests::alias_table_matches_length` 盯着长度这个前提。
const FENCE_ALIASES: &[(&str, &str)] = &[
    ("rust", "Rust"),
    ("python", "Python"),
    ("javascript", "JavaScript"),
    ("ruby", "Ruby"),
    ("perl", "Perl"),
    ("haskell", "Haskell"),
    ("erlang", "Erlang"),
    ("clojure", "Clojure"),
    ("objective-c", "Objective-C"),
];

impl RenderSource {
    fn new(text: &str) -> Self {
        let ranges = footnote_ranges(text);

        // 先把正文里的脚注定义块用等长的空格盖住（保留换行），这样正文里所有偏移
        // 都不动，任务列表复选框的 span 仍然落在原处。
        let mut raw = String::with_capacity(text.len());
        let mut cursor = 0;
        for range in &ranges {
            raw.push_str(&text[cursor..range.start]);
            for ch in text[range.clone()].chars() {
                if ch == '\n' || ch == '\r' {
                    raw.push(ch);
                } else {
                    for _ in 0..ch.len_utf8() {
                        raw.push(' ');
                    }
                }
            }
            cursor = range.end;
        }
        raw.push_str(&text[cursor..]);
        let body_len = raw.len();

        // 再把定义块按原顺序贴到文末；分隔符不是任何一条定义的内容，不参与还原。
        let mut moved = Vec::with_capacity(ranges.len());
        if !ranges.is_empty() {
            raw.push_str("\n\n");
        }
        for (index, range) in ranges.iter().enumerate() {
            if index > 0 {
                raw.push('\n');
            }
            let rendered_start = raw.len();
            raw.push_str(&text[range.clone()]);
            moved.push(MovedNote {
                rendered_start,
                original_start: range.start,
                len: range.end - range.start,
            });
        }

        let mut out = String::with_capacity(raw.len());
        let mut aliases: Vec<(usize, &'static str)> = Vec::new();
        // 当前打开的围栏：(字符, 长度)。围栏内部不解析，免得把内容里的 ``` 当成新的开头
        let mut fence: Option<(u8, usize)> = None;

        // 围栏的判定方式和 `mermaid::split`、`markdown::outline` 保持一致
        for line in raw.split_inclusive('\n') {
            let trimmed = line.trim();
            let lead = line.len() - line.trim_start().len();

            if let Some((ch, len)) = fence {
                if closes_fence(trimmed, ch, len) {
                    fence = None;
                }
                out.push_str(line);
                continue;
            }

            let Some((ch, len)) = opens_fence(trimmed) else {
                out.push_str(line);
                continue;
            };
            fence = Some((ch, len));

            // 围栏后第一个词就是语言标签，前面可能有空格
            let info = &trimmed[len..];
            let gap = info.len() - info.trim_start_matches([' ', '\t']).len();
            let info = &info[gap..];
            let tag_len = info.find(char::is_whitespace).unwrap_or(info.len());
            let tag = &info[..tag_len];

            match FENCE_ALIASES.iter().find(|(alias, _)| *alias == tag) {
                Some((alias, canonical)) => {
                    // 反引号/波浪号都是 ASCII，`len` 既是字符数也是字节偏移
                    let at = lead + len + gap;
                    aliases.push((out.len() + at, alias));
                    out.push_str(&line[..at]);
                    out.push_str(canonical);
                    out.push_str(&line[at + tag.len()..]);
                }
                None => out.push_str(line),
            }
        }

        Self {
            text: out,
            aliases,
            body_len,
            moved,
        }
    }

    /// 把（可能被复选框改过的）副本还原成用户的正文。
    fn into_document_text(mut self) -> String {
        for (at, alias) in self.aliases {
            let Some((_, canonical)) = FENCE_ALIASES.iter().find(|(name, _)| *name == alias) else {
                continue;
            };
            // 视图层只改复选框那一个字节（等长），偏移不会漂；真漂了（比如哪个版本开始
            // 改文本长度了）就干脆不还原，不能 panic，也不能把正文写坏
            if self.text.get(at..at + canonical.len()) == Some(*canonical) {
                self.text.replace_range(at..at + alias.len(), alias);
            }
        }
        if self.moved.is_empty() {
            return self.text;
        }

        // 正文里定义原来的位置被空格盖着，把文末的副本（含复选框改动）贴回去。
        let mut doc = self.text[..self.body_len].to_owned();
        for note in self.moved {
            let Some(rendered) = self
                .text
                .get(note.rendered_start..note.rendered_start + note.len)
            else {
                continue;
            };
            let end = note.original_start + note.len;
            if end <= doc.len()
                && doc.is_char_boundary(note.original_start)
                && doc.is_char_boundary(end)
            {
                doc.replace_range(note.original_start..end, rendered);
            }
        }
        doc
    }
}

/// 找出全文的脚注定义块在原文里的字节范围（顺序与出现顺序一致）。
///
/// 交给 pulldown-cmark 判断块边界，免得自己处理缩进、续行和代码围栏里的假定义。
fn footnote_ranges(text: &str) -> Vec<Range<usize>> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_DEFINITION_LIST);
    Parser::new_ext(text, opts)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::FootnoteDefinition(_)) => Some(range),
            _ => None,
        })
        .collect()
}

/// 这一行是不是围栏开头（3 个以上的 ` 或 ~）。入参已 `trim`，返回值里 `len` 也是字节偏移。
fn opens_fence(trimmed: &str) -> Option<(u8, usize)> {
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|b| *b == first).count();
    (len >= 3).then_some((first, len))
}

/// 收尾围栏：同一种字符、不短于开头，后面不许再有内容。
fn closes_fence(trimmed: &str, ch: u8, open_len: usize) -> bool {
    let len = trimmed.bytes().take_while(|b| *b == ch).count();
    len >= open_len && trimmed[len..].trim().is_empty()
}

/// 渲染一段 Markdown，并把它的持久化 id 和前后的段隔开。
///
/// 有 Mermaid 的文档是按围栏切成若干段、逐段交给 `egui_commonmark` 的，
/// 而每一段都会新建一个 `CommonMarkViewer` —— 它内部给表格起的 id 是
/// `ui.make_persistent_id(("_table", 序号))`，序号**每段都从 0 重新数**
/// （`CommonMarkViewerInternal::new()` 里 `curr_table: 0`）。
///
/// 段与段之间共用同一个 `ui`，于是「第一段的第 1 张表」和「第二段的第 1 张表」
/// 算出的是同一个 id：egui 把 Grid 的列宽、表格外层横向 `ScrollArea` 的偏移都存在
/// 这个 id 下面，**后一张表直接套用了前一张表的列宽**。列宽比内容窄、文字又不换行，
/// 前一格的文字就压到后一格里去了（egui 的 debug 构建还会打
/// "First/Second use of Grid ID ..."）。
///
/// 每段套一个独立的 `ui` id（`push_id`）之后，段内的编号再怎么重复也不会共用状态。
fn show_segment<R>(ui: &mut Ui, index: usize, render: impl FnOnce(&mut Ui) -> R) -> R {
    ui.push_id(("litesee.preview.segment", index), render)
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_keeps_the_original_style() {
        assert!(preview_style(ArticleTheme::Default, false).is_none());
        assert!(preview_style(ArticleTheme::Default, true).is_none());
    }

    #[test]
    fn international_preview_ignores_article_themes() {
        // 英文 / 国际版没有公众号 / 知乎阅读主题：无论偏好里存了什么，都按默认样式渲染。
        for theme in [
            ArticleTheme::Default,
            ArticleTheme::WeChat,
            ArticleTheme::Zhihu,
        ] {
            let effective = effective_article_theme(Edition::International, theme);
            assert_eq!(effective, ArticleTheme::Default);
            assert!(preview_style(effective, true).is_none());
            assert!(preview_style(effective, false).is_none());
        }
        // 中文版保留所选主题。
        assert_eq!(
            effective_article_theme(Edition::Chinese, ArticleTheme::WeChat),
            ArticleTheme::WeChat
        );
        assert_eq!(
            effective_article_theme(Edition::Chinese, ArticleTheme::Zhihu),
            ArticleTheme::Zhihu
        );
    }

    #[test]
    fn dark_mode_uses_the_dark_tokens() {
        let light = preview_style(ArticleTheme::WeChat, false).expect("公众号主题");
        let dark = preview_style(ArticleTheme::WeChat, true).expect("公众号主题");
        assert_ne!(light.fg, dark.fg, "深色下正文色要跟着换");
        assert_ne!(light.code_bg, dark.code_bg, "深色下代码块底色要跟着换");
        assert_eq!(light.column_px, 677.0);
        assert_eq!(
            preview_style(ArticleTheme::Zhihu, false)
                .expect("知乎主题")
                .column_px,
            690.0
        );
    }

    /// 真在无头 egui 里应用一次，确认字号和颜色确实落到了文字图元上。
    #[test]
    fn article_theme_applies_font_and_colour() {
        let ctx = egui::Context::default();
        let style = preview_style(ArticleTheme::Zhihu, false).expect("知乎主题");

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            apply_preview_style(ui, style);
            // egui 0.38 的文字颜色在 style 里，galley 的 section 只留 PLACEHOLDER
            assert_eq!(ui.style().visuals.text_color(), style.fg);
            assert_eq!(ui.style().visuals.code.bg_color, style.code_bg);
            assert_eq!(
                ui.style().text_styles.get(&TextStyle::Body).unwrap().size,
                style.body_px
            );
            ui.label("主题测试");
        });
        output.textures_delta.clear();

        fn walk(shape: &egui::epaint::Shape, sizes: &mut Vec<f32>) {
            match shape {
                egui::epaint::Shape::Text(text) => {
                    for section in &text.galley.job.sections {
                        if !section.byte_range.is_empty() {
                            sizes.push(section.format.font_id.size);
                        }
                    }
                }
                egui::epaint::Shape::Vec(shapes) => {
                    for shape in shapes {
                        walk(shape, sizes);
                    }
                }
                _ => {}
            }
        }

        let mut sizes = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut sizes);
        }
        assert!(
            sizes.iter().any(|size| (*size - style.body_px).abs() < 0.01),
            "正文字号没有生效：{sizes:?}"
        );
    }

    /// 把一帧里所有的文字图元连同它们的矩形收集出来（`Shape::Text` 才是真正画出去的字）。
    fn text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(egui::Rect, String)> {
        fn walk(shape: &egui::epaint::Shape, out: &mut Vec<(egui::Rect, String)>) {
            match shape {
                egui::epaint::Shape::Text(text) => out.push((
                    egui::Rect::from_min_size(text.pos, text.galley.size()),
                    text.galley.job.text.clone(),
                )),
                egui::epaint::Shape::Vec(shapes) => {
                    for shape in shapes {
                        walk(shape, out);
                    }
                }
                _ => {}
            }
        }

        let mut out = Vec::new();
        for clipped in shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    /// 找某个文字图元，返回它的矩形。
    fn rect_of(rects: &[(egui::Rect, String)], needle: &str) -> egui::Rect {
        rects
            .iter()
            .find(|(_, text)| text.contains(needle))
            .unwrap_or_else(|| panic!("没有找到 {needle:?} 的文字图元"))
            .0
    }

    /// 无头跑几帧，让 Grid 的列宽稳定下来，返回最后一帧的所有文字图元。
    fn render_segments(segments: &[&str]) -> Vec<(egui::Rect, String)> {
        let ctx = egui::Context::default();
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut last = Vec::new();

        for _ in 0..4 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(600.0);
                for (index, src) in segments.iter().enumerate() {
                    let mut scratch = (*src).to_owned();
                    show_segment(ui, index, |ui| {
                        egui_commonmark::CommonMarkViewer::new()
                            .default_width(Some(500))
                            .max_image_width(Some(500))
                            .show_mut(ui, &mut cache, &mut scratch);
                    });
                }
            });
            // 不放掉纹理增量的话，epaint 的 debug 断言会在 drop 时 panic
            output.textures_delta.clear();
            last = text_rects(&output.shapes);
        }

        last
    }

    #[test]
    fn segments_do_not_share_table_column_widths() {
        // 第一段是一张窄表，第二段有一格超长文字。
        // 两段的表格编号都从 0 开始，共用一个 ui 时 Grid 的 id 会撞上：
        // 后一张表套用前一张的窄列宽，文字就压到下一格里（见 `show_segment`）。
        let narrow = "| a | b |\n| --- | --- |\n| 1 | 2 |\n";
        let wide = "| this_is_a_long_cell_name | 值 |\n\
                    | --- | --- |\n\
                    | very_long_environment_variable_name_for_testing | ok |\n";

        let rects = render_segments(&[narrow, wide]);

        // 表头行与数据行各查一遍：右边那格必须排在前一格文字的后面
        for (left, right) in [
            ("this_is_a_long_cell_name", "值"),
            ("very_long_environment_variable_name_for_testing", "ok"),
        ] {
            let left = rect_of(&rects, left);
            let right = rect_of(&rects, right);
            assert!(
                right.min.x >= left.max.x - 0.5,
                "{left:?} 的右边界 {:?} 越过了 {right:?} 的左边界 {:?}",
                left.max.x,
                right.min.x
            );
        }
    }

    // -------------------------------------------------- RenderSource

    /// 替换必须等长，否则副本和正文的偏移就对不上，复选框会改错地方。
    #[test]
    fn alias_table_matches_length() {
        for (alias, canonical) in FENCE_ALIASES {
            assert_eq!(
                alias.len(),
                canonical.len(),
                "{alias} -> {canonical} 长度不同，不能原地替换"
            );
        }
    }

    #[test]
    fn fence_tags_are_rewritten_in_place() {
        let doc = "前言\n\n```rust\nlet x = 1;\n```\n\n后记\n";
        let source = RenderSource::new(doc);

        assert_eq!(source.text.len(), doc.len());
        assert!(source.text.contains("```Rust\n"));
        assert!(source.text.ends_with("```\n\n后记\n"));
        // 还原之后必须是用户的原文
        assert_eq!(source.into_document_text(), doc);
    }

    #[test]
    fn fence_content_and_unknown_tags_are_left_alone() {
        let doc = "```python\n# ```rust\nprint(1)\n```\n\n```text\nrust\n```\n";
        let source = RenderSource::new(doc);
        assert!(source.text.contains("```Python\n"));
        // 围栏内部（哪怕是 ```rust）和表外的标签都不能动
        assert!(source.text.contains("# ```rust\n"));
        assert!(source.text.contains("```text\nrust\n```"));
        assert_eq!(source.into_document_text(), doc);
    }

    #[test]
    fn tilde_fences_and_indented_fences_work_too() {
        let doc = "  ~~~python\n  print(1)\n  ~~~\n";
        let source = RenderSource::new(doc);
        assert!(source.text.contains("  ~~~Python\n"));
        assert_eq!(source.into_document_text(), doc);
    }

    /// 复选框改动（`[ ]` -> `[x]`）落在副本上，还原标签不能把它抹掉。
    #[test]
    fn checkbox_edits_survive_the_round_trip() {
        let doc = "```rust\nlet x = 1;\n```\n\n- [ ] 待办\n";
        let mut source = RenderSource::new(doc);
        let at = source.text.find("[ ]").expect("有复选框");
        source.text.replace_range(at..at + 3, "[x]");

        let restored = source.into_document_text();
        assert_eq!(restored, doc.replace("[ ]", "[x]"));
        assert!(restored.contains("```rust\n"));
    }

    #[test]
    fn footnote_definitions_move_to_the_end() {
        let doc = "正文[^1] 和 [^b]\n\n[^1]: 第一条\n\n[^b]: 第二条\n\n后记\n";
        let source = RenderSource::new(doc);

        let body = source.text.find("后记").expect("正文还在");
        let first = source.text.find("[^1]: 第一条").expect("第一条脚注");
        let second = source.text.find("[^b]: 第二条").expect("第二条脚注");
        assert!(body < first, "脚注定义应该排在正文后面：{:?}", source.text);
        assert!(first < second, "脚注定义应保持原顺序：{:?}", source.text);
        assert!(
            source.text[..source.body_len].contains("        "),
            "原位置应该被空格盖住，保持正文偏移不变"
        );
        assert_eq!(source.into_document_text(), doc);
    }

    /// 脚注定义搬走后，正文里的复选框仍然改在原来的偏移上。
    #[test]
    fn checkbox_in_body_survives_moved_footnotes() {
        let doc = "正文[^1]\n\n[^1]: 注释\n\n- [ ] 待办\n\n后记\n";
        let mut source = RenderSource::new(doc);
        let at = source.text.find("[ ]").expect("有复选框");
        source.text.replace_range(at..at + 3, "[x]");

        let restored = source.into_document_text();
        assert_eq!(restored, doc.replace("[ ]", "[x]"));
    }

    /// 脚注定义里的复选框也能写回原文，而不是留在文末副本里。
    #[test]
    fn checkbox_in_moved_footnote_survives_round_trip() {
        let doc = "正文[^1]\n\n[^1]: \n    - [ ] 注释里的待办\n\n后记\n";
        let mut source = RenderSource::new(doc);
        let at = source.text.find("[ ]").expect("有复选框");
        source.text.replace_range(at..at + 3, "[x]");

        let restored = source.into_document_text();
        assert_eq!(restored, doc.replace("[ ]", "[x]"));
    }

    /// 代码围栏里的 `[^1]:` 不是脚注定义，不能被当成定义搬走。
    #[test]
    fn footnote_syntax_in_code_fence_is_not_moved() {
        let doc = "正文[^1]\n\n```text\n[^1]: 代码里的假定义\n```\n\n[^1]: 真定义\n";
        let source = RenderSource::new(doc);
        let fence = source.text.find("```text").expect("代码围栏还在");
        let fake = source
            .text
            .find("[^1]: 代码里的假定义")
            .expect("围栏里的文本还在");
        let real = source.text.find("[^1]: 真定义").expect("真定义");
        assert!(fence < fake && fake < real, "只搬真定义：{:?}", source.text);
        assert_eq!(source.into_document_text(), doc);
    }

    /// 真正渲染一遍：文末注释区必须排在正文后面。
    #[test]
    fn footnote_body_renders_after_the_body() {
        let doc = "正文[^1]\n\n[^1]: 注释内容\n\n后记\n";
        let source = RenderSource::new(doc);
        let rects = render_segments(&[&source.text]);

        let body = rect_of(&rects, "后记");
        let note = rect_of(&rects, "注释内容");
        assert!(
            note.min.y > body.min.y,
            "脚注应显示在正文后面：后记 {body:?}，注释 {note:?}"
        );
    }

    /// 真正渲染一遍：```rust 必须还是彩色的。
    ///
    /// 这条是回归测试 —— 关掉 `better_syntax_highlighting` 之后，高亮器不认小写全名，
    /// 少了 [`RenderSource`] 的标签改写，代码块会静悄悄退化成纯文本。
    #[test]
    fn code_blocks_keep_their_colors() {
        let doc = "```rust\npub fn main() -> u8 { let answer = 42; \"text\" }\n```\n";
        let source = RenderSource::new(doc);

        let ctx = egui::Context::default();
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                CommonMarkViewer::new().show(ui, &mut cache, &source.text);
            });
        });
        output.textures_delta.clear();

        let mut colors = Vec::new();
        for clipped in &output.shapes {
            collect_text_colors(&clipped.shape, &mut colors);
        }
        colors.sort_unstable_by_key(|color| color.to_array());
        colors.dedup();
        assert!(
            colors.len() > 1,
            "代码块只有一种颜色 {:?}，语法高亮没生效",
            colors
        );
    }

    fn collect_text_colors(shape: &egui::Shape, out: &mut Vec<egui::Color32>) {
        match shape {
            egui::Shape::Text(text) => {
                for section in &text.galley.job.sections {
                    if !section.byte_range.is_empty() {
                        out.push(section.format.color);
                    }
                }
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text_colors(shape, out);
                }
            }
            _ => {}
        }
    }
}
