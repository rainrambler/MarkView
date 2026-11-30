//! 本地路径与 `file://` URI 之间的转换。
//!
//! 预览区靠 [`base_uri`] 把 Markdown 里的相对图片路径解析到文档所在目录；
//! 「插入图片」靠 [`image_destination`] 把选中的文件写成一条尽量可移植的相对路径。
//! 两者放在一起，是为了让"写进去的路径"和"预览时怎么读"永远用同一套规则。

use std::path::Path;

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
    fn image_inside_document_directory_uses_a_relative_path() {
        let dir = std::env::temp_dir().join(format!("markview-uri-{}", std::process::id()));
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
        let dir = std::env::temp_dir().join(format!("markview-uri-other-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let image =
            std::env::temp_dir().join(format!("markview-outside-{}.png", std::process::id()));
        std::fs::write(&image, b"png").expect("临时图片应当写成功");

        let dest = image_destination(&image, Some(&dir));
        assert!(dest.starts_with("file:///"), "实际是 {dest}");
        assert!(dest.ends_with(".png"));

        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_dir(&dir);
    }
}
