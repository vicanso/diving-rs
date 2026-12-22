//! Pure preview DTOs, constants, and text formatters shared across targets.

use bytesize::ByteSize;
use serde::{Deserialize, Serialize};

/// Maximum bytes read for plain-text and source files during inline preview.
pub const PREVIEW_TEXT_LIMIT: u64 = 256 * 1024;
/// Maximum bytes read for rich binary, image, media, and archive inspection.
pub const PREVIEW_RICH_LIMIT: u64 = 16 * 1024 * 1024;
/// Maximum bytes decompressed when previewing `.gz` / `.zst` single files.
pub const PREVIEW_DECOMPRESSED_TEXT_LIMIT: usize = 256 * 1024;
/// Maximum archive entries returned by inline TAR/ZIP inspection.
pub const PREVIEW_ARCHIVE_MAX_ENTRIES: usize = 500;
/// Maximum compressed/tar stream bytes scanned during nested archive listing.
pub const PREVIEW_ARCHIVE_SCAN_BYTES: u64 = 64 * 1024 * 1024;

/// Visual metadata extracted from an image header or SVG root element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePreviewMeta {
    pub format: String,
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Metadata describing an audio or video container detected by magic header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPreviewMeta {
    pub media_type: String,
    pub format: String,
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One entry inside a nested archive file (`.tar`, `.tar.gz`, `.zip`, `.jar`, `.apk`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntryPreview {
    pub path: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressed_size: Option<u64>,
    pub mode: String,
    pub is_dir: bool,
}

/// Archive directory listing built without writing extracted files to disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePreviewMeta {
    pub format: String,
    pub total_entries: usize,
    pub total_uncompressed_size: u64,
    pub truncated_entries: bool,
    pub entries: Vec<ArchiveEntryPreview>,
}

/// Key/value metadata row inside a structured binary inspection card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewField {
    pub label: String,
    pub value: String,
}

/// Named list section inside a structured binary inspection card (e.g. `NEEDED` libraries).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredSection {
    pub title: String,
    pub items: Vec<String>,
}

/// Structured summary of an ELF, Wasm, SQLite, Java class, Mach-O, font, or PDF file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredPreviewMeta {
    pub format: String,
    pub summary: String,
    pub fields: Vec<PreviewField>,
    pub sections: Vec<StructuredSection>,
}

/// Outcome of classifying raw file bytes from a container layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectedPreview {
    Empty,
    Image {
        meta: ImagePreviewMeta,
        truncated: bool,
    },
    Svg {
        meta: ImagePreviewMeta,
        source: String,
        formatted_source: Option<String>,
        truncated: bool,
    },
    Media {
        meta: MediaPreviewMeta,
        truncated: bool,
    },
    Archive {
        meta: ArchivePreviewMeta,
    },
    Structured {
        meta: StructuredPreviewMeta,
    },
    Text {
        text: String,
        formatted_text: Option<String>,
        language: Option<&'static str>,
        compression: Option<&'static str>,
        shown_bytes: u64,
        total_size: u64,
        truncated: bool,
    },
    Binary {
        shown_bytes: u64,
        total_size: u64,
        truncated: bool,
    },
}

/// Content discriminator for `/api/file-preview` JSON responses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FilePreviewKind {
    #[default]
    Empty,
    Text,
    Image,
    Svg,
    Media,
    Archive,
    Structured,
    Binary,
}

/// JSON payload returned by `GET /api/file-preview`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreviewResponse {
    pub size: u64,
    pub binary: bool,
    /// Whether `content` (or inspected prefix) covers less than the whole file.
    pub truncated: bool,
    /// The text / SVG markup, or a hex dump of the first bytes of a binary file.
    pub content: String,
    pub kind: FilePreviewKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formatted_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImagePreviewMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaPreviewMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<ArchivePreviewMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<StructuredPreviewMeta>,
}

/// Chooses the byte budget for reading a file prior to preview classification.
pub fn preview_read_limit(file_path: &str) -> u64 {
    let base = file_path.rsplit('/').next().unwrap_or(file_path);
    let lower = base.to_ascii_lowercase();
    let trimmed = lower.strip_prefix('.').unwrap_or(&lower);
    let ext = trimmed.rsplit_once('.').map(|(_, ext)| ext);

    if matches!(ext, Some("gz" | "zst" | "svg" | "svgz")) {
        return PREVIEW_RICH_LIMIT;
    }

    if detect_code_language(file_path).is_some()
        || matches!(
            ext,
            Some(
                "txt"
                    | "log"
                    | "out"
                    | "csv"
                    | "tsv"
                    | "rst"
                    | "adoc"
                    | "asciidoc"
                    | "mdx"
                    | "tex"
                    | "pem"
                    | "pub"
                    | "asc"
                    | "csr"
                    | "man"
                    | "lic"
            )
        )
        || matches!(
            lower.as_str(),
            "license"
                | "licence"
                | "copying"
                | "notice"
                | "readme"
                | "changelog"
                | "changes"
                | "authors"
                | "contributors"
                | "3rdpartylicenses.txt"
                | ".gitignore"
                | ".gitattributes"
                | ".gitmodules"
                | ".dockerignore"
                | ".editorconfig"
                | ".npmrc"
                | ".yarnrc"
                | ".nvmrc"
                | ".browserslistrc"
        )
    {
        return PREVIEW_TEXT_LIMIT;
    }

    PREVIEW_RICH_LIMIT
}

/// Maps filenames and extensions to syntax highlighter language identifiers.
pub fn detect_code_language(path: &str) -> Option<&'static str> {
    let basename = path.rsplit('/').next().unwrap_or(path);
    let lower = basename.to_ascii_lowercase();
    if lower == "dockerfile"
        || lower == "containerfile"
        || lower.starts_with("dockerfile.")
        || lower.starts_with("containerfile.")
    {
        return Some("Dockerfile");
    }
    if lower == "makefile" || lower == "gnumakefile" {
        return Some("makefile");
    }
    if lower == "cmakelists.txt" {
        return Some("cmake");
    }
    if lower == "cargo.lock" {
        return Some("toml");
    }
    if matches!(
        lower.as_str(),
        ".bashrc"
            | ".bash_profile"
            | ".bash_logout"
            | ".profile"
            | ".zshrc"
            | ".zprofile"
            | ".ashrc"
            | "entrypoint"
    ) {
        return Some("bash");
    }
    if matches!(lower.as_str(), ".prettierrc" | ".eslintrc" | ".babelrc") {
        return Some("json");
    }
    if lower == ".env" || lower.starts_with(".env.") {
        return Some("ini");
    }

    let trimmed = lower.strip_prefix('.').unwrap_or(&lower);
    let ext = trimmed.rsplit_once('.')?.1;
    match ext {
        "rs" => Some("rust"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("tsx"),
        "js" | "mjs" | "cjs" => Some("javascript"),
        "jsx" => Some("jsx"),
        "json" | "jsonc" | "webmanifest" | "map" => Some("json"),
        "yml" | "yaml" => Some("yaml"),
        "toml" => Some("toml"),
        "sh" | "bash" | "zsh" | "ash" | "dash" | "ksh" => Some("bash"),
        "ps1" | "psm1" => Some("powershell"),
        "py" | "pyi" => Some("python"),
        "go" => Some("go"),
        "md" | "markdown" | "mdx" => Some("markdown"),
        "xml" | "svg" | "xhtml" | "plist" => Some("xml"),
        "html" | "htm" | "vue" | "svelte" | "astro" => Some("html"),
        "css" | "scss" | "sass" | "less" => Some("css"),
        "sql" => Some("sql"),
        "conf" | "ini" | "env" | "cfg" | "cnf" | "properties" | "service" | "socket" | "timer" => {
            Some("ini")
        }
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => Some("cpp"),
        "java" | "gradle" => Some("java"),
        "kt" | "kts" => Some("kotlin"),
        "cs" => Some("csharp"),
        "rb" | "erb" => Some("ruby"),
        "php" => Some("php"),
        "swift" => Some("swift"),
        "lua" => Some("lua"),
        "pl" | "pm" => Some("perl"),
        "r" => Some("r"),
        "proto" => Some("protobuf"),
        "graphql" | "gql" => Some("graphql"),
        "tf" | "tfvars" | "hcl" => Some("hcl"),
        "cmake" => Some("cmake"),
        "nix" => Some("nix"),
        _ => None,
    }
}

/// Formats a [`StructuredPreviewMeta`] report into plain copyable text.
pub fn format_structured_text(meta: &StructuredPreviewMeta) -> String {
    let mut out = format!("{} — {}\n", meta.format, meta.summary);
    if !meta.fields.is_empty() {
        out.push('\n');
        for field in &meta.fields {
            out.push_str(&format!("{:<18} {}\n", field.label, field.value));
        }
    }
    for section in &meta.sections {
        if section.items.is_empty() {
            continue;
        }
        out.push_str(&format!("\n[{}]\n", section.title));
        for item in &section.items {
            out.push_str(&format!("  {item}\n"));
        }
    }
    out
}

/// Formats an [`ArchivePreviewMeta`] listing into plain copyable text.
pub fn format_archive_text(meta: &ArchivePreviewMeta) -> String {
    let mut out = format!(
        "{} ({} entries, {} uncompressed)\n\n",
        meta.format,
        meta.total_entries,
        ByteSize(meta.total_uncompressed_size)
    );
    for entry in &meta.entries {
        out.push_str(&format!(
            "{} {:>10}  {}\n",
            entry.mode,
            ByteSize(entry.size),
            entry.path
        ));
    }
    if meta.truncated_entries {
        out.push_str(&format!(
            "\n... showing first {} of {} entries\n",
            meta.entries.len(),
            meta.total_entries
        ));
    }
    out
}

/// Formats a [`MediaPreviewMeta`] header summary into plain copyable text.
pub fn format_media_text(meta: &MediaPreviewMeta, total_size: u64) -> String {
    let mut out = format!(
        "{} ({}) — {}\n",
        meta.format,
        meta.mime,
        ByteSize(total_size)
    );
    if let Some(detail) = &meta.detail {
        out.push_str(&format!("Details: {detail}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_str, to_string};

    #[test]
    fn file_preview_response_roundtrips_json() {
        let resp = FilePreviewResponse {
            size: 42,
            binary: false,
            truncated: false,
            content: "hello".into(),
            kind: FilePreviewKind::Text,
            language: Some("rust".into()),
            compression: None,
            formatted_content: None,
            image: None,
            data_uri: None,
            media: None,
            archive: None,
            structured: None,
        };
        let encoded = to_string(&resp).unwrap();
        let decoded: FilePreviewResponse = from_str(&encoded).unwrap();
        assert_eq!(decoded, resp);
    }
}
