//! Path and file name rules for the virtual drive. Paths look like `/Folder/file.txt`.

/// Root folder that holds files imported from chats.
pub const IMPORT_ROOT: &str = "/Telegram";

/// Keeps folders the user took off the drive, one per channel. The drive never shows it.
pub const HIDDEN_ROOT: &str = "/.t2drive-hidden";

const MAX_NAME: usize = 150;

/// Collapses separators and resolves `.` and `..` without ever escaping the root.
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Windows treats names as case-insensitive, so lookups use this key.
pub fn key(path: &str) -> String {
    normalize(path).to_lowercase()
}

pub fn parent(path: &str) -> &str {
    match path.rfind('/') {
        None | Some(0) => "/",
        Some(i) => &path[..i],
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

pub fn join(dir: &str, name: &str) -> String {
    if dir == "/" { format!("/{name}") } else { format!("{dir}/{name}") }
}

/// Whether `path` is `dir` or something below it.
pub fn within(path: &str, dir: &str) -> bool {
    let (path, dir) = (key(path), key(dir));
    dir == "/"
        || path.strip_prefix(&dir).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// First-level folder that contains `path`, or `None` for the root and the import area.
pub fn top_folder(path: &str) -> Option<String> {
    let normal = normalize(path);
    let first = normal.split('/').nth(1).filter(|s| !s.is_empty())?;
    let top = format!("/{first}");
    (key(&top) != key(IMPORT_ROOT)).then_some(top)
}

/// Splits `photo.jpg` into `photo` and `.jpg`. Dot files have no extension.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        None | Some(0) => (name, ""),
        Some(i) => name.split_at(i),
    }
}

/// Turns any text into a name Windows accepts.
pub fn safe_name(raw: &str, fallback: &str) -> String {
    let replaced: String = raw
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_end_matches(['.', ' ']);
    let mut name = if trimmed.is_empty() { fallback.to_owned() } else { trimmed.to_owned() };
    if is_reserved(&name) {
        name.insert(0, '_');
    }
    if name.chars().count() > MAX_NAME {
        let (stem, ext) = split_ext(&name);
        let ext: String = ext.chars().take(12).collect();
        let stem: String = stem.chars().take(MAX_NAME - ext.chars().count()).collect();
        name = format!("{stem}{ext}");
    }
    name
}

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    match stem.as_str() {
        "con" | "prn" | "aux" | "nul" => true,
        s if s.len() == 4 && (s.starts_with("com") || s.starts_with("lpt")) => {
            s.as_bytes()[3].is_ascii_digit()
        }
        _ => false,
    }
}

/// Folder an imported file is sorted into, by extension first and media type second.
pub fn category(name: &str, mime: &str) -> &'static str {
    let ext = split_ext(name).1.trim_start_matches('.').to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "tif" | "tiff"
        | "svg" | "raw" | "cr2" | "nef" | "dng" | "psd" => return "Photos",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "3gp" | "mts" | "mpg"
        | "mpeg" => return "Videos",
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "oga" | "opus" | "m4a" | "wma" | "mid" => {
            return "Audio";
        }
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "odt"
        | "ods" | "odp" | "csv" | "epub" | "mobi" | "md" | "json" | "xml" | "html" | "srt" => {
            return "Documents";
        }
        "exe" | "msi" | "msix" | "apk" | "dmg" | "deb" | "rpm" | "appimage" | "jar" => {
            return "Apps";
        }
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" => {
            return "Archives";
        }
        _ => {}
    }
    match mime.split('/').next().unwrap_or_default() {
        "image" => "Photos",
        "video" => "Videos",
        "audio" => "Audio",
        "text" => "Documents",
        _ if mime == "application/pdf" => "Documents",
        _ if mime == "application/zip" => "Archives",
        _ => "Other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_never_escapes_the_root() {
        assert_eq!(normalize(r"a\b//c/./d"), "/a/b/c/d");
        assert_eq!(normalize("/../../etc"), "/etc");
        assert_eq!(normalize(""), "/");
    }

    #[test]
    fn names_are_made_safe_for_windows() {
        assert_eq!(safe_name("a:b?c.", "x"), "a_b_c");
        assert_eq!(safe_name("nul.txt", "x"), "_nul.txt");
        assert_eq!(safe_name("com1", "x"), "_com1");
        assert_eq!(safe_name("com", "x"), "com");
        assert_eq!(safe_name(" .. ", "file"), "file");
        let long = safe_name(&format!("{}.jpeg", "é".repeat(400)), "x");
        assert_eq!(long.chars().count(), 150);
        assert!(long.ends_with(".jpeg"));
    }

    #[test]
    fn top_folder_skips_root_files_and_imports() {
        assert_eq!(top_folder("/Work/2024/a.txt").as_deref(), Some("/Work"));
        assert_eq!(top_folder("/"), None);
        assert_eq!(top_folder("/telegram/Chat"), None);
    }

    #[test]
    fn categories_fall_back_to_media_type() {
        assert_eq!(category("a.EXE", ""), "Apps");
        assert_eq!(category("clip", "video/mp4"), "Videos");
        assert_eq!(category("x.qqq", "application/octet-stream"), "Other");
    }
}
