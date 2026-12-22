use crate::error::{Error, IoSnafu, Result};
use crate::image::{
    analyze_once, analyze_or_last_known, get_file_content_from_layer, get_file_head_from_layer,
    hash_files_from_layer, is_local_registry, is_private_or_loopback_host, load_docker_config,
    match_host_specificity, parse_image_info, preview_image, registry_host, stream_file_from_layer,
    DockerAnalyzeResult, DockerConfig, ImageInfo, ImagePreview, LocalManifest, PipelineContext,
    PipelineOptions, RegistryCaches, RegistryCredentials, RegistryRule, RegistryRuleSet, TarIndex,
    IO_BUF_SIZE, REGISTRY_LOCAL_CONTAINER, REGISTRY_LOCAL_DOCKER, REGISTRY_LOCAL_FILE,
    REGISTRY_LOCAL_PODMAN,
};
use crate::sensitive::SensitivePatterns;
use crate::store::{
    is_safe_blob_id, read_diff_hash_cache, read_layer_cache, sha256_hex, sha256_hex_of_reader,
    touch_blob_times, write_diff_hash_cache, CacheConfig, CacheStore, CleanupStats, RecentCache,
};
use crate::trace::{clone_value_from_task_local, TRACE_ID};
use diving_model::{
    build_recommendations, diff_images_with_batch_opener, DiffOptions, FileTreeItem, ImageDiff,
    ImageLayer, Lang, ProgressCallback,
};
use futures::future::{try_join, FutureExt, Shared};
use hex::encode as hex_encode;
use lru::LruCache;
use num_cpus::get as num_cpus_get;
use reqwest::redirect::Policy as RedirectPolicy;
use reqwest::{Certificate, Client};
use rustc_hash::FxHashMap;
#[allow(deprecated)]
use rustls::crypto::{ring::default_provider, CryptoProvider};
use serde_json::from_slice;
use snafu::ResultExt;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::future::Future;
use std::io::{BufReader, Read, Result as IoResult, Take};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::pin::Pin;
use std::result::Result as StdResult;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as TokioMutex, Semaphore};

const DEFAULT_MEMORY_CACHE_CAPACITY: usize = 4;
const DEFAULT_MEMORY_CACHE_MAX_NODES: usize = 500_000;
const DIFF_HASH_MEM_CACHE_CAP: usize = 32;

enum LocalLayerReader {
    Blob(File),
    Entry(Take<File>),
}

impl Read for LocalLayerReader {
    fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
        match self {
            Self::Blob(f) => f.read(buf),
            Self::Entry(t) => t.read(buf),
        }
    }
}

fn open_tar_index_layer(index: &TarIndex, layer_digest: &str) -> Result<Take<File>> {
    match index.open_reader(layer_digest) {
        Ok((reader, _)) => Ok(reader),
        Err(err) => {
            if let Some(hex) = layer_digest.strip_prefix("sha256:") {
                let oci_entry = format!("blobs/sha256/{hex}");
                if let Ok((reader, _)) = index.open_reader(&oci_entry) {
                    return Ok(reader);
                }
                if let Ok(manifest_bytes) = index.read("manifest.json") {
                    if let Ok(manifests) = from_slice::<Vec<LocalManifest>>(&manifest_bytes) {
                        let mut seen = HashSet::new();
                        for entry_name in manifests.iter().flat_map(|m| m.layers.iter()) {
                            if !seen.insert(entry_name.as_str()) {
                                continue;
                            }
                            let key = if index.size_of(entry_name).is_some() {
                                entry_name.as_str()
                            } else {
                                let trimmed = entry_name.trim_start_matches("./");
                                if index.size_of(trimmed).is_some() {
                                    trimmed
                                } else {
                                    continue;
                                }
                            };
                            let Ok((reader, _)) = index.open_reader(key) else {
                                continue;
                            };
                            if let Ok(actual) = sha256_hex_of_reader(reader) {
                                if actual.eq_ignore_ascii_case(hex) {
                                    if let Ok((matched, _)) = index.open_reader(key) {
                                        return Ok(matched);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Err(err)
        }
    }
}

type FlightOutput = StdResult<(Arc<DockerAnalyzeResult>, Lang), Arc<Error>>;
type AnalysisFuture = Shared<Pin<Box<dyn Future<Output = FlightOutput> + Send>>>;
type RecentAnalysisCache = RecentCache<(Arc<DockerAnalyzeResult>, Lang)>;

/// Options controlling a single [`Analyzer::analyze`] or [`Analyzer::diff`] call.
#[derive(Clone)]
pub struct AnalyzeOptions {
    pub lang: Lang,
    pub verify_dup: bool,
    pub fallback_to_last_known: bool,
    pub skip_memory_cache: bool,
    pub credentials: Option<RegistryCredentials>,
    pub on_progress: Option<ProgressCallback>,
}

impl Default for AnalyzeOptions {
    fn default() -> Self {
        Self {
            lang: Lang::En,
            verify_dup: true,
            fallback_to_last_known: false,
            skip_memory_cache: false,
            credentials: None,
            on_progress: None,
        }
    }
}

impl AnalyzeOptions {
    pub fn lang(mut self, lang: Lang) -> Self {
        self.lang = lang;
        self
    }

    pub fn verify_dup(mut self, verify_dup: bool) -> Self {
        self.verify_dup = verify_dup;
        self
    }

    pub fn fallback_to_last_known(mut self, fallback: bool) -> Self {
        self.fallback_to_last_known = fallback;
        self
    }

    pub fn skip_memory_cache(mut self, skip: bool) -> Self {
        self.skip_memory_cache = skip;
        self
    }

    pub fn credentials(mut self, credentials: Option<RegistryCredentials>) -> Self {
        self.credentials = credentials;
        self
    }

    pub fn on_progress(mut self, cb: ProgressCallback) -> Self {
        self.on_progress = Some(cb);
        self
    }
}

/// Options controlling a [`Analyzer::preview`] call.
#[derive(Default, Clone)]
pub struct PreviewOptions {
    pub credentials: Option<RegistryCredentials>,
}

impl PreviewOptions {
    pub fn credentials(mut self, credentials: Option<RegistryCredentials>) -> Self {
        self.credentials = credentials;
        self
    }
}

/// Builder for configuring an isolated [`Analyzer`] instance.
///
/// Defaults follow a secure-by-default server posture:
/// - Ephemeral `TempDir` cache (no implicit `~/.diving` I/O)
/// - Local sources (`file://`, `docker://`, `podman://`, `container://`) disabled
/// - `~/.docker/config.json` / credential helpers disabled
/// - Singleflight deduplication enabled
#[derive(Clone)]
pub struct AnalyzerBuilder {
    cache: CacheConfig,
    http_client: Option<reqwest::Client>,
    layer_concurrency: Option<usize>,
    sensitive_patterns: SensitivePatterns,
    allow_local_file: Option<bool>,
    allow_local_docker: Option<bool>,
    allow_local_podman: Option<bool>,
    allow_local_container: Option<bool>,
    use_docker_config: bool,
    docker_config_path: Option<PathBuf>,
    registry_allowlist: Vec<String>,
    registries: Vec<RegistryRule>,
    block_private_registries: bool,
    singleflight: bool,
    max_concurrent_analyses: Option<usize>,
    memory_cache_ttl: Duration,
    memory_cache_capacity: usize,
    background_cache_writes: bool,
}

impl Default for AnalyzerBuilder {
    fn default() -> Self {
        Self {
            cache: CacheConfig::ephemeral(),
            http_client: None,
            layer_concurrency: None,
            sensitive_patterns: SensitivePatterns::default(),
            allow_local_file: None,
            allow_local_docker: None,
            allow_local_podman: None,
            allow_local_container: None,
            use_docker_config: false,
            docker_config_path: None,
            registry_allowlist: vec![],
            registries: vec![],
            block_private_registries: false,
            singleflight: true,
            max_concurrent_analyses: None,
            memory_cache_ttl: Duration::ZERO,
            memory_cache_capacity: DEFAULT_MEMORY_CACHE_CAPACITY,
            background_cache_writes: false,
        }
    }
}

impl AnalyzerBuilder {
    pub fn cache(mut self, cache: CacheConfig) -> Self {
        self.cache = cache;
        self
    }

    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client = Some(client);
        self
    }

    pub fn layer_concurrency(mut self, concurrency: usize) -> Self {
        self.layer_concurrency = (concurrency > 0).then_some(concurrency);
        self
    }

    pub fn sensitive_patterns(mut self, patterns: SensitivePatterns) -> Self {
        self.sensitive_patterns = patterns;
        self
    }

    /// Enable or disable all local image sources (`file://`, `docker://`, `podman://`, `container://`).
    pub fn allow_local_sources(mut self, allow: bool) -> Self {
        self.allow_local_file = Some(allow);
        self.allow_local_docker = Some(allow);
        self.allow_local_podman = Some(allow);
        self.allow_local_container = Some(allow);
        self
    }

    pub fn allow_local_file(mut self, allow: bool) -> Self {
        self.allow_local_file = Some(allow);
        self
    }

    pub fn allow_local_docker(mut self, allow: bool) -> Self {
        self.allow_local_docker = Some(allow);
        self
    }

    pub fn allow_local_podman(mut self, allow: bool) -> Self {
        self.allow_local_podman = Some(allow);
        self
    }

    pub fn allow_local_container(mut self, allow: bool) -> Self {
        self.allow_local_container = Some(allow);
        self
    }

    /// Enable reading `~/.docker/config.json` (or `$DOCKER_CONFIG/config.json`)
    /// and Docker credential helpers when explicit credentials are not provided.
    pub fn use_docker_config(mut self, use_cfg: bool) -> Self {
        self.use_docker_config = use_cfg;
        self
    }

    /// Supply an explicit `config.json` path for registry authentication.
    pub fn docker_config_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.docker_config_path = Some(path.into());
        self.use_docker_config = true;
        self
    }

    /// Restrict permitted registry hosts (and optionally `local-file`,
    /// `local-docker`, `local-podman`, `local-container`). Empty means unrestricted for remote registries.
    pub fn registry_allowlist<I, S>(mut self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.registry_allowlist = hosts
            .into_iter()
            .map(|s| s.as_ref().trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        self
    }

    /// Deduplicate concurrent in-flight analyses of the same image.
    pub fn singleflight(mut self, enabled: bool) -> Self {
        self.singleflight = enabled;
        self
    }

    /// Cap how many different images may be analyzed concurrently (`0` = unlimited).
    pub fn max_concurrent_analyses(mut self, max: usize) -> Self {
        self.max_concurrent_analyses = (max > 0).then_some(max);
        self
    }

    /// Keep recently completed registry analyses in memory for `ttl` (`Duration::ZERO` = off).
    pub fn memory_cache_ttl(mut self, ttl: Duration) -> Self {
        self.memory_cache_ttl = ttl;
        self
    }

    pub fn memory_cache_capacity(mut self, capacity: usize) -> Self {
        self.memory_cache_capacity = capacity.max(1);
        self
    }

    /// Persist disk analysis cache entries asynchronously after returning the result.
    pub fn background_cache_writes(mut self, enabled: bool) -> Self {
        self.background_cache_writes = enabled;
        self
    }

    /// Configure per-domain private registry auth, header, HTTP, and TLS rules.
    pub fn registries<I>(mut self, rules: I) -> Self
    where
        I: IntoIterator<Item = RegistryRule>,
    {
        self.registries = rules.into_iter().collect();
        self
    }

    /// Reject private, loopback, link-local, and `.local`/`.internal` registry
    /// and token-realm hosts when no explicit `registry_allowlist` is configured.
    pub fn block_private_registries(mut self, block: bool) -> Self {
        self.block_private_registries = block;
        self
    }

    pub fn build(self) -> Result<Analyzer> {
        let store = Arc::new(CacheStore::from_config(self.cache)?);
        let http_client = match self.http_client {
            Some(c) => c,
            None => build_default_http_client()?,
        };
        let registry_http_client = build_registry_http_client(None)?;
        let registries = Arc::new(RegistryRuleSet::new(self.registries));
        let mut rule_clients = HashMap::new();
        for (idx, rule) in registries.rules().iter().enumerate() {
            let ca_path = rule
                .ca_cert
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if rule.insecure_skip_tls_verify || ca_path.is_some() {
                rule_clients.insert(idx, build_registry_http_client(Some(rule))?);
            }
        }
        let rule_clients = Arc::new(rule_clients);
        let recent_analyses = (!self.memory_cache_ttl.is_zero()).then(|| {
            let cap = NonZeroUsize::new(self.memory_cache_capacity.max(1)).unwrap();
            StdMutex::new(RecentCache::with_max_weight(
                cap,
                DEFAULT_MEMORY_CACHE_MAX_NODES,
                self.memory_cache_ttl,
            ))
        });

        let has_in_allowlist = |id: &str| self.registry_allowlist.iter().any(|h| h == id);
        let allow_local_file = self
            .allow_local_file
            .unwrap_or_else(|| has_in_allowlist(REGISTRY_LOCAL_FILE));
        let allow_local_docker = self
            .allow_local_docker
            .unwrap_or_else(|| has_in_allowlist(REGISTRY_LOCAL_DOCKER));
        let allow_local_podman = self
            .allow_local_podman
            .unwrap_or_else(|| has_in_allowlist(REGISTRY_LOCAL_PODMAN));
        let allow_local_container = self
            .allow_local_container
            .unwrap_or_else(|| has_in_allowlist(REGISTRY_LOCAL_CONTAINER));

        let analysis_slots = self.max_concurrent_analyses.map(Semaphore::new);
        let diff_hash_cap = NonZeroUsize::new(DIFF_HASH_MEM_CACHE_CAP).unwrap();

        Ok(Analyzer {
            inner: Arc::new(AnalyzerInner {
                store,
                http_client,
                registry_http_client,
                registries,
                rule_clients,
                registry_caches: Arc::new(RegistryCaches::default()),
                sensitive_patterns: Arc::new(self.sensitive_patterns),
                layer_concurrency: self.layer_concurrency,
                allow_local_file,
                allow_local_docker,
                allow_local_podman,
                allow_local_container,
                use_docker_config: self.use_docker_config,
                docker_config_path: self.docker_config_path,
                docker_config: OnceLock::new(),
                registry_allowlist: self.registry_allowlist,
                block_private_registries: self.block_private_registries,
                singleflight_enabled: self.singleflight,
                analysis_slots,
                in_flight: TokioMutex::new(HashMap::new()),
                recent_analyses,
                memory_cache_ttl: self.memory_cache_ttl,
                background_cache_writes: self.background_cache_writes,
                diff_hash_cache: StdMutex::new(LruCache::new(diff_hash_cap)),
                purge_scheduled: AtomicBool::new(false),
            }),
        })
    }
}

struct AnalyzerInner {
    store: Arc<CacheStore>,
    http_client: reqwest::Client,
    registry_http_client: reqwest::Client,
    registries: Arc<RegistryRuleSet>,
    rule_clients: Arc<HashMap<usize, reqwest::Client>>,
    registry_caches: Arc<RegistryCaches>,
    sensitive_patterns: Arc<SensitivePatterns>,
    layer_concurrency: Option<usize>,
    allow_local_file: bool,
    allow_local_docker: bool,
    allow_local_podman: bool,
    allow_local_container: bool,
    use_docker_config: bool,
    docker_config_path: Option<PathBuf>,
    docker_config: OnceLock<Option<Arc<DockerConfig>>>,
    registry_allowlist: Vec<String>,
    block_private_registries: bool,
    singleflight_enabled: bool,
    analysis_slots: Option<Semaphore>,
    in_flight: TokioMutex<HashMap<String, AnalysisFuture>>,
    recent_analyses: Option<StdMutex<RecentAnalysisCache>>,
    memory_cache_ttl: Duration,
    background_cache_writes: bool,
    diff_hash_cache: StdMutex<LruCache<String, Arc<FxHashMap<String, String>>>>,
    purge_scheduled: AtomicBool,
}

impl AnalyzerInner {
    fn docker_config(&self) -> Option<Arc<DockerConfig>> {
        if !self.use_docker_config {
            return None;
        }
        self.docker_config
            .get_or_init(|| load_docker_config(self.docker_config_path.as_deref()).map(Arc::new))
            .clone()
    }

    fn pipeline_context(&self) -> PipelineContext {
        PipelineContext {
            http_client: self.registry_http_client.clone(),
            store: self.store.clone(),
            registry_caches: self.registry_caches.clone(),
            docker_config: self.docker_config(),
            sensitive_patterns: self.sensitive_patterns.clone(),
            layer_concurrency: self.layer_concurrency,
            block_private_hosts: self.block_private_registries
                && self.registry_allowlist.is_empty(),
            registries: self.registries.clone(),
            rule_clients: self.rule_clients.clone(),
            background_cache_writes: self.background_cache_writes,
        }
    }

    async fn run_in_slot<T>(&self, task: impl Future<Output = T>) -> T {
        let _permit = match &self.analysis_slots {
            Some(slots) => slots.acquire().await.ok(),
            None => None,
        };
        task.await
    }
}

/// Isolated, cloneable handle for analyzing container images.
///
/// Cloning an `Analyzer` shares the underlying cache store, connection pool,
/// singleflight coordinator, concurrency limiter, and in-memory cache.
#[derive(Clone)]
pub struct Analyzer {
    inner: Arc<AnalyzerInner>,
}

#[allow(clippy::too_many_arguments)]
fn hash_diff_layer_job(
    store: &CacheStore,
    diff_hash_cache: &StdMutex<LruCache<String, Arc<FxHashMap<String, String>>>>,
    is_target: bool,
    layer: &ImageLayer,
    paths: &HashSet<String>,
    base_tar: &Option<String>,
    target_tar: &Option<String>,
    base_index_cell: &StdMutex<Option<Option<TarIndex>>>,
    target_index_cell: &StdMutex<Option<Option<TarIndex>>>,
) -> Option<HashMap<String, String>> {
    if is_safe_blob_id(&layer.digest) {
        let mut resolved = HashMap::new();
        let mut remaining: HashSet<String> = HashSet::new();
        let mem_hit = diff_hash_cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.get(&layer.digest).cloned());
        if let Some(mem_map) = &mem_hit {
            for target in paths {
                let norm = target.trim_start_matches("./").trim_start_matches('/');
                if let Some(hex) = mem_map.get(target.as_str()).or_else(|| mem_map.get(norm)) {
                    resolved.insert(target.clone(), hex.clone());
                } else {
                    remaining.insert(target.clone());
                }
            }
            if remaining.is_empty() {
                return Some(resolved);
            }
        }

        let mut base_map = FxHashMap::default();
        let mut dirty = false;
        let query_set = if mem_hit.is_some() { &remaining } else { paths };
        let mut next_remaining: HashSet<String> = HashSet::new();

        if let Some(disk_map) = read_diff_hash_cache(store, &layer.digest) {
            base_map = disk_map;
            for target in query_set {
                let norm = target.trim_start_matches("./").trim_start_matches('/');
                if let Some(hex) = base_map.get(target.as_str()).or_else(|| base_map.get(norm)) {
                    resolved.insert(target.clone(), hex.clone());
                } else {
                    next_remaining.insert(target.clone());
                }
            }
        } else {
            next_remaining = query_set.clone();
        }
        if let Some(mem_map) = mem_hit {
            for (k, v) in mem_map.iter() {
                if base_map.insert(k.clone(), v.clone()).is_none() {
                    dirty = true;
                }
            }
        }
        remaining = next_remaining;

        if !remaining.is_empty() {
            if let Some(cached) = read_layer_cache(store, &layer.digest) {
                let mut map: FxHashMap<&str, &[u8; 32]> = FxHashMap::with_capacity_and_hasher(
                    cached.file_hashes.len(),
                    Default::default(),
                );
                for (p, h) in &cached.file_hashes {
                    map.insert(p.as_str(), h);
                }
                let mut unresolved = HashSet::new();
                for target in &remaining {
                    let norm = target.trim_start_matches("./").trim_start_matches('/');
                    if let Some(bytes) = map.get(target.as_str()).or_else(|| map.get(norm)) {
                        let hex = hex_encode(*bytes);
                        resolved.insert(target.clone(), hex.clone());
                        base_map.insert(target.clone(), hex.clone());
                        if target != norm {
                            base_map.insert(norm.to_string(), hex);
                        }
                        dirty = true;
                    } else {
                        unresolved.insert(target.clone());
                    }
                }
                remaining = unresolved;
            }
        }

        if !remaining.is_empty() {
            let blob = store.blob_path(&layer.digest);
            if let Ok(file) = File::open(&blob) {
                touch_blob_times(&blob);
                if let Ok(hashed) = hash_files_from_layer(
                    BufReader::with_capacity(IO_BUF_SIZE, file),
                    &layer.media_type,
                    &remaining,
                ) {
                    for (k, v) in hashed {
                        let norm = k.trim_start_matches("./").trim_start_matches('/');
                        if k != norm {
                            base_map.insert(norm.to_string(), v.clone());
                        }
                        base_map.insert(k.clone(), v.clone());
                        resolved.insert(k, v);
                        dirty = true;
                    }
                }
                remaining.clear();
            }
        }

        if !base_map.is_empty() {
            if dirty {
                write_diff_hash_cache(store, &layer.digest, &base_map);
            }
            if let Ok(mut cache) = diff_hash_cache.lock() {
                cache.put(layer.digest.clone(), Arc::new(base_map));
            }
        }
        if remaining.is_empty() {
            return Some(resolved);
        }
    }
    let (tar_path, index_cell) = if is_target {
        (target_tar, target_index_cell)
    } else {
        (base_tar, base_index_cell)
    };
    let archive_path = tar_path.as_deref()?;
    let reader = {
        let mut guard = index_cell.lock().ok()?;
        let index = guard
            .get_or_insert_with(|| TarIndex::build(archive_path).ok())
            .as_ref()?;
        open_tar_index_layer(index, &layer.digest).ok()?
    };
    hash_files_from_layer(
        BufReader::with_capacity(IO_BUF_SIZE, reader),
        &layer.media_type,
        paths,
    )
    .ok()
}

impl Analyzer {
    pub fn builder() -> AnalyzerBuilder {
        AnalyzerBuilder::default()
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.inner.http_client
    }

    /// Parse `image` and apply any configured `insecure_http` scheme override.
    pub fn resolve_image_info(&self, image: &str) -> ImageInfo {
        let mut info = parse_image_info(image);
        let trimmed = image.trim();
        let has_explicit_scheme = trimmed
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
            || trimmed
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case("https://"));
        if !is_local_registry(&info.registry) && !has_explicit_scheme {
            if let Some(host) = registry_host(&info.registry) {
                if self
                    .inner
                    .registries
                    .match_host(&host)
                    .is_some_and(|(_, rule)| rule.insecure_http)
                {
                    info.registry = format!("http://{host}/v2");
                }
            }
        }
        info
    }

    /// Validate whether `info` is permitted by this `Analyzer`'s local-source
    /// flags, `registry_allowlist`, and configured `registries`.
    pub fn check_allowed(&self, info: &ImageInfo) -> Result<()> {
        if is_local_registry(&info.registry) {
            let local_enabled = match info.registry.as_str() {
                REGISTRY_LOCAL_FILE => self.inner.allow_local_file,
                REGISTRY_LOCAL_DOCKER => self.inner.allow_local_docker,
                REGISTRY_LOCAL_PODMAN => self.inner.allow_local_podman,
                REGISTRY_LOCAL_CONTAINER => self.inner.allow_local_container,
                _ => false,
            };
            if !local_enabled {
                return Err(Error::LocalSourceDisabled {
                    source: info.registry.clone(),
                });
            }
        }
        if self.inner.registry_allowlist.is_empty() {
            if self.inner.block_private_registries && !is_local_registry(&info.registry) {
                let scheme = info
                    .registry
                    .split_once("://")
                    .map(|(s, _)| s)
                    .unwrap_or("https");
                let host = registry_host(&info.registry).unwrap_or_default();
                if self.inner.registries.allows_private_target(scheme, &host) {
                    return Ok(());
                }
                if !scheme.eq_ignore_ascii_case("https") || is_private_or_loopback_host(&host) {
                    return Err(Error::DisallowedRegistry { registry: host });
                }
            }
            return Ok(());
        }
        let id = if is_local_registry(&info.registry) {
            info.registry.clone()
        } else {
            registry_host(&info.registry).unwrap_or_default()
        }
        .to_ascii_lowercase();
        if self.inner.registry_allowlist.iter().any(|allowed| {
            allowed == &id
                || (!is_local_registry(&info.registry)
                    && match_host_specificity(allowed, &id).is_some())
        }) {
            return Ok(());
        }
        Err(Error::DisallowedRegistry { registry: id })
    }

    /// Analyze an image string (registry ref, `file://`, `docker://`, `podman://`).
    pub async fn analyze(
        &self,
        image: &str,
        opts: AnalyzeOptions,
    ) -> Result<Arc<DockerAnalyzeResult>> {
        let info = self.resolve_image_info(image);
        self.analyze_info(info, opts).await
    }

    /// Analyze a pre-parsed [`ImageInfo`].
    pub async fn analyze_info(
        &self,
        info: ImageInfo,
        opts: AnalyzeOptions,
    ) -> Result<Arc<DockerAnalyzeResult>> {
        self.check_allowed(&info)?;

        let is_local = is_local_registry(&info.registry);
        let rule_scope = (!is_local)
            .then(|| {
                registry_host(&info.registry)
                    .and_then(|host| self.inner.registries.auth_fingerprint(&host))
            })
            .flatten();
        let auth_scope = match (
            opts.credentials.as_ref().filter(|c| !c.is_empty()),
            rule_scope,
        ) {
            (Some(c), Some(fp)) => {
                sha256_hex(format!("{}:{}|{fp}", c.username, c.password).as_bytes())
            }
            (Some(c), None) => sha256_hex(format!("{}:{}", c.username, c.password).as_bytes()),
            (None, Some(fp)) => format!("rule:{fp}"),
            (None, None) => "anon".to_string(),
        };
        let key = format!(
            "{}|{}|{}|{}|{}|{}|{}",
            info.registry, info.user, info.name, info.tag, info.arch, opts.verify_dup, auth_scope
        );

        if !is_local && !opts.skip_memory_cache {
            if let Some(recent) = &self.inner.recent_analyses {
                let hit = recent
                    .lock()
                    .ok()
                    .and_then(|mut cache| cache.get(&key, Instant::now()));
                if let Some((result, result_lang)) = hit {
                    return Ok(in_lang(result, result_lang, opts.lang));
                }
            }
        }

        let use_singleflight = self.inner.singleflight_enabled
            && !opts.skip_memory_cache
            && opts.on_progress.is_none();

        if !use_singleflight {
            let lang = opts.lang;
            let ctx = self.inner.pipeline_context();
            let pipeline_opts = PipelineOptions {
                lang,
                verify_dup: opts.verify_dup,
                credentials: opts.credentials,
                on_progress: opts.on_progress,
            };
            let result = self
                .inner
                .run_in_slot(async move {
                    if opts.fallback_to_last_known {
                        analyze_or_last_known(&ctx, info, pipeline_opts).await
                    } else {
                        analyze_once(&ctx, info, pipeline_opts).await
                    }
                })
                .await?;
            if !is_local {
                remember_analysis(&self.inner, key, result.clone(), lang);
            }
            return Ok(result);
        }

        let fut = {
            let mut map = self.inner.in_flight.lock().await;
            if let Some(existing) = map.get(&key) {
                existing.clone()
            } else {
                let inner = self.inner.clone();
                let key_for_cleanup = key.clone();
                let lang = opts.lang;
                let fallback = opts.fallback_to_last_known;
                let verify_dup = opts.verify_dup;
                let credentials = opts.credentials;
                let tid = TRACE_ID
                    .try_with(clone_value_from_task_local)
                    .unwrap_or_default();
                let handle = tokio::spawn(TRACE_ID.scope(tid, async move {
                    let mut guard = InFlightGuard {
                        inner: inner.clone(),
                        key: Some(key_for_cleanup.clone()),
                    };
                    let ctx = inner.pipeline_context();
                    let pipeline_opts = PipelineOptions {
                        lang,
                        verify_dup,
                        credentials,
                        on_progress: None,
                    };
                    let res = inner
                        .run_in_slot(async move {
                            if fallback {
                                analyze_or_last_known(&ctx, info, pipeline_opts).await
                            } else {
                                analyze_once(&ctx, info, pipeline_opts).await
                            }
                        })
                        .await
                        .map(|r| (r, lang))
                        .map_err(|e| Arc::new(e.clone_for_waiter()));
                    if let (Ok((analysis, _)), false) = (&res, is_local) {
                        remember_analysis(&inner, key_for_cleanup.clone(), analysis.clone(), lang);
                    }
                    guard.key = None;
                    inner.in_flight.lock().await.remove(&key_for_cleanup);
                    res
                }));
                let shared = async move {
                    match handle.await {
                        Ok(res) => res,
                        Err(join_err) => Err(Arc::new(Error::Other {
                            message: format!("singleflight coordinator failed: {join_err}"),
                        })),
                    }
                }
                .boxed()
                .shared();
                map.insert(key, shared.clone());
                shared
            }
        };

        let (result, flight_lang) = fut.await.map_err(|e| e.clone_for_waiter())?;
        Ok(in_lang(result, flight_lang, opts.lang))
    }

    /// Lightweight preview of a registry image from manifest + config alone.
    pub async fn preview(&self, image: &str, opts: PreviewOptions) -> Result<ImagePreview> {
        let info = self.resolve_image_info(image);
        self.preview_info(info, opts).await
    }

    pub async fn preview_info(
        &self,
        info: ImageInfo,
        opts: PreviewOptions,
    ) -> Result<ImagePreview> {
        self.check_allowed(&info)?;
        let ctx = self.inner.pipeline_context();
        preview_image(&ctx, info, opts.credentials).await
    }

    /// Compare two images concurrently (singleflight still deduplicates any
    /// shared layers) and compute their [`ImageDiff`].
    /// Compare two images (fetching/analyzing them in parallel) with default [`DiffOptions`].
    pub async fn diff(&self, base: &str, target: &str, opts: AnalyzeOptions) -> Result<ImageDiff> {
        self.diff_with_options(base, target, opts, DiffOptions::default())
            .await
    }

    /// Compare two images (fetching/analyzing them in parallel) with explicit [`DiffOptions`].
    pub async fn diff_with_options(
        &self,
        base: &str,
        target: &str,
        analyze_opts: AnalyzeOptions,
        diff_opts: DiffOptions,
    ) -> Result<ImageDiff> {
        let base_info = self.resolve_image_info(base);
        let target_info = self.resolve_image_info(target);
        self.check_allowed(&base_info)?;
        self.check_allowed(&target_info)?;

        let (base_res, target_res) = try_join(
            self.analyze_info(base_info, analyze_opts.clone()),
            self.analyze_info(target_info, analyze_opts),
        )
        .await?;
        self.compute_diff(base, target, base_res, target_res, diff_opts)
            .await
    }

    /// Recompute [`ImageDiff`] from already-analyzed results while verifying
    /// same-size regular file contents against locally available layer blobs or
    /// `file://` archives.
    pub async fn compute_diff(
        &self,
        base_ref: &str,
        target_ref: &str,
        base_res: Arc<DockerAnalyzeResult>,
        target_res: Arc<DockerAnalyzeResult>,
        diff_opts: DiffOptions,
    ) -> Result<ImageDiff> {
        let base_info = parse_image_info(base_ref);
        let target_info = parse_image_info(target_ref);
        let base_tar = (base_info.registry == REGISTRY_LOCAL_FILE
            && self.check_allowed(&base_info).is_ok())
        .then_some(base_info.name);
        let target_tar = (target_info.registry == REGISTRY_LOCAL_FILE
            && self.check_allowed(&target_info).is_ok())
        .then_some(target_info.name);
        let store = self.inner.store.clone();
        let inner_for_diff = self.inner.clone();

        tokio::task::spawn_blocking(move || {
            let base_index_cell: StdMutex<Option<Option<TarIndex>>> = StdMutex::new(None);
            let target_index_cell: StdMutex<Option<Option<TarIndex>>> = StdMutex::new(None);
            diff_images_with_batch_opener(&base_res, &target_res, &diff_opts, true, |jobs| {
                let mut out: Vec<Option<HashMap<String, String>>> = vec![None; jobs.len()];
                if jobs.is_empty() {
                    return out;
                }
                let next = AtomicUsize::new(0);
                let workers = num_cpus_get().max(1).min(jobs.len());
                let results_mutex = StdMutex::new(&mut out);
                thread::scope(|scope| {
                    for _ in 0..workers {
                        scope.spawn(|| {
                            let mut local: Vec<(usize, Option<HashMap<String, String>>)> =
                                Vec::new();
                            loop {
                                let idx = next.fetch_add(1, Ordering::Relaxed);
                                let Some(&(is_target, _, layer, ref paths)) = jobs.get(idx) else {
                                    break;
                                };
                                let res = hash_diff_layer_job(
                                    &store,
                                    &inner_for_diff.diff_hash_cache,
                                    is_target,
                                    layer,
                                    paths,
                                    &base_tar,
                                    &target_tar,
                                    &base_index_cell,
                                    &target_index_cell,
                                );
                                local.push((idx, res));
                            }
                            if let Ok(mut guard) = results_mutex.lock() {
                                for (idx, val) in local {
                                    guard[idx] = val;
                                }
                            }
                        });
                    }
                });
                out
            })
        })
        .await
        .map_err(|e| Error::Other {
            message: format!("diff task failed: {e}"),
        })
    }

    /// Read a file's full bytes (up to `max_bytes`) from a cached layer blob.
    pub fn read_file(
        &self,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>> {
        let path = self.layer_blob_path(layer_digest)?;
        let file = File::open(&path).context(IoSnafu {})?;
        touch_blob_times(&path);
        get_file_content_from_layer(
            BufReader::with_capacity(IO_BUF_SIZE, file),
            media_type,
            file_path,
            max_bytes,
        )
    }

    /// Stream a file's bytes (up to `max_bytes`) in chunks from a cached layer blob.
    pub fn stream_file<F>(
        &self,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
        max_bytes: u64,
        on_chunk: F,
    ) -> Result<()>
    where
        F: FnMut(&[u8]) -> Result<()>,
    {
        let path = self.layer_blob_path(layer_digest)?;
        let file = File::open(&path).context(IoSnafu {})?;
        touch_blob_times(&path);
        stream_file_from_layer(
            BufReader::with_capacity(IO_BUF_SIZE, file),
            media_type,
            file_path,
            max_bytes,
            on_chunk,
        )
    }

    /// Read up to `limit` bytes from the start of a file inside a cached layer blob.
    pub fn read_file_head(
        &self,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
        limit: u64,
    ) -> Result<(Vec<u8>, u64)> {
        let path = self.layer_blob_path(layer_digest)?;
        let file = File::open(&path).context(IoSnafu {})?;
        touch_blob_times(&path);
        get_file_head_from_layer(
            BufReader::with_capacity(IO_BUF_SIZE, file),
            media_type,
            file_path,
            limit,
        )
    }

    fn open_local_layer_reader(
        &self,
        archive_path: &str,
        layer_digest: &str,
    ) -> Result<BufReader<LocalLayerReader>> {
        let info = ImageInfo {
            registry: REGISTRY_LOCAL_FILE.to_string(),
            name: archive_path.to_string(),
            ..Default::default()
        };
        self.check_allowed(&info)?;
        if is_safe_blob_id(layer_digest) {
            let blob = self.inner.store.blob_path(layer_digest);
            if let Ok(file) = File::open(&blob) {
                touch_blob_times(&blob);
                return Ok(BufReader::with_capacity(
                    IO_BUF_SIZE,
                    LocalLayerReader::Blob(file),
                ));
            }
        }
        let index = TarIndex::build(archive_path)?;
        let reader = open_tar_index_layer(&index, layer_digest)?;
        Ok(BufReader::with_capacity(
            IO_BUF_SIZE,
            LocalLayerReader::Entry(reader),
        ))
    }

    /// Read a file's full bytes (up to `max_bytes`) from a layer inside a local `file://` archive or directory.
    pub fn read_local_file(
        &self,
        archive_path: &str,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>> {
        let reader = self.open_local_layer_reader(archive_path, layer_digest)?;
        get_file_content_from_layer(
            reader,
            media_type,
            file_path.trim_start_matches('/'),
            max_bytes,
        )
    }

    /// Read up to `limit` bytes from the start of a file inside a local `file://` archive or directory layer.
    pub fn read_local_file_head(
        &self,
        archive_path: &str,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
        limit: u64,
    ) -> Result<(Vec<u8>, u64)> {
        let reader = self.open_local_layer_reader(archive_path, layer_digest)?;
        get_file_head_from_layer(reader, media_type, file_path.trim_start_matches('/'), limit)
    }

    /// Check whether a layer blob file currently exists in this analyzer's cache.
    pub fn has_layer_blob(&self, layer_digest: &str) -> bool {
        is_safe_blob_id(layer_digest) && self.inner.store.blob_path(layer_digest).is_file()
    }

    /// Resolve a validated layer blob path inside this analyzer's cache.
    pub fn layer_blob_path(&self, layer_digest: &str) -> Result<PathBuf> {
        if !is_safe_blob_id(layer_digest) {
            return Err(Error::InvalidDigest {
                digest: layer_digest.to_string(),
            });
        }
        Ok(self.inner.store.blob_path(layer_digest))
    }

    /// Invalidate cached manifest and in-memory analysis entries for an image reference.
    pub fn invalidate(&self, image: &str) {
        let info = self.resolve_image_info(image);
        self.invalidate_info(&info);
    }

    pub fn invalidate_info(&self, info: &ImageInfo) {
        self.inner.registry_caches.invalidate_manifest(info);
        if let Some(recent) = &self.inner.recent_analyses {
            let prefix = format!(
                "{}|{}|{}|{}|",
                info.registry, info.user, info.name, info.tag
            );
            if let Ok(mut cache) = recent.lock() {
                cache.remove_prefix(&prefix);
            }
        }
    }

    /// Run TTL expiration and layer size-limit eviction on this analyzer's disk caches.
    pub async fn cleanup_caches(&self) -> Result<CleanupStats> {
        if let Some(recent) = &self.inner.recent_analyses {
            if let Ok(mut cache) = recent.lock() {
                cache.purge_expired(Instant::now());
            }
        }
        self.inner.store.cleanup().await
    }
}

struct InFlightGuard {
    inner: Arc<AnalyzerInner>,
    key: Option<String>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            let inner = self.inner.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    inner.in_flight.lock().await.remove(&key);
                });
            }
        }
    }
}

fn count_tree_nodes(trees: &[Vec<FileTreeItem>]) -> usize {
    fn count_items(items: &[FileTreeItem]) -> usize {
        items
            .iter()
            .map(|item| 1 + count_items(&item.children))
            .sum()
    }
    trees.iter().map(|root| count_items(root)).sum()
}

fn remember_analysis(
    inner: &Arc<AnalyzerInner>,
    key: String,
    result: Arc<DockerAnalyzeResult>,
    lang: Lang,
) {
    let Some(recent) = &inner.recent_analyses else {
        return;
    };
    let weight = count_tree_nodes(&result.file_tree_list).max(1);
    let should_spawn = {
        let Ok(mut cache) = recent.lock() else {
            return;
        };
        cache.put_weighted(key, (result, lang), weight, Instant::now());
        inner
            .purge_scheduled
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    };
    if should_spawn {
        let ttl = inner.memory_cache_ttl;
        let weak = Arc::downgrade(inner);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(ttl).await;
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let Some(recent) = &inner.recent_analyses else {
                    inner.purge_scheduled.store(false, Ordering::Release);
                    break;
                };
                let Ok(mut cache) = recent.lock() else {
                    inner.purge_scheduled.store(false, Ordering::Release);
                    break;
                };
                cache.purge_expired(Instant::now());
                if cache.is_empty() {
                    inner.purge_scheduled.store(false, Ordering::Release);
                    break;
                }
            }
        });
    }
}

fn in_lang(
    result: Arc<DockerAnalyzeResult>,
    result_lang: Lang,
    lang: Lang,
) -> Arc<DockerAnalyzeResult> {
    if result_lang == lang {
        return result;
    }
    let mut owned = result.as_ref().clone();
    owned.recommendations = build_recommendations(&owned, lang);
    Arc::new(owned)
}

// rustls 0.23.48+ deprecates `ring::default_provider` (no PQ KX); keep `ring`
// (already linked for SHA-256/HMAC) to avoid `aws-lc-sys` C/CMake/NASM in musl/cross builds.
#[allow(deprecated)]
fn ensure_rustls_provider() {
    if CryptoProvider::get_default().is_none() {
        let _ = default_provider().install_default();
    }
}

fn build_default_http_client() -> Result<Client> {
    ensure_rustls_provider();
    Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(32)
        .build()
        .map_err(|e| Error::Other {
            message: format!("failed to build HTTP client: {e}"),
        })
}

fn build_registry_http_client(rule: Option<&RegistryRule>) -> Result<Client> {
    ensure_rustls_provider();
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(32)
        .redirect(RedirectPolicy::none());
    if let Some(rule) = rule {
        if rule.insecure_skip_tls_verify {
            builder = builder.danger_accept_invalid_certs(true);
        }
        if let Some(ca_path) = rule
            .ca_cert
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let pem_bytes = fs::read(ca_path).map_err(|e| Error::InvalidConfig {
                message: format!("failed to read ca_cert {ca_path}: {e}"),
            })?;
            let certs =
                Certificate::from_pem_bundle(&pem_bytes).map_err(|e| Error::InvalidConfig {
                    message: format!("invalid PEM in ca_cert {ca_path}: {e}"),
                })?;
            if certs.is_empty() {
                return Err(Error::InvalidConfig {
                    message: format!("no certificates found in ca_cert {ca_path}"),
                });
            }
            for cert in certs {
                builder = builder.add_root_certificate(cert);
            }
        }
    }
    builder.build().map_err(|e| Error::Other {
        message: format!("failed to build registry HTTP client: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_analyzer_blocks_local_sources() {
        let analyzer = Analyzer::builder().build().unwrap();
        assert!(analyzer
            .check_allowed(&parse_image_info("file:///tmp/a.tar"))
            .unwrap_err()
            .is_forbidden());
        assert!(analyzer
            .check_allowed(&parse_image_info("docker://redis:alpine"))
            .unwrap_err()
            .is_forbidden());
        assert!(analyzer
            .check_allowed(&parse_image_info("podman://app:dev"))
            .unwrap_err()
            .is_forbidden());
        assert!(analyzer
            .check_allowed(&parse_image_info("container://redis:8.10"))
            .unwrap_err()
            .is_forbidden());
        assert!(analyzer
            .check_allowed(&parse_image_info("redis:alpine"))
            .is_ok());
    }

    #[test]
    fn allowlist_and_local_source_policies_compose() {
        let analyzer = Analyzer::builder()
            .registry_allowlist(["ghcr.io", "local-file", "local-container"])
            .build()
            .unwrap();
        assert!(analyzer
            .check_allowed(&parse_image_info("ghcr.io/org/app:1"))
            .is_ok());
        assert!(analyzer
            .check_allowed(&parse_image_info("file:///tmp/a.tar"))
            .is_ok());
        assert!(analyzer
            .check_allowed(&parse_image_info("container://redis:8.10"))
            .is_ok());
        assert!(matches!(
            analyzer.check_allowed(&parse_image_info("redis:alpine")),
            Err(Error::DisallowedRegistry { .. })
        ));
        assert!(matches!(
            analyzer.check_allowed(&parse_image_info("docker://redis:alpine")),
            Err(Error::LocalSourceDisabled { .. })
        ));
        let container_only = Analyzer::builder()
            .allow_local_container(true)
            .build()
            .unwrap();
        assert!(container_only
            .check_allowed(&parse_image_info("container://redis:8.10"))
            .is_ok());
        let all_local = Analyzer::builder()
            .allow_local_sources(true)
            .build()
            .unwrap();
        assert!(all_local
            .check_allowed(&parse_image_info("container://redis:8.10"))
            .is_ok());
    }

    #[test]
    fn read_file_rejects_unsafe_digest() {
        let analyzer = Analyzer::builder().build().unwrap();
        let err = analyzer
            .read_file("../../etc/passwd", "tar", "etc/passwd", 1024)
            .unwrap_err();
        assert!(matches!(err, Error::InvalidDigest { .. }));
    }

    #[tokio::test]
    async fn run_in_slot_caps_how_many_tasks_run_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        async fn peak_concurrency(limit: Option<usize>) -> usize {
            let mut builder = Analyzer::builder();
            if let Some(n) = limit {
                builder = builder.max_concurrent_analyses(n);
            }
            let analyzer = builder.build().unwrap();
            let running = Arc::new(AtomicUsize::new(0));
            let peak = Arc::new(AtomicUsize::new(0));
            let tasks: Vec<_> = (0..8)
                .map(|_| {
                    let (inner, running, peak) =
                        (analyzer.inner.clone(), running.clone(), peak.clone());
                    tokio::spawn(async move {
                        inner
                            .run_in_slot(async {
                                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                                peak.fetch_max(now, Ordering::SeqCst);
                                tokio::time::sleep(Duration::from_millis(20)).await;
                                running.fetch_sub(1, Ordering::SeqCst);
                            })
                            .await;
                    })
                })
                .collect();
            for task in tasks {
                task.await.unwrap();
            }
            peak.load(Ordering::SeqCst)
        }

        assert_eq!(peak_concurrency(Some(1)).await, 1);
        assert_eq!(peak_concurrency(Some(3)).await, 3);
        assert_eq!(peak_concurrency(None).await, 8);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dropped_singleflight_caller_does_not_leak_in_flight_or_slot() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            drop(listener);
            let mut buf = [0u8; 512];
            let _ = socket.read(&mut buf).await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            let _ = socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
        });

        let analyzer = Analyzer::builder()
            .singleflight(true)
            .max_concurrent_analyses(1)
            .build()
            .unwrap();
        let info = ImageInfo {
            registry: format!("http://{addr}/v2"),
            user: "org".into(),
            name: "app".into(),
            tag: "v1".into(),
            arch: "amd64".into(),
        };

        // Caller drops the future before the server answers.
        let timed_out = tokio::time::timeout(
            Duration::from_millis(5),
            analyzer.analyze_info(info, AnalyzeOptions::default()),
        )
        .await;
        assert!(timed_out.is_err());

        server.await.unwrap();
        for _ in 0..100 {
            if analyzer.inner.in_flight.lock().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(analyzer.inner.in_flight.lock().await.is_empty());

        // The single concurrency slot must have been released too.
        let acquired = tokio::time::timeout(
            Duration::from_millis(100),
            analyzer.inner.run_in_slot(async { true }),
        )
        .await;
        assert!(acquired.unwrap());
    }

    #[test]
    fn block_private_registries_rejects_ssrf_targets_and_allows_public_hosts() {
        let analyzer = Analyzer::builder()
            .block_private_registries(true)
            .build()
            .unwrap();

        for blocked in [
            "169.254.169.254/latest/meta-data:v1",
            "10.0.0.5:5000/app:latest",
            "127.0.0.1:5000/app:latest",
            "localhost:5000/app:latest",
            "metadata.google.internal/app:v1",
            "192.168.1.10/app:v1",
        ] {
            let err = analyzer
                .check_allowed(&parse_image_info(blocked))
                .unwrap_err();
            assert!(err.is_forbidden(), "expected forbidden for {blocked}");
        }

        for allowed in ["redis:alpine", "ghcr.io/org/app:v1", "quay.io/org/app:v1"] {
            assert!(
                analyzer.check_allowed(&parse_image_info(allowed)).is_ok(),
                "expected {allowed} to be allowed"
            );
        }
    }
}
