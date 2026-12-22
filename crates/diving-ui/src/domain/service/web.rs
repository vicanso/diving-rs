//! Web backend querying `diving-web` HTTP APIs over `nsh_core::element::fetch`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use diving_model::{
    DiffOptions, DockerAnalyzeResult, FilePreviewKind, FilePreviewResponse, ImageDiff,
    ImagePreview, Lang, PREVIEW_RICH_LIMIT,
};
use nsh_core::element::HttpResponse;
use nsh_core::platform::{HttpCache, HttpRequest};
use nsh_core::prelude::*;
use serde::Deserialize;

use crate::domain::launch::{
    encode_query_component, format_base_layer_mode_param, resolve_api_base, resolve_mcp_endpoint,
};
use crate::domain::model::{FilePreviewContent, ImageSourceKind, image_source_kind};
use crate::domain::treemap::{FsNode, build_final_tree};

use super::{
    AnalyzeMessage, AnalyzeTaskHandle, DiffMessage, DiffRunResult, ServerInfo, ServiceError,
    format_image_target,
};

#[derive(Deserialize)]
struct ApiErrorBody {
    #[serde(default)]
    message: String,
    #[serde(default)]
    category: String,
}

struct WebBackendInner {
    explicit_page_url: Option<String>,
    api_token: StdRwLock<Option<String>>,
    cached_api_base: StdRwLock<Option<String>>,
}

/// Asynchronous HTTP backend talking to `diving-web` via NSH's platform `fetch`.
#[derive(Clone)]
pub(super) struct WebBackend {
    inner: Arc<WebBackendInner>,
}

impl WebBackend {
    pub(super) fn new(explicit_page_url: Option<String>) -> Self {
        let initial_base = explicit_page_url.as_deref().and_then(resolve_api_base);
        Self {
            inner: Arc::new(WebBackendInner {
                explicit_page_url,
                api_token: StdRwLock::new(None),
                cached_api_base: StdRwLock::new(initial_base),
            }),
        }
    }

    pub(super) fn set_api_token(&self, token: Option<String>) {
        let cleaned = token.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        *self
            .inner
            .api_token
            .write()
            .unwrap_or_else(|e| e.into_inner()) = cleaned;
    }

    pub(super) fn api_token(&self) -> Option<String> {
        self.inner
            .api_token
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn resolved_api_base_sync(&self) -> Option<String> {
        if let Some(cached) = self
            .inner
            .cached_api_base
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return Some(cached.clone());
        }
        self.inner
            .explicit_page_url
            .as_deref()
            .and_then(resolve_api_base)
    }

    async fn resolve_api_base_async(&self) -> Result<String, ServiceError> {
        if let Some(base) = self.resolved_api_base_sync() {
            return Ok(base);
        }
        let page_url = app_url().await.ok_or_else(|| {
            ServiceError::Message("unable to read page URL for API base resolution".to_owned())
        })?;
        let base = resolve_api_base(&page_url).ok_or_else(|| {
            ServiceError::Message(format!(
                "invalid page URL for API base resolution: {page_url}"
            ))
        })?;
        *self
            .inner
            .cached_api_base
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(base.clone());
        Ok(base)
    }

    async fn send_get(&self, url: String) -> Result<HttpResponse, ServiceError> {
        let mut req = HttpRequest::get(url).cache(HttpCache::NoStore);
        if let Some(token) = self.api_token() {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        let resp = fetch(req).await.map_err(ServiceError::Message)?;
        if resp.ok() {
            return Ok(resp);
        }
        let parsed = serde_json::from_slice::<ApiErrorBody>(&resp.body).ok();
        let message = parsed
            .as_ref()
            .map(|e| e.message.trim().to_owned())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| format!("HTTP {}", resp.status()));
        let category = parsed
            .map(|e| e.category.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if resp.status() == 401 && (category.is_empty() || category == "auth") {
            return Err(ServiceError::Unauthorized(message));
        }
        Err(ServiceError::Message(message))
    }

    pub(super) fn fetch_server_info(
        &self,
        owner: Owner,
        on_done: impl FnOnce(Result<ServerInfo, ServiceError>) + 'static,
    ) {
        let this = self.clone();
        owner.run(|| {
            drop(spawn(async move {
                let res = async {
                    let base = this.resolve_api_base_async().await?;
                    let resp = this.send_get(format!("{base}latest-images")).await?;
                    serde_json::from_slice::<ServerInfo>(&resp.body)
                        .map_err(|err| ServiceError::Message(err.to_string()))
                }
                .await;
                on_done(res);
            }));
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_analyze_with_options(
        &self,
        owner: Owner,
        image: String,
        arch: Option<String>,
        lang: Lang,
        verify_dup: bool,
        _skip_memory_cache: bool,
        _fallback_to_last_known: bool,
        on_msg: impl FnMut(AnalyzeMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        let target = format_image_target(&image, arch.as_deref());
        let lang_code = lang_query_value(lang);
        let no_verify = if verify_dup { "" } else { "&noVerifyDup=true" };
        let analyze_query = format!(
            "analyze?image={}&lang={lang_code}{no_verify}",
            encode_query_component(&target)
        );

        let is_registry = image_source_kind(&target) == ImageSourceKind::Registry;
        let cancelled = Rc::new(Cell::new(false));
        let done = Rc::new(Cell::new(false));
        let cb = Rc::new(RefCell::new(on_msg));
        let mut ui_tasks = Vec::with_capacity(2);

        let main_this = self.clone();
        let main_done = Rc::clone(&done);
        let main_cancelled = Rc::clone(&cancelled);
        let main_cb = Rc::clone(&cb);
        let main_task = owner.run(|| {
            spawn(async move {
                let res: Result<DockerAnalyzeResult, ServiceError> = async {
                    let base = main_this.resolve_api_base_async().await?;
                    let resp = main_this.send_get(format!("{base}{analyze_query}")).await?;
                    serde_json::from_slice::<DockerAnalyzeResult>(&resp.body)
                        .map_err(|err| ServiceError::Message(err.to_string()))
                }
                .await;
                if main_cancelled.get() {
                    return;
                }
                main_done.set(true);
                match res {
                    Ok(result) => {
                        (main_cb.borrow_mut())(AnalyzeMessage::Finished(Arc::new(result)));
                    }
                    Err(ServiceError::Unauthorized(msg)) => {
                        (main_cb.borrow_mut())(AnalyzeMessage::Unauthorized(msg));
                    }
                    Err(ServiceError::Message(msg)) => {
                        (main_cb.borrow_mut())(AnalyzeMessage::Failed(msg));
                    }
                }
            })
        });
        ui_tasks.push(main_task);

        if is_registry {
            let preview_this = self.clone();
            let preview_done = Rc::clone(&done);
            let preview_cancelled = Rc::clone(&cancelled);
            let preview_cb = Rc::clone(&cb);
            let preview_query = format!("manifest?image={}", encode_query_component(&target));
            let preview_task = owner.run(|| {
                set_timeout(Duration::from_millis(500), move || {
                    if preview_cancelled.get() || preview_done.get() {
                        return;
                    }
                    owner.run(|| {
                        drop(spawn(async move {
                            let Ok(base) = preview_this.resolve_api_base_async().await else {
                                return;
                            };
                            let Ok(resp) = preview_this
                                .send_get(format!("{base}{preview_query}"))
                                .await
                            else {
                                return;
                            };
                            if preview_cancelled.get() || preview_done.get() {
                                return;
                            }
                            if let Ok(preview) = serde_json::from_slice::<ImagePreview>(&resp.body)
                            {
                                (preview_cb.borrow_mut())(AnalyzeMessage::Preview(preview));
                            }
                        }));
                    });
                })
            });
            ui_tasks.push(preview_task);
        }

        AnalyzeTaskHandle {
            #[cfg(not(target_arch = "wasm32"))]
            tokio_tasks: Vec::new(),
            ui_tasks,
            cancelled: Some(cancelled),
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
        _skip_memory_cache: bool,
        mut on_msg: impl FnMut(DiffMessage) + 'static,
    ) -> AnalyzeTaskHandle {
        let base_ref = format_image_target(&base_image, base_arch.as_deref());
        let target_ref = format_image_target(&target_image, target_arch.as_deref());
        let query = diff_query(&base_ref, &target_ref, diff_opts, lang);
        let cancelled = Rc::new(Cell::new(false));
        let cancel_flag = Rc::clone(&cancelled);
        let this = self.clone();

        let ui_task = owner.run(|| {
            spawn(async move {
                let res = this.fetch_diff(&query).await;
                if cancel_flag.get() {
                    return;
                }
                let msg = match res {
                    Ok(diff) => DiffRunResult::Ready {
                        diff,
                        base: None,
                        target: None,
                    },
                    Err(ServiceError::Unauthorized(err)) => DiffRunResult::Unauthorized(err),
                    Err(ServiceError::Message(err)) => DiffRunResult::BaseFailed(err),
                };
                on_msg(DiffMessage::Finished(msg));
            })
        });

        AnalyzeTaskHandle {
            #[cfg(not(target_arch = "wasm32"))]
            tokio_tasks: Vec::new(),
            ui_tasks: vec![ui_task],
            cancelled: Some(cancelled),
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
        diff_opts: DiffOptions,
        lang: Lang,
        on_done: impl FnOnce(Result<Arc<ImageDiff>, ServiceError>) + 'static,
    ) -> AnalyzeTaskHandle {
        let base_ref = format_image_target(&base_image, base_arch.as_deref());
        let target_ref = format_image_target(&target_image, target_arch.as_deref());
        let query = diff_query(&base_ref, &target_ref, diff_opts, lang);
        let cancelled = Rc::new(Cell::new(false));
        let cancel_flag = Rc::clone(&cancelled);
        let this = self.clone();

        let ui_task = owner.run(|| {
            spawn(async move {
                let res = this.fetch_diff(&query).await;
                if cancel_flag.get() {
                    return;
                }
                on_done(res);
            })
        });

        AnalyzeTaskHandle {
            #[cfg(not(target_arch = "wasm32"))]
            tokio_tasks: Vec::new(),
            ui_tasks: vec![ui_task],
            cancelled: Some(cancelled),
        }
    }

    async fn fetch_diff(&self, query: &str) -> Result<Arc<ImageDiff>, ServiceError> {
        let base = self.resolve_api_base_async().await?;
        let resp = self.send_get(format!("{base}{query}")).await?;
        let diff = serde_json::from_slice::<ImageDiff>(&resp.body)
            .map_err(|err| ServiceError::Message(err.to_string()))?;
        Ok(Arc::new(diff))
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
        let this = self.clone();
        let file_query = file_params_query(&image_ref, &layer_digest, &media_type, &file_path);
        owner.run(|| {
            drop(spawn(async move {
                let res: Result<FilePreviewContent, ServiceError> = async {
                    let base = this.resolve_api_base_async().await?;
                    let resp = this
                        .send_get(format!("{base}file-preview?{file_query}"))
                        .await?;
                    let mut preview = serde_json::from_slice::<FilePreviewResponse>(&resp.body)
                        .map_err(|err| ServiceError::Message(err.to_string()))?;
                    let image_data_uri = if preview.kind == FilePreviewKind::Image
                        && !preview.truncated
                        && preview.size <= PREVIEW_RICH_LIMIT
                        && let Some(meta) = preview.image.as_ref()
                        && !meta.mime.is_empty()
                    {
                        if let Some(inline_uri) = preview.data_uri.take() {
                            Some(inline_uri)
                        } else {
                            match this.send_get(format!("{base}file?{file_query}")).await {
                                Ok(file_resp) => {
                                    let encoded = STANDARD.encode(&file_resp.body);
                                    Some(format!("data:{};base64,{encoded}", meta.mime))
                                }
                                Err(_) => None,
                            }
                        }
                    } else {
                        None
                    };
                    Ok(FilePreviewContent::from_response(preview, image_data_uri))
                }
                .await;
                on_done(res);
            }));
        });
    }

    pub(super) fn build_final_tree_async(
        &self,
        owner: Owner,
        res: Arc<DockerAnalyzeResult>,
        on_done: impl FnOnce(Arc<FsNode>) + 'static,
    ) {
        owner.run(|| {
            drop(set_timeout(Duration::from_millis(0), move || {
                let tree = Arc::new(build_final_tree(&res.file_tree_list));
                on_done(tree);
            }));
        });
    }

    pub(super) fn build_file_download_url(
        &self,
        image_ref: &str,
        layer_digest: &str,
        media_type: &str,
        file_path: &str,
    ) -> Option<String> {
        let base = self.resolved_api_base_sync()?;
        let query = file_params_query(image_ref, layer_digest, media_type, file_path);
        Some(format!("{base}file?{query}"))
    }

    pub(super) fn resolve_file_download_url(
        &self,
        owner: Owner,
        image_ref: String,
        layer_digest: String,
        media_type: String,
        file_path: String,
        on_done: impl FnOnce(Result<String, ServiceError>) + 'static,
    ) {
        let this = self.clone();
        let query = file_params_query(&image_ref, &layer_digest, &media_type, &file_path);
        owner.run(|| {
            drop(spawn(async move {
                let res = this
                    .resolve_api_base_async()
                    .await
                    .map(|base| format!("{base}file?{query}"));
                on_done(res);
            }));
        });
    }

    pub(super) fn resolve_mcp_endpoint(
        &self,
        owner: Owner,
        on_done: impl FnOnce(Option<(String, String)>) + 'static,
    ) {
        let explicit = self.inner.explicit_page_url.clone();
        owner.run(|| {
            drop(spawn(async move {
                let page = match explicit {
                    Some(url) => Some(url),
                    None => app_url().await,
                };
                on_done(page.as_deref().and_then(resolve_mcp_endpoint));
            }));
        });
    }

    pub(super) fn probe_mcp_host(
        &self,
        owner: Owner,
        endpoint: String,
        on_done: impl FnOnce(bool) + 'static,
    ) {
        owner.run(|| {
            drop(spawn(async move {
                let req = HttpRequest::post(
                    endpoint,
                    br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_vec(),
                )
                .cache(HttpCache::NoStore)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2025-06-18");
                let blocked = matches!(fetch(req).await, Ok(resp) if resp.status() == 403);
                on_done(blocked);
            }));
        });
    }
}

fn lang_query_value(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Zh => "zh",
    }
}

fn diff_query(base_ref: &str, target_ref: &str, diff_opts: DiffOptions, lang: Lang) -> String {
    let mode = format_base_layer_mode_param(diff_opts.base_layer_mode);
    let lang_code = lang_query_value(lang);
    let verify = if diff_opts.verify_content {
        ""
    } else {
        "&verifyContent=false"
    };
    format!(
        "diff?base={}&target={}&baseLayerMode={}&lang={lang_code}{verify}",
        encode_query_component(base_ref),
        encode_query_component(target_ref),
        encode_query_component(&mode),
    )
}

fn file_params_query(
    image_ref: &str,
    layer_digest: &str,
    media_type: &str,
    file_path: &str,
) -> String {
    let mut query = format!(
        "digest={}&mediaType={}&file={}",
        encode_query_component(layer_digest),
        encode_query_component(media_type),
        encode_query_component(file_path.trim_start_matches('/')),
    );
    if image_source_kind(image_ref) == ImageSourceKind::LocalFile {
        query.push_str("&image=");
        query.push_str(&encode_query_component(image_ref));
    }
    query
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::Mutex;
    use std::time::SystemTime;

    use diving_model::{BaseLayerMode, ImageLayer, ImagePreviewMeta};
    use nsh_core::element::{
        AnyValue, Children, Component, NoEvent, PropError, PropSpec, Props, Scope, Slot, TsTypes,
    };
    use nsh_engine::{Clock, EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, StubNetwork, StubResponse, windowed_root_with};

    use super::*;
    use crate::domain::DivingService;
    use crate::ui::app_tokens;

    type TestAction = Box<dyn FnOnce(DivingService, Owner, Signal<String>) + Send>;

    #[derive(Clone, Default)]
    struct WebHarnessProps {
        origin: String,
        action: Arc<Mutex<Option<TestAction>>>,
    }

    impl PartialEq for WebHarnessProps {
        fn eq(&self, other: &Self) -> bool {
            self.origin == other.origin && Arc::ptr_eq(&self.action, &other.action)
        }
    }

    impl Props for WebHarnessProps {
        fn spec(_: &mut TsTypes) -> Vec<PropSpec> {
            Vec::new()
        }

        fn initial() -> Self {
            Self::default()
        }

        fn set(&mut self, _: &str, _: Option<AnyValue>) -> Result<bool, PropError> {
            Ok(false)
        }

        fn set_slot(&mut self, _: &str, _: Option<Slot>) -> bool {
            false
        }

        fn set_children(&mut self, _: Children) -> bool {
            false
        }
    }

    struct WebBackendHarness;

    impl Component for WebBackendHarness {
        type Props = WebHarnessProps;
        type Event = NoEvent;

        fn view(props: Self::Props, _: Scope<Self::Event>) -> impl IntoElement {
            let status = signal("pending".to_owned());
            let owner = Owner::current();
            if let Some(action) = props
                .action
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                let service = DivingService::web_with_origin(props.origin);
                action(service, owner, status);
            }
            view().child(dynamic(move || {
                let mut col = view().flex_col();
                for line in status.get().split('\n') {
                    col = col.child(text(line.to_owned()));
                }
                col
            }))
        }
    }

    fn stub_json(status: u16, json: &[u8]) -> StubResponse {
        let mut resp = StubResponse::default();
        resp.status = status;
        resp.headers = vec![("content-type".to_owned(), "application/json".to_owned())];
        resp.body = json.to_vec();
        resp
    }

    fn run_harness(
        origin: &str,
        routes: Vec<(String, StubResponse)>,
        clock: Clock,
        action: TestAction,
    ) -> (Headless, Arc<StubNetwork>) {
        let origin = origin.to_owned();
        let action_slot = Arc::new(Mutex::new(Some(action)));
        let root = windowed_root_with::<WebBackendHarness>(move || WebHarnessProps {
            origin: origin.clone(),
            action: Arc::clone(&action_slot),
        })
        .tokens(app_tokens());
        let network = Arc::new(
            StubNetwork::new(routes.into_iter().collect::<HashMap<_, _>>())
                .with_clock(clock.clone()),
        );
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(600.0)),
            clock,
            network: Some(network.clone()),
            ..EngineConfig::new(root)
        };
        let app = Headless::start(config).expect("start WebBackend harness");
        (app, network)
    }

    #[test]
    fn analyze_sends_bearer_token_and_returns_result() {
        let payload = DockerAnalyzeResult {
            name: "redis:alpine".to_owned(),
            arch: "amd64".to_owned(),
            size: 1024,
            total_size: 2048,
            ..Default::default()
        };
        let body = serde_json::to_vec(&payload).expect("serialize analyze result");

        let (mut app, network) = run_harness(
            "https://diving.example.com/tools/diving/?image=old",
            vec![(
                "GET https://diving.example.com/tools/diving/api/analyze?image=redis%3Aalpine%3Farch%3Damd64&lang=en"
                    .to_owned(),
                stub_json(200, &body),
            )],
            Clock::system(),
            Box::new(|service, owner, status| {
                service.set_api_token(Some("secret-tok".to_owned()));
                let _handle = service.start_analyze_with_options(
                    owner,
                    "redis:alpine".to_owned(),
                    Some("amd64".to_owned()),
                    Lang::En,
                    true,
                    false,
                    true,
                    move |msg| {
                        if let AnalyzeMessage::Finished(res) = msg {
                            status.set(format!("finished:{}", res.name));
                        }
                    },
                );
            }),
        );

        app.wait_for_within("text:finished:redis:alpine", Duration::from_secs(2))
            .expect("analyze response delivered");

        let reqs = network.requests();
        assert_eq!(reqs.len(), 1);
        assert!(
            reqs[0]
                .headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v == "Bearer secret-tok"),
            "missing Authorization Bearer header in {reqs:?}"
        );
    }

    #[test]
    fn slow_analyze_triggers_manifest_preview_and_abort_cancels() {
        let mut slow_analyze = stub_json(
            200,
            &serde_json::to_vec(&DockerAnalyzeResult {
                name: "nginx:alpine".to_owned(),
                ..Default::default()
            })
            .unwrap(),
        );
        slow_analyze.delay = Duration::from_secs(5);

        let preview = ImagePreview {
            name: "nginx:alpine".to_owned(),
            arch: "amd64".to_owned(),
            os: "linux".to_owned(),
            layers: vec![ImageLayer::default()],
            size: 4096,
            supported_archs: vec!["amd64".to_owned()],
        };
        let preview_resp = stub_json(200, &serde_json::to_vec(&preview).unwrap());

        let (mut app, network) = run_harness(
            "https://diving.example.com/",
            vec![
                (
                    "GET https://diving.example.com/api/analyze?image=nginx%3Aalpine&lang=zh"
                        .to_owned(),
                    slow_analyze,
                ),
                (
                    "GET https://diving.example.com/api/manifest?image=nginx%3Aalpine".to_owned(),
                    preview_resp,
                ),
            ],
            Clock::manual(SystemTime::UNIX_EPOCH),
            Box::new(|service, owner, status| {
                let events: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
                let events_cb = Rc::clone(&events);
                let _handle = service.start_analyze_with_options(
                    owner,
                    "nginx:alpine".to_owned(),
                    None,
                    Lang::Zh,
                    true,
                    false,
                    true,
                    move |msg| {
                        let tag = match msg {
                            AnalyzeMessage::Preview(p) => format!("preview:{}", p.name),
                            AnalyzeMessage::Finished(r) => format!("finished:{}", r.name),
                            _ => "other".to_owned(),
                        };
                        events_cb.borrow_mut().push(tag);
                        status.set(events_cb.borrow().join("|"));
                    },
                );
            }),
        );

        app.fast_forward(Duration::from_millis(550))
            .expect("advance 550ms to fire delayed manifest preview");
        app.wait_for_within("text:preview:nginx:alpine", Duration::from_secs(2))
            .expect("manifest preview emitted before analyze completes");

        app.fast_forward(Duration::from_secs(5))
            .expect("advance past 5s analyze delay");
        app.wait_for_within(
            "text:preview:nginx:alpine|finished:nginx:alpine",
            Duration::from_secs(2),
        )
        .expect("final analyze arrives after preview");
        assert_eq!(network.requests().len(), 2);

        // Now verify immediate abort cancels both timers cleanly.
        let (mut app2, network2) = run_harness(
            "https://diving.example.com/",
            vec![],
            Clock::manual(SystemTime::UNIX_EPOCH),
            Box::new(|service, owner, status| {
                let handle = service.start_analyze_with_options(
                    owner,
                    "abort:latest".to_owned(),
                    None,
                    Lang::En,
                    true,
                    false,
                    true,
                    move |_| status.set("unexpected".to_owned()),
                );
                handle.abort();
                status.set("aborted".to_owned());
            }),
        );
        app2.wait_for_within("aborted", Duration::from_secs(2))
            .expect("aborted marker visible");
        app2.fast_forward(Duration::from_secs(2))
            .expect("advance past 500ms after abort");
        assert!(app2.shows("aborted"));
        assert!(!app2.shows("unexpected"));
        // Aborting immediately prevents the delayed /api/manifest request from ever firing.
        assert!(
            network2
                .requests()
                .iter()
                .all(|r| !r.url.contains("/api/manifest"))
        );
        assert!(network2.requests().len() <= 1);
    }

    #[test]
    fn diff_and_recompute_hit_diff_endpoint() {
        let diff_auto = ImageDiff::default();
        let diff_force = ImageDiff {
            size_delta: 512,
            ..ImageDiff::default()
        };

        let (mut app, network) = run_harness(
            "https://diving.example.com/",
            vec![
                (
                    "GET https://diving.example.com/api/diff?base=a%3A1&target=b%3A2&baseLayerMode=auto&lang=en"
                        .to_owned(),
                    stub_json(200, &serde_json::to_vec(&diff_auto).unwrap()),
                ),
                (
                    "GET https://diving.example.com/api/diff?base=a%3A1&target=b%3A2&baseLayerMode=force&lang=en"
                        .to_owned(),
                    stub_json(200, &serde_json::to_vec(&diff_force).unwrap()),
                ),
            ],
            Clock::system(),
            Box::new(|service, owner, status| {
                let svc2 = service.clone();
                let _handle = service.start_diff(
                    owner,
                    "a:1".to_owned(),
                    None,
                    "b:2".to_owned(),
                    None,
                    DiffOptions::default(),
                    Lang::En,
                    false,
                    move |msg| {
                        if let DiffMessage::Finished(DiffRunResult::Ready { base, target, .. }) =
                            msg
                        {
                            assert!(base.is_none() && target.is_none());
                            let _recompute = svc2.recompute_diff(
                                owner,
                                "a:1".to_owned(),
                                None,
                                "b:2".to_owned(),
                                None,
                                None,
                                None,
                                DiffOptions {
                                    base_layer_mode: BaseLayerMode::ForceAuto,
                                    verify_content: true,
                                },
                                Lang::En,
                                move |res| {
                                    if let Ok(diff) = res {
                                        status.set(format!("recomputed:{}", diff.size_delta));
                                    }
                                },
                            );
                        }
                    },
                );
            }),
        );

        app.wait_for_within("text:recomputed:512", Duration::from_secs(2))
            .expect("diff and recompute succeeded");
        assert_eq!(network.requests().len(), 2);
    }

    #[test]
    fn preview_fetches_text_structured_and_raster_image_bytes() {
        let preview_resp = FilePreviewResponse {
            size: 100,
            binary: true,
            truncated: false,
            content: "00000000  89 50 4e 47".to_owned(),
            kind: FilePreviewKind::Image,
            image: Some(ImagePreviewMeta {
                format: "PNG".to_owned(),
                mime: "image/png".to_owned(),
                width: Some(1),
                height: Some(1),
                detail: None,
            }),
            ..Default::default()
        };
        let mut raw_png = StubResponse::default();
        raw_png.status = 200;
        raw_png.body = vec![0x89, 0x50, 0x4e, 0x47];

        let (mut app, network) = run_harness(
            "https://diving.example.com/",
            vec![
                (
                    "GET https://diving.example.com/api/file-preview?digest=sha256%3Aabc&mediaType=&file=assets%2Flogo.png"
                        .to_owned(),
                    stub_json(200, &serde_json::to_vec(&preview_resp).unwrap()),
                ),
                (
                    "GET https://diving.example.com/api/file?digest=sha256%3Aabc&mediaType=&file=assets%2Flogo.png"
                        .to_owned(),
                    raw_png,
                ),
            ],
            Clock::system(),
            Box::new(|service, owner, status| {
                service.set_api_token(Some("img-tok".to_owned()));
                service.load_file_preview(
                    owner,
                    "redis:alpine".to_owned(),
                    "sha256:abc".to_owned(),
                    String::new(),
                    "/assets/logo.png".to_owned(),
                    move |res| {
                        if let Ok(FilePreviewContent::Image { data_uri, .. }) = res {
                            status.set(format!("uri:{}", data_uri.unwrap_or_default()));
                        }
                    },
                );
            }),
        );

        let expected = format!(
            "text:uri:data:image/png;base64,{}",
            STANDARD.encode([0x89, 0x50, 0x4e, 0x47])
        );
        app.wait_for_within(&expected, Duration::from_secs(2))
            .expect("image preview fetched raw file with Bearer token");
        let reqs = network.requests();
        assert_eq!(reqs.len(), 2);
        assert!(reqs.iter().all(|r| {
            r.headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v == "Bearer img-tok")
        }));
    }

    #[test]
    fn preview_uses_inline_data_uri_without_second_file_fetch() {
        let inline_uri = format!(
            "data:image/png;base64,{}",
            STANDARD.encode([0x89, 0x50, 0x4e, 0x47])
        );
        let preview_resp = FilePreviewResponse {
            size: 100,
            binary: true,
            truncated: false,
            content: "00000000  89 50 4e 47".to_owned(),
            kind: FilePreviewKind::Image,
            image: Some(ImagePreviewMeta {
                format: "PNG".to_owned(),
                mime: "image/png".to_owned(),
                width: Some(1),
                height: Some(1),
                detail: None,
            }),
            data_uri: Some(inline_uri.clone()),
            ..Default::default()
        };

        let (mut app, network) = run_harness(
            "https://diving.example.com/",
            vec![(
                "GET https://diving.example.com/api/file-preview?digest=sha256%3Aabc&mediaType=&file=assets%2Flogo.png"
                    .to_owned(),
                stub_json(200, &serde_json::to_vec(&preview_resp).unwrap()),
            )],
            Clock::system(),
            Box::new(|service, owner, status| {
                service.load_file_preview(
                    owner,
                    "redis:alpine".to_owned(),
                    "sha256:abc".to_owned(),
                    String::new(),
                    "/assets/logo.png".to_owned(),
                    move |res| {
                        if let Ok(FilePreviewContent::Image { data_uri, .. }) = res {
                            status.set(format!("uri:{}", data_uri.unwrap_or_default()));
                        }
                    },
                );
            }),
        );

        app.wait_for_within(&format!("text:uri:{inline_uri}"), Duration::from_secs(2))
            .expect("inline data_uri rendered directly");
        assert_eq!(network.requests().len(), 1);
    }

    #[test]
    fn latest_images_and_401_auth_classification_match_diving_web_contract() {
        let info = ServerInfo {
            images: vec!["redis:alpine".to_owned()],
            version: "0.13.0".to_owned(),
            mcp: super::super::ServerMcpStatus {
                enabled: true,
                token_required: false,
            },
        };
        let auth_err =
            br#"{"message":"missing or invalid API token","category":"auth","status":401}"#;
        let registry_401 =
            br#"{"message":"registry pull unauthorized","category":"registry","status":401}"#;

        let (mut app, _) = run_harness(
            "https://diving.example.com/",
            vec![
                (
                    "GET https://diving.example.com/api/latest-images".to_owned(),
                    stub_json(200, &serde_json::to_vec(&info).unwrap()),
                ),
                (
                    "GET https://diving.example.com/api/analyze?image=auth-fail&lang=en".to_owned(),
                    stub_json(401, auth_err),
                ),
                (
                    "GET https://diving.example.com/api/analyze?image=reg-fail&lang=en".to_owned(),
                    stub_json(401, registry_401),
                ),
            ],
            Clock::system(),
            Box::new(|service, owner, status| {
                let parts: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
                let p1 = Rc::clone(&parts);
                let s1 = status;
                service.fetch_server_info(owner, move |res| {
                    if let Ok(info) = res {
                        p1.borrow_mut()
                            .push(format!("info:{}:mcp={}", info.version, info.mcp.enabled));
                        s1.set(p1.borrow().join("\n"));
                    }
                });
                let p2 = Rc::clone(&parts);
                let s2 = status;
                let _h1 = service.start_analyze_with_options(
                    owner,
                    "auth-fail".to_owned(),
                    None,
                    Lang::En,
                    true,
                    false,
                    true,
                    move |msg| {
                        if let AnalyzeMessage::Unauthorized(msg) = msg {
                            p2.borrow_mut().push(format!("unauth:{msg}"));
                            s2.set(p2.borrow().join("\n"));
                        }
                    },
                );
                let p3 = Rc::clone(&parts);
                let s3 = status;
                let _h2 = service.start_analyze_with_options(
                    owner,
                    "reg-fail".to_owned(),
                    None,
                    Lang::En,
                    true,
                    false,
                    true,
                    move |msg| {
                        if let AnalyzeMessage::Failed(msg) = msg {
                            p3.borrow_mut().push(format!("failed:{msg}"));
                            s3.set(p3.borrow().join("\n"));
                        }
                    },
                );
            }),
        );

        app.wait_for_within("text:info:0.13.0:mcp=true", Duration::from_secs(2))
            .expect("latest-images parsed");
        app.wait_for_within(
            "text:unauth:missing or invalid API token",
            Duration::from_secs(2),
        )
        .expect("401 auth error classified as Unauthorized");
        app.wait_for_within(
            "text:failed:registry pull unauthorized",
            Duration::from_secs(2),
        )
        .expect("401 non-auth error classified as Failed");
    }
}
