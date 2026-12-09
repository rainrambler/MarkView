//! 查找 / 替换栏的状态与匹配逻辑（`⌘F` / `⌘H`）。

use crate::markdown::byte_to_char;

/// 一次匹配：字节区间 `[start, end)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

/// 一次替换的结果。新文本还没写回文档，由调用方统一落盘并更新光标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub text: String,
    /// 替换后选区的字符序号（`TextEdit` 用的是字符，不是字节）。
    pub selection: (usize, usize),
    /// 实际替换掉的条数。
    pub count: usize,
}

/// 匹配数量上限，防止在大文件里对单字符查询炸出几十万条。
const MAX_MATCHES: usize = 20_000;

#[derive(Debug, Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    /// 替换串。不参与匹配扫描，但和查询串一样跨开关保留。
    pub replacement: String,
    pub case_sensitive: bool,
    pub matches: Vec<Match>,
    /// 当前匹配在 `matches` 中的下标。
    pub current: usize,
    /// 查询串或正文变了 -> 需要重新扫描。避免每帧都扫全文。
    dirty: bool,
    /// 刚被 `⌘F` 打开，下一帧把键盘焦点交给查询输入框。
    pub just_opened: bool,
    /// 替换行是否展开（`⌘H`）。
    pub replace_open: bool,
    /// 刚被 `⌘H` 打开，下一帧把键盘焦点交给替换输入框。
    pub just_opened_replace: bool,
}

impl FindState {
    /// 打开查找栏（保留上一次的查询串和替换串）。
    pub fn open(&mut self) {
        self.open = true;
        self.replace_open = false;
        self.dirty = true;
        self.just_opened = true;
        self.just_opened_replace = false;
    }

    /// 打开带替换行的查找栏。
    pub fn open_replace(&mut self) {
        self.open = true;
        self.replace_open = true;
        self.dirty = true;
        self.just_opened = false;
        self.just_opened_replace = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.replace_open = false;
        self.just_opened = false;
        self.just_opened_replace = false;
    }

    /// 正文或查询串发生变化，标脏等待下一次 [`Self::rebuild`]。
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// 若需要则重新扫描全部匹配。每帧最多调用一次。
    pub fn rebuild(&mut self, text: &str) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.matches.clear();

        if self.query.is_empty() {
            self.current = 0;
            return;
        }

        if self.case_sensitive {
            scan(text, &self.query, &mut self.matches);
        } else {
            // 注意：某些语言（如土耳其语 İ）小写化会改变字节长度，这里按
            // "长度不变" 的常见情况处理，错位只会让高亮偏一个字符，不会 panic。
            let hay = text.to_lowercase();
            let needle = self.query.to_lowercase();
            if hay.len() == text.len() {
                scan(&hay, &needle, &mut self.matches);
            } else {
                scan(text, &self.query, &mut self.matches);
            }
        }

        if self.current >= self.matches.len() {
            self.current = 0;
        }
    }

    /// 跳到上/下一个匹配。
    pub fn step(&mut self, delta: isize) {
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len() as isize;
        self.current = (((self.current as isize + delta) % n + n) % n) as usize;
    }

    pub fn current_match(&self) -> Option<Match> {
        self.matches.get(self.current).copied()
    }

    /// 替换当前匹配。
    ///
    /// 匹配是字节区间，所以可以直接切片原文；只有替换后的选区要转回字符序号
    /// 才能交给 `TextEdit`。替换完立刻按新文本重扫一遍，让计数和下一条匹配
    /// 在同一帧里就是对的。
    pub fn replace_current(&mut self, text: &str) -> Option<Replacement> {
        self.rebuild(text);
        let found = self.current_match()?;

        let mut out = String::with_capacity(text.len().saturating_add(self.replacement.len()));
        out.push_str(&text[..found.start]);
        out.push_str(&self.replacement);
        out.push_str(&text[found.end..]);

        // 被换掉的那条从 `matches` 里消失了，原本排在它后面的匹配会补到
        // 同一个下标上，所以 `current` 不用动。只有替换串本身又命中查询串时
        // 才跳过刚写进去的那一段，免得「替换」一直停在原地。
        self.mark_dirty();
        self.rebuild(&out);
        if !self.replacement.is_empty() {
            let replaced_end = found.start.saturating_add(self.replacement.len());
            let total = self.matches.len();
            for _ in 0..total {
                match self.current_match() {
                    Some(next) if next.start >= found.start && next.start < replaced_end => {
                        self.current = (self.current + 1) % total;
                    }
                    _ => break,
                }
            }
        }

        // 选中下一条匹配，计数和编辑器里的选区就指的是同一个地方；
        // 没有下一条了才退回刚写入的替换串。
        let selection = match self.current_match() {
            Some(next) => (
                byte_to_char(&out, next.start),
                byte_to_char(&out, next.end),
            ),
            None => (
                byte_to_char(&out, found.start),
                byte_to_char(&out, found.start.saturating_add(self.replacement.len())),
            ),
        };

        Some(Replacement {
            text: out,
            selection,
            count: 1,
        })
    }

    /// 替换全部匹配。
    ///
    /// 用一次线性拼接完成，避免「先换前面的、后面的字节偏移就失效」这类问题。
    pub fn replace_all_matches(&mut self, text: &str) -> Option<Replacement> {
        self.rebuild(text);
        if self.matches.is_empty() {
            return None;
        }

        let count = self.matches.len();
        let capacity = text
            .len()
            .saturating_add(self.replacement.len().saturating_mul(count));
        let mut out = String::with_capacity(capacity);
        let mut cursor = 0usize;
        let mut last_end = 0usize;
        for found in &self.matches {
            out.push_str(&text[cursor..found.start]);
            out.push_str(&self.replacement);
            cursor = found.end;
            last_end = out.len();
        }
        out.push_str(&text[cursor..]);

        // 光标停在最后一条替换串的末尾：替换串可能比原文长或短，
        // 用原文的偏移会错位（尤其是中文这类多字节字符）。
        let caret = byte_to_char(&out, last_end);
        self.current = 0;
        self.mark_dirty();
        self.rebuild(&out);

        Some(Replacement {
            text: out,
            selection: (caret, caret),
            count,
        })
    }
}

fn scan(haystack: &str, needle: &str, out: &mut Vec<Match>) {
    if needle.is_empty() {
        return;
    }
    let mut from = 0usize;
    while let Some(offset) = haystack[from..].find(needle) {
        let start = from + offset;
        let end = start + needle.len();
        out.push(Match { start, end });
        if out.len() >= MAX_MATCHES {
            return;
        }
        // 空模式不会出现（上面已挡），所以 end > start，前进是安全的
        from = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_all_occurrences() {
        let mut f = FindState {
            query: "ab".into(),
            case_sensitive: true,
            dirty: true,
            ..Default::default()
        };
        f.rebuild("abab ab");
        assert_eq!(f.matches.len(), 3);
    }

    #[test]
    fn case_insensitive_matches() {
        let mut f = FindState {
            query: "RUST".into(),
            dirty: true,
            ..Default::default()
        };
        f.rebuild("I love rust and Rust");
        assert_eq!(f.matches.len(), 2);
    }

    #[test]
    fn step_wraps_around() {
        let mut f = FindState {
            query: "x".into(),
            dirty: true,
            ..Default::default()
        };
        f.rebuild("x x x");
        assert_eq!(f.current, 0);
        f.step(1);
        assert_eq!(f.current, 1);
        f.step(-1);
        assert_eq!(f.current, 0);
        f.step(-1);
        assert_eq!(f.current, 2);
    }

    #[test]
    fn empty_query_yields_nothing() {
        let mut f = FindState {
            dirty: true,
            ..Default::default()
        };
        f.rebuild("anything");
        assert!(f.matches.is_empty());
        assert!(f.current_match().is_none());
    }

    #[test]
    fn replace_current_changes_only_the_selected_match() {
        let mut f = FindState {
            query: "ab".into(),
            replacement: "X".into(),
            dirty: true,
            ..Default::default()
        };
        let replaced = f.replace_current("ab ab ab").expect("应当替换一处");
        assert_eq!(replaced.text, "X ab ab");
        assert_eq!(replaced.count, 1);
        // 重扫后剩下两条，当前指向原来那条的下一条，选区也跟着它
        assert_eq!(f.matches.len(), 2);
        assert_eq!(f.current, 0);
        assert_eq!(replaced.selection, (2, 4));
    }

    #[test]
    fn replace_current_wraps_after_the_last_match() {
        let mut f = FindState {
            query: "x".into(),
            replacement: "y".into(),
            dirty: true,
            ..Default::default()
        };
        f.rebuild("x x");
        f.current = 1;
        let replaced = f.replace_current("x x").expect("应当替换一处");
        assert_eq!(replaced.text, "x y");
        assert_eq!(f.current, 0);
    }

    #[test]
    fn replace_current_skips_a_replacement_that_matches_the_query() {
        let mut f = FindState {
            query: "ab".into(),
            replacement: "ab".into(),
            dirty: true,
            ..Default::default()
        };
        f.rebuild("ab ab");
        let replaced = f.replace_current("ab ab").expect("应当替换一处");
        assert_eq!(replaced.text, "ab ab");
        // 替换串本身又命中查询串，不能让「替换」卡在刚写进去的这一条上
        assert_eq!(f.current, 1);
        assert_eq!(replaced.selection, (3, 5));
    }

    #[test]
    fn replace_current_selects_the_replacement_when_no_match_remains() {
        let mut f = FindState {
            query: "ab".into(),
            replacement: "XYZ".into(),
            dirty: true,
            ..Default::default()
        };
        let replaced = f.replace_current("ab").expect("应当替换一处");
        assert_eq!(replaced.text, "XYZ");
        assert_eq!(replaced.selection, (0, 3));
        assert!(f.matches.is_empty());
    }

    #[test]
    fn replace_all_changes_every_match() {
        let mut f = FindState {
            query: "ab".into(),
            replacement: "XYZ".into(),
            dirty: true,
            ..Default::default()
        };
        let replaced = f.replace_all_matches("ab ab ab").expect("应当替换全部");
        assert_eq!(replaced.text, "XYZ XYZ XYZ");
        assert_eq!(replaced.count, 3);
        // 光标落在最后一条替换串末尾（"XYZ XYZ XYZ" 共 11 个字符）
        assert_eq!(replaced.selection, (11, 11));
        assert!(f.matches.is_empty());
    }

    #[test]
    fn replace_all_can_delete_matches() {
        let mut f = FindState {
            query: "ab".into(),
            dirty: true,
            ..Default::default()
        };
        let replaced = f.replace_all_matches("ab ab ab").expect("应当替换全部");
        assert_eq!(replaced.text, "  ");
        assert_eq!(replaced.count, 3);
    }

    #[test]
    fn replace_handles_multibyte_characters() {
        let mut f = FindState {
            query: "你".into(),
            replacement: "好".into(),
            dirty: true,
            ..Default::default()
        };
        let replaced = f.replace_all_matches("你a你").expect("应当替换全部");
        assert_eq!(replaced.text, "好a好");
        assert_eq!(replaced.selection, (3, 3));
    }

    #[test]
    fn replace_uses_case_insensitive_matches() {
        let mut f = FindState {
            query: "RUST".into(),
            replacement: "go".into(),
            dirty: true,
            ..Default::default()
        };
        let replaced = f.replace_all_matches("I love rust and Rust").expect("应当替换全部");
        assert_eq!(replaced.text, "I love go and go");
        assert_eq!(replaced.count, 2);
    }

    #[test]
    fn empty_query_replaces_nothing() {
        let mut f = FindState {
            replacement: "X".into(),
            dirty: true,
            ..Default::default()
        };
        assert!(f.replace_current("anything").is_none());
        assert!(f.replace_all_matches("anything").is_none());
    }

    #[test]
    fn open_replace_expands_and_focuses_the_replacement_box() {
        let mut f = FindState::default();
        f.open_replace();
        assert!(f.open && f.replace_open && f.just_opened_replace);
        f.close();
        assert!(!f.open && !f.replace_open && !f.just_opened_replace);
    }
}
