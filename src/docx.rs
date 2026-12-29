//! 把 Markdown 导出成真正的 Word 文档（`.docx`）。
//!
//! `.docx` 本身就是一个装着若干 XML 部件的 zip。这里不经过 HTML 中转，而是直接
//! 消费 `pulldown-cmark` 的事件流生成 WordprocessingML：标题、列表、表格、脚注、
//! 超链接在 Word 里都是原生对象，可以接着编辑、更新目录。
//!
//! 设计取舍：
//! - 纯逻辑模块，不碰 UI、不碰 `egui` 上下文；和 `markdown::to_html` 一样好测。
//! - 所有部件在内存里拼好，一次写盘，不需要模板文件、外部进程或临时目录。
//! - 图片、Mermaid、公式都烘成 PNG 塞进包里 —— 导出的文件可以单独拷走，不会
//!   因为原图被移动而变成一片空白。
//! - 沿用 HTML 导出的 Markdown 选项集和「数学公式」开关，两边语义一致。

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::path::Path;

use base64::Engine;
use pulldown_cmark::{
    Alignment, CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::math;
use crate::mermaid;

/// 96 dpi 下 1 px 对应的 EMU（Word 里图片尺寸的单位）。
const EMU_PER_PX: f64 = 9525.0;
/// 页面正文宽度约 6.5 英寸，超出就等比缩小。
const MAX_IMAGE_WIDTH_EMU: u64 = 5_943_600;
/// 公式 / Mermaid 的光栅化密度：按 2 倍画，按 1 倍显示，打印时不会发虚。
const RASTER_EM_PX: f64 = 32.0;
const DISPLAY_EM_PX: f64 = 16.0;
/// 单张图片解码后的像素上限，防止坏图把内存吃光。
const MAX_IMAGE_PIXELS: u64 = 24 * 1024 * 1024;

/// 注释在 Word 里的落点：页脚脚注（每页底部）或文末尾注。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotePlacement {
    #[default]
    Footnote,
    Endnote,
}

impl NotePlacement {
    /// OOXML 里对应的元素名（`footnote` / `endnote`）。
    fn element(self) -> &'static str {
        match self {
            Self::Footnote => "footnote",
            Self::Endnote => "endnote",
        }
    }

    /// 包在 `<w:footnotes>` / `<w:endnotes>` 里的复数标签。
    fn container(self) -> &'static str {
        match self {
            Self::Footnote => "footnotes",
            Self::Endnote => "endnotes",
        }
    }

    /// 包在 zip 里的部件文件名，例如 `footnotes.xml`。
    fn part_name(self) -> &'static str {
        match self {
            Self::Footnote => "footnotes.xml",
            Self::Endnote => "endnotes.xml",
        }
    }

    fn content_type(self) -> &'static str {
        match self {
            Self::Footnote => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"
            }
            Self::Endnote => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml"
            }
        }
    }

    fn rel_type(self) -> &'static str {
        match self {
            Self::Footnote => {
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes"
            }
            Self::Endnote => {
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes"
            }
        }
    }

    fn paragraph_style(self) -> &'static str {
        match self {
            Self::Footnote => "FootnoteText",
            Self::Endnote => "EndnoteText",
        }
    }
}

/// 一段注释：正文在 `xml` 里（已经是 `<w:p>…</w:p>`）。
struct Note {
    id: usize,
    xml: String,
}

/// Word 段落。先攒着 run，遇到结束标签再一次性写出去。
struct Paragraph {
    style: &'static str,
    num_id: Option<u8>,
    level: u8,
    alignment: Option<&'static str>,
    parts: String,
}

/// 行内样式。嵌套用计数，避免 `**粗*斜***` 这类交错把状态弄丢。
#[derive(Default)]
struct Inline {
    strong: usize,
    emphasis: usize,
    strike: usize,
    code: usize,
    hyperlinks: Vec<String>,
}

struct CodeBlock {
    lang: String,
    text: String,
}

struct Image {
    dest: String,
    alt: String,
}

struct Table {
    cell: usize,
    /// 当前 `<w:tr>` 是否已经打开（表头和表体都要包在行里）。
    row_open: bool,
    head: bool,
    col_width: u32,
    alignments: Vec<Alignment>,
}

/// 构建器：事件流进，OPC 部件出。
struct Builder<'a> {
    base_dir: Option<&'a Path>,
    render_math: bool,
    placement: NotePlacement,
    body: String,
    notes: Vec<Note>,
    note_ids: HashMap<String, usize>,
    /// 正在写哪条注释；`None` 表示正文。
    note_active: Option<usize>,
    rels: Vec<String>,
    media: Vec<(String, Vec<u8>)>,
    next_rid: usize,
    next_image: usize,
    next_drawing: usize,
    para: Option<Paragraph>,
    lists: Vec<bool>,
    inline: Inline,
    image: Option<Image>,
    code: Option<CodeBlock>,
    table: Option<Table>,
}

/// 把 Markdown 转成一份 `.docx` 的字节内容。
///
/// `base_dir` 用来解析相对图片路径（一般传文档所在目录）；`title` 写进文档属性。
/// `render_math` 为真时把 `$...$` 烘成 PNG 嵌入，否则 `$` 原样留在文字里 ——
/// 和预览 / HTML 导出的「数学公式」开关是同一个意思。
/// `placement` 决定 GFM 脚注导出成 Word 脚注还是尾注。
///
/// 返回 `Err` 表示渲染阶段出错（例如图片解码失败），调用方应该提示用户。
pub fn to_docx(
    text: &str,
    title: &str,
    base_dir: Option<&Path>,
    render_math: bool,
    placement: NotePlacement,
) -> Result<Vec<u8>, String> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_SMART_PUNCTUATION);
    if render_math {
        opts.insert(Options::ENABLE_MATH);
    }

    // 先收成 Vec：表格要先扫一眼有几列才能写 `<w:tblGrid>`。
    let events: Vec<Event<'_>> = Parser::new_ext(text, opts).collect();
    let mut builder = Builder::new(base_dir, render_math, placement);
    for (index, event) in events.iter().enumerate() {
        builder.handle(event, &events, index);
    }
    builder.finish(title)
}

impl<'a> Builder<'a> {
    fn new(base_dir: Option<&'a Path>, render_math: bool, placement: NotePlacement) -> Self {
        Self {
            base_dir,
            render_math,
            placement,
            body: String::with_capacity(4096),
            notes: Vec::new(),
            note_ids: HashMap::new(),
            note_active: None,
            // rId1..rId3 留给 styles / numbering / 注释部件。
            rels: Vec::new(),
            media: Vec::new(),
            next_rid: 4,
            next_image: 1,
            next_drawing: 1,
            para: None,
            lists: Vec::new(),
            inline: Inline::default(),
            image: None,
            code: None,
            table: None,
        }
    }

    // ------------------------------------------------------------ 输出目标

    fn current_out(&mut self) -> &mut String {
        match self.note_active {
            Some(index) => &mut self.notes[index].xml,
            None => &mut self.body,
        }
    }

    fn ensure_para(&mut self) {
        if self.para.is_none() {
            self.open_para("Normal", None, 0);
        }
    }

    fn open_para(&mut self, style: &'static str, num_id: Option<u8>, level: u8) {
        self.flush_para();
        let alignment = self.table.as_ref().and_then(|table| {
            let align = table.alignments.get(table.cell)?;
            Some(match align {
                Alignment::Center => "center",
                Alignment::Right => "right",
                _ => "left",
            })
        });
        self.para = Some(Paragraph {
            style,
            num_id,
            level,
            alignment,
            parts: String::new(),
        });
    }

    fn flush_para(&mut self) {
        let Some(para) = self.para.take() else {
            return;
        };
        let mut props = String::from("<w:pPr>");
        if para.style != "Normal" {
            props.push_str(&format!("<w:pStyle w:val=\"{}\"/>", para.style));
        }
        if let Some(num_id) = para.num_id {
            props.push_str(&format!(
                "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{}\"/></w:numPr>",
                para.level, num_id
            ));
        }
        if let Some(alignment) = para.alignment {
            props.push_str(&format!("<w:jc w:val=\"{alignment}\"/>"));
        }
        props.push_str("</w:pPr>");
        self.current_out()
            .push_str(&format!("<w:p>{props}{}</w:p>", para.parts));
    }

    // ------------------------------------------------------------ 行内输出

    fn run_props(&self, extra: &str) -> String {
        // `w:rPr` 的子元素有固定顺序，乱序时 Word 可能直接修文档；按 schema 排。
        let mut props = String::from("<w:rPr>");
        if self.inline.hyperlinks.last().is_some() {
            props.push_str(r#"<w:rStyle w:val="Hyperlink"/>"#);
        }
        if self.inline.code > 0 {
            props.push_str(r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/>"#);
        }
        if self.inline.strong > 0 || self.table.as_ref().is_some_and(|t| t.head) {
            props.push_str("<w:b/>");
        }
        if self.inline.emphasis > 0 {
            props.push_str("<w:i/>");
        }
        if self.inline.strike > 0 {
            props.push_str("<w:strike/>");
        }
        // noProof（图片）在 shd 之前，vertAlign（脚注编号）在 shd 之后。
        if extra.contains("noProof") {
            props.push_str(extra);
        }
        if self.inline.code > 0 {
            props.push_str(r#"<w:shd w:val="clear" w:color="auto" w:fill="F2F4F7"/>"#);
        }
        if !extra.contains("noProof") {
            props.push_str(extra);
        }
        props.push_str("</w:rPr>");
        props
    }

    fn push_text(&mut self, text: &str) {
        let escaped = escape_xml(text);
        if escaped.is_empty() {
            return;
        }
        self.ensure_para();
        let props = self.run_props("");
        self.para
            .as_mut()
            .expect("ensure_para 刚开过段落")
            .parts
            .push_str(&format!(
                "<w:r>{props}<w:t xml:space=\"preserve\">{escaped}</w:t></w:r>"
            ));
    }

    /// 插入一个已经写好的 run 内容（`<w:br/>`、`<w:footnoteReference/>` 等）。
    fn push_run_xml(&mut self, inner: &str, extra_props: &str) {
        self.ensure_para();
        let props = self.run_props(extra_props);
        self.para
            .as_mut()
            .expect("ensure_para 刚开过段落")
            .parts
            .push_str(&format!("<w:r>{props}{inner}</w:r>"));
    }

    fn add_rel(&mut self, kind: &str, target: &str, external: bool) -> String {
        let id = format!("rId{}", self.next_rid);
        self.next_rid += 1;
        let mode = if external { " TargetMode=\"External\"" } else { "" };
        self.rels.push(format!(
            "<Relationship Id=\"{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"{}\"{mode}/>",
            escape_xml(target)
        ));
        id
    }

    fn note_id(&mut self, label: &str) -> usize {
        if let Some(id) = self.note_ids.get(label) {
            return *id;
        }
        let id = self.notes.len() + 1;
        self.note_ids.insert(label.to_owned(), id);
        self.notes.push(Note {
            id,
            xml: String::new(),
        });
        id
    }

    /// 把 PNG 作为一张行内图片写进当前段落。`scale` 是「显示像素 / 图片像素」。
    fn embed_png(&mut self, png: &[u8], alt: &str, scale: f64) {
        let Some(image) = image::load_from_memory(png).ok() else {
            return;
        };
        let (width, height) = (image.width(), image.height());
        if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
            return;
        }
        let mut cx = (f64::from(width) * scale * EMU_PER_PX).round() as u64;
        let mut cy = (f64::from(height) * scale * EMU_PER_PX).round() as u64;
        if cx > MAX_IMAGE_WIDTH_EMU {
            let ratio = MAX_IMAGE_WIDTH_EMU as f64 / cx as f64;
            cx = MAX_IMAGE_WIDTH_EMU;
            cy = (cy as f64 * ratio).round() as u64;
        }
        let cx = cx.max(1);
        let cy = cy.max(1);

        let name = format!("image{}.png", self.next_image);
        self.next_image += 1;
        let rid = self.add_rel("image", &format!("media/{name}"), false);
        self.media.push((name, png.to_vec()));

        let drawing_id = self.next_drawing;
        self.next_drawing += 1;
        let title = format!("Picture {drawing_id}");
        let descr = escape_xml(alt);
        let name = escape_xml(&title);
        // 用 concat! 拼原始 XML 片段：raw string 里的反斜杠是字面量，不是续行符。
        self.push_run_xml(
            &format!(
                concat!(
                    r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0">"#,
                    r#"<wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>"#,
                    r#"<wp:docPr id="{drawing_id}" name="{name}" descr="{descr}"/>"#,
                    r#"<wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" noChangeAspect="1"/></wp:cNvGraphicFramePr>"#,
                    r#"<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
                    r#"<pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
                    r#"<pic:nvPicPr><pic:cNvPr id="{drawing_id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr>"#,
                    r#"<pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
                    r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>"#,
                    r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
                    r#"</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#,
                ),
                cx = cx,
                cy = cy,
                drawing_id = drawing_id,
                name = name,
                descr = descr,
                rid = rid,
            ),
            "<w:noProof/>",
        );
    }

    /// 开一个表行；表头/表体都可能触发，重复调用只会开一次。
    fn open_row(&mut self) {
        if self.table.as_ref().is_some_and(|t| t.row_open) {
            return;
        }
        self.current_out().push_str("<w:tr>");
        if let Some(table) = self.table.as_mut() {
            table.row_open = true;
            table.cell = 0;
        }
    }

    fn close_row(&mut self) {
        if self.table.as_ref().is_some_and(|t| t.row_open) {
            self.current_out().push_str("</w:tr>");
            if let Some(table) = self.table.as_mut() {
                table.row_open = false;
            }
        }
    }

    // ------------------------------------------------------------ 事件分发

    fn handle(&mut self, event: &Event<'_>, events: &[Event<'_>], index: usize) {
        // 图片里的文字是 alt，不写进正文。
        if let Some(image) = self.image.as_mut()
            && let Event::Text(text) = event
        {
            image.alt.push_str(text);
            return;
        }
        if let Some(code) = self.code.as_mut()
            && let Event::Text(text) = event
        {
            code.text.push_str(text);
            return;
        }

        match event {
            Event::Start(tag) => self.start_tag(tag, events, index),
            Event::End(tag) => self.end_tag(*tag),

            Event::Text(text) => self.push_text(text),
            Event::Code(text) => {
                self.inline.code += 1;
                self.push_text(text);
                self.inline.code -= 1;
            }
            Event::SoftBreak | Event::HardBreak => self.push_run_xml("<w:br/>", ""),
            Event::Rule => {
                self.flush_para();
                self.current_out().push_str(
                    "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"4\" \
                     w:space=\"1\" w:color=\"D1D9E0\"/></w:pBdr></w:pPr></w:p>",
                );
            }
            Event::TaskListMarker(checked) => {
                self.push_text(if *checked { "☑ " } else { "☐ " });
            }
            Event::InlineMath(tex) => self.math(tex, false),
            Event::DisplayMath(tex) => self.math(tex, true),
            Event::FootnoteReference(label) => {
                let id = self.note_id(label);
                let element = self.placement.element();
                self.push_run_xml(
                    &format!("<w:{element}Reference w:id=\"{id}\"/>"),
                    r#"<w:vertAlign w:val="superscript"/>"#,
                );
            }
            // 原始 HTML 在 Word 里没有意义，预览和 HTML 导出也都不解析它。
            Event::Html(_) | Event::InlineHtml(_) => {}
        }
    }

    fn start_tag(&mut self, tag: &Tag<'_>, events: &[Event<'_>], index: usize) {
        match tag {
            Tag::Paragraph => self.open_para("Normal", None, 0),
            Tag::Heading { level, .. } => {
                let style = match level {
                    HeadingLevel::H1 => "Heading1",
                    HeadingLevel::H2 => "Heading2",
                    HeadingLevel::H3 => "Heading3",
                    HeadingLevel::H4 => "Heading4",
                    HeadingLevel::H5 => "Heading5",
                    HeadingLevel::H6 => "Heading6",
                };
                self.open_para(style, None, 0);
            }
            Tag::BlockQuote(_) => self.open_para("Quote", None, 0),
            Tag::List(start) => self.lists.push(start.is_some()),
            Tag::Item => {
                let level = (self.lists.len().saturating_sub(1)).min(8) as u8;
                let num_id = if self.lists.last() == Some(&true) { 2 } else { 1 };
                self.open_para("ListParagraph", Some(num_id), level);
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.flush_para();
                self.code = Some(CodeBlock {
                    lang,
                    text: String::new(),
                });
            }
            Tag::FootnoteDefinition(label) => {
                self.flush_para();
                let id = self.note_id(label);
                self.note_active = Some(id - 1);
                let (element, style) = (self.placement.element(), self.placement.paragraph_style());
                self.open_para(style, None, 0);
                self.push_run_xml(
                    &format!("<w:{element}Ref/>"),
                    r#"<w:vertAlign w:val="superscript"/>"#,
                );
                self.push_text(" ");
            }
            Tag::Emphasis => self.inline.emphasis += 1,
            Tag::Strong => self.inline.strong += 1,
            Tag::Strikethrough => self.inline.strike += 1,
            Tag::Link { dest_url, .. } => {
                if !dest_url.is_empty() {
                    let rid = self.add_rel("hyperlink", dest_url, true);
                    self.ensure_para();
                    self.para.as_mut().expect("ensure_para 刚开过段落").parts.push_str(
                        &format!("<w:hyperlink r:id=\"{rid}\">"),
                    );
                    self.inline.hyperlinks.push(rid);
                }
            }
            Tag::Image { dest_url, .. } => {
                self.image = Some(Image {
                    dest: dest_url.to_string(),
                    alt: String::new(),
                });
            }
            Tag::Table(alignments) => {
                self.flush_para();
                let columns = table_columns(events, index);
                // 正文宽度 9360 twips（6.5 英寸），平分给各列。
                let col_width = (9360 / columns) as u32;
                let grid = format!("<w:gridCol w:w=\"{col_width}\"/>").repeat(columns);
                self.current_out().push_str(&format!(
                    "<w:tbl><w:tblPr><w:tblBorders>\
                     <w:top w:val=\"single\" w:sz=\"4\" w:color=\"D1D9E0\"/>\
                     <w:left w:val=\"single\" w:sz=\"4\" w:color=\"D1D9E0\"/>\
                     <w:bottom w:val=\"single\" w:sz=\"4\" w:color=\"D1D9E0\"/>\
                     <w:right w:val=\"single\" w:sz=\"4\" w:color=\"D1D9E0\"/>\
                     <w:insideH w:val=\"single\" w:sz=\"4\" w:color=\"D1D9E0\"/>\
                     <w:insideV w:val=\"single\" w:sz=\"4\" w:color=\"D1D9E0\"/>\
                     </w:tblBorders></w:tblPr><w:tblGrid>{grid}</w:tblGrid>"
                ));
                self.table = Some(Table {
                    cell: 0,
                    row_open: false,
                    head: false,
                    col_width,
                    alignments: alignments.clone(),
                });
            }
            Tag::TableHead => {
                // pulldown-cmark 的表头直接含 TableCell，不会包一层 TableRow；
                // Word 却要求每个单元格都在 `<w:tr>` 里，所以这里自己开一行。
                self.open_row();
                if let Some(table) = self.table.as_mut() {
                    table.head = true;
                }
            }
            Tag::TableRow => {
                // 万一以后解析器改成表头也发 TableRow，别开出嵌套的 `<w:tr>`。
                self.open_row();
            }
            Tag::TableCell => {
                self.flush_para();
                let width = self.table.as_ref().map_or(4680, |t| t.col_width);
                self.current_out().push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/></w:tcPr>"
                ));
                self.open_para("Normal", None, 0);
                if let Some(table) = self.table.as_mut() {
                    table.cell += 1;
                }
            }
            Tag::HtmlBlock => {}
            // 这些扩展选项没打开，理论上不会出现；留个出口免得将来加选项时漏掉。
            Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::Item
            | TagEnd::BlockQuote(_) => self.flush_para(),

            TagEnd::FootnoteDefinition => {
                self.flush_para();
                // 脚注定义结束必须切回正文；否则它后面的内容会继续写进最后一条注释。
                self.note_active = None;
            }

            TagEnd::TableCell => {
                self.flush_para();
                self.current_out().push_str("</w:tc>");
            }

            TagEnd::Emphasis => self.inline.emphasis = self.inline.emphasis.saturating_sub(1),
            TagEnd::Strong => self.inline.strong = self.inline.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.inline.strike = self.inline.strike.saturating_sub(1),
            TagEnd::Link => {
                if self.inline.hyperlinks.pop().is_some()
                    && let Some(para) = self.para.as_mut()
                {
                    para.parts.push_str("</w:hyperlink>");
                }
            }
            TagEnd::Image => {
                let image = self.image.take().expect("Image 起止成对");
                match load_image(&image.dest, self.base_dir) {
                    Some((png, scale)) => self.embed_png(&png, &image.alt, scale),
                    // 网络图片、坏图：至少把 alt 留在文档里，不让内容凭空消失。
                    None => self.push_text(&image.alt),
                }
            }
            TagEnd::CodeBlock => {
                let code = self.code.take().expect("CodeBlock 起止成对");
                self.flush_para();
                if code.lang.trim().eq_ignore_ascii_case("mermaid")
                    && let Some((png, scale)) = mermaid_png(&code.text)
                {
                    self.open_para("Normal", None, 0);
                    self.embed_png(&png, "Mermaid diagram", scale);
                    self.flush_para();
                    return;
                }
                // 失败的 Mermaid 和其它代码块一样退回源码。
                self.open_para("Code", None, 0);
                let mut lines = code.text.split('\n').peekable();
                while let Some(line) = lines.next() {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    self.push_text(line);
                    if lines.peek().is_some() {
                        self.push_run_xml("<w:br/>", "");
                    }
                }
                self.flush_para();
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::TableHead => {
                if let Some(table) = self.table.as_mut() {
                    table.head = false;
                }
                self.close_row();
            }
            TagEnd::TableRow => self.close_row(),
            TagEnd::Table => {
                self.flush_para();
                self.close_row();
                self.current_out().push_str("</w:tbl>");
                self.table = None;
            }
            TagEnd::HtmlBlock
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => {}
        }
    }

    fn math(&mut self, tex: &CowStr<'_>, display: bool) {
        if self.render_math
            && let Some((png, scale)) = math_png(tex, display)
        {
            self.embed_png(&png, tex, scale);
            return;
        }
        // 关掉开关或排不出来：和 HTML 导出一样，源码原样留在正文里。
        let source = if display {
            format!("$${tex}$$")
        } else {
            format!("${tex}$")
        };
        self.push_text(&source);
    }

    // ------------------------------------------------------------ 打包

    fn finish(mut self, title: &str) -> Result<Vec<u8>, String> {
        self.flush_para();
        // Word 要求正文最后一个块级元素是段落；文档以表格结尾时补一个空段。
        if self.body.trim_end().ends_with("</w:tbl>") {
            self.body.push_str("<w:p/>");
        }

        // 尾注的默认编号是 i / ii / iii，这里统一成阿拉伯数字，和脚注一致。
        let note_props = match self.placement {
            NotePlacement::Footnote => "",
            NotePlacement::Endnote => "<w:endnotePr><w:numFmt w:val=\"decimal\"/></w:endnotePr>",
        };
        let document = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\">\
             <w:body>{body}\
             <w:sectPr>{note_props}<w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
             <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" \
             w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>\
             </w:body></w:document>",
            body = self.body,
            note_props = note_props,
        );
        let note_rel = format!(
            "<Relationship Id=\"rId3\" Type=\"{}\" Target=\"{}\"/>",
            self.placement.rel_type(),
            self.placement.part_name()
        );
        let rels = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
             <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>\
             {note_rel}\
             {hyperlinks}</Relationships>",
            note_rel = note_rel,
            hyperlinks = self.rels.join(""),
        );
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
            <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
            <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
            </Relationships>";
        let note_override = format!(
            "<Override PartName=\"/word/{}\" ContentType=\"{}\"/>",
            self.placement.part_name(),
            self.placement.content_type()
        );
        let content_types = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Default Extension=\"png\" ContentType=\"image/png\"/>\
            <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
            <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
            <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
            {note_override}\
            <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
            <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
            </Types>",
            note_override = note_override,
        );
        let core = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
             xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
             <dc:title>{}</dc:title><dc:creator>LiteSee</dc:creator>\
             <cp:lastModifiedBy>LiteSee</cp:lastModifiedBy></cp:coreProperties>",
            escape_xml(title)
        );
        let app = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\
            <Application>LiteSee</Application></Properties>";

        let note_part = notes_xml(self.placement, &self.notes);
        let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, data) in [
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("word/document.xml", document.as_bytes()),
            ("word/styles.xml", styles_xml().as_bytes()),
            ("word/numbering.xml", numbering_xml().as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("docProps/core.xml", core.as_bytes()),
            ("docProps/app.xml", app.as_bytes()),
        ] {
            parts.push((name.to_owned(), data.to_vec()));
        }
        parts.push((
            format!("word/{}", self.placement.part_name()),
            note_part.into_bytes(),
        ));
        for (name, data) in self.media {
            parts.push((format!("word/media/{name}"), data));
        }

        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in parts {
            archive
                .start_file(name, options)
                .map_err(|err| err.to_string())?;
            archive.write_all(&data).map_err(|err| err.to_string())?;
        }
        let cursor = archive.finish().map_err(|err| err.to_string())?;
        Ok(cursor.into_inner())
    }
}

// ---------------------------------------------------------------- 辅助函数

/// 扫一张表最多有几列，用来写 `<w:tblGrid>`。嵌套表只数最外层。
fn table_columns(events: &[Event<'_>], start: usize) -> usize {
    let mut depth = 0usize;
    let mut cells = 0usize;
    let mut max = 0usize;
    for event in &events[start + 1..] {
        match event {
            Event::Start(Tag::Table(_)) => depth += 1,
            Event::End(TagEnd::Table) => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            Event::Start(Tag::TableRow) if depth == 0 => cells = 0,
            Event::Start(Tag::TableCell) if depth == 0 => cells += 1,
            Event::End(TagEnd::TableRow) if depth == 0 => max = max.max(cells),
            _ => {}
        }
    }
    max.max(1)
}

/// 读图片：本地路径相对文档目录解析，`data:` URI 直接解码；两者都统一转成 PNG。
/// 返回值里的数是「显示像素 / 图片像素」。
fn load_image(dest: &str, base_dir: Option<&Path>) -> Option<(Vec<u8>, f64)> {
    let bytes = if let Some(encoded) = dest.strip_prefix("data:") {
        let (_, payload) = encoded.split_once(',')?;
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(compact)
            .ok()?
    } else {
        // http(s) / file:// 没法在这里下载，退回 alt 文本。
        if dest.contains("://") {
            return None;
        }
        let path = Path::new(dest);
        let path = match base_dir {
            Some(dir) => dir.join(path),
            None => path.to_path_buf(),
        };
        std::fs::read(path).ok()?
    };

    let image = image::load_from_memory(&bytes).ok()?;
    if u64::from(image.width()) * u64::from(image.height()) > MAX_IMAGE_PIXELS {
        return None;
    }
    let mut cursor = Cursor::new(Vec::new());
    image
        .write_to(&mut cursor, image::ImageFormat::Png)
        .ok()?;
    Some((cursor.into_inner(), 1.0))
}

/// 公式：复用 HTML 导出的 typeset → SVG（字形已经是 path），再光栅化成 PNG。
fn math_png(tex: &str, display: bool) -> Option<(Vec<u8>, f64)> {
    let svg = math::to_html(tex, display)?;
    let sized = svg_with_px_size(&svg, RASTER_EM_PX)?;
    let tree = resvg::usvg::Tree::from_str(
        &sized,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .ok()?;
    let size = tree.size();
    let width = (size.width().ceil() as u32).max(1);
    let height = (size.height().ceil() as u32).max(1);
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return None;
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    // tiny-skia 的像素是预乘的；先铺白底，alpha 恒为 255，编码就不会偏色。
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let image = image::RgbaImage::from_raw(width, height, pixmap.data().to_vec())?;
    let mut cursor = Cursor::new(Vec::new());
    image.write_to(&mut cursor, image::ImageFormat::Png).ok()?;
    Some((cursor.into_inner(), DISPLAY_EM_PX / RASTER_EM_PX))
}

/// `math::to_html` 的尺寸写成 `em`；resvg 不理解 em，替换成明确的像素。
fn svg_with_px_size(svg: &str, em_px: f64) -> Option<String> {
    // `math::to_html` 返回的是 `<span …><svg …></svg></span>`，
    // resvg 只吃裸的 svg，所以先把外面那层 span 剥掉。
    let start = svg.find("<svg")?;
    let end = start + svg[start..].find("</svg>")? + "</svg>".len();
    let svg = &svg[start..end];
    let head_end = svg.find('>')?;
    let (head, rest) = svg.split_at(head_end);
    let width = em_attribute(head, "width")?;
    let height = em_attribute(head, "height")?;
    let head = strip_attribute(&strip_attribute(head, "width"), "height");
    let head = format!(
        "{head} width=\"{}\" height=\"{}\"",
        width * em_px,
        height * em_px
    );
    // Word 文档是白底，currentColor 就定成黑色；公式里显式的 \color 不受影响。
    Some(format!("{head}{rest}").replace("currentColor", "#000000"))
}

fn em_attribute(head: &str, name: &str) -> Option<f64> {
    let needle = format!(" {name}=\"");
    let start = head.find(&needle)? + needle.len();
    let end = start + head[start..].find('"')?;
    head[start..end].strip_suffix("em")?.parse().ok()
}

fn strip_attribute(head: &str, name: &str) -> String {
    let needle = format!(" {name}=\"");
    if let Some(start) = head.find(&needle) {
        let value_start = start + needle.len();
        if let Some(offset) = head[value_start..].find('"') {
            let mut out = String::with_capacity(head.len());
            out.push_str(&head[..start]);
            out.push_str(&head[value_start + offset + 1..]);
            return out;
        }
    }
    head.to_owned()
}

/// Mermaid 走和预览同一条纯 Rust 管线，白底 2 倍分辨率。
fn mermaid_png(source: &str) -> Option<(Vec<u8>, f64)> {
    let png = mermaid::to_png(source).ok()?;
    Some((png, DISPLAY_EM_PX / RASTER_EM_PX))
}

/// Word 的 XML 容不下控制字符；顺手把 5 个实体字符都转义掉。
fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn styles_xml() -> String {
    let mut styles = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
         <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val=\"22\"/></w:rPr></w:rPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>",
    );
    for level in 1..=6 {
        let size = [32, 26, 22, 20, 18, 16][level - 1];
        // outlineLvl 让 Word 的导航窗格 / 自动目录认出标题。
        let outline = level - 1;
        styles.push_str(&format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\">\
             <w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"Normal\"/>\
             <w:next w:val=\"Normal\"/><w:qFormat/>\
             <w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/>\
             <w:outlineLvl w:val=\"{outline}\"/></w:pPr>\
             <w:rPr><w:b/><w:sz w:val=\"{size}\"/></w:rPr></w:style>"
        ));
    }
    styles.push_str(
        "<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/>\
         <w:basedOn w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" \
         w:space=\"8\" w:color=\"D1D9E0\"/></w:pBdr><w:ind w:left=\"720\"/></w:pPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/>\
         <w:basedOn w:val=\"Normal\"/>\
         <w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F6F8FA\"/>\
         <w:spacing w:after=\"0\"/><w:ind w:left=\"180\"/></w:pPr>\
         <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"18\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/>\
         <w:basedOn w:val=\"Normal\"/><w:qFormat/></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\"><w:name w:val=\"footnote text\"/>\
         <w:basedOn w:val=\"Normal\"/><w:rPr><w:sz w:val=\"18\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"EndnoteText\"><w:name w:val=\"endnote text\"/>\
         <w:basedOn w:val=\"Normal\"/><w:rPr><w:sz w:val=\"18\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/>\
         <w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
         </w:styles>",
    );
    styles
}

fn numbering_xml() -> String {
    let mut numbering = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
    );
    for (abstract_id, ordered) in [(0, false), (1, true)] {
        numbering.push_str(&format!(
            "<w:abstractNum w:abstractNumId=\"{abstract_id}\"><w:multiLevelType w:val=\"singleLevel\"/>"
        ));
        for level in 0..9 {
            let bullets = ["•", "○", "▪"];
            let text = if ordered {
                format!("%{}.", level + 1)
            } else {
                bullets[level % bullets.len()].to_owned()
            };
            let format = if ordered { "decimal" } else { "bullet" };
            numbering.push_str(&format!(
                "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/>\
                 <w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/>\
                 <w:lvlJc w:val=\"left\"/>\
                 <w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
                720 * (level + 1)
            ));
        }
        numbering.push_str("</w:abstractNum>");
    }
    numbering.push_str(
        "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
         <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num></w:numbering>",
    );
    numbering
}

fn notes_xml(placement: NotePlacement, notes: &[Note]) -> String {
    let container = placement.container();
    let element = placement.element();
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:{container} xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
         <w:{element} w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:{element}>\
         <w:{element} w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{element}>",
    );
    for note in notes {
        let body = if note.xml.is_empty() {
            "<w:p/>".to_owned()
        } else {
            note.xml.clone()
        };
        out.push_str(&format!(
            "<w:{element} w:id=\"{}\">{body}</w:{element}>",
            note.id
        ));
    }
    out.push_str(&format!("</w:{container}>"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use zip::ZipArchive;

    fn export(markdown: &str) -> Vec<u8> {
        to_docx(
            markdown,
            "测试标题",
            None,
            false,
            NotePlacement::Footnote,
        )
        .expect("导出不该失败")
    }

    fn part(bytes: &[u8], name: &str) -> String {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("应该是合法 zip");
        let mut file = archive.by_name(name).unwrap_or_else(|_| panic!("缺少 {name}"));
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        text
    }

    fn names(bytes: &[u8]) -> Vec<String> {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("应该是合法 zip");
        (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect()
    }

    #[test]
    fn produces_a_valid_docx_with_all_required_parts() {
        let bytes = export("# 标题\n\n正文");
        assert!(bytes.starts_with(b"PK"), "docx 本质是 zip");
        let all = names(&bytes);
        for required in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/styles.xml",
            "word/numbering.xml",
            "word/footnotes.xml",
            "word/_rels/document.xml.rels",
            "docProps/core.xml",
            "docProps/app.xml",
        ] {
            assert!(all.iter().any(|name| name == required), "缺少 {required}");
        }
    }

    #[test]
    fn maps_gfm_blocks_to_native_word_objects() {
        let doc = part(
            &export(
                "# 一级\n\n**粗** *斜* ~~删~~ `码`\n\n\
                 - 条目\n\n1. 有序\n\n> 引用\n\n\
                 | A | B |\n| - | - |\n| 1 | 2 |\n\n---\n",
            ),
            "word/document.xml",
        );
        assert!(doc.contains(r#"w:val="Heading1""#), "{doc}");
        assert!(doc.contains("<w:b/>") && doc.contains("<w:i/>"), "{doc}");
        assert!(doc.contains("<w:strike/>"), "{doc}");
        assert!(doc.contains("Consolas"), "{doc}");
        assert!(doc.contains(r#"w:val="ListParagraph""#), "{doc}");
        assert!(doc.contains("<w:numPr>"), "{doc}");
        assert!(doc.contains(r#"w:val="Quote""#), "{doc}");
        assert!(doc.contains("<w:tbl>"), "{doc}");
        assert!(doc.contains("<w:gridCol"), "{doc}");
        assert!(doc.contains("<w:pBdr>"), "{doc}");
    }

    #[test]
    fn table_cells_are_wrapped_in_rows_and_cells() {
        // 回归测试：Word 只接受 `<w:tr><w:tc><w:p>…`，以前漏了 `<w:tc>`，
        // 表头也没包进 `<w:tr>`，生成的文件 Word 直接报损坏。
        let doc = part(&export("| A | B |\n|---|---|\n| 1 | 2 |\n"), "word/document.xml");
        assert_eq!(doc.matches("<w:tc>").count(), 4, "{doc}");
        assert_eq!(doc.matches("</w:tc>").count(), 4, "{doc}");
        assert_eq!(doc.matches("<w:tr>").count(), 2, "{doc}");
        assert_eq!(doc.matches("</w:tr>").count(), 2, "{doc}");
        assert!(!doc.contains("<w:tr><w:p>"), "行里必须有单元格：{doc}");
        assert!(doc.contains("<w:tr><w:tc>"), "{doc}");
    }

    #[test]
    fn escapes_text_and_keeps_control_characters_out() {
        // 引号放进行内代码，免得 SMART_PUNCTUATION 把它们变成弯引号；
        // `<c>` 会被当成行内 HTML，所以比较符两边留空格。
        let doc = part(&export("a & b < c > d `\"e\" 'f'`\u{1}"), "word/document.xml");
        // pulldown 会把裸的 `<` / `>` 拆成独立事件，所以分开断言。
        assert!(doc.contains("a &amp; b "), "{doc}");
        assert!(doc.contains("&lt;"), "{doc}");
        assert!(doc.contains(" c &gt; d "), "{doc}");
        assert!(doc.contains("&quot;e&quot; &apos;f&apos;"), "{doc}");
        assert!(!doc.contains('\u{1}'), "控制字符不能进 XML：{doc}");
    }

    #[test]
    fn footnotes_and_links_become_real_relationships() {
        let bytes = export("看这里[^1]和[链接](https://example.com)。\n\n[^1]: 脚注内容\n");
        let doc = part(&bytes, "word/document.xml");
        let notes = part(&bytes, "word/footnotes.xml");
        let rels = part(&bytes, "word/_rels/document.xml.rels");
        assert!(doc.contains("<w:footnoteReference"), "{doc}");
        assert!(doc.contains("<w:hyperlink"), "{doc}");
        assert!(notes.contains("<w:footnoteRef/>"), "{notes}");
        assert!(notes.contains("脚注内容"), "{notes}");
        assert!(rels.contains("relationships/footnotes"), "{rels}");
        assert!(rels.contains("https://example.com"), "{rels}");
        assert!(rels.contains("TargetMode=\"External\""), "{rels}");
    }

    #[test]
    fn endnotes_use_the_endnotes_part_and_reference_elements() {
        let bytes = to_docx(
            "看这里[^1]。\n\n[^1]: 尾注内容\n",
            "t",
            None,
            false,
            NotePlacement::Endnote,
        )
        .unwrap();
        let all = names(&bytes);
        assert!(!all.iter().any(|name| name == "word/footnotes.xml"), "{all:?}");
        assert!(all.iter().any(|name| name == "word/endnotes.xml"), "{all:?}");
        let doc = part(&bytes, "word/document.xml");
        let notes = part(&bytes, "word/endnotes.xml");
        let rels = part(&bytes, "word/_rels/document.xml.rels");
        let types = part(&bytes, "[Content_Types].xml");
        let styles = part(&bytes, "word/styles.xml");
        assert!(doc.contains("<w:endnoteReference w:id=\"1\"/>"), "{doc}");
        assert!(!doc.contains("<w:footnoteReference"), "{doc}");
        assert!(doc.contains("<w:endnotePr>"), "{doc}");
        assert!(notes.contains("<w:endnotes "), "{notes}");
        assert!(notes.contains("<w:endnote w:id=\"1\">"), "{notes}");
        assert!(notes.contains("<w:endnoteRef/>"), "{notes}");
        assert!(notes.contains("尾注内容"), "{notes}");
        assert!(notes.contains("w:type=\"separator\""), "{notes}");
        assert!(rels.contains("relationships/endnotes"), "{rels}");
        assert!(rels.contains("Target=\"endnotes.xml\""), "{rels}");
        assert!(types.contains("/word/endnotes.xml"), "{types}");
        assert!(types.contains("wordprocessingml.endnotes+xml"), "{types}");
        assert!(styles.contains("w:styleId=\"EndnoteText\""), "{styles}");
    }

    #[test]
    fn content_after_a_footnote_definition_stays_in_the_body() {
        // 回归测试：以前 TagEnd::FootnoteDefinition 后没有清掉注释目标，
        // 定义之后的正文会被写进最后一条脚注里，Word 正文里凭空少一段。
        let bytes = export("正文[^1]\n\n[^1]: 注释内容\n\n后续正文\n");
        let doc = part(&bytes, "word/document.xml");
        let notes = part(&bytes, "word/footnotes.xml");
        assert!(doc.contains("后续正文"), "{doc}");
        assert!(!notes.contains("后续正文"), "{notes}");
        assert!(notes.contains("注释内容"), "{notes}");
    }

    #[test]
    fn local_images_are_embedded_as_png_parts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let bytes = to_docx(
            "![截图](screenshots/app.png)",
            "t",
            Some(&root.join("assets")),
            false,
            NotePlacement::Footnote,
        )
        .expect("导出不该失败");
        let all = names(&bytes);
        assert!(all.contains(&"word/media/image1.png".to_owned()), "{all:?}");
        let doc = part(&bytes, "word/document.xml");
        assert!(doc.contains("<w:drawing>"), "{doc}");
        let rels = part(&bytes, "word/_rels/document.xml.rels");
        assert!(rels.contains("media/image1.png"), "{rels}");
    }

    #[test]
    fn math_is_baked_into_an_image_unless_switched_off() {
        let on = to_docx("公式 $x^2$", "t", None, true, NotePlacement::Footnote).unwrap();
        assert!(names(&on).contains(&"word/media/image1.png".to_owned()));
        let off = to_docx("公式 $x^2$", "t", None, false, NotePlacement::Footnote).unwrap();
        assert!(!names(&off).iter().any(|name| name.starts_with("word/media/")));
        let doc = part(&off, "word/document.xml");
        assert!(doc.contains("$x^2$"), "{doc}");
    }

    #[test]
    fn mermaid_blocks_become_images() {
        let bytes = to_docx(
            "```mermaid\nflowchart TD\nA[开始] --> B[结束]\n```",
            "t",
            None,
            false,
            NotePlacement::Footnote,
        )
        .unwrap();
        assert!(names(&bytes).contains(&"word/media/image1.png".to_owned()));
    }

    #[test]
    fn broken_math_keeps_its_source() {
        let bytes = to_docx(
            "坏公式 $\\frac{1}{$ 结束",
            "t",
            None,
            true,
            NotePlacement::Footnote,
        )
        .unwrap();
        let doc = part(&bytes, "word/document.xml");
        assert!(doc.contains("frac"), "{doc}");
        assert!(!names(&bytes).iter().any(|name| name.starts_with("word/media/")));
    }

    #[test]
    fn svg_size_is_converted_to_pixels() {
        let svg = r#"<span class="math math-inline" aria-label="x"><svg width="1.25em" height="0.5em" style="vertical-align:-0.1em"><path fill="currentColor"/></svg></span>"#;
        let sized = svg_with_px_size(svg, 32.0).unwrap();
        assert!(sized.contains("width=\"40\""), "{sized}");
        assert!(sized.contains("height=\"16\""), "{sized}");
        assert!(sized.contains("#000000"), "{sized}");
        assert!(!sized.contains("currentColor"), "{sized}");
    }

    #[test]
    fn untrusted_image_paths_do_not_become_local_files() {
        assert!(load_image("https://example.com/a.png", None).is_none());
        assert!(load_image("data:image/png;base64,!!!", None).is_none());
    }
}
