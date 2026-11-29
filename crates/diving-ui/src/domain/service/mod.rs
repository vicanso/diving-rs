//! Unified analysis service facade backed by local `diving-core` (Desktop) or HTTP `fetch` (Web).

#[cfg(not(target_arch = "wasm32"))]
mod local;
mod web;

use std::cell::Cell;
use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use diving_model::{
    DiffOptions, DockerAnalyzeResult, ImageDiff, ImagePreview, Lang, ProgressEvent,
};
#[cfg(not(target_arch = "wasm32"))]
use diving_model::{LocalContainerImage, LocalRuntime, RegistryRule};
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::oneshot;
#[cfg(not(target_arch = "wasm32"))]
use tokio::task::AbortHandle;

#[cfg(not(target_arch = "wasm32"))]
use diving_core::{Analyzer, CleanupStats};

use crate::domain::model::{FilePreviewContent, ImageSourceKind, image_source_kind};
use crate::domain::treemap::FsNode;

/// Feature flags describing which runtime capabilities the active backend supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendCapabilities {
    pub local_runtimes: bool,
    pub local_file_picker: bool,
    pub native_save_dialog: bool,
    pub registry_settings: bool,
    pub self_updater: bool,
    pub cache_cleanup: bool,
    pub web_api_token: bool,
    pub web_mcp_guide: bool,
    pub url_routing: bool,
}

impl BackendCapabilities {
    /// Capabilities available in the standalone native desktop application.
    pub const fn desktop() -> Self {
        Self {
            local_runtimes: true,
            local_file_picker: true,
            native_save_dialog: true,
            registry_settings: true,
            self_updater: true,
            cache_cleanup: true,
            web_api_token: false,
            web_mcp_guide: false,
            url_routing: false,
        }
    }

    /// Capabilities available when running in the browser against `diving-web`.
    pub const fn web() -> Self {
        Self {
            local_runtimes: false,
            local_file_picker: false,
            native_save_dialog: false,
            registry_settings: false,
            self_updater: false,
            cache_cleanup: false,
            web_api_token: true,
            web_mcp_guide: true,
            url_routing: true,
        }
    }

    /// Capabilities available when running inside the embedded terminal TUI (`nsh-platform-tui`).
    #[cfg(not(target_arch = "wasm32"))]
    pub const fn tui() -> Self {
        Self {
            local_runtimes: true,
            local_file_picker: false,
            native_save_dialog: false,
            registry_settings: false,
            self_updater: false,
            cache_cleanup: true,
            web_api_token: false,
            web_mcp_guide: false,
            url_routing: false,
        }
    }
}

/// MCP server advertisement status returned by `GET /api/latest-images`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerMcpStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub token_required: bool,
}

/// Server metadata and recent images returned by `GET /api/latest-images`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mcp: ServerMcpStatus,
}

/// Backend request error distinguishing missing/invalid Web API auth from general failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    Unauthorized(String),
    Message(String),
}

impl ServiceError {
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Unauthorized(_))
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Unauthorized(msg) | Self::Message(msg) => msg,
        }
    }

    pub fn into_message(self) -> String {
        match self {
            Self::Unauthorized(msg) | Self::Message(msg) => msg,
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// Progress, preview, completion, auth challenge, or failure event emitted by analysis.
#[derive(Debug, Clone)]
pub enum AnalyzeMessage {
    Progress(ProgressEvent),
    Preview(ImagePreview),
    Finished(Arc<DockerAnalyzeResult>),
    Unauthorized(String),
    Failed(String),
}

/// Outcome returned when running base/target comparison for `Image Diff`.
#[derive(Debug, Clone)]
pub enum DiffRunResult {
    Ready {
        diff: Arc<ImageDiff>,
        base: Option<Arc<DockerAnalyzeResult>>,
        target: Option<Arc<DockerAnalyzeResult>>,
    },
    BaseFailed(String),
    TargetFailed(String),
    BothFailed {
        base: String,
        target: String,
    },
    Unauthorized(String),
}

/// Progress or completion event emitted by diff execution.
#[derive(Debug, Clone)]
pub enum DiffMessage {
    BaseProgress(ProgressEvent),
    TargetProgress(ProgressEvent),
    Finished(DiffRunResult),
}

/// Cancellation handle owning background Tokio tasks and/or UI async tasks/timers.
pub struct AnalyzeTaskHandle {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) tokio_tasks: Vec<AbortHandle>,
    pub(super) ui_tasks: Vec<Spawned<()>>,
    pub(super) cancelled: Option<Rc<Cell<bool>>>,
}

impl AnalyzeTaskHandle {
    pub fn abort(self) {
        if let Some(flag) = self.cancelled {
            flag.set(true);
        }
        #[cfg(not(target_arch = "wasm32"))]
        for handle in self.tokio_tasks {
            handle.abort();
        }
        for task in self.ui_tasks {
            task.cancel();
        }
    }
}

#[derive(Clone)]
enum BackendKind {
    #[cfg(not(target_arch = "wasm32"))]
    Local(local::LocalBackend),
    Web(web::WebBackend),
}

/// Thread-safe / UI-safe handle dispatching operations to the active native or Web backend.
#[derive(Clone)]
pub struct DivingService {
    backend: BackendKind,
    #[cfg(not(target_arch = "wasm32"))]
    is_tui: bool,
}

impl Default for DivingService {
    fn default() -> Self {
        Self::new()
    }
}

impl DivingService {
    /// Creates the default service for the current target (`Local` on Desktop, `Web` on WebAssembly).
    pub fn new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                backend: BackendKind::Local(local::LocalBackend::new()),
                is_tui: false,
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::web()
        }
    }

    /// Creates a Web backend service resolving the `/api/` base dynamically from [`app_url`].
    pub fn web() -> Self {
        Self {
            backend: BackendKind::Web(web::WebBackend::new(None)),
            #[cfg(not(target_arch = "wasm32"))]
            is_tui: false,
        }
    }

    /// Creates a Web backend service targeting an explicit page/origin URL (useful in headless tests).
    pub fn web_with_origin(origin_or_page_url: impl Into<String>) -> Self {
        Self {
            backend: BackendKind::Web(web::WebBackend::new(Some(origin_or_page_url.into()))),
            #[cfg(not(target_arch = "wasm32"))]
            is_tui: false,
        }
    }

    /// Creates an isolated native service backed by a custom `Analyzer` (used in tests).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_analyzer(analyzer: Analyzer) -> Self {
        Self {
            backend: BackendKind::Local(local::LocalBackend::with_analyzer(analyzer)),
            is_tui: false,
        }
    }

    /// Creates an isolated native service with a custom `TempDir` config directory.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_analyzer_and_config_dir(analyzer: Analyzer, config_dir: PathBuf) -> Self {
        Self {
            backend: BackendKind::Local(local::LocalBackend::with_analyzer_and_config_dir(
                analyzer, config_dir,
            )),
            is_tui: false,
        }
    }

    /// Creates a terminal TUI service backed by a custom `Analyzer` and optional config directory.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn tui_with_analyzer(analyzer: Analyzer, config_dir: Option<PathBuf>) -> Self {
        let backend = match config_dir {
            Some(dir) => local::LocalBackend::with_analyzer_and_config_dir(analyzer, dir),
            None => local::LocalBackend::with_analyzer(analyzer),
        };
        Self {
            backend: BackendKind::Local(backend),
            is_tui: true,
        }
    }

    /// Creates a terminal TUI service backed by a custom `Analyzer` and config directory.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn tui_with_analyzer_and_config_dir(analyzer: Analyzer, config_dir: PathBuf) -> Self {
        Self::tui_with_analyzer(analyzer, Some(config_dir))
    }

    /// Installs a test callback replacing real CLI execution in [`Self::remove_local`].
    #[cfg(all(not(target_arch = "wasm32"), test))]
    pub fn with_local_remove_hook<F>(self, hook: F) -> Self
    where
        F: Fn(LocalRuntime, &str, &str, bool) -> Result<(), String> + Send + Sync + 'static,
    {
        match self.backend {
            BackendKind::Local(local) => Self {
                backend: BackendKind::Local(local.with_local_remove_hook(hook)),
                is_tui: self.is_tui,
            },
            BackendKind::Web(_) => {
                panic!("with_local_remove_hook is only valid on LocalBackend")
            }
        }
    }

    /// Returns capability flags for the active backend.
    pub fn capabilities(&self) -> BackendCapabilities {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) if self.is_tui => BackendCapabilities::tui(),
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => BackendCapabilities::desktop(),
            BackendKind::Web(_) => BackendCapabilities::web(),
        }
    }

    /// Returns `true` when backed by HTTP `fetch` against `diving-web`.
    pub fn is_web(&self) -> bool {
        matches!(self.backend, BackendKind::Web(_))
    }

    /// Returns any non-fatal warning captured while loading `~/.diving/config.yml`.
    pub fn config_warning(&self) -> Option<String> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(local) => local.config_warning(),
            BackendKind::Web(_) => None,
        }
    }

    /// Updates the optional Bearer API token used by Web backend requests.
    pub fn set_api_token(&self, token: Option<String>) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => {
                let _ = token;
            }
            BackendKind::Web(web) => web.set_api_token(token),
        }
    }

    /// Returns the currently configured Web Bearer API token, if any.
    pub fn api_token(&self) -> Option<String> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => None,
            BackendKind::Web(web) => web.api_token(),
        }
    }

    /// Fetches `/api/latest-images` server info (version, recent images, MCP status) on Web.
    pub fn fetch_server_info(
        &self,
        owner: Owner,
        on_done: impl FnOnce(Result<ServerInfo, ServiceError>) + 'static,
    ) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => {
                let _ = (owner, on_done);
            }
            BackendKind::Web(web) => web.fetch_server_info(owner, on_done),
        }
    }

    /// Starts analyzing `image` and invokes `on_msg` on `owner`'s engine thread.
    pub fn start_analyze(
        &self,
        owner: Owner,
        image: String,
        arch: Option<String>,
        lang: Lang,
        verify_dup: bool,
        on_msg: impl FnMut(AnalyzeMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        self.start_analyze_with_options(owner, image, arch, lang, verify_dup, false, true, on_msg)
    }

    /// Starts analyzing `image` with explicit memory-cache bypass and offline fallback controls.
    #[allow(clippy::too_many_arguments)]
    pub fn start_analyze_with_options(
        &self,
        owner: Owner,
        image: String,
        arch: Option<String>,
        lang: Lang,
        verify_dup: bool,
        skip_memory_cache: bool,
        fallback_to_last_known: bool,
        on_msg: impl FnMut(AnalyzeMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(local) => local.start_analyze_with_options(
                owner,
                image,
                arch,
                lang,
                verify_dup,
                skip_memory_cache,
                fallback_to_last_known,
                on_msg,
            ),
            BackendKind::Web(web) => web.start_analyze_with_options(
                owner,
                image,
                arch,
                lang,
                verify_dup,
                skip_memory_cache,
                fallback_to_last_known,
                on_msg,
            ),
        }
    }

    /// Compares `base_image` and `target_image` and streams progress + outcome to `on_msg`.
    #[allow(clippy::too_many_arguments)]
    pub fn start_diff(
        &self,
        owner: Owner,
        base_image: String,
        base_arch: Option<String>,
        target_image: String,
        target_arch: Option<String>,
        diff_opts: DiffOptions,
        lang: Lang,
        skip_memory_cache: bool,
        on_msg: impl FnMut(DiffMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(local) => local.start_diff(
                owner,
                base_image,
                base_arch,
                target_image,
                target_arch,
                diff_opts,
                lang,
                skip_memory_cache,
                on_msg,
            ),
            BackendKind::Web(web) => web.start_diff(
                owner,
                base_image,
                base_arch,
                target_image,
                target_arch,
                diff_opts,
                lang,
                skip_memory_cache,
                on_msg,
            ),
        }
    }

    /// Recomputes `ImageDiff` (from cached results locally, or `/api/diff` on Web).
    #[allow(clippy::too_many_arguments)]
    pub fn recompute_diff(
        &self,
        owner: Owner,
        base_image: String,
        base_arch: Option<String>,
        target_image: String,
        target_arch: Option<String>,
        base: Option<Arc<DockerAnalyzeResult>>,
        target: Option<Arc<DockerAnalyzeResult>>,
        diff_opts: DiffOptions,
        lang: Lang,
        on_done: impl FnOnce(Result<Arc<ImageDiff>, ServiceError>) + 'static,
    ) -> AnalyzeTaskHandle {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(local) => local.recompute_diff(
                owner,
                base_image,
                base_arch,
                target_image,
                target_arch,
                base,
                target,
                diff_opts,
                on_done,
            ),
            BackendKind::Web(web) => {
                let _ = (&base, &target);
                web.recompute_diff(
                    owner,
                    base_image,
                    base_arch,
                    target_image,
                    target_arch,
                    diff_opts,
                    lang,
                    on_done,
                )
            }
        }
    }

    /// Loads rich preview content for a single file inside an analyzed layer.
    pub fn load_file_preview(
        &self,
        owner: Owner,
        image_ref: String,
        layer_digest: String,
        media_type: String,
        file_path: String,
        on_done: impl FnOnce(Result<FilePreviewContent, ServiceError>) + 'static,
    ) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(local) => local.load_file_preview(
                owner,
                image_ref,
                layer_digest,
                media_type,
                file_path,
                on_done,
            ),
            BackendKind::Web(web) => web.load_file_preview(
                owner,
                image_ref,
                layer_digest,
                media_type,
                file_path,
                on_done,
            ),
        }
    }

    /// Computes the merged final filesystem tree for the Treemap tab.
    pub fn build_final_tree_async(
        &self,
        owner: Owner,
        res: Arc<DockerAnalyzeResult>,
        on_done: impl FnOnce(Arc<FsNode>) + 'static,
    ) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(local) => local.build_final_tree_async(owner, res, on_done),
            BackendKind::Web(web) => web.build_final_tree_async(owner, res, on_done),
        }
    }

    /// Builds a direct `/api/file?...` download URL when running on the Web backend.
    pub fn build_file_download_url(
        &self,
        image_ref: &str,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
    ) -> Option<String> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => None,
            BackendKind::Web(web) => {
                web.build_file_download_url(image_ref, layer_digest, media_type, file_path)
            }
        }
    }

    /// Asynchronously resolves `/api/file?...` against the page URL on Web backends.
    pub fn resolve_file_download_url(
        &self,
        owner: Owner,
        image_ref: String,
        layer_digest: String,
        media_type: String,
        file_path: String,
        on_done: impl FnOnce(Result<String, ServiceError>) + 'static,
    ) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => {
                let _ = (owner, image_ref, layer_digest, media_type, file_path);
                on_done(Err(ServiceError::Message(
                    "Web file download URL is only available on Web".to_owned(),
                )));
            }
            BackendKind::Web(web) => web.resolve_file_download_url(
                owner,
                image_ref,
                layer_digest,
                media_type,
                file_path,
                on_done,
            ),
        }
    }

    /// Resolves `(endpoint_url, host_authority)` for the Web MCP endpoint.
    pub fn resolve_mcp_endpoint(
        &self,
        owner: Owner,
        on_done: impl FnOnce(Option<(String, String)>) + 'static,
    ) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => {
                let _ = owner;
                on_done(None);
            }
            BackendKind::Web(web) => web.resolve_mcp_endpoint(owner, on_done),
        }
    }

    /// Sends an advisory JSON-RPC `ping` to `/mcp` to detect `403` Host-allowlist rejection.
    pub fn probe_mcp_host(
        &self,
        owner: Owner,
        endpoint: String,
        on_done: impl FnOnce(bool) + 'static,
    ) {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            BackendKind::Local(_) => {
                let _ = (owner, endpoint);
                on_done(false);
            }
            BackendKind::Web(web) => web.probe_mcp_host(owner, endpoint, on_done),
        }
    }

    /// Loads raw `(config.yml, registries.yml)` rules without expanding `${ENV_VAR}` placeholders.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_registry_sources(&self) -> Result<(Vec<RegistryRule>, Vec<RegistryRule>), String> {
        match &self.backend {
            BackendKind::Local(local) => local.load_registry_sources(),
            BackendKind::Web(_) => Err("registry config is only available on Desktop".to_owned()),
        }
    }

    /// Saves user registry rules to `<config_dir>/registries.yml` and hot-reloads the `Analyzer`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_user_registry_rules(&self, rules: &[RegistryRule]) -> Result<(), String> {
        match &self.backend {
            BackendKind::Local(local) => local.save_user_registry_rules(rules),
            BackendKind::Web(_) => Err("registry config is only available on Desktop".to_owned()),
        }
    }

    /// Rebuilds the active `Analyzer` from disk config (`config.yml` + `registries.yml`) in place.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn reload_config(&self) -> Result<(), String> {
        match &self.backend {
            BackendKind::Local(local) => local.reload_config(),
            BackendKind::Web(_) => Err("registry config is only available on Desktop".to_owned()),
        }
    }

    /// Exports an entire file (up to 100 MiB) from a cached layer blob or local archive to `dest`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_layer_file(
        &self,
        image_ref: String,
        layer_digest: String,
        media_type: String,
        file_path: String,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<u64, String>> {
        match &self.backend {
            BackendKind::Local(local) => {
                local.export_layer_file(image_ref, layer_digest, media_type, file_path, dest)
            }
            BackendKind::Web(_) => ready_oneshot(Err(
                "native file export is only available on Desktop".to_owned(),
            )),
        }
    }

    /// Renders and writes a Markdown analysis report off the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_markdown_report(
        &self,
        res: Arc<DockerAnalyzeResult>,
        lang: Lang,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<(), String>> {
        match &self.backend {
            BackendKind::Local(local) => local.export_markdown_report(res, lang, dest),
            BackendKind::Web(_) => ready_oneshot(Err(
                "native report export is only available on Desktop".to_owned(),
            )),
        }
    }

    /// Serializes and writes an `AnalyzeReport` JSON document off the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_json_report(
        &self,
        res: Arc<DockerAnalyzeResult>,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<(), String>> {
        match &self.backend {
            BackendKind::Local(local) => local.export_json_report(res, dest),
            BackendKind::Web(_) => ready_oneshot(Err(
                "native JSON export is only available on Desktop".to_owned(),
            )),
        }
    }

    /// Renders and writes a Markdown diff report off the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_diff_markdown(
        &self,
        diff: Arc<ImageDiff>,
        lang: Lang,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<(), String>> {
        match &self.backend {
            BackendKind::Local(local) => local.export_diff_markdown(diff, lang, dest),
            BackendKind::Web(_) => ready_oneshot(Err(
                "native diff export is only available on Desktop".to_owned(),
            )),
        }
    }

    /// Writes a text document (such as reconstructed Dockerfile) off the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_text_file(
        &self,
        dest: PathBuf,
        body: String,
    ) -> oneshot::Receiver<Result<(), String>> {
        match &self.backend {
            BackendKind::Local(local) => local.write_text_file(dest, body),
            BackendKind::Web(_) => ready_oneshot(Err(
                "native file writing is only available on Desktop".to_owned(),
            )),
        }
    }

    /// Lists local images from Docker, Podman, or Apple Container CLI.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn list_local(
        &self,
        runtime: LocalRuntime,
    ) -> oneshot::Receiver<Result<Vec<LocalContainerImage>, String>> {
        match &self.backend {
            BackendKind::Local(local) => local.list_local(runtime),
            BackendKind::Web(_) => ready_oneshot(Err(
                "local container runtimes are only available on Desktop".to_owned(),
            )),
        }
    }

    /// Removes a single local image via the `docker`, `podman`, or `container` CLI.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn remove_local(
        &self,
        runtime: LocalRuntime,
        target: String,
        id: String,
        force: bool,
    ) -> oneshot::Receiver<Result<(), String>> {
        match &self.backend {
            BackendKind::Local(local) => local.remove_local(runtime, target, id, force),
            BackendKind::Web(_) => ready_oneshot(Err(
                "local container runtimes are only available on Desktop".to_owned(),
            )),
        }
    }

    /// Runs expired cache cleanup on layer blobs and saved analyses.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn cleanup_caches(&self) -> oneshot::Receiver<Result<CleanupStats, String>> {
        match &self.backend {
            BackendKind::Local(local) => local.cleanup_caches(),
            BackendKind::Web(_) => ready_oneshot(Err(
                "disk cache cleanup is only available on Desktop".to_owned(),
            )),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn ready_oneshot<T>(value: T) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    let _ = tx.send(value);
    rx
}

pub(crate) fn format_image_target(image: &str, arch: Option<&str>) -> String {
    let trimmed = image.trim();
    let kind = image_source_kind(trimmed);
    if matches!(
        kind,
        ImageSourceKind::LocalDocker | ImageSourceKind::LocalPodman
    ) {
        return trimmed.to_owned();
    }
    let Some(arch) = arch.map(str::trim).filter(|a| !a.is_empty()) else {
        return trimmed.to_owned();
    };
    if kind == ImageSourceKind::LocalFile {
        let path = trimmed
            .rsplit_once("?arch=")
            .map_or(trimmed, |(path, _)| path);
        return format!("{path}?arch={arch}");
    }
    let Some((base, query)) = trimmed.split_once('?') else {
        return format!("{trimmed}?arch={arch}");
    };
    let mut replaced = false;
    let mut params: Vec<String> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter_map(|pair| {
            if let Some((key, _)) = pair.split_once('=')
                && key.trim() == "arch"
            {
                if replaced {
                    None
                } else {
                    replaced = true;
                    Some(format!("arch={arch}"))
                }
            } else {
                Some(pair.to_owned())
            }
        })
        .collect();
    if !replaced {
        params.push(format!("arch={arch}"));
    }
    format!("{base}?{}", params.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_image_target_sets_replaces_and_preserves_query_params() {
        assert_eq!(format_image_target("redis:alpine", None), "redis:alpine");
        assert_eq!(
            format_image_target("redis:alpine", Some("   ")),
            "redis:alpine"
        );
        assert_eq!(
            format_image_target("redis:alpine", Some("arm64")),
            "redis:alpine?arch=arm64"
        );
        assert_eq!(
            format_image_target("redis:alpine?arch=amd64", Some("arm64")),
            "redis:alpine?arch=arm64"
        );
        assert_eq!(
            format_image_target("redis:alpine?arch=amd64", None),
            "redis:alpine?arch=amd64"
        );
        assert_eq!(
            format_image_target("redis:alpine?foo=1&arch=amd64&bar=2", Some("arm64")),
            "redis:alpine?foo=1&arch=arm64&bar=2"
        );
        assert_eq!(
            format_image_target("redis:alpine?foo=1", Some("arm64")),
            "redis:alpine?foo=1&arch=arm64"
        );
        assert_eq!(
            format_image_target("redis:alpine?arch=amd64&arch=386", Some("arm64")),
            "redis:alpine?arch=arm64"
        );
        assert_eq!(
            format_image_target("redis:alpine?", Some("arm64")),
            "redis:alpine?arch=arm64"
        );
        assert_eq!(
            format_image_target("file:///tmp/oci?arch=amd64", Some("arm64")),
            "file:///tmp/oci?arch=arm64"
        );
        assert_eq!(
            format_image_target("file:///tmp/dir?name/oci", Some("arm64")),
            "file:///tmp/dir?name/oci?arch=arm64"
        );
        assert_eq!(
            format_image_target("docker://redis:alpine", Some("arm64")),
            "docker://redis:alpine"
        );
        assert_eq!(
            format_image_target("podman://redis:alpine", Some("arm64")),
            "podman://redis:alpine"
        );
        assert_eq!(
            format_image_target("container://redis:alpine", Some("arm64")),
            "container://redis:alpine?arch=arm64"
        );
        assert_eq!(
            format_image_target("container://redis:alpine", None),
            "container://redis:alpine"
        );
    }
}
