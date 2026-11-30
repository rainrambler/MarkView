//! 插入功能的纯文本逻辑：表格语法、图片链接，以及"在光标处插入一个块"的偏移计算。
//!
//! 这里只处理字符串和**字节**偏移，不认识 egui，也不碰系统 API，所以规则可以用
//! 单元测试钉死。字符偏移 ↔ 字节偏移由编辑区（[`crate::ui::editor`]）负责转换。

/// 表格对齐方式，对应 GFM 分隔行里的冒号位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TableAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TableAlign {
    fn delimiter(self) -> &'static str {
        match self {
            Self::Left => "---",
            Self::Center => ":---:",
            Self::Right => "---:",
        }
    }
}

/// 行列数的上限。拖动数字时误输入 10000 不应该卡死编辑器。
pub const MAX_DIM: usize = 20;

/// 选中的图片文件类型；和 `egui_extras` 打开的格式保持一致（没开 svg）。
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// 生成一张 GFM 表格。
///
/// 返回值是 `(markdown, 第一个表头单元格的字节范围)`。表头写成 `列 1` / `Column 1`
/// 这样的占位文字，插入后直接选中它，用户敲字就能改列名。
///
/// `rows` 是数据行数，不含表头和分隔行；GFM 至少要有一行表头，所以行数按 1 向上夹取。
pub fn table(
    rows: usize,
    cols: usize,
    align: TableAlign,
    header_label: &str,
) -> (String, (usize, usize)) {
    let rows = rows.clamp(1, MAX_DIM);
    let cols = cols.clamp(1, MAX_DIM);

    let mut out = String::with_capacity(32 * cols * (rows + 2));
    out.push_str("| ");

    // 第一格的范围在拼第一行时就记下来，不用事后再去文本里找。
    let mut first_cell = (2usize, 2usize);
    for c in 1..=cols {
        if c > 1 {
            out.push_str(" | ");
        }
        out.push_str(header_label);
        out.push(' ');
        out.push_str(&c.to_string());
        if c == 1 {
            first_cell.1 = out.len();
        }
    }
    out.push_str(" |\n| ");

    for c in 1..=cols {
        if c > 1 {
            out.push_str(" | ");
        }
        out.push_str(align.delimiter());
    }
    out.push_str(" |");

    for _ in 0..rows {
        out.push_str("\n| ");
        for c in 1..=cols {
            if c > 1 {
                out.push_str(" | ");
            }
        }
        out.push_str(" |");
    }
    out.push('\n');

    (out, first_cell)
}

/// 在 `[start, end)`（字节偏移）处插入一个独立的块，返回 `(新文本, 块首字节偏移)`。
///
/// 块会自成一段：光标所在行原来的前后文字被保留下来，但各自移到单独的一段，
/// 块的前后各保证一个空行。这样在段落中间插入表格时不会把两段文字黏到表格里。
pub fn insert_block_at(text: &str, start: usize, end: usize, block: &str) -> (String, usize) {
    let (start, end) = (start.min(end), start.max(end)).map_clamped(text.len());
    // 扩到整行边界，行内光标前后的文字分别保留。
    let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = text[end..]
        .find('\n')
        .map(|i| end + i)
        .unwrap_or(text.len());

    let head = &text[..line_start];
    let before = &text[line_start..start];
    let after = &text[end..line_end];
    // `text[line_end]` 是光标所在行自己的行尾换行：这一行被块替换掉了，别再留着它，
    // 否则光标停在空行上时会凭空多出一个空行。下一行的正文从这里开始。
    let tail = if line_end < text.len() {
        &text[line_end + 1..]
    } else {
        ""
    };

    let mut out = String::with_capacity(text.len() + block.len() + 8);
    out.push_str(head);
    out.push_str(before.trim_end());
    if !out.is_empty() {
        // 块前保证一个空行，但原来就有空行时不要叠出两个
        if !out.ends_with("\n\n") {
            if out.ends_with('\n') {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
    }

    let block_start = out.len();
    out.push_str(block);
    if !block.ends_with('\n') {
        out.push('\n');
    }

    let after = after.trim();
    if !after.is_empty() {
        // 块已经以 \n 结尾，再来一个才是空行
        out.push('\n');
        out.push_str(after);
        if !tail.is_empty() {
            out.push('\n');
        }
    } else if !tail.is_empty() {
        out.push('\n');
    }
    out.push_str(tail);

    (out, block_start)
}

/// 在 `[start, end)` 处插入 `![alt](dest)`，返回 `(新文本, alt 文本的字节范围)`。
///
/// 选区非空时调用方通常把选中文字当作 alt；插入后选中 alt，方便立刻改写描述。
pub fn insert_image_at(
    text: &str,
    start: usize,
    end: usize,
    alt: &str,
    dest: &str,
) -> (String, (usize, usize)) {
    let (start, end) = (start.min(end), start.max(end)).map_clamped(text.len());

    let mut out = String::with_capacity(text.len() + alt.len() + dest.len() + 4);
    out.push_str(&text[..start]);
    let alt_start = out.len();
    out.push_str("![");
    out.push_str(alt);
    let alt_end = out.len();
    out.push_str("](");
    out.push_str(dest);
    out.push(')');
    out.push_str(&text[end..]);

    (out, (alt_start + 2, alt_end))
}

/// 把任意文字洗成能安全放进 `![...]` 里的 alt 文本。
///
/// CommonMark 的 alt 里 `[` `]` 和 `\` 都要转义，与其生成一堆反斜杠，不如直接
/// 换成空格；换行也压成空格，免得一个选区把图片语法撑成多行。
pub fn sanitize_alt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' | '\r' | '\\' | '[' | ']' => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            other => out.push(other),
        }
    }
    out.trim().to_owned()
}

/// 把一对偏移夹到 `len` 以内。纯文本文件里偏移来自字符换算，正常不会越界，
/// 但夹一下能让这里的切片永远安全。
trait ClampToLen {
    fn map_clamped(self, len: usize) -> Self;
}

impl ClampToLen for (usize, usize) {
    fn map_clamped(self, len: usize) -> Self {
        (self.0.min(len), self.1.min(len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_header_delimiter_and_body_rows() {
        let (md, first) = table(2, 3, TableAlign::Left, "列");
        assert_eq!(
            md,
            "| 列 1 | 列 2 | 列 3 |\n\
             | --- | --- | --- |\n\
             |  |  |  |\n\
             |  |  |  |\n"
        );
        assert_eq!(&md[first.0..first.1], "列 1");
    }

    #[test]
    fn alignment_moves_the_colons() {
        let (center, _) = table(1, 1, TableAlign::Center, "C");
        assert!(center.contains("| :---: |"), "{center}");
        let (right, _) = table(1, 1, TableAlign::Right, "C");
        assert!(right.contains("| ---: |"), "{right}");
        let (left, _) = table(1, 1, TableAlign::Left, "C");
        assert!(left.contains("| --- |"), "{left}");
    }

    #[test]
    fn generated_table_is_real_gfm_markdown() {
        use pulldown_cmark::{Event, Options, Parser, Tag};

        let (md, _) = table(2, 2, TableAlign::Center, "列");
        let events: Vec<Event<'_>> = Parser::new_ext(&md, Options::ENABLE_TABLES).collect();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Start(Tag::Table(_))))
                .count(),
            1,
            "应当解析成一张表：{md}"
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Start(Tag::TableCell)))
                .count(),
            2 * (2 + 1), // 两行数据 + 一行表头，每行两格
        );
    }

    #[test]
    fn generated_image_link_is_real_markdown() {
        use pulldown_cmark::{Event, Parser, Tag};

        let (text, _) = insert_image_at("", 0, 0, "图", "my%20photo.png");
        let events: Vec<Event<'_>> = Parser::new(&text).collect();
        let dest = events.iter().find_map(|event| match event {
            Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url.to_string()),
            _ => None,
        });
        // pulldown-cmark 原样给出 URI；egui_extras 的 file:// loader 会做百分号解码
        assert_eq!(dest.as_deref(), Some("my%20photo.png"));
    }

    #[test]
    fn dimensions_are_clamped() {
        let (md, _) = table(0, MAX_DIM + 50, TableAlign::Left, "列");
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines.len(), 3); // 表头 + 分隔行 + 一行数据
        assert_eq!(lines[1].matches("---").count(), MAX_DIM);
    }

    #[test]
    fn block_inserted_into_empty_document() {
        let (out, at) = insert_block_at("", 0, 0, "A\nB\n");
        assert_eq!(out, "A\nB\n");
        assert_eq!(at, 0);
    }

    #[test]
    fn block_is_separated_from_text_on_the_same_line() {
        let (out, at) = insert_block_at("hello", 2, 2, "T\n");
        assert_eq!(out, "he\n\nT\n\nllo");
        assert_eq!(&out[at..], "T\n\nllo");
    }

    #[test]
    fn existing_blank_lines_are_not_doubled() {
        let (out, at) = insert_block_at("a\n\n", 2, 2, "T\n");
        assert_eq!(out, "a\n\nT\n");
        assert_eq!(at, 3);
    }

    #[test]
    fn block_at_end_of_line_keeps_the_following_line() {
        let (out, _) = insert_block_at("x\ny", 1, 1, "T\n");
        assert_eq!(out, "x\n\nT\n\ny");
    }

    #[test]
    fn text_on_both_sides_of_the_caret_survives_as_two_paragraphs() {
        let (out, _) = insert_block_at("x\ny", 0, 0, "T\n");
        assert_eq!(out, "T\n\nx\ny");
    }

    #[test]
    fn selection_spanning_lines_is_replaced() {
        let (out, at) = insert_block_at("a\nb\nc", 1, 3, "T\n");
        assert_eq!(out, "a\n\nT\n\nc");
        assert_eq!(at, 3);
    }

    #[test]
    fn block_without_trailing_newline_gets_one() {
        let (out, _) = insert_block_at("a\nb", 1, 3, "| x |");
        assert_eq!(out, "a\n\n| x |\n");
    }

    #[test]
    fn image_replaces_selection_and_selects_alt() {
        let (out, (a, b)) = insert_image_at("abc", 0, 3, "图", "img.png");
        assert_eq!(out, "![图](img.png)");
        // "图" 是三个字节，选区要正好盖住它，不能多也不能少
        assert_eq!(&out[a..b], "图");
        assert_eq!(&out[..a], "![");
        assert_eq!(&out[b..], "](img.png)");
    }

    #[test]
    fn sanitized_alt_cannot_break_the_syntax() {
        assert_eq!(sanitize_alt("a[b]\nc\\d"), "a b c d");
        assert_eq!(sanitize_alt("  图中  "), "图中");
        assert_eq!(sanitize_alt(""), "");
    }
}
