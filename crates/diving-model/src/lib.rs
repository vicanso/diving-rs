//! Pure, `wasm32`-compatible container image analysis models and derivations.

mod diff;
pub mod heuristics;
mod i18n;
mod image_ref;
mod markdown;
mod oci;
mod preview;
mod progress;
mod recommend;

pub use diff::{
    diff_images, diff_images_with_batch_opener, diff_images_with_opener, diff_images_with_options,
    to_diff_markdown, BaseLayerMode, BaseLayerSkipReason, ChangeSet, ConfigDiff, DiffLayer,
    DiffOptions, DiffSide, DirChange, FileChange, ImageDiff, KeyValueDiff, ParityStatus,
    ParitySummary, RuntimeDiff, ScalarChange, DIFF_CONTENT_HASH_MAX_BYTES, DIFF_MAX_DIRS,
    DIFF_MAX_FILES,
};
pub use heuristics::{contains_ignore_case, is_image_in_use_error};
pub use i18n::{fill, tr, Lang};
pub use image_ref::{
    host_arch, is_local_registry, match_host_specificity, normalize_arch,
    normalize_registry_host_pattern, parse_image_info, platform_matches, platform_name,
    registry_host, registry_host_matches, repository_path, ImageInfo, RegistryRule,
    REGISTRY_DOCKER_HUB, REGISTRY_LOCAL_CONTAINER, REGISTRY_LOCAL_DOCKER, REGISTRY_LOCAL_FILE,
    REGISTRY_LOCAL_PODMAN,
};
pub use markdown::{clip, icon, to_markdown, to_summary_markdown};
pub use oci::{
    final_filesystem, parse_created_timestamp, parse_human_size_bytes, AnalyzeReport,
    AnalyzeReportWithoutTrees, BigModifiedFileInfo, DockerAnalyzeResult, DockerAnalyzeSummary,
    DuplicateGroup, DuplicatePath, FileTreeItem, FinalFile, ImageFileInfo, ImageFileSummary,
    ImageFileWastedSummary, ImageLayer, ImagePreview, LocalContainerImage, LocalRuntime, Op,
    RuntimeCompat, SensitiveFileInfo, UnixMode, UnstrippedBinary, WasteChange,
};
pub use preview::{
    detect_code_language, format_archive_text, format_media_text, format_structured_text,
    preview_read_limit, ArchiveEntryPreview, ArchivePreviewMeta, FilePreviewKind,
    FilePreviewResponse, ImagePreviewMeta, InspectedPreview, MediaPreviewMeta, PreviewField,
    StructuredPreviewMeta, StructuredSection, PREVIEW_ARCHIVE_MAX_ENTRIES,
    PREVIEW_ARCHIVE_SCAN_BYTES, PREVIEW_DECOMPRESSED_TEXT_LIMIT, PREVIEW_RICH_LIMIT,
    PREVIEW_TEXT_LIMIT,
};
pub use progress::{emit_progress, ProgressCallback, ProgressEvent};
pub use recommend::{
    build_recommendations, gate_violations, severity_at_least, Recommendation, CATEGORY_NECESSITY,
    CATEGORY_SECURITY, CATEGORY_SIZE, SEVERITY_HIGH, SEVERITY_INFO, SEVERITY_LOW, SEVERITY_MEDIUM,
};
