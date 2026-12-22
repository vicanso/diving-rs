//! Pure domain derivations, async service bridge, and reactive application state.

pub mod launch;
pub mod model;
pub mod service;
pub mod shell_fmt;
pub mod state;
pub mod treemap;
#[cfg(not(target_arch = "wasm32"))]
pub mod updater;

pub use launch::{
    LaunchTarget, format_launch_url, parse_launch_target, resolve_api_base, resolve_mcp_endpoint,
};
pub use model::{
    AppRoute, ArchiveEntryPreview, ArchivePreviewMeta, DiffFileTab, FileKind, FilePreviewContent,
    FileProvenanceHit, FileTreeFilter, FileTreeRow, ImagePreviewMeta, ImageSourceKind, IndexedTree,
    IndexedTreeNode, InspectorTab, LARGE_LAYER_BYTES, LayerFileCounts, LayerFilterMode,
    LayerSortOrder, LocalImageSort, LocalImageSortField, MediaPreviewMeta, PreviewField,
    RecentImageEntry, SharedRef, SortDirection, StructuredPreviewMeta, StructuredSection,
    TreemapViewMode, WhatIfProjection, build_indexed_tree, classify_file_kind,
    classify_layer_opcode, compute_what_if_projection, count_layer_file_ops,
    default_selected_layer, extract_registry_host_from_image, findings_total_count,
    flatten_file_tree, flatten_indexed_tree, format_bytes, format_command_lines,
    format_runtime_compat, image_source_kind, is_registry_auth_or_tls_error, layer_matches_filter,
    next_local_image_sort, relocalize_image_diff, remove_recent, search_file_provenance,
    sort_local_images, symlink_preview_content, upsert_recent, visible_layer_indices,
};
#[cfg(not(target_arch = "wasm32"))]
pub use model::{classify_file_entry, classify_file_preview};
pub use service::{
    AnalyzeMessage, AnalyzeTaskHandle, BackendCapabilities, DiffMessage, DiffRunResult,
    DivingService, ServerInfo, ServerMcpStatus, ServiceError,
};
pub use shell_fmt::{ParsedLayerCommand, format_dockerfile, parse_layer_command};
pub use state::{
    AppState, DiffErrorState, MobileInspectorPane, PreviewTarget, RegistryDraftRule,
    RegistryHeaderDraft, RegistryRetryTarget, TreemapHoverInfo, UpdatePhase,
    has_pending_update_indicator,
};
pub use treemap::{
    FsNode, TreemapChildTile, TreemapRect, TreemapTile, build_final_tree, dominant_layer,
    find_fs_node, find_fs_node_with_prefix, join_child_path, layer_bytes, layout_treemap_tiles,
    layout_treemap_tiles_at, slot_for_layer, squarify, top_three_layers,
};
