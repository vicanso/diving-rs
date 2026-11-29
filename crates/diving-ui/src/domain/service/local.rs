//! Native desktop backend running `diving-core` pipelines on a multi-threaded Tokio runtime.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use diving_app::config::{
    LoadedConfig, build_desktop_analyzer, build_http_client, load_config, load_config_in_dir,
    load_user_registries, save_user_registries,
};
use diving_core::{
    AnalyzeOptions, Analyzer, CleanupStats, DiffOptions, DockerAnalyzeResult, Error as CoreError,
    ImageDiff, Lang, LocalContainerImage, LocalRuntime, PreviewOptions, REGISTRY_LOCAL_FILE,
    RegistryRule, diff_images_with_options, list_local_images, parse_image_info,
    preview_read_limit, remove_local_image, to_diff_markdown, to_markdown,
};
use nsh_core::prelude::*;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::sleep;

use crate::domain::model::{
    FilePreviewContent, ImageSourceKind, classify_file_preview, image_source_kind,
};
use crate::domain::treemap::{FsNode, build_final_tree};

use super::{
    AnalyzeMessage, AnalyzeTaskHandle, DiffMessage, DiffRunResult, ServiceError,
    format_image_target,
};

const FILE_EXPORT_LIMIT: u64 = 100 * 1024 * 1024;

#[cfg(test)]
type LocalRemoveHook =
    Arc<dyn Fn(LocalRuntime, &str, &str, bool) -> Result<(), String> + Send + Sync>;

struct ServiceInner {
    rt: Runtime,
    analyzer: StdRwLock<Analyzer>,
    config_warning: StdRwLock<Option<String>>,
    config_dir: Option<PathBuf>,
    #[cfg(test)]
    local_remove_hook: Option<LocalRemoveHook>,
}

/// Thread-safe handle wrapping the desktop `Analyzer` and shared Tokio runtime.
#[derive(Clone)]
pub(super) struct LocalBackend {
    inner: Arc<ServiceInner>,
}

impl LocalBackend {
    /// Initializes config from `~/.diving/config.yml` (falling back safely on error)
    /// and starts the dedicated multi-threaded Tokio runtime.
    pub(super) fn new() -> Self {
        let mut config_warning = None;
        let loaded = match load_config(None) {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                log::warn!("falling back to default desktop config: {err}");
                config_warning = Some(err);
                None
            }
        };
        let worker_threads = loaded
            .as_ref()
            .map_or(4, |cfg| cfg.config.worker_threads().clamp(1, 8));
        let rt = Builder::new_multi_thread()
            .worker_threads(worker_threads)
            .enable_all()
            .build()
            .expect("create Tokio runtime for DivingService");

        let analyzer = loaded
            .as_ref()
            .map(|cfg| {
                build_http_client().and_then(|client| {
                    build_desktop_analyzer(cfg, client).map_err(|err| err.to_string())
                })
            })
            .transpose()
            .unwrap_or_else(|err| {
                log::warn!("falling back to ephemeral desktop analyzer: {err}");
                if config_warning.is_none() {
                    config_warning = Some(err);
                }
                None
            })
            .unwrap_or_else(|| {
                Analyzer::builder()
                    .allow_local_sources(true)
                    .use_docker_config(true)
                    .build()
                    .expect("build ephemeral desktop analyzer")
            });

        Self {
            inner: Arc::new(ServiceInner {
                rt,
                analyzer: StdRwLock::new(analyzer),
                config_warning: StdRwLock::new(config_warning),
                config_dir: None,
                #[cfg(test)]
                local_remove_hook: None,
            }),
        }
    }

    pub(super) fn with_analyzer(analyzer: Analyzer) -> Self {
        Self::with_analyzer_inner(analyzer, None)
    }

    pub(super) fn with_analyzer_and_config_dir(analyzer: Analyzer, config_dir: PathBuf) -> Self {
        Self::with_analyzer_inner(analyzer, Some(config_dir))
    }

    #[cfg(test)]
    pub(super) fn with_local_remove_hook<F>(self, hook: F) -> Self
    where
        F: Fn(LocalRuntime, &str, &str, bool) -> Result<(), String> + Send + Sync + 'static,
    {
        let rt = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("create test Tokio runtime");
        Self {
            inner: Arc::new(ServiceInner {
                rt,
                analyzer: StdRwLock::new(self.analyzer_snapshot()),
                config_warning: StdRwLock::new(self.config_warning()),
                config_dir: self.inner.config_dir.clone(),
                local_remove_hook: Some(Arc::new(hook)),
            }),
        }
    }

    fn with_analyzer_inner(analyzer: Analyzer, config_dir: Option<PathBuf>) -> Self {
        let rt = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("create test Tokio runtime");
        Self {
            inner: Arc::new(ServiceInner {
                rt,
                analyzer: StdRwLock::new(analyzer),
                config_warning: StdRwLock::new(None),
                config_dir,
                #[cfg(test)]
                local_remove_hook: None,
            }),
        }
    }

    fn analyzer_snapshot(&self) -> Analyzer {
        self.inner
            .analyzer
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn load_effective_config(&self) -> Result<LoadedConfig, String> {
        match &self.inner.config_dir {
            Some(dir) => load_config_in_dir(dir),
            None => load_config(None),
        }
    }

    pub(super) fn load_registry_sources(
        &self,
    ) -> Result<(Vec<RegistryRule>, Vec<RegistryRule>), String> {
        let loaded = self.load_effective_config()?;
        let base = loaded.config.registries.unwrap_or_default();
        let user = load_user_registries(&loaded.config_dir)?;
        Ok((base, user))
    }

    pub(super) fn save_user_registry_rules(&self, rules: &[RegistryRule]) -> Result<(), String> {
        let dir = match &self.inner.config_dir {
            Some(dir) => dir.clone(),
            None => self.load_effective_config()?.config_dir,
        };
        save_user_registries(&dir, rules)?;
        self.reload_config()
    }

    pub(super) fn reload_config(&self) -> Result<(), String> {
        let loaded = self.load_effective_config()?;
        let client = build_http_client()?;
        let next = build_desktop_analyzer(&loaded, client).map_err(|err| err.to_string())?;
        *self
            .inner
            .analyzer
            .write()
            .unwrap_or_else(|e| e.into_inner()) = next;
        *self
            .inner
            .config_warning
            .write()
            .unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }

    pub(super) fn config_warning(&self) -> Option<String> {
        self.inner
            .config_warning
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn start_analyze_channel(
        &self,
        image: String,
        arch: Option<String>,
        lang: Lang,
        verify_dup: bool,
        skip_memory_cache: bool,
        fallback_to_last_known: bool,
    ) -> (Vec<AbortHandle>, mpsc::UnboundedReceiver<AnalyzeMessage>) {
        let target = format_image_target(&image, arch.as_deref());
        let (tx, rx) = mpsc::unbounded_channel();
        let analyzer = self.analyzer_snapshot();
        let done = Arc::new(AtomicBool::new(false));
        let is_registry = image_source_kind(&target) == ImageSourceKind::Registry;

        let mut handles = Vec::with_capacity(2);

        let main_tx = tx.clone();
        let main_done = Arc::clone(&done);
        let main_target = target.clone();
        let main_analyzer = analyzer.clone();
        let main_handle = self.inner.rt.spawn(async move {
            let progress_tx = main_tx.clone();
            let opts = AnalyzeOptions::default()
                .lang(lang)
                .verify_dup(verify_dup)
                .skip_memory_cache(skip_memory_cache)
                .fallback_to_last_known(fallback_to_last_known)
                .on_progress(Arc::new(move |ev| {
                    let _ = progress_tx.send(AnalyzeMessage::Progress(ev));
                }));

            let outcome = main_analyzer.analyze(&main_target, opts).await;
            main_done.store(true, Ordering::SeqCst);
            match outcome {
                Ok(result) => {
                    let _ = main_tx.send(AnalyzeMessage::Finished(result));
                }
                Err(err) => {
                    let _ = main_tx.send(AnalyzeMessage::Failed(err.to_string()));
                }
            }
        });
        handles.push(main_handle.abort_handle());

        if is_registry {
            let preview_handle = self.inner.rt.spawn(async move {
                sleep(Duration::from_millis(500)).await;
                if done.load(Ordering::SeqCst) {
                    return;
                }
                if let Ok(preview) = analyzer.preview(&target, PreviewOptions::default()).await
                    && !done.load(Ordering::SeqCst)
                {
                    let _ = tx.send(AnalyzeMessage::Preview(preview));
                }
            });
            handles.push(preview_handle.abort_handle());
        }

        (handles, rx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_analyze_with_options(
        &self,
        owner: Owner,
        image: String,
        arch: Option<String>,
        lang: Lang,
        verify_dup: bool,
        skip_memory_cache: bool,
        fallback_to_last_known: bool,
        mut on_msg: impl FnMut(AnalyzeMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        let (tokio_tasks, mut rx) = self.start_analyze_channel(
            image,
            arch,
            lang,
            verify_dup,
            skip_memory_cache,
            fallback_to_last_known,
        );
        let ui_task = owner.run(|| {
            spawn(async move {
                while let Some(msg) = rx.recv().await {
                    on_msg(msg);
                }
            })
        });
        AnalyzeTaskHandle {
            tokio_tasks,
            ui_tasks: vec![ui_task],
            cancelled: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_diff(
        &self,
        owner: Owner,
        base_image: String,
        base_arch: Option<String>,
        target_image: String,
        target_arch: Option<String>,
        diff_opts: DiffOptions,
        lang: Lang,
        skip_memory_cache: bool,
        mut on_msg: impl FnMut(DiffMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        let base_ref = format_image_target(&base_image, base_arch.as_deref());
        let target_ref = format_image_target(&target_image, target_arch.as_deref());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let analyzer = self.analyzer_snapshot();

        let handle = self.inner.rt.spawn(async move {
            let base_tx = tx.clone();
            let target_tx = tx.clone();
            let base_opts = AnalyzeOptions::default()
                .lang(lang)
                .verify_dup(true)
                .skip_memory_cache(skip_memory_cache)
                .fallback_to_last_known(true)
                .on_progress(Arc::new(move |ev| {
                    let _ = base_tx.send(DiffMessage::BaseProgress(ev));
                }));
            let target_opts = AnalyzeOptions::default()
                .lang(lang)
                .verify_dup(true)
                .skip_memory_cache(skip_memory_cache)
                .fallback_to_last_known(true)
                .on_progress(Arc::new(move |ev| {
                    let _ = target_tx.send(DiffMessage::TargetProgress(ev));
                }));

            let (base_res, target_res) = tokio::join!(
                analyzer.analyze(&base_ref, base_opts),
                analyzer.analyze(&target_ref, target_opts),
            );

            let outcome = match (base_res, target_res) {
                (Ok(base), Ok(target)) => {
                    let diff = analyzer
                        .compute_diff(
                            &base_ref,
                            &target_ref,
                            Arc::clone(&base),
                            Arc::clone(&target),
                            diff_opts,
                        )
                        .await
                        .unwrap_or_else(|_| diff_images_with_options(&base, &target, &diff_opts));
                    DiffRunResult::Ready {
                        diff: Arc::new(diff),
                        base: Some(base),
                        target: Some(target),
                    }
                }
                (Err(b_err), Ok(_)) => DiffRunResult::BaseFailed(b_err.to_string()),
                (Ok(_), Err(t_err)) => DiffRunResult::TargetFailed(t_err.to_string()),
                (Err(b_err), Err(t_err)) => DiffRunResult::BothFailed {
                    base: b_err.to_string(),
                    target: t_err.to_string(),
                },
            };
            let _ = tx.send(DiffMessage::Finished(outcome));
        });

        let ui_task = owner.run(|| {
            spawn(async move {
                while let Some(msg) = rx.recv().await {
                    on_msg(msg);
                }
            })
        });

        AnalyzeTaskHandle {
            tokio_tasks: vec![handle.abort_handle()],
            ui_tasks: vec![ui_task],
            cancelled: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn recompute_diff(
        &self,
        owner: Owner,
        base_image: String,
        base_arch: Option<String>,
        target_image: String,
        target_arch: Option<String>,
        base: Option<Arc<DockerAnalyzeResult>>,
        target: Option<Arc<DockerAnalyzeResult>>,
        diff_opts: DiffOptions,
        on_done: impl FnOnce(Result<Arc<ImageDiff>, ServiceError>) + 'static,
    ) -> AnalyzeTaskHandle {
        let Some((base, target)) = base.zip(target) else {
            let ui_task = owner.run(|| {
                spawn(async move {
                    on_done(Err(ServiceError::Message(
                        "missing cached base or target analysis".to_owned(),
                    )));
                })
            });
            return AnalyzeTaskHandle {
                tokio_tasks: Vec::new(),
                ui_tasks: vec![ui_task],
                cancelled: None,
            };
        };

        let base_ref = format_image_target(&base_image, base_arch.as_deref());
        let target_ref = format_image_target(&target_image, target_arch.as_deref());
        let (tx, rx) = oneshot::channel();
        let analyzer = self.analyzer_snapshot();

        let handle = self.inner.rt.spawn(async move {
            let outcome = analyzer
                .compute_diff(
                    &base_ref,
                    &target_ref,
                    Arc::clone(&base),
                    Arc::clone(&target),
                    diff_opts,
                )
                .await
                .map(Arc::new)
                .or_else(|_| {
                    Ok(Arc::new(diff_images_with_options(
                        &base, &target, &diff_opts,
                    )))
                });
            let _ = tx.send(outcome);
        });

        let ui_task = owner.run(|| {
            spawn(async move {
                if let Ok(outcome) = rx.await {
                    on_done(outcome);
                }
            })
        });

        AnalyzeTaskHandle {
            tokio_tasks: vec![handle.abort_handle()],
            ui_tasks: vec![ui_task],
            cancelled: None,
        }
    }

    pub(super) fn load_file_preview(
        &self,
        owner: Owner,
        image_ref: String,
        layer_digest: String,
        media_type: String,
        file_path: String,
        on_done: impl FnOnce(Result<FilePreviewContent, ServiceError>) + 'static,
    ) {
        let (tx, rx) = oneshot::channel();
        let analyzer = self.analyzer_snapshot();
        self.inner.rt.spawn_blocking(move || {
            let result = read_preview_head(
                &analyzer,
                &image_ref,
                &layer_digest,
                &media_type,
                &file_path,
            )
            .map(|(bytes, total_size)| classify_file_preview(&file_path, &bytes, total_size))
            .map_err(ServiceError::Message);
            let _ = tx.send(result);
        });
        owner.run(|| {
            drop(spawn(async move {
                let outcome = match rx.await {
                    Ok(res) => res,
                    Err(_) => Err(ServiceError::Message("error.preview_cancelled".to_owned())),
                };
                on_done(outcome);
            }));
        });
    }

    pub(super) fn export_layer_file(
        &self,
        image_ref: String,
        layer_digest: String,
        media_type: String,
        file_path: String,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<u64, String>> {
        let (tx, rx) = oneshot::channel();
        let analyzer = self.analyzer_snapshot();
        self.inner.rt.spawn_blocking(move || {
            let result = export_layer_file_sync(
                &analyzer,
                &image_ref,
                &layer_digest,
                &media_type,
                &file_path,
                &dest,
            );
            let _ = tx.send(result);
        });
        rx
    }

    pub(super) fn build_final_tree_async(
        &self,
        owner: Owner,
        res: Arc<DockerAnalyzeResult>,
        on_done: impl FnOnce(Arc<FsNode>) + 'static,
    ) {
        let (tx, rx) = oneshot::channel();
        self.inner.rt.spawn_blocking(move || {
            let tree = Arc::new(build_final_tree(&res.file_tree_list));
            let _ = tx.send(tree);
        });
        owner.run(|| {
            drop(spawn(async move {
                if let Ok(tree) = rx.await {
                    on_done(tree);
                }
            }));
        });
    }

    pub(super) fn export_markdown_report(
        &self,
        res: Arc<DockerAnalyzeResult>,
        lang: Lang,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.inner.rt.spawn_blocking(move || {
            let md = to_markdown(&res, false, lang);
            let outcome = fs::write(&dest, md).map_err(|e| e.to_string());
            let _ = tx.send(outcome);
        });
        rx
    }

    pub(super) fn export_json_report(
        &self,
        res: Arc<DockerAnalyzeResult>,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.inner.rt.spawn_blocking(move || {
            let summary = res.summary();
            let outcome = serde_json::to_string_pretty(&res.report(&summary))
                .map_err(|e| e.to_string())
                .and_then(|json| fs::write(&dest, json).map_err(|e| e.to_string()));
            let _ = tx.send(outcome);
        });
        rx
    }

    pub(super) fn export_diff_markdown(
        &self,
        diff: Arc<ImageDiff>,
        lang: Lang,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.inner.rt.spawn_blocking(move || {
            let md = to_diff_markdown(&diff, lang, None);
            let outcome = fs::write(&dest, md).map_err(|e| e.to_string());
            let _ = tx.send(outcome);
        });
        rx
    }

    pub(super) fn write_text_file(
        &self,
        dest: PathBuf,
        body: String,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.inner.rt.spawn_blocking(move || {
            let outcome = fs::write(&dest, body).map_err(|e| e.to_string());
            let _ = tx.send(outcome);
        });
        rx
    }

    pub(super) fn list_local(
        &self,
        runtime: LocalRuntime,
    ) -> oneshot::Receiver<Result<Vec<LocalContainerImage>, String>> {
        let (tx, rx) = oneshot::channel();
        self.inner.rt.spawn(async move {
            let result = list_local_images(runtime)
                .await
                .map_err(|err| err.to_string());
            let _ = tx.send(result);
        });
        rx
    }

    pub(super) fn remove_local(
        &self,
        runtime: LocalRuntime,
        target: String,
        id: String,
        force: bool,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        #[cfg(test)]
        if let Some(hook) = self.inner.local_remove_hook.clone() {
            self.inner.rt.spawn_blocking(move || {
                let res = hook(runtime, &target, &id, force);
                let _ = tx.send(res);
            });
            return rx;
        }
        self.inner.rt.spawn(async move {
            let result = remove_local_image(runtime, &target, &id, force)
                .await
                .map_err(|err| err.to_string());
            let _ = tx.send(result);
        });
        rx
    }

    pub(super) fn cleanup_caches(&self) -> oneshot::Receiver<Result<CleanupStats, String>> {
        let (tx, rx) = oneshot::channel();
        let analyzer = self.analyzer_snapshot();
        self.inner.rt.spawn(async move {
            let result = analyzer
                .cleanup_caches()
                .await
                .map_err(|err| err.to_string());
            let _ = tx.send(result);
        });
        rx
    }
}

fn read_preview_head(
    analyzer: &Analyzer,
    image_ref: &str,
    layer_digest: &str,
    media_type: &str,
    file_path: &str,
) -> Result<(Vec<u8>, u64), String> {
    let limit = preview_read_limit(file_path);
    let info = parse_image_info(image_ref);
    if info.registry != REGISTRY_LOCAL_FILE {
        return analyzer
            .read_file_head(layer_digest, media_type, file_path, limit)
            .map_err(|err| err.to_string());
    }
    if layer_digest.starts_with("sha256:")
        && analyzer.has_layer_blob(layer_digest)
        && let Ok(head) = analyzer.read_file_head(layer_digest, media_type, file_path, limit)
    {
        return Ok(head);
    }
    analyzer
        .read_local_file_head(&info.name, layer_digest, media_type, file_path, limit)
        .map_err(|err| err.to_string())
}

fn stream_cached_blob_to_file(
    analyzer: &Analyzer,
    layer_digest: &str,
    media_type: &str,
    file_path: &str,
    dest: &Path,
) -> Result<u64, String> {
    let mut writer: Option<BufWriter<File>> = None;
    let mut written: u64 = 0;
    let stream_res = analyzer.stream_file(
        layer_digest,
        media_type,
        file_path,
        FILE_EXPORT_LIMIT,
        |chunk| {
            let w = match writer.as_mut() {
                Some(w) => w,
                None => {
                    let file = File::create(dest).map_err(|e| CoreError::Other {
                        message: e.to_string(),
                    })?;
                    writer.insert(BufWriter::new(file))
                }
            };
            w.write_all(chunk).map_err(|e| CoreError::Other {
                message: e.to_string(),
            })?;
            written = written.saturating_add(chunk.len() as u64);
            Ok(())
        },
    );
    match stream_res {
        Ok(()) => {
            if let Some(mut w) = writer {
                w.flush().map(|()| written).map_err(|e| e.to_string())
            } else {
                fs::write(dest, []).map(|()| 0).map_err(|e| e.to_string())
            }
        }
        Err(err) => {
            drop(writer);
            let _ = fs::remove_file(dest);
            Err(err.to_string())
        }
    }
}

fn export_local_archive_file(
    analyzer: &Analyzer,
    archive_path: &str,
    layer_digest: &str,
    media_type: &str,
    file_path: &str,
    dest: &Path,
) -> Result<u64, String> {
    analyzer
        .read_local_file(
            archive_path,
            layer_digest,
            media_type,
            file_path,
            FILE_EXPORT_LIMIT,
        )
        .map_err(|err| err.to_string())
        .and_then(|bytes| {
            let len = bytes.len() as u64;
            fs::write(dest, &bytes)
                .map(|()| len)
                .map_err(|err| err.to_string())
        })
}

fn export_layer_file_sync(
    analyzer: &Analyzer,
    image_ref: &str,
    layer_digest: &str,
    media_type: &str,
    file_path: &str,
    dest: &Path,
) -> Result<u64, String> {
    let info = parse_image_info(image_ref);
    if info.registry != REGISTRY_LOCAL_FILE {
        return stream_cached_blob_to_file(analyzer, layer_digest, media_type, file_path, dest);
    }
    if layer_digest.starts_with("sha256:")
        && analyzer.has_layer_blob(layer_digest)
        && let Ok(written) =
            stream_cached_blob_to_file(analyzer, layer_digest, media_type, file_path, dest)
    {
        return Ok(written);
    }
    export_local_archive_file(
        analyzer,
        &info.name,
        layer_digest,
        media_type,
        file_path,
        dest,
    )
}

#[cfg(test)]
mod tests {
    use diving_core::CacheConfig;
    use tar::{Builder as TarBuilder, Header as TarHeader};
    use tempfile::TempDir;

    use super::*;

    fn single_file_tar(path: &str, contents: &[u8]) -> Vec<u8> {
        let mut builder = TarBuilder::new(Vec::new());
        let mut header = TarHeader::new_gnu();
        header.set_path(path).expect("tar path");
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, contents).expect("append entry");
        builder.into_inner().expect("finish tar")
    }

    #[test]
    fn start_analyze_emits_raw_core_error_without_preformatting() {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let backend = LocalBackend::with_analyzer(analyzer);
        let (_handles, mut rx) = backend.start_analyze_channel(
            "file:///nonexistent/diving-service-missing.tar".to_owned(),
            None,
            Lang::En,
            false,
            true,
            false,
        );
        let err = backend.inner.rt.block_on(async {
            while let Some(msg) = rx.recv().await {
                if let AnalyzeMessage::Failed(err) = msg {
                    return err;
                }
            }
            panic!("expected AnalyzeMessage::Failed");
        });
        assert!(
            !err.starts_with("Unable to read local archive:"),
            "analyze error must stay raw for live EN/ZH formatting, got: {err}"
        );
        assert!(
            !err.starts_with("无法读取本地镜像归档："),
            "analyze error must stay raw for live EN/ZH formatting, got: {err}"
        );
    }

    #[test]
    fn local_file_cached_sha256_blob_streams_first_then_falls_back_to_archive() {
        let dir = TempDir::new().expect("temp dir");
        let layer_dir = dir.path().join("layers");
        let analysis_dir = dir.path().join("analysis");
        let analyzer = Analyzer::builder()
            .cache(CacheConfig::persistent(&layer_dir, &analysis_dir))
            .allow_local_file(true)
            .build()
            .expect("persistent analyzer");

        // Local docker-save archive holding the fallback file content.
        let archive_layer = single_file_tar("etc/app.conf", b"from-local-archive");
        let archive_tar = dir.path().join("image.tar");
        {
            let mut outer = TarBuilder::new(File::create(&archive_tar).expect("create outer tar"));
            let mut h = TarHeader::new_gnu();
            h.set_path("layer0.tar").expect("layer path");
            h.set_size(archive_layer.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            outer
                .append(&h, &archive_layer[..])
                .expect("append layer0.tar");
            outer.finish().expect("finish outer tar");
        }
        let image_ref = format!("file://{}", archive_tar.display());

        // Seed a cached sha256 layer blob whose digest matches the cached layer path.
        let cached_digest = format!("sha256:{}", "a".repeat(64));
        let blob_path = analyzer.layer_blob_path(&cached_digest).expect("blob path");
        fs::create_dir_all(blob_path.parent().expect("blob parent")).expect("mkdir blob parent");
        fs::write(
            &blob_path,
            single_file_tar("etc/app.conf", b"from-cached-blob"),
        )
        .expect("seed cached blob");

        let (head, total) =
            read_preview_head(&analyzer, &image_ref, &cached_digest, "", "etc/app.conf")
                .expect("preview head from cached blob");
        assert_eq!(head, b"from-cached-blob");
        assert_eq!(total, b"from-cached-blob".len() as u64);

        let exported_cached = dir.path().join("exported-cached.conf");
        let written = export_layer_file_sync(
            &analyzer,
            &image_ref,
            &cached_digest,
            "",
            "etc/app.conf",
            &exported_cached,
        )
        .expect("export from cached blob");
        assert_eq!(written, b"from-cached-blob".len() as u64);
        assert_eq!(
            fs::read(&exported_cached).expect("read cached export"),
            b"from-cached-blob"
        );

        // Removing the cached blob forces fallback to the local archive member.
        fs::remove_file(&blob_path).expect("evict cached blob");
        let missing_sha_digest = "layer0.tar";
        let (fallback_head, _) = read_preview_head(
            &analyzer,
            &image_ref,
            missing_sha_digest,
            "",
            "etc/app.conf",
        )
        .expect("fallback preview head");
        assert_eq!(fallback_head, b"from-local-archive");

        // Also test a `sha256:` digest missing from the blob cache when the local archive maps it.
        let non_blob_tar = dir.path().join("legacy-sha.tar");
        let sha_entry_name = format!("sha256:{}", "b".repeat(64));
        let manifest_json = format!(
            r#"[{{"Config":"config.json","RepoTags":["demo:v1"],"Layers":["{sha_entry_name}"]}}]"#
        );
        let config_json = br#"{"architecture":"amd64","os":"linux","rootfs":{"type":"layers","diff_ids":["sha256:bbbb"]},"config":{}}"#;
        {
            let mut outer = TarBuilder::new(File::create(&non_blob_tar).expect("create sha tar"));
            for (name, body) in [
                ("manifest.json", manifest_json.as_bytes()),
                ("config.json", &config_json[..]),
                (sha_entry_name.as_str(), &archive_layer[..]),
            ] {
                let mut h = TarHeader::new_gnu();
                h.set_path(name).expect("entry path");
                h.set_size(body.len() as u64);
                h.set_mode(0o644);
                h.set_cksum();
                outer.append(&h, body).expect("append entry");
            }
            outer.finish().expect("finish sha tar");
        }
        let sha_ref = format!("file://{}", non_blob_tar.display());
        let evicted_digest = format!("sha256:{}", "b".repeat(64));
        assert!(!analyzer.has_layer_blob(&evicted_digest));
        let (fallback_sha_head, _) =
            read_preview_head(&analyzer, &sha_ref, &evicted_digest, "", "etc/app.conf")
                .expect("sha256 digest falls back to local archive when blob cache misses");
        assert_eq!(fallback_sha_head, b"from-local-archive");

        let exported_fallback = dir.path().join("exported-fallback.conf");
        let written_fallback = export_layer_file_sync(
            &analyzer,
            &sha_ref,
            &evicted_digest,
            "",
            "etc/app.conf",
            &exported_fallback,
        )
        .expect("export falls back to local archive when blob cache misses");
        assert_eq!(written_fallback, b"from-local-archive".len() as u64);
        assert_eq!(
            fs::read(&exported_fallback).expect("read fallback export"),
            b"from-local-archive"
        );
    }
}
