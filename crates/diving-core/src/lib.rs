//! Pure Rust core library for analyzing Docker / OCI container image layers.
//!
//! Create an [`Analyzer`] via [`Analyzer::builder()`] to inspect images from
//! registries, local `file://` archives/layouts, or `docker://` / `podman://` / `container://`
//! clients with isolated disk caches and configurable security policies.

mod analyzer;
mod error;
mod gate;
mod image;
mod preview;
mod sensitive;
mod store;
pub mod trace;

#[doc(hidden)]
pub use tracing as __tracing;

pub use analyzer::{AnalyzeOptions, Analyzer, AnalyzerBuilder, PreviewOptions};
pub use diving_model::{
    build_recommendations, contains_ignore_case, detect_code_language, diff_images,
    diff_images_with_options, fill, final_filesystem, format_archive_text, format_media_text,
    format_structured_text, gate_violations, host_arch, is_image_in_use_error, is_local_registry,
    normalize_registry_host_pattern, parse_image_info, preview_read_limit, registry_host,
    registry_host_matches, to_diff_markdown, to_markdown, to_summary_markdown, tr, AnalyzeReport,
    ArchiveEntryPreview, ArchivePreviewMeta, BaseLayerMode, BaseLayerSkipReason,
    BigModifiedFileInfo, ChangeSet, ConfigDiff, DiffLayer, DiffOptions, DiffSide, DirChange,
    DockerAnalyzeResult, DockerAnalyzeSummary, DuplicateGroup, DuplicatePath, FileChange,
    FilePreviewKind, FilePreviewResponse, FileTreeItem, FinalFile, ImageDiff, ImageFileInfo,
    ImageFileSummary, ImageFileWastedSummary, ImageInfo, ImageLayer, ImagePreview,
    ImagePreviewMeta, InspectedPreview, KeyValueDiff, Lang, LocalContainerImage, LocalRuntime,
    MediaPreviewMeta, Op, ParityStatus, ParitySummary, PreviewField, ProgressCallback,
    ProgressEvent, Recommendation, RegistryRule, RuntimeCompat, RuntimeDiff, ScalarChange,
    SensitiveFileInfo, StructuredPreviewMeta, StructuredSection, UnixMode, UnstrippedBinary,
    WasteChange, CATEGORY_NECESSITY, CATEGORY_SECURITY, CATEGORY_SIZE, DIFF_CONTENT_HASH_MAX_BYTES,
    DIFF_MAX_DIRS, DIFF_MAX_FILES, PREVIEW_ARCHIVE_MAX_ENTRIES, PREVIEW_RICH_LIMIT,
    PREVIEW_TEXT_LIMIT, REGISTRY_DOCKER_HUB, REGISTRY_LOCAL_CONTAINER, REGISTRY_LOCAL_DOCKER,
    REGISTRY_LOCAL_FILE, REGISTRY_LOCAL_PODMAN, SEVERITY_HIGH, SEVERITY_INFO, SEVERITY_LOW,
    SEVERITY_MEDIUM,
};
pub use error::{Error, Result};
pub use gate::{
    evaluate_diff_gate, evaluate_gate, gate_verdict_md, GateConfig, GateFailure, SeverityThreshold,
};
pub use image::{
    is_local_runtime_installed, is_private_or_loopback_host, list_local_images,
    ordered_local_runtimes, parse_local_images_output, remove_local_image,
    resolve_explicit as resolve_explicit_credentials, RegistryCredentials,
};
pub use preview::{encode_data_uri, inspect_file_preview};
pub use sensitive::{SensitivePatterns, SensitiveRule};
pub use store::{
    is_safe_blob_id, sha256_hex, tmp_sibling_path, CacheConfig, CacheMode, CleanupStats,
};
