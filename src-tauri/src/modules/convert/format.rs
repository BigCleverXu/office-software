//! 格式目录：可转换格式的静态定义与按扩展名识别。
//!
//! 格式 id 用小写短名（`jpg` / `docx`），扩展名列表用于文件识别，
//! 同一格式可有多个扩展名（`.jpg` / `.jpeg` / `.jpe`）。

/// 一个可转换格式的定义。
#[derive(Debug, Clone, Copy)]
pub struct FormatDef {
    /// 格式 id，同时是转换图里的节点名
    pub id: &'static str,
    /// 展示名（大写短名，如 `JPG`）
    pub display_name: &'static str,
    /// 类别：image | audio | video | document | pdf
    pub category: &'static str,
    /// 该格式对应的文件扩展名（小写、不含点）
    pub extensions: &'static [&'static str],
    /// 是否可作为转换目标写出
    pub writable: bool,
}

/// 全部已知格式。
pub const FORMATS: &[FormatDef] = &[
    // ---------------- 图片 ----------------
    FormatDef {
        id: "png",
        display_name: "PNG",
        category: "image",
        extensions: &["png"],
        writable: true,
    },
    FormatDef {
        id: "jpg",
        display_name: "JPG",
        category: "image",
        extensions: &["jpg", "jpeg", "jpe"],
        writable: true,
    },
    FormatDef {
        id: "webp",
        display_name: "WEBP",
        category: "image",
        extensions: &["webp"],
        writable: true,
    },
    FormatDef {
        id: "gif",
        display_name: "GIF",
        category: "image",
        extensions: &["gif"],
        writable: true,
    },
    FormatDef {
        id: "bmp",
        display_name: "BMP",
        category: "image",
        extensions: &["bmp"],
        writable: true,
    },
    FormatDef {
        id: "tiff",
        display_name: "TIFF",
        category: "image",
        extensions: &["tiff", "tif"],
        writable: true,
    },
    FormatDef {
        id: "ico",
        display_name: "ICO",
        category: "image",
        extensions: &["ico"],
        writable: true,
    },
    FormatDef {
        id: "heic",
        display_name: "HEIC",
        category: "image",
        extensions: &["heic", "heif"],
        writable: false,
    },
    FormatDef {
        id: "avif",
        display_name: "AVIF",
        category: "image",
        extensions: &["avif"],
        writable: false,
    },
    FormatDef {
        id: "svg",
        display_name: "SVG",
        category: "image",
        extensions: &["svg"],
        writable: false,
    },
    // ---------------- 音频 ----------------
    FormatDef {
        id: "mp3",
        display_name: "MP3",
        category: "audio",
        extensions: &["mp3"],
        writable: true,
    },
    FormatDef {
        id: "wav",
        display_name: "WAV",
        category: "audio",
        extensions: &["wav"],
        writable: true,
    },
    FormatDef {
        id: "m4a",
        display_name: "M4A",
        category: "audio",
        extensions: &["m4a"],
        writable: true,
    },
    FormatDef {
        id: "flac",
        display_name: "FLAC",
        category: "audio",
        extensions: &["flac"],
        writable: true,
    },
    FormatDef {
        id: "ogg",
        display_name: "OGG",
        category: "audio",
        extensions: &["ogg"],
        writable: true,
    },
    FormatDef {
        id: "aac",
        display_name: "AAC",
        category: "audio",
        extensions: &["aac"],
        writable: true,
    },
    // ---------------- 视频（视频 → GIF 由 ffmpeg 边提供） ----------------
    FormatDef {
        id: "mp4",
        display_name: "MP4",
        category: "video",
        extensions: &["mp4", "m4v"],
        writable: true,
    },
    FormatDef {
        id: "mkv",
        display_name: "MKV",
        category: "video",
        extensions: &["mkv"],
        writable: true,
    },
    FormatDef {
        id: "mov",
        display_name: "MOV",
        category: "video",
        extensions: &["mov"],
        writable: true,
    },
    FormatDef {
        id: "webm",
        display_name: "WEBM",
        category: "video",
        extensions: &["webm"],
        writable: true,
    },
    FormatDef {
        id: "avi",
        display_name: "AVI",
        category: "video",
        extensions: &["avi"],
        writable: true,
    },
    // ---------------- 文档 ----------------
    FormatDef {
        id: "docx",
        display_name: "DOCX",
        category: "document",
        extensions: &["docx"],
        writable: false,
    },
    FormatDef {
        id: "doc",
        display_name: "DOC",
        category: "document",
        extensions: &["doc"],
        writable: false,
    },
    FormatDef {
        id: "odt",
        display_name: "ODT",
        category: "document",
        extensions: &["odt"],
        writable: false,
    },
    FormatDef {
        id: "rtf",
        display_name: "RTF",
        category: "document",
        extensions: &["rtf"],
        writable: false,
    },
    FormatDef {
        id: "txt",
        display_name: "TXT",
        category: "document",
        extensions: &["txt"],
        writable: true,
    },
    FormatDef {
        id: "xlsx",
        display_name: "XLSX",
        category: "document",
        extensions: &["xlsx"],
        writable: false,
    },
    FormatDef {
        id: "xls",
        display_name: "XLS",
        category: "document",
        extensions: &["xls"],
        writable: false,
    },
    FormatDef {
        id: "ods",
        display_name: "ODS",
        category: "document",
        extensions: &["ods"],
        writable: false,
    },
    FormatDef {
        id: "pptx",
        display_name: "PPTX",
        category: "document",
        extensions: &["pptx"],
        writable: false,
    },
    FormatDef {
        id: "ppt",
        display_name: "PPT",
        category: "document",
        extensions: &["ppt"],
        writable: false,
    },
    FormatDef {
        id: "odp",
        display_name: "ODP",
        category: "document",
        extensions: &["odp"],
        writable: false,
    },
    FormatDef {
        id: "csv",
        display_name: "CSV",
        category: "document",
        extensions: &["csv"],
        writable: true,
    },
    // ---------------- PDF ----------------
    FormatDef {
        id: "pdf",
        display_name: "PDF",
        category: "pdf",
        extensions: &["pdf"],
        writable: true,
    },
];

/// 取路径最后一段的小写扩展名；无扩展名或隐藏文件（`.env`）返回 None。
fn extension_of(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() || extension.is_empty() {
        return None;
    }
    Some(extension.to_ascii_lowercase())
}

/// 按 id 查格式，大小写不敏感。
pub fn format_by_id(id: &str) -> Option<&'static FormatDef> {
    FORMATS.iter().find(|def| def.id.eq_ignore_ascii_case(id))
}

/// 按文件路径的扩展名识别格式（大小写不敏感），未知扩展名返回 None。
pub fn detect_format(path: &str) -> Option<&'static FormatDef> {
    let extension = extension_of(path)?;
    FORMATS
        .iter()
        .find(|def| def.extensions.contains(&extension.as_str()))
}

/// 是否为已知格式 id。
pub fn is_known_format(id: &str) -> bool {
    format_by_id(id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_ignores_extension_case() {
        assert_eq!(detect_format("photo.JPG").map(|def| def.id), Some("jpg"));
        assert_eq!(
            detect_format("/tmp/相册/假期.Jpeg").map(|def| def.id),
            Some("jpg")
        );
        assert_eq!(detect_format("scan.TIF").map(|def| def.id), Some("tiff"));
        assert_eq!(detect_format("report.DOCX").map(|def| def.id), Some("docx"));
    }

    #[test]
    fn detect_unknown_extension_and_no_extension() {
        assert!(detect_format("archive.zip").is_none());
        assert!(detect_format("README").is_none());
        assert!(detect_format("").is_none());
        assert!(detect_format("/tmp/.env").is_none());
    }

    #[test]
    fn format_lookup_hits_and_misses() {
        assert_eq!(format_by_id("pdf").map(|def| def.display_name), Some("PDF"));
        assert_eq!(
            format_by_id("DOCX").map(|def| def.category),
            Some("document")
        );
        assert!(format_by_id("unknown").is_none());
        assert!(is_known_format("mp4"));
        assert!(!is_known_format("zip"));
    }

    #[test]
    fn writable_targets() {
        for id in ["pdf", "csv", "txt"] {
            assert!(
                format_by_id(id).map(|def| def.writable).unwrap_or(false),
                "{id} 应可作为转换目标"
            );
        }
        assert!(!format_by_id("docx").map(|def| def.writable).unwrap_or(true));
        assert!(!format_by_id("heic").map(|def| def.writable).unwrap_or(true));
    }
}
