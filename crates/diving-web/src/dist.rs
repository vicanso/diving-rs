use std::borrow::Cow;
use std::io::{Cursor, Error as IoError};

use axum::body::Body;
use axum::response::{IntoResponse, Response};
use brotli_decompressor::BrotliDecompress;
use hex::encode;
use http::{header, HeaderMap, HeaderValue, StatusCode};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "dist/"]
struct Assets;

#[derive(Debug)]
struct ResolvedStaticFile {
    data: Cow<'static, [u8]>,
    mime_type: Cow<'static, str>,
    etag: String,
    cache_control: &'static str,
    content_encoding: Option<&'static str>,
    vary_accept_encoding: bool,
    not_modified: bool,
}

/// Embedded static asset response honoring pre-compressed `.br` siblings and `Accept-Encoding`.
pub struct StaticFile(Option<ResolvedStaticFile>);

fn mime_type_for_path(path: &str, fallback: Option<&str>) -> Cow<'static, str> {
    if let Some((_, ext)) = path.rsplit_once('.') {
        match ext.to_ascii_lowercase().as_str() {
            "html" => return Cow::Borrowed("text/html; charset=utf-8"),
            "js" | "mjs" => return Cow::Borrowed("text/javascript; charset=utf-8"),
            "css" => return Cow::Borrowed("text/css; charset=utf-8"),
            "wasm" => return Cow::Borrowed("application/wasm"),
            "json" => return Cow::Borrowed("application/json; charset=utf-8"),
            "webmanifest" => return Cow::Borrowed("application/manifest+json; charset=utf-8"),
            "png" => return Cow::Borrowed("image/png"),
            "svg" => return Cow::Borrowed("image/svg+xml"),
            "ico" => return Cow::Borrowed("image/x-icon"),
            "txt" => return Cow::Borrowed("text/plain; charset=utf-8"),
            "bin" => return Cow::Borrowed("application/octet-stream"),
            _ => {}
        }
    }
    fallback
        .map(|mime| Cow::Owned(mime.to_owned()))
        .unwrap_or(Cow::Borrowed("application/octet-stream"))
}

fn cache_control_for_path(path: &str) -> &'static str {
    if path.ends_with(".html") || path.ends_with(".webmanifest") {
        // HTML and manifest entrypoints must revalidate so hashed bundle references stay fresh.
        "public, max-age=0"
    } else {
        "public, max-age=31536000, s-maxage=600, immutable"
    }
}

fn accepts_brotli(headers: &HeaderMap) -> bool {
    let mut saw_positive = false;
    for value in headers.get_all(header::ACCEPT_ENCODING) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for item in raw.split(',') {
            let mut parts = item.split(';');
            let Some(coding) = parts.next().map(str::trim) else {
                continue;
            };
            if !coding.eq_ignore_ascii_case("br") {
                continue;
            }
            let mut q = Some(1.0_f32);
            for param in parts {
                if let Some((k, v)) = param.split_once('=') {
                    if k.trim().eq_ignore_ascii_case("q") {
                        q = v
                            .trim()
                            .parse::<f32>()
                            .ok()
                            .filter(|parsed| parsed.is_finite());
                    }
                }
            }
            match q {
                Some(weight) if weight > 0.0 => saw_positive = true,
                _ => return false,
            }
        }
    }
    saw_positive
}

fn decompress_brotli(bytes: &[u8]) -> Result<Vec<u8>, IoError> {
    let mut out = Vec::new();
    BrotliDecompress(&mut Cursor::new(bytes), &mut out)?;
    Ok(out)
}

fn normalize_etag(tag: &str) -> &str {
    let trimmed = tag.trim();
    trimmed
        .strip_prefix("W/")
        .or_else(|| trimmed.strip_prefix("w/"))
        .unwrap_or(trimmed)
        .trim()
}

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    let target = normalize_etag(etag);
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|cand| cand == "*" || normalize_etag(cand) == target)
}

impl IntoResponse for StaticFile {
    fn into_response(self) -> Response {
        let Some(resolved) = self.0 else {
            return StatusCode::NOT_FOUND.into_response();
        };

        if resolved.not_modified {
            let mut builder = Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, resolved.etag.as_str())
                .header(header::CACHE_CONTROL, resolved.cache_control);
            if resolved.vary_accept_encoding {
                builder = builder.header(header::VARY, HeaderValue::from_static("Accept-Encoding"));
            }
            return builder
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }

        let mut builder = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, resolved.mime_type.as_ref())
            .header(header::ETAG, resolved.etag.as_str())
            .header(header::CACHE_CONTROL, resolved.cache_control);

        if let Some(encoding) = resolved.content_encoding {
            builder = builder.header(header::CONTENT_ENCODING, encoding);
        }
        if resolved.vary_accept_encoding {
            builder = builder.header(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        }

        let body = match resolved.data {
            Cow::Borrowed(slice) => Body::from(slice),
            Cow::Owned(vec) => Body::from(vec),
        };
        builder
            .body(body)
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
    }
}

/// Resolves an embedded asset for `file_path`, serving `.br` siblings directly to Brotli clients
/// and falling back to on-demand Brotli decompression when `Accept-Encoding` omits `br`.
pub fn get_static_file(file_path: &str, req_headers: &HeaderMap) -> StaticFile {
    let normalized = file_path.trim_start_matches('/');
    if normalized.is_empty() || normalized.ends_with(".br") {
        return StaticFile(None);
    }

    if let Some(file) = Assets::get(normalized) {
        let hash8 = &encode(file.metadata.sha256_hash())[..8];
        let etag = format!(r#""{:x}-{hash8}""#, file.data.len());
        let mime_type = mime_type_for_path(normalized, Some(file.metadata.mimetype()));
        let cache_control = cache_control_for_path(normalized);
        if if_none_match_matches(req_headers, &etag) {
            return StaticFile(Some(ResolvedStaticFile {
                data: Cow::Borrowed(&[]),
                mime_type,
                etag,
                cache_control,
                content_encoding: None,
                vary_accept_encoding: false,
                not_modified: true,
            }));
        }
        return StaticFile(Some(ResolvedStaticFile {
            data: file.data,
            mime_type,
            etag,
            cache_control,
            content_encoding: None,
            vary_accept_encoding: false,
            not_modified: false,
        }));
    }

    if let Some(file) = Assets::get(&format!("{normalized}.br")) {
        let hash8 = &encode(file.metadata.sha256_hash())[..8];
        let mime_type = mime_type_for_path(normalized, None);
        let cache_control = cache_control_for_path(normalized);

        if accepts_brotli(req_headers) {
            let etag = format!(r#""{:x}-{hash8}-br""#, file.data.len());
            if if_none_match_matches(req_headers, &etag) {
                return StaticFile(Some(ResolvedStaticFile {
                    data: Cow::Borrowed(&[]),
                    mime_type,
                    etag,
                    cache_control,
                    content_encoding: Some("br"),
                    vary_accept_encoding: true,
                    not_modified: true,
                }));
            }
            return StaticFile(Some(ResolvedStaticFile {
                data: file.data,
                mime_type,
                etag,
                cache_control,
                content_encoding: Some("br"),
                vary_accept_encoding: true,
                not_modified: false,
            }));
        }

        let etag = format!(r#""{:x}-{hash8}""#, file.data.len());
        if if_none_match_matches(req_headers, &etag) {
            return StaticFile(Some(ResolvedStaticFile {
                data: Cow::Borrowed(&[]),
                mime_type,
                etag,
                cache_control,
                content_encoding: None,
                vary_accept_encoding: true,
                not_modified: true,
            }));
        }

        if let Ok(decoded) = decompress_brotli(file.data.as_ref()) {
            return StaticFile(Some(ResolvedStaticFile {
                data: Cow::Owned(decoded),
                mime_type,
                etag,
                cache_control,
                content_encoding: None,
                vary_accept_encoding: true,
                not_modified: false,
            }));
        }
    }

    StaticFile(None)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use axum::body::{to_bytes, Body};
    use diving_core::{Analyzer, GateConfig};
    use http::{header, HeaderMap, HeaderValue, Request, StatusCode};
    use reqwest::Client;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;
    use crate::controller::new_router;
    use crate::state::{McpStatus, WebState};

    fn test_app() -> axum::Router {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = Arc::new(WebState::new(
            analyzer,
            Client::new(),
            PathBuf::new(),
            GateConfig::default(),
            1024 * 1024,
            McpStatus::default(),
            Vec::new(),
        ));
        new_router(state)
    }

    fn extract_nsh_app_wasm_and_host(html: &str) -> (String, String) {
        let marker = r#"<script type="application/json" id="nsh-app">"#;
        let start = html.find(marker).expect("missing #nsh-app script") + marker.len();
        let end = html[start..]
            .find("</script>")
            .expect("unterminated #nsh-app script");
        let manifest: Value =
            serde_json::from_str(&html[start..start + end]).expect("parse #nsh-app JSON");
        let wasm = manifest["wasm"]
            .as_str()
            .expect("wasm entry in #nsh-app")
            .to_owned();
        let host = manifest["host"]
            .as_str()
            .expect("host entry in #nsh-app")
            .trim_start_matches("./")
            .to_owned();
        (wasm, host)
    }

    #[test]
    fn accepts_brotli_parses_header_values() {
        let mut headers = HeaderMap::new();
        assert!(!accepts_brotli(&headers));

        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("gzip, deflate, br"),
        );
        assert!(accepts_brotli(&headers));

        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("BR;q=0.8, gzip"),
        );
        assert!(accepts_brotli(&headers));

        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("br;q=0, gzip"),
        );
        assert!(!accepts_brotli(&headers));

        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("gzip, deflate"),
        );
        assert!(!accepts_brotli(&headers));

        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("foobar"));
        assert!(!accepts_brotli(&headers));
    }

    #[test]
    fn mime_type_and_cache_control_cover_nsh_web_assets() {
        assert_eq!(
            mime_type_for_path("index.html", None),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            mime_type_for_path("nsh.6cb0cf5a0e.wasm", None),
            "application/wasm"
        );
        assert_eq!(
            mime_type_for_path("host.69bcfbd91d.js", None),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            mime_type_for_path("browser.de8aa0f5a1/bootstrap.mjs", None),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            mime_type_for_path("nsh-page.css", None),
            "text/css; charset=utf-8"
        );
        assert_eq!(
            mime_type_for_path("manifest.webmanifest", None),
            "application/manifest+json; charset=utf-8"
        );
        assert_eq!(mime_type_for_path("icons/32.png", None), "image/png");
        assert_eq!(
            mime_type_for_path("nsh-syntaxes.bin", None),
            "application/octet-stream"
        );

        assert_eq!(cache_control_for_path("index.html"), "public, max-age=0");
        assert_eq!(
            cache_control_for_path("manifest.webmanifest"),
            "public, max-age=0"
        );
        assert_eq!(
            cache_control_for_path("nsh.6cb0cf5a0e.wasm"),
            "public, max-age=31536000, s-maxage=600, immutable"
        );
    }

    #[tokio::test]
    async fn static_routes_serve_brotli_gzip_and_identity_cleanly() {
        let app = test_app();
        let has_nsh_bundle = Assets::get("index.html.br").is_some();

        // 1. `Accept-Encoding: gzip, deflate, br`
        let req_br = Request::builder()
            .uri("/")
            .header(header::ACCEPT_ENCODING, "gzip, deflate, br")
            .body(Body::empty())
            .unwrap();
        let resp_br = app.clone().oneshot(req_br).await.unwrap();
        assert_eq!(resp_br.status(), StatusCode::OK);
        assert_eq!(
            resp_br.headers().get(header::CONTENT_TYPE),
            Some(&HeaderValue::from_static("text/html; charset=utf-8"))
        );
        assert_eq!(
            resp_br.headers().get(header::CACHE_CONTROL),
            Some(&HeaderValue::from_static("public, max-age=0"))
        );
        if has_nsh_bundle {
            assert_eq!(
                resp_br.headers().get(header::CONTENT_ENCODING),
                Some(&HeaderValue::from_static("br"))
            );
            let vary = resp_br
                .headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            assert!(vary.contains("Accept-Encoding"), "missing Vary: {vary}");

            let compressed = to_bytes(resp_br.into_body(), usize::MAX).await.unwrap();
            let decoded = decompress_brotli(&compressed).expect("valid brotli index.html");
            let html = String::from_utf8(decoded).expect("UTF-8 index.html");
            assert!(html.contains(r#"<script type="application/json" id="nsh-app">"#));
            assert!(html.contains(r#""host":"./host."#));
        }

        // 2. Identity request (no Accept-Encoding)
        let resp_plain = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp_plain.status(), StatusCode::OK);
        assert!(resp_plain.headers().get(header::CONTENT_ENCODING).is_none());
        let plain_html = String::from_utf8(
            to_bytes(resp_plain.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .expect("UTF-8 plain HTML");
        if has_nsh_bundle {
            assert!(plain_html.contains(r#"id="nsh-app""#));
        }

        // 3. `Accept-Encoding: gzip` without `br`
        let req_gzip = Request::builder()
            .uri("/")
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap();
        let resp_gzip = app.clone().oneshot(req_gzip).await.unwrap();
        assert_eq!(resp_gzip.status(), StatusCode::OK);
        assert_eq!(
            resp_gzip.headers().get(header::CONTENT_ENCODING),
            Some(&HeaderValue::from_static("gzip"))
        );

        // 4. Verify referenced wasm + host script when NSH Web bundle is staged
        if has_nsh_bundle {
            let (wasm_path, host_path) = extract_nsh_app_wasm_and_host(&plain_html);

            let resp_wasm_br = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/{wasm_path}"))
                        .header(header::ACCEPT_ENCODING, "br")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp_wasm_br.status(), StatusCode::OK);
            assert_eq!(
                resp_wasm_br.headers().get(header::CONTENT_TYPE),
                Some(&HeaderValue::from_static("application/wasm"))
            );
            assert_eq!(
                resp_wasm_br.headers().get(header::CONTENT_ENCODING),
                Some(&HeaderValue::from_static("br"))
            );
            let cache_ctrl = resp_wasm_br
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            assert!(cache_ctrl.contains("immutable"));
            let etag_br = resp_wasm_br
                .headers()
                .get(header::ETAG)
                .cloned()
                .expect("ETag on br wasm");
            let wasm_br_bytes = to_bytes(resp_wasm_br.into_body(), usize::MAX)
                .await
                .unwrap();
            let wasm_decoded = decompress_brotli(&wasm_br_bytes).expect("valid brotli wasm");
            assert!(wasm_decoded.starts_with(b"\0asm"));

            let resp_wasm_plain = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/{wasm_path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp_wasm_plain.status(), StatusCode::OK);
            assert_eq!(
                resp_wasm_plain.headers().get(header::CONTENT_TYPE),
                Some(&HeaderValue::from_static("application/wasm"))
            );
            assert!(resp_wasm_plain
                .headers()
                .get(header::CONTENT_ENCODING)
                .is_none());
            let etag_plain = resp_wasm_plain
                .headers()
                .get(header::ETAG)
                .cloned()
                .expect("ETag on identity wasm");
            assert_ne!(etag_br, etag_plain);
            let wasm_plain_bytes = to_bytes(resp_wasm_plain.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(wasm_plain_bytes.starts_with(b"\0asm"));

            let resp_host_br = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/{host_path}"))
                        .header(header::ACCEPT_ENCODING, "br")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp_host_br.status(), StatusCode::OK);
            assert_eq!(
                resp_host_br.headers().get(header::CONTENT_TYPE),
                Some(&HeaderValue::from_static("text/javascript; charset=utf-8"))
            );
            let host_br_bytes = to_bytes(resp_host_br.into_body(), usize::MAX)
                .await
                .unwrap();
            let host_text =
                String::from_utf8(decompress_brotli(&host_br_bytes).expect("valid brotli host js"))
                    .expect("UTF-8 host js");
            assert!(host_text.contains("createHost"));
        }

        // 5. Raw `.br` keys and unknown files return 404
        let resp_raw_br = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/index.html.br")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_raw_br.status(), StatusCode::NOT_FOUND);

        let resp_missing = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/nonexistent.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn returns_304_not_modified_for_matching_if_none_match() {
        let path = if Assets::get("index.html").is_some() || Assets::get("index.html.br").is_some()
        {
            "index.html"
        } else {
            return;
        };

        let mut br_headers = HeaderMap::new();
        br_headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("br"));
        let br_resp = get_static_file(path, &br_headers).into_response();
        assert_eq!(br_resp.status(), StatusCode::OK);
        let br_etag = br_resp
            .headers()
            .get(header::ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();

        let mut cond_br = HeaderMap::new();
        cond_br.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("br"));
        cond_br.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&br_etag).unwrap(),
        );
        let not_mod_br = get_static_file(path, &cond_br).into_response();
        assert_eq!(not_mod_br.status(), StatusCode::NOT_MODIFIED);
        assert!(to_bytes(not_mod_br.into_body(), usize::MAX)
            .await
            .unwrap()
            .is_empty());

        let plain_headers = HeaderMap::new();
        let plain_resp = get_static_file(path, &plain_headers).into_response();
        assert_eq!(plain_resp.status(), StatusCode::OK);
        let plain_etag = plain_resp
            .headers()
            .get(header::ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();

        let mut weak_cond = HeaderMap::new();
        weak_cond.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&format!(r#""stale", W/{plain_etag}"#)).unwrap(),
        );
        let not_mod_plain = get_static_file(path, &weak_cond).into_response();
        assert_eq!(not_mod_plain.status(), StatusCode::NOT_MODIFIED);
        assert!(to_bytes(not_mod_plain.into_body(), usize::MAX)
            .await
            .unwrap()
            .is_empty());

        let mut mismatch = HeaderMap::new();
        mismatch.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static(r#""does-not-match""#),
        );
        assert_eq!(
            get_static_file(path, &mismatch).into_response().status(),
            StatusCode::OK
        );
    }
}
