use super::analysis_cache::safe_segment;
use super::blob::{sha256_hex, tmp_sibling_path};
use super::codec::{
    decode_diff_hashes, decode_layer_data, decode_probe_data, encode_diff_hashes,
    encode_layer_data_ref, encode_probe_data, CachedLayerData, CachedProbeData,
    LayerUnstrippedEntry,
};
use super::CacheStore;
use diving_model::ImageFileInfo;
use rustc_hash::FxHashMap;
use std::fs::{read as fs_read, remove_file, rename, write as fs_write};
use std::path::PathBuf;
use tracing::warn;
use zstd::bulk::compress;
use zstd::stream::decode_all;

const LAYER_CACHE_MAGIC: [u8; 4] = *b"DVLY";
pub(crate) const LAYER_CACHE_SCHEMA: u32 = 1;
const PROBE_CACHE_MAGIC: [u8; 4] = *b"DVPR";
const PROBE_CACHE_SCHEMA: u32 = 1;
const DIFF_HASH_MAGIC: [u8; 4] = *b"DVDH";
const DIFF_HASH_SCHEMA: u32 = 1;

fn layer_cache_path(store: &CacheStore, digest: &str) -> PathBuf {
    store
        .analysis_dir()
        .join(format!("layer_v1_{}.bin", safe_segment(digest)))
}

fn probe_cache_path(store: &CacheStore, digest: &str, path: &str) -> PathBuf {
    let key = sha256_hex(format!("{digest}|{path}").as_bytes());
    store.analysis_dir().join(format!("probe_v1_{key}.bin"))
}

fn diff_hash_cache_path(store: &CacheStore, digest: &str) -> PathBuf {
    store
        .analysis_dir()
        .join(format!("diff_hashes_v1_{}.bin", safe_segment(digest)))
}

fn write_compressed_atomic(dest: PathBuf, magic: [u8; 4], raw: &[u8]) {
    let Ok(compressed) = compress(raw, 1) else {
        return;
    };
    let mut payload = Vec::with_capacity(4 + compressed.len());
    payload.extend_from_slice(&magic);
    payload.extend_from_slice(&compressed);
    let tmp = tmp_sibling_path(&dest);
    if let Err(e) = fs_write(&tmp, &payload) {
        let _ = remove_file(&tmp);
        warn!(err = e.to_string(), "failed to write binary cache entry");
        return;
    }
    if let Err(e) = rename(&tmp, &dest) {
        let _ = remove_file(&tmp);
        warn!(err = e.to_string(), "failed to rename binary cache entry");
    }
}

fn read_compressed_payload(path: PathBuf, magic: [u8; 4]) -> Option<Vec<u8>> {
    let raw = fs_read(&path).ok()?;
    if raw.len() < 4 || raw[..4] != magic {
        return None;
    }
    decode_all(&raw[4..]).ok()
}

pub(crate) fn read_layer_cache(store: &CacheStore, digest: &str) -> Option<CachedLayerData> {
    let decompressed = read_compressed_payload(layer_cache_path(store, digest), LAYER_CACHE_MAGIC)?;
    let decoded = decode_layer_data(&decompressed).ok()?;
    (decoded.schema_version == LAYER_CACHE_SCHEMA).then_some(decoded)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_layer_cache_ref(
    store: &CacheStore,
    digest: &str,
    size: u64,
    unpack_size: u64,
    files: &[ImageFileInfo],
    os_release: Option<&(String, Vec<u8>)>,
    content_secrets: &[(String, u64, String)],
    file_hashes: &[(String, [u8; 32])],
    unstripped_candidates: &[LayerUnstrippedEntry],
) {
    let encoded = encode_layer_data_ref(
        LAYER_CACHE_SCHEMA,
        size,
        unpack_size,
        files,
        os_release,
        content_secrets,
        file_hashes,
        unstripped_candidates,
    );
    write_compressed_atomic(layer_cache_path(store, digest), LAYER_CACHE_MAGIC, &encoded);
}

pub(crate) fn read_probe_cache(
    store: &CacheStore,
    digest: &str,
    path: &str,
) -> Option<CachedProbeData> {
    let decompressed =
        read_compressed_payload(probe_cache_path(store, digest, path), PROBE_CACHE_MAGIC)?;
    let (schema, probe) = decode_probe_data(&decompressed).ok()?;
    (schema == PROBE_CACHE_SCHEMA).then_some(probe)
}

pub(crate) fn write_probe_cache(
    store: &CacheStore,
    digest: &str,
    path: &str,
    probe: &CachedProbeData,
) {
    let encoded = encode_probe_data(PROBE_CACHE_SCHEMA, probe);
    write_compressed_atomic(
        probe_cache_path(store, digest, path),
        PROBE_CACHE_MAGIC,
        &encoded,
    );
}

pub(crate) fn read_diff_hash_cache(
    store: &CacheStore,
    digest: &str,
) -> Option<FxHashMap<String, String>> {
    let decompressed =
        read_compressed_payload(diff_hash_cache_path(store, digest), DIFF_HASH_MAGIC)?;
    let (schema, hashes) = decode_diff_hashes(&decompressed).ok()?;
    (schema == DIFF_HASH_SCHEMA).then_some(hashes)
}

pub(crate) fn write_diff_hash_cache(
    store: &CacheStore,
    digest: &str,
    hashes: &FxHashMap<String, String>,
) {
    let encoded = encode_diff_hashes(DIFF_HASH_SCHEMA, hashes);
    write_compressed_atomic(
        diff_hash_cache_path(store, digest),
        DIFF_HASH_MAGIC,
        &encoded,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::CacheConfig;

    #[test]
    fn diff_hash_cache_round_trips() {
        let store = CacheStore::from_config(CacheConfig::ephemeral()).unwrap();
        assert!(read_diff_hash_cache(&store, "sha256:abc").is_none());

        let mut hashes = FxHashMap::default();
        hashes.insert("usr/bin/tool".into(), "aa".repeat(32));
        hashes.insert("lib/libfoo.so".into(), "bb".repeat(32));
        write_diff_hash_cache(&store, "sha256:abc", &hashes);

        let loaded = read_diff_hash_cache(&store, "sha256:abc").expect("cached diff hashes");
        assert_eq!(loaded, hashes);
    }
}
