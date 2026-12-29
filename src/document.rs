//! 文档模型：负责磁盘 I/O、换行符与 BOM 的保真，以及"脏"标记。
//!
//! 这里不产出任何面向用户的句子 —— 错误以 [`DocError`] 的形式返回，由调用方
//! 按当前界面语言渲染成文案，这样模型层不用知道用户在说哪国话。

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::i18n::{Strings, fill};
use crate::uri::display_path;

/// 「打开 / 另存为」对话框里认的 Markdown 扩展名。
///
/// 放在这里而不是散在对话框代码里，是为了让打开和保存两边永远不会对不上。
pub const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "txt"];

/// 磁盘冲突的种类：文件在外部被改写，或者干脆被删掉 / 移走。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskConflict {
    Modified,
    Missing,
}

/// 上次与磁盘同步时的指纹。
///
/// 时间戳 + 长度用来做廉价的第一道筛查；只有它们变了才去读文件比对内容哈希，
/// 这样「touch 了一下但内容没变」不会误报，也不必每帧把整个文件读进来。
#[derive(Debug, Clone, Copy)]
struct DiskStamp {
    modified: Option<SystemTime>,
    len: u64,
    hash: u64,
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// 用刚读到 / 刚写出的原始字节建立指纹（哈希必须针对磁盘上的原始字节，
/// 而不是归一化成 LF 之后的正文）。
fn stamp_of(path: &Path, bytes: &[u8]) -> DiskStamp {
    DiskStamp {
        modified: fs::metadata(path).ok().and_then(|m| m.modified().ok()),
        len: bytes.len() as u64,
        hash: hash_bytes(bytes),
    }
}

/// 读写失败的原因。
#[derive(Debug)]
pub enum DocError {
    /// 还没有路径，得先「另存为」。
    NoPath,
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl DocError {
    /// 渲染成当前界面语言的一句话。
    pub fn message(&self, s: &Strings) -> String {
        match self {
            Self::NoPath => s.error_no_path.to_owned(),
            Self::Read { path, source } => fill(
                s.error_read,
                &[
                    ("path", &display_path(path)),
                    ("err", &source.to_string()),
                ],
            ),
            Self::Write { path, source } => fill(
                s.error_write,
                &[
                    ("path", &display_path(path)),
                    ("err", &source.to_string()),
                ],
            ),
        }
    }
}

/// 文件原本使用的换行风格。编辑器内部统一用 `\n`，只在落盘时还原。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
        }
    }
}

/// 一个被打开的文本文件。
///
/// `dirty` 是显式标记而不是 `text != baseline` 比较：后者在每帧对大文档做
/// O(n) memcmp 纯属浪费，而这里只需要在编辑/保存这两个时刻维护一个 bool。
#[derive(Debug, Clone)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub text: String,
    pub dirty: bool,
    pub line_ending: LineEnding,
    /// 原文件带头部 UTF-8 BOM，保存时补回去，避免污染 git diff。
    pub had_bom: bool,
    /// 原文件不是合法 UTF-8，内容是用替换字符读取的（保存会丢信息）。
    pub lossy: bool,
    /// 上次打开 / 保存时磁盘文件的指纹；`None` 表示未命名、无需监视。
    disk: Option<DiskStamp>,
    /// 检测到外部改动后一直保留，直到用户重新加载或覆盖写回。
    pub conflict: Option<DiskConflict>,
    /// 这次冲突是否已经弹过提示，避免每帧重复弹窗。
    pub conflict_shown: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self::untitled()
    }
}

impl Document {
    /// 空白新文档。
    pub fn untitled() -> Self {
        Self {
            path: None,
            text: String::new(),
            dirty: false,
            line_ending: LineEnding::Lf,
            had_bom: false,
            lossy: false,
            disk: None,
            conflict: None,
            conflict_shown: false,
        }
    }

    /// 从磁盘读取。会自动剥离 BOM 并把 CRLF/CR 归一成 LF。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DocError> {
        let path = path.as_ref().to_path_buf();
        let bytes = fs::read(&path).map_err(|source| DocError::Read {
            path: path.clone(),
            source,
        })?;

        let had_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let body = if had_bom { &bytes[3..] } else { &bytes[..] };

        // 绝大多数 Markdown 都是 UTF-8；不是的话用有损解码兜底，
        // 至少让用户能看能改，并在状态栏把这件事说出来。
        let (mut text, lossy) = match std::str::from_utf8(body) {
            Ok(s) => (s.to_owned(), false),
            Err(_) => (String::from_utf8_lossy(body).into_owned(), true),
        };

        let line_ending = if text.contains("\r\n") {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        };
        if line_ending == LineEnding::CrLf {
            text = text.replace("\r\n", "\n");
        }
        // 老式 Mac 的裸 CR
        if text.contains('\r') {
            text = text.replace('\r', "\n");
        }

        Ok(Self {
            path: Some(path.clone()),
            text,
            dirty: false,
            line_ending,
            had_bom,
            lossy,
            disk: Some(stamp_of(&path, &bytes)),
            conflict: None,
            conflict_shown: false,
        })
    }

    /// 存回原路径。没有路径时报 `DocError::NoPath`，调用方应改用 [`Self::save_as`]。
    pub fn save(&mut self) -> Result<(), DocError> {
        let Some(path) = self.path.clone() else {
            return Err(DocError::NoPath);
        };
        self.write_to(&path)
    }

    /// 存到指定路径，并把文档路径切换到那里。
    pub fn save_as(&mut self, path: impl Into<PathBuf>) -> Result<(), DocError> {
        self.write_to(&path.into())
    }

    fn write_to(&mut self, path: &Path) -> Result<(), DocError> {
        let mut out = String::with_capacity(self.text.len() + 64);
        if self.had_bom {
            out.push('\u{FEFF}');
        }
        match self.line_ending {
            LineEnding::Lf => out.push_str(&self.text),
            // text 内部已经是纯 \n，所以这次替换不会产生 \r\r\n
            LineEnding::CrLf => out.push_str(&self.text.replace('\n', "\r\n")),
        }

        Self::write_atomic(path, out.as_bytes()).map_err(|source| DocError::Write {
            path: path.to_path_buf(),
            source,
        })?;

        self.path = Some(path.to_path_buf());
        self.disk = Some(stamp_of(path, out.as_bytes()));
        // 写回成功就说明冲突已经按用户的选择解决了
        self.conflict = None;
        self.conflict_shown = false;
        self.dirty = false;
        // 已经按 UTF-8 重新写回，丢失的信息无法找回但状态要如实反映
        self.lossy = false;
        Ok(())
    }

    /// 原子写盘先写到同目录临时文件再改名，避免写到一半崩溃 / 磁盘满时把原文件截断。
    fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write as _;
        use std::sync::atomic::{AtomicU64, Ordering};

        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let directory = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".to_owned());
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = directory.join(format!(
            ".{file_name}.{}.{serial}.tmp",
            std::process::id()
        ));

        let result = (|| {
            let mut file = fs::File::create(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    /// 检查磁盘文件是否被外部改动或删除。返回 `Some` 只发生在冲突第一次出现时，
    /// 之后一直保留在 `conflict` 里等用户处理，不会每帧重复报。
    pub fn poll_disk(&mut self) -> Option<DiskConflict> {
        if self.conflict.is_some() {
            return None;
        }
        let Some(path) = self.path.clone() else {
            return None;
        };
        let Some(stamp) = self.disk else {
            return None;
        };

        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(_) => {
                self.conflict = Some(DiskConflict::Missing);
                return self.conflict;
            }
        };
        let modified = meta.modified().ok();
        if modified == stamp.modified && meta.len() == stamp.len {
            return None;
        }

        // 元数据变了也可能是"只改了时间戳"或内容最终相同的原子替换：
        // 读一次文件比对内容，确认真的变了再打扰用户。
        match fs::read(&path) {
            Ok(bytes) if hash_bytes(&bytes) == stamp.hash => {
                self.disk = Some(DiskStamp {
                    modified,
                    len: meta.len(),
                    hash: stamp.hash,
                });
                None
            }
            Ok(_) => {
                self.conflict = Some(DiskConflict::Modified);
                self.conflict
            }
            Err(_) => {
                self.conflict = Some(DiskConflict::Missing);
                self.conflict
            }
        }
    }

    /// 放弃当前内容，从磁盘重新读取（同时清掉冲突状态）。
    pub fn reload(&mut self) -> Result<(), DocError> {
        let Some(path) = self.path.clone() else {
            return Err(DocError::NoPath);
        };
        *self = Self::open(&path)?;
        Ok(())
    }

    /// 文件名；未命名文档给个占位名。
    pub fn display_name(&self, s: &Strings) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| s.untitled_file_name.to_owned())
    }

    pub fn full_path(&self, s: &Strings) -> String {
        self.path
            .as_ref()
            .map(|p| display_path(p))
            .unwrap_or_else(|| s.no_path_placeholder.to_owned())
    }

    /// 文件所在目录（预览里解析相对图片路径要用）。
    pub fn dir(&self) -> Option<PathBuf> {
        self.path
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    fn temp_file(name: &str, content: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("litesee-disk-{}-{name}.md", std::process::id()));
        fs::write(&path, content).expect("临时文件应当写成功");
        path
    }

    #[test]
    fn external_write_is_detected_once_and_stays_pending() {
        let path = temp_file("modified", "before");
        let mut doc = Document::open(&path).unwrap();
        assert_eq!(doc.poll_disk(), None);

        // 长度不同，元数据一定变；即便文件系统时间戳精度很粗也能测到
        fs::write(&path, "external change").unwrap();
        assert_eq!(doc.poll_disk(), Some(DiskConflict::Modified));
        // 只报一次：冲突留着等用户处理，不每帧重复弹
        assert_eq!(doc.poll_disk(), None);
        assert_eq!(doc.conflict, Some(DiskConflict::Modified));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn touch_with_same_content_is_not_reported() {
        let path = temp_file("touched", "same content");
        let mut doc = Document::open(&path).unwrap();

        // 强制改时间戳但内容一字不改
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(10))
            .unwrap();
        drop(file);

        assert_eq!(doc.poll_disk(), None);
        assert_eq!(doc.conflict, None);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_refreshes_the_fingerprint() {
        let path = temp_file("saved", "before");
        let mut doc = Document::open(&path).unwrap();
        doc.text.push_str(" local edit");
        doc.dirty = true;
        doc.save().unwrap();

        assert_eq!(doc.poll_disk(), None, "自己刚写的文件不该被当成外部改动");
        assert_eq!(fs::read_to_string(&path).unwrap(), "before local edit");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn deleted_file_is_reported_as_missing() {
        let path = temp_file("deleted", "hello");
        let mut doc = Document::open(&path).unwrap();
        fs::remove_file(&path).unwrap();

        assert_eq!(doc.poll_disk(), Some(DiskConflict::Missing));
        assert_eq!(doc.conflict, Some(DiskConflict::Missing));
    }

    #[test]
    fn reload_discards_local_edits_and_clears_conflict() {
        let path = temp_file("reloaded", "before");
        let mut doc = Document::open(&path).unwrap();
        doc.text.push_str(" unsaved");
        doc.dirty = true;
        fs::write(&path, "external version").unwrap();
        assert_eq!(doc.poll_disk(), Some(DiskConflict::Modified));

        doc.reload().unwrap();
        assert_eq!(doc.text, "external version");
        assert!(!doc.dirty);
        assert_eq!(doc.conflict, None);
        assert_eq!(doc.poll_disk(), None);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!("litesee-atomic-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("doc.md");
        fs::write(&path, "old").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.text = "new".to_owned();
        doc.dirty = true;
        doc.save().unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "保存后不应留下临时文件：{leftovers:?}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn untitled_document_has_nothing_to_poll() {
        let mut doc = Document::untitled();
        assert_eq!(doc.poll_disk(), None);
        assert!(doc.reload().is_err());
    }
}
