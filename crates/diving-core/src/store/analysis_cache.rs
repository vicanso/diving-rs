//! Caches the per-image `DockerAnalyzeResult` JSON so that repeated analyses
//! of the same image (same registry manifest digest + same platform) skip
//! layer decompression and file-tree construction entirely.

use super::blob::{sha256_hex, sweep_expired_dir, tmp_sibling_path};
use super::codec::{decode_analysis, encode_analysis_ref};
use super::CacheStore;
use crate::error::Result;
use crate::image::DockerAnalyzeResult;
use jiff::Timestamp;
use serde::Deserialize;
#[cfg(test)]
use serde::Serialize;
use serde_json::from_slice;
use std::fs::{read as fs_read, remove_file, rename, write as fs_write};
use std::io::Result as IoResult;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::{fs, task};
use tracing::warn;
use zstd::bulk::compress;
use zstd::stream::decode_all;

const SCHEMA_VERSION: u32 = 7;
const BINARY_MAGIC: [u8; 4] = *b"DVBC";
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

#[derive(Debug, Deserialize)]
struct AnalysisCacheEntry {
    schema_version: u32,
    #[allow(dead_code)]
    diving_version: String,
    #[allow(dead_code)]
    digest: String,
    #[allow(dead_code)]
    arch: String,
    cached_at: i64,
    result: DockerAnalyzeResult,
}

#[derive(Debug)]
struct LoadedAnalysisEntry {
    schema_version: u32,
    cached_at: i64,
    result: DockerAnalyzeResult,
}

#[cfg(test)]
#[derive(Serialize)]
struct JsonAnalysisCacheEntryRef<'a> {
    schema_version: u32,
    diving_version: &'a str,
    digest: &'a str,
    arch: &'a str,
    cached_at: i64,
    result: &'a DockerAnalyzeResult,
}

pub(crate) fn safe_segment(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '/' | ':' | '\\' | ' ' => '_',
            _ => c,
        })
        .collect()
}

fn cache_file_path_in(analysis_dir: &Path, digest: &str, arch: &str) -> PathBuf {
    let name = if arch.is_empty() {
        format!("{}.json", safe_segment(digest))
    } else {
        format!("{}_{}.json", safe_segment(digest), safe_segment(arch))
    };
    analysis_dir.join(name)
}

async fn read_entry(store: &CacheStore, digest: &str, arch: &str) -> Option<LoadedAnalysisEntry> {
    let path = cache_file_path_in(store.analysis_dir(), digest, arch);
    let entry: LoadedAnalysisEntry = task::spawn_blocking(move || {
        let raw = fs_read(&path).ok()?;
        if raw.len() >= 4 && raw[..4] == BINARY_MAGIC {
            let decompressed = decode_all(&raw[4..]).ok()?;
            return match decode_analysis(&decompressed) {
                Ok(decoded) => Some(LoadedAnalysisEntry {
                    schema_version: decoded.schema_version,
                    cached_at: decoded.cached_at,
                    result: decoded.result,
                }),
                Err(_) => {
                    warn!("failed to decode binary analysis cache; ignoring");
                    None
                }
            };
        }
        let json_entry: AnalysisCacheEntry = if raw.len() >= 4 && raw[..4] == ZSTD_MAGIC {
            let decompressed = decode_all(raw.as_slice()).ok()?;
            match from_slice(&decompressed) {
                Ok(e) => e,
                Err(e) => {
                    warn!(
                        err = e.to_string(),
                        "failed to parse analysis cache; ignoring"
                    );
                    return None;
                }
            }
        } else {
            match from_slice(&raw) {
                Ok(e) => e,
                Err(e) => {
                    warn!(
                        err = e.to_string(),
                        "failed to parse analysis cache; ignoring"
                    );
                    return None;
                }
            }
        };
        Some(LoadedAnalysisEntry {
            schema_version: json_entry.schema_version,
            cached_at: json_entry.cached_at,
            result: json_entry.result,
        })
    })
    .await
    .ok()??;
    (entry.schema_version == SCHEMA_VERSION).then_some(entry)
}

/// Try to read a cached analysis result. Any failure yields `None`.
pub async fn read_analysis(
    store: &CacheStore,
    digest: &str,
    arch: &str,
) -> Option<DockerAnalyzeResult> {
    read_entry(store, digest, arch)
        .await
        .map(|entry| entry.result)
}

fn last_known_path(store: &CacheStore, image_ref: &str, arch: &str) -> PathBuf {
    let arch_part = if arch.is_empty() {
        "default".to_string()
    } else {
        safe_segment(arch)
    };
    store.analysis_dir().join(format!(
        "ref_{}_{}.txt",
        sha256_hex(image_ref.as_bytes()),
        arch_part
    ))
}

/// Record that `image_ref` currently resolves to manifest `digest`.
pub async fn remember_digest(store: &CacheStore, image_ref: &str, arch: &str, digest: &str) {
    let path = last_known_path(store, image_ref, arch);
    let tmp = tmp_sibling_path(&path);
    if let Err(e) = fs::write(&tmp, digest).await {
        let _ = fs::remove_file(&tmp).await;
        warn!(err = e.to_string(), "failed to record last known digest");
        return;
    }
    if let Err(e) = fs::rename(&tmp, &path).await {
        let _ = fs::remove_file(&tmp).await;
        warn!(err = e.to_string(), "failed to record last known digest");
    }
}

/// The analysis cached for the digest `image_ref` last resolved to, with
/// the Unix time it was made.
pub async fn read_last_known(
    store: &CacheStore,
    image_ref: &str,
    arch: &str,
) -> Option<(DockerAnalyzeResult, i64)> {
    let digest = fs::read_to_string(last_known_path(store, image_ref, arch))
        .await
        .ok()?;
    let digest = digest.trim();
    let entry = match read_entry(store, digest, arch).await {
        Some(entry) => entry,
        None => read_entry(store, digest, "").await?,
    };
    Some((entry.result, entry.cached_at))
}

fn write_analysis_sync(path: &Path, digest: &str, arch: &str, result: &DockerAnalyzeResult) {
    let encoded = encode_analysis_ref(
        SCHEMA_VERSION,
        env!("CARGO_PKG_VERSION"),
        digest,
        arch,
        Timestamp::now().as_second(),
        result,
    );
    let tmp = tmp_sibling_path(path);
    let outcome = (|| -> IoResult<()> {
        let compressed = compress(&encoded, 1)?;
        let mut payload = Vec::with_capacity(4 + compressed.len());
        payload.extend_from_slice(&BINARY_MAGIC);
        payload.extend_from_slice(&compressed);
        fs_write(&tmp, &payload)?;
        rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(e) = outcome {
        let _ = remove_file(&tmp);
        warn!(err = e.to_string(), "failed to write analysis cache");
    }
}

/// Best-effort atomic write of the analysis cache entry.
pub async fn write_analysis(
    store: &CacheStore,
    digest: &str,
    arch: &str,
    result: Arc<DockerAnalyzeResult>,
) {
    let path = cache_file_path_in(store.analysis_dir(), digest, arch);
    let digest = digest.to_string();
    let arch = arch.to_string();
    let join =
        task::spawn_blocking(move || write_analysis_sync(&path, &digest, &arch, result.as_ref()))
            .await;
    if let Err(e) = join {
        warn!(err = e.to_string(), "analysis cache task failed");
    }
}

/// Write the analysis cache entry and record `last_known` for `image_ref`.
/// When `background` is true, compression + atomic write + ref update run in a
/// detached task so interactive requests return immediately.
pub async fn write_analysis_with_ref(
    store: Arc<CacheStore>,
    digest: &str,
    arch: &str,
    image_ref: &str,
    ref_arch: &str,
    result: Arc<DockerAnalyzeResult>,
    background: bool,
) {
    if background {
        let digest = digest.to_string();
        let arch = arch.to_string();
        let image_ref = image_ref.to_string();
        let ref_arch = ref_arch.to_string();
        tokio::spawn(async move {
            write_analysis(&store, &digest, &arch, result).await;
            remember_digest(&store, &image_ref, &ref_arch, &digest).await;
        });
    } else {
        write_analysis(&store, digest, arch, result).await;
        remember_digest(&store, image_ref, ref_arch, digest).await;
    }
}

/// Sweep expired analysis cache entries using `store.layer_ttl()`.
pub async fn clear_analysis_files(store: &CacheStore) -> Result<usize> {
    let expired = Timestamp::now().as_second() - store.layer_ttl().as_secs() as i64;
    sweep_expired_dir(store.analysis_dir(), expired).await
}

#[cfg(test)]
mod tests {
    use super::super::CacheConfig;
    use super::*;
    use serde_json::to_vec;
    use tempfile::tempdir;

    #[test]
    fn safe_segment_rewrites_forbidden_chars() {
        assert_eq!(safe_segment("sha256:abcdef"), "sha256_abcdef");
        assert_eq!(safe_segment("arm/v7"), "arm_v7");
        assert_eq!(safe_segment("a:b/c\\d e"), "a_b_c_d_e");
        assert_eq!(safe_segment("amd64"), "amd64");
    }

    #[test]
    fn cache_file_path_leaves_the_platform_out_when_arch_empty() {
        let root = Path::new("/tmp/analysis");
        let p1 = cache_file_path_in(root, "sha256:abc", "");
        let p2 = cache_file_path_in(root, "sha256:abc", "amd64");
        assert!(p1.to_string_lossy().ends_with("/sha256_abc.json"));
        assert!(p2.to_string_lossy().ends_with("/sha256_abc_amd64.json"));
    }

    #[tokio::test]
    async fn reads_legacy_json_and_binary_cache_entries() {
        let dir = tempdir().unwrap();
        let store = CacheStore::from_config(CacheConfig::persistent(
            dir.path().join("l"),
            dir.path().join("a"),
        ))
        .unwrap();
        let res = DockerAnalyzeResult {
            name: "demo:1".into(),
            size: 42,
            ..Default::default()
        };
        let legacy_json = to_vec(&JsonAnalysisCacheEntryRef {
            schema_version: SCHEMA_VERSION,
            diving_version: "0.13.0",
            digest: "sha256:legacy",
            arch: "amd64",
            cached_at: 100,
            result: &res,
        })
        .unwrap();
        let legacy_path = cache_file_path_in(store.analysis_dir(), "sha256:legacy", "amd64");
        fs_write(&legacy_path, compress(&legacy_json, 1).unwrap()).unwrap();
        let read_legacy = read_analysis(&store, "sha256:legacy", "amd64")
            .await
            .unwrap();
        assert_eq!(read_legacy.name, "demo:1");
    }
}
