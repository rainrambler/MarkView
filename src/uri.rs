//! 本地路径与 `file://` URI 之间的转换。
//!
//! 预览区靠 [`base_uri`] 把 Markdown 里的相对图片路径解析到文档所在目录；
//! 「插入图片」靠 [`image_destination`] 把选中的文件写成一条尽量可移植的相对路径。
//! 两者放在一起，是为了让"写进去的路径"和"预览时怎么读"永远用同一套规则。

use std::path::{Path, PathBuf};

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// 给预览里的相对图片路径拼一个 `file://` 基地址。
///
/// `dir` 是文档所在目录；`None` 表示文档还没保存过，退回当前目录。
pub fn base_uri(dir: Option<&Path>) -> String {
    let Some(dir) = dir else {
        return "file://".to_owned();
    };

    let path = file_url_path(&dir.to_string_lossy());
    // 三种形状，拼出来的 URL 各不相同：
    //   `//server/share`（UNC）-> `file://server/share/`，主机名走 authority 位
    //   `/home/u`             -> `file:///home/u/`，多一个斜杠凑出空 authority
    //   `D:/a`                -> `file:///D:/a/`，同上，否则盘符会被当成主机名
    let uri = if let Some(unc) = path.strip_prefix("//") {
        format!("file://{unc}")
    } else if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    };

    // 结尾必须有斜杠，否则会和文件名粘在一起
    format!("{}/", uri.trim_end_matches('/'))
}

/// 把本地路径渲染成各平台用户习惯看到的样式（toast、悬停提示、错误消息共用）。
///
/// * Windows：`fs::canonicalize` 给出的 `\\?\D:\...` 扩展长度前缀还原成 `D:\...`，
///   `\\?\UNC\server\share` 还原成 `\\server\share`，并统一使用反斜杠；
/// * macOS / Linux：位于用户主目录下的路径缩写成 `~/...`。
#[cfg(windows)]
pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = match raw.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned(),
    };
    stripped.replace('/', "\\")
}

/// 把本地路径渲染成各平台用户习惯看到的样式（toast、悬停提示、错误消息共用）。
///
/// macOS / Linux 上把用户主目录缩写成 `~`，其余路径原样显示。
#[cfg(not(windows))]
pub fn display_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(|h| h.to_string_lossy().into_owned());
    abbreviate_home(&path.to_string_lossy(), home.as_deref())
}

#[cfg(not(windows))]
fn abbreviate_home(raw: &str, home: Option<&str>) -> String {
    if let Some(home) = home {
        let home = home.trim_end_matches('/');
        if !home.is_empty() {
            if raw == home {
                return "~".to_owned();
            }
            if let Some(rest) = raw.strip_prefix(home)
                && rest.starts_with('/')
            {
                return format!("~{rest}");
            }
        }
    }
    raw.to_owned()
}

/// 本地目录 -> 能塞进 `file://` URL 的路径片段。
///
/// Windows 上有两个坑：
///  * `fs::canonicalize` 返回的是 `\\?\D:\...` 扩展长度形式。原样放进 URL 就不再是
///    合法地址了（`?` 会被当成 query 的分隔符），微软家的 `.jpg` 图片就此消失；
///  * 路径分隔符是反斜杠，而 URL 只认正斜杠。
pub fn file_url_path(path: &str) -> String {
    // `\\?\UNC\server\share` 就是 `\\server\share` 的扩展长度写法，先还原成后者，
    // 好让下面统一按 `\\` 开头处理
    let path = match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    };

    path.replace('\\', "/")
}

/// 把图片路径写成 Markdown 链接里的目标（dest）。
///
/// 优先写成相对文档目录的相对路径 —— 整个文件夹拷走也不会丢图；文档还没保存时
/// 以当前目录为基准。跨盘符或无法求相对路径时退回绝对 `file://` URI，保证一定能显示。
pub fn image_destination(path: &Path, base_dir: Option<&Path>) -> String {
    let absolute = path.canonicalize().ok();
    let base = base_dir.and_then(|dir| dir.canonicalize().ok());

    if let (Some(absolute), Some(base)) = (absolute.as_ref(), base.as_ref()) {
        if let Ok(relative) = absolute.strip_prefix(base) {
            let path = file_url_path(&relative.to_string_lossy());
            return percent_encode_path(&path);
        }
    }

    // 相对路径求不出来：用绝对路径，并显式带上 file:// 方案，
    // 这样预览里 `default_implicit_uri_scheme` 就不会再在前面拼一次。
    let target = absolute.as_deref().unwrap_or(path);
    let path = file_url_path(&target.to_string_lossy());
    if let Some(unc) = path.strip_prefix("//") {
        format!("file://{}", percent_encode_path(unc))
    } else if path.starts_with('/') {
        format!("file:///{}", percent_encode_path(&path[1..]))
    } else {
        // Windows 盘符路径：`D:/a` 加三个斜杠，否则 D: 会被当成主机名
        format!("file:///{}", percent_encode_path(&path))
    }
}

/// URI 路径片段的百分号编码。
///
/// 保留未保留字符、`/` 和 `:`（Windows 盘符要留着），其余字节按 UTF-8 逐字节编码。
/// 已有的 `%` 也会变成 `%25`，所以文件名里带百分号不会和真正的转义撞车。
pub fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for &byte in path.as_bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'/'
            | b':'
            | b'@' => out.push(byte as char),
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
    out
}

/// 把 [`percent_encode_path`] 编出来的路径片段还原回普通文本。
///
/// 不认识的 `%xx` 原样保留；非 UTF-8 字节用替换字符兜底，绝不 panic。
pub fn percent_decode_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            out.push((hi << 4) | lo);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 把 Markdown 图片目标（相对路径 / `file://` URI，可能带百分号编码）解析成磁盘路径。
///
/// 和 [`image_destination`] / [`base_uri`] 共用同一套编码规则：文章导出内联图片、
/// Word 导出读取本地图片都必须走这里，否则「插入图片」写进去的 `my%20photo.png`
/// 或 `file:///D:/...` 会解析不到。`base_dir` 为空时相对路径落在当前工作目录。
pub fn local_file_path(dest: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let dest = dest.trim();
    if dest.is_empty() {
        return None;
    }

    let decoded = if let Some(rest) = dest.strip_prefix("file://") {
        let decoded = percent_decode_path(rest);
        // `file://localhost/path` 的主机名等于本机，去掉后按普通绝对路径处理
        let decoded = decoded
            .strip_prefix("localhost")
            .filter(|rest| rest.starts_with('/'))
            .map(str::to_owned)
            .unwrap_or(decoded);
        #[cfg(windows)]
        {
            let bytes = decoded.as_bytes();
            // `file:///D:/a` 去掉 scheme 后是 `/D:/a`：盘符路径要花掉盘符前那个斜杠，
            // 否则 `Path::is_absolute` 为假，会被错误地拼到 base_dir 下面。
            if bytes.len() >= 3
                && bytes[0] == b'/'
                && bytes[1].is_ascii_alphabetic()
                && bytes[2] == b':'
            {
                decoded[1..].to_owned()
            } else if !decoded.starts_with('/') {
                // `file://server/share/a` -> UNC 路径 `//server/share/a`
                format!("//{decoded}")
            } else {
                decoded
            }
        }
        #[cfg(not(windows))]
        {
            decoded
        }
    } else {
        percent_decode_path(dest)
    };

    let path = Path::new(&decoded);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    let base = base_dir
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok());
    Some(match base {
        Some(base) => base.join(path),
        None => path.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_paths_keep_the_drive_out_of_the_host_slot() {
        // `file://D:/a/` 会把 `D:` 当成主机名，必须写成 `file:///D:/a/`
        assert_eq!(
            base_uri(Some(Path::new(r"D:\docs\notes"))),
            "file:///D:/docs/notes/"
        );
    }

    #[test]
    fn canonicalized_windows_paths_lose_the_extended_length_prefix() {
        // fs::canonicalize 给的就是这个形状，`?` 直接塞进 URL 会变成 query 分隔符
        assert_eq!(
            base_uri(Some(Path::new(r"\\?\D:\docs"))),
            "file:///D:/docs/"
        );
        assert_eq!(
            base_uri(Some(Path::new(r"\\?\UNC\server\share\docs"))),
            "file://server/share/docs/"
        );
        assert_eq!(
            base_uri(Some(Path::new(r"\\server\share\docs"))),
            "file://server/share/docs/"
        );
    }

    #[cfg(windows)]
    #[test]
    fn display_path_hides_extended_length_prefix() {
        assert_eq!(
            display_path(Path::new(r"\\?\D:\docs\笔记.md")),
            r"D:\docs\笔记.md"
        );
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share\a.md")),
            r"\\server\share\a.md"
        );
        assert_eq!(display_path(Path::new(r"D:/docs/a.md")), r"D:\docs\a.md");
    }

    #[cfg(not(windows))]
    #[test]
    fn display_path_abbreviates_home_directory() {
        assert_eq!(
            abbreviate_home("/home/me/docs/a.md", Some("/home/me")),
            "~/docs/a.md"
        );
        assert_eq!(abbreviate_home("/home/me", Some("/home/me/")), "~");
        // 只是前缀相同但不是同一个目录时不能误缩
        assert_eq!(
            abbreviate_home("/home/meow/a.md", Some("/home/me")),
            "/home/meow/a.md"
        );
        assert_eq!(abbreviate_home("/tmp/a.md", None), "/tmp/a.md");
    }

    #[test]
    fn unix_paths_become_a_three_slash_file_url() {
        assert_eq!(
            base_uri(Some(Path::new("/home/u/docs"))),
            "file:///home/u/docs/"
        );
    }

    #[test]
    fn trailing_separators_do_not_double_up() {
        // Path::new("/a/") 的 to_string_lossy 可能带尾斜杠，拼完不能变成 //
        assert_eq!(base_uri(Some(Path::new("/a/"))), "file:///a/");
    }

    #[test]
    fn an_unsaved_document_falls_back_to_the_plain_scheme() {
        assert_eq!(base_uri(None), "file://");
    }

    #[test]
    fn spaces_and_reserved_characters_are_encoded() {
        assert_eq!(percent_encode_path("a b#c(d).png"), "a%20b%23c%28d%29.png");
        assert_eq!(percent_encode_path("a%20b.png"), "a%2520b.png");
        // 盘符的冒号和目录分隔符必须原样留住
        assert_eq!(
            percent_encode_path("D:/图 片/a.png"),
            "D:/%E5%9B%BE%20%E7%89%87/a.png"
        );
    }

    #[test]
    fn percent_decoding_restores_encoded_paths() {
        assert_eq!(
            percent_decode_path("a%20b%23c%28d%29.png"),
            "a b#c(d).png"
        );
        assert_eq!(percent_decode_path("a%2520b.png"), "a%20b.png");
        assert_eq!(
            percent_decode_path("D:/%E5%9B%BE%20%E7%89%87/a.png"),
            "D:/图 片/a.png"
        );
        // 残缺或非法转义原样保留
        assert_eq!(percent_decode_path("100%"), "100%");
        assert_eq!(percent_decode_path("a%zz.png"), "a%zz.png");
    }

    #[test]
    fn percent_decode_round_trips_the_encoder() {
        for raw in ["a b#c(d).png", "图 片/a%20b.png", "D:/x y/z.png"] {
            assert_eq!(percent_decode_path(&percent_encode_path(raw)), raw);
        }
    }

    #[test]
    fn inserted_image_destination_resolves_back_to_the_file() {
        let dir = std::env::temp_dir().join(format!("litesee-uri-resolve-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let image = dir.join("my photo.png");
        std::fs::write(&image, b"png").expect("临时图片应当写成功");

        let dest = image_destination(&image, Some(&dir));
        assert_eq!(dest, "my%20photo.png");
        let resolved = local_file_path(&dest, Some(&dir)).expect("应当解析出本地路径");
        assert!(resolved.exists(), "解析结果不存在：{}", resolved.display());
        assert_eq!(std::fs::read(&resolved).unwrap(), b"png");

        // 文档目录之外的绝对路径：image_destination 写成 file:///...，同样要能读回来
        let outside = std::env::temp_dir().join(format!("litesee-uri-outside-{}.png", std::process::id()));
        std::fs::write(&outside, b"png").expect("临时图片应当写成功");
        let dest = image_destination(&outside, Some(&dir));
        assert!(dest.starts_with("file://"), "实际是 {dest}");
        let resolved = local_file_path(&dest, None).expect("应当解析出本地路径");
        assert!(resolved.exists(), "解析结果不存在：{}", resolved.display());
        assert_eq!(std::fs::read(&resolved).unwrap(), b"png");

        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_file_uri_with_drive_is_absolute() {
        let resolved = local_file_path("file:///D:/docs/my%20note.png", Some(Path::new(r"C:\elsewhere")))
            .expect("应当解析");
        assert_eq!(resolved, PathBuf::from(r"D:\docs\my note.png"));
    }

    #[test]
    fn image_inside_document_directory_uses_a_relative_path() {
        let dir = std::env::temp_dir().join(format!("litesee-uri-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let image = dir.join("my photo.png");
        std::fs::write(&image, b"png").expect("临时图片应当写成功");

        let dest = image_destination(&image, Some(&dir));
        assert_eq!(dest, "my%20photo.png");

        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn image_outside_document_directory_uses_an_absolute_uri() {
        let dir = std::env::temp_dir().join(format!("litesee-uri-other-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let image =
            std::env::temp_dir().join(format!("litesee-outside-{}.png", std::process::id()));
        std::fs::write(&image, b"png").expect("临时图片应当写成功");

        let dest = image_destination(&image, Some(&dir));
        assert!(dest.starts_with("file:///"), "实际是 {dest}");
        assert!(dest.ends_with(".png"));

        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_dir(&dir);
    }
}
