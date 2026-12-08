use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use diving_core::{
    build_recommendations, diff_images, final_filesystem, sha256_hex, AnalyzeOptions, Analyzer,
    CacheConfig, DiffOptions, DockerAnalyzeResult, ImageInfo, Lang,
};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, to_vec};
use std::collections::HashMap;
use std::fs::{create_dir_all, write as write_file};
use std::hint::black_box;
use std::io::Write;
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tar::{Builder as TarBuilder, Header as TarHeader};
use tempfile::tempdir;
use tokio::net::TcpListener as TokioTcpListener;
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};

const MANIFEST_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";

fn digest_of(data: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(data))
}

fn pseudo_pattern(seed: u64, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut x = seed | 1;
    let dict = b"0123456789abcdef_abcdefghijklmnopqrstuvwxyz_ABCDEFGHIJKLMNOPQRSTUVWXYZ./:=\n ";
    for i in 0..len {
        if i & 3 == 0 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
        }
        out.push(dict[((x >> ((i & 3) * 8)) as usize) % dict.len()]);
    }
    out
}

fn make_synthetic_elf(total_size: usize, debug_size: usize, sym_size: usize) -> Vec<u8> {
    let shstrtab = b"\0.shstrtab\0.debug_info\0.symtab\0.text\0";
    let hdr_size = 64usize;
    let sh_table_off = hdr_size;
    let sh_num = 5usize;
    let sh_size = 64usize;
    let shstr_off = sh_table_off + sh_num * sh_size;
    let debug_off = (shstr_off + shstrtab.len() + 63) & !63;
    let sym_off = debug_off + debug_size;
    let text_off = sym_off + sym_size;
    let final_len = total_size.max(text_off + 4096);

    let mut buf = pseudo_pattern(0x5eed1234, final_len);
    buf[0..hdr_size].fill(0);
    buf[shstr_off..sym_off].fill(0);
    // ELF64 LE ET_DYN x86_64
    buf[0..4].copy_from_slice(b"\x7fELF");
    buf[4] = 2; // 64-bit
    buf[5] = 1; // little endian
    buf[6] = 1; // EV_CURRENT
    buf[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
    buf[18..20].copy_from_slice(&62u16.to_le_bytes()); // EM_X86_64
    buf[20..24].copy_from_slice(&1u32.to_le_bytes());
    buf[40..48].copy_from_slice(&(sh_table_off as u64).to_le_bytes());
    buf[52..54].copy_from_slice(&64u16.to_le_bytes());
    buf[54..56].copy_from_slice(&56u16.to_le_bytes());
    buf[58..60].copy_from_slice(&64u16.to_le_bytes());
    buf[60..62].copy_from_slice(&(sh_num as u16).to_le_bytes());
    buf[62..64].copy_from_slice(&1u16.to_le_bytes());

    buf[shstr_off..shstr_off + shstrtab.len()].copy_from_slice(shstrtab);

    let write_shdr =
        |dst: &mut [u8], idx: usize, name_off: u32, sh_type: u32, off: usize, sz: usize| {
            let base = sh_table_off + idx * sh_size;
            dst[base..base + 4].copy_from_slice(&name_off.to_le_bytes());
            dst[base + 4..base + 8].copy_from_slice(&sh_type.to_le_bytes());
            dst[base + 24..base + 32].copy_from_slice(&(off as u64).to_le_bytes());
            dst[base + 32..base + 40].copy_from_slice(&(sz as u64).to_le_bytes());
        };
    write_shdr(&mut buf, 1, 1, 3, shstr_off, shstrtab.len());
    write_shdr(&mut buf, 2, 11, 1, debug_off, debug_size);
    write_shdr(&mut buf, 3, 23, 2, sym_off, sym_size);
    write_shdr(&mut buf, 4, 31, 1, text_off, final_len - text_off);
    buf
}

fn append_tar_file(builder: &mut TarBuilder<Vec<u8>>, path: &str, data: &[u8], mode: u32) {
    let mut h = TarHeader::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(mode);
    h.set_uid(0);
    h.set_gid(0);
    h.set_cksum();
    builder.append_data(&mut h, path, data).unwrap();
}

fn tar_entries(files: &[(String, Vec<u8>, u32)]) -> Vec<u8> {
    let mut builder = TarBuilder::new(Vec::new());
    for (path, data, mode) in files {
        append_tar_file(&mut builder, path, data, *mode);
    }
    builder.into_inner().unwrap()
}

fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(raw).unwrap();
    enc.finish().unwrap()
}

struct ImageFixture {
    layers_raw: Vec<(Vec<u8>, String)>, // (uncompressed tar, created_by)
    layers_gz: Vec<(Vec<u8>, String, String)>, // (gz bytes, digest, diff_id)
    config_bytes: Vec<u8>,
    config_digest: String,
    oci_manifest_bytes: Vec<u8>,
    oci_manifest_digest: String,
    docker_save_tar: Vec<u8>,
    oci_gz_tar: Vec<u8>,
}

fn build_fixture(variant: u8) -> ImageFixture {
    let mut layers_raw: Vec<(Vec<u8>, String)> = Vec::with_capacity(12);
    let elf_bin = make_synthetic_elf(1_250_000, 360_000, 140_000);
    let dup_blob = pseudo_pattern(0xdeadbeef, 256 * 1024);
    let text_small = b"configuration key=value example\nline=2\n".to_vec();

    // Layer 0: Base OS + 8k files + 2 ELF binaries
    {
        let mut files = Vec::with_capacity(8_050);
        files.push((
            "etc/os-release".to_string(),
            b"PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nID=debian\nVERSION_ID=\"12\"\n"
                .to_vec(),
            0o644,
        ));
        files.push(("usr/lib/libbase0.so.1".to_string(), elf_bin.clone(), 0o755));
        files.push(("usr/bin/base-tool0".to_string(), elf_bin.clone(), 0o755));
        for i in 0..8_000usize {
            let dir = match i % 4 {
                0 => "usr/lib",
                1 => "usr/share/doc",
                2 => "usr/share/locale",
                _ => "etc/conf.d",
            };
            files.push((
                format!("{dir}/pkg_{:02}/file_{i:05}.txt", i % 40),
                text_small.clone(),
                0o644,
            ));
        }
        layers_raw.push((
            tar_entries(&files),
            "/bin/sh -c #(nop) ADD rootfs.tar.xz /".to_string(),
        ));
    }

    // Layers 1..=9: shared runtime layers (~3,000 files each, dup blobs, cache dirs, ELFs)
    for layer_idx in 1..=9usize {
        let mut files = Vec::with_capacity(3_100);
        if matches!(layer_idx, 2 | 5 | 8) {
            files.push((
                format!("opt/cache/dir_{layer_idx}/shared_bundle.dat"),
                dup_blob.clone(),
                0o644,
            ));
        }
        if matches!(layer_idx, 3 | 6 | 9) {
            files.push((
                format!("usr/lib/libruntime_{layer_idx}.so"),
                elf_bin.clone(),
                0o755,
            ));
        }
        // Populate var/cache/pkg_00..pkg_49 across layers 1..=3 so upper opaque whiteouts delete thousands
        if layer_idx <= 3 {
            let start = (layer_idx - 1) * 16;
            for pkg in start..start + 16 {
                for f in 0..90usize {
                    files.push((
                        format!("var/cache/pkg_{pkg:02}/item_{f:03}.dat"),
                        text_small.clone(),
                        0o644,
                    ));
                }
            }
        }
        let target_count = 3_000usize.saturating_sub(files.len());
        for i in 0..target_count {
            let bucket = (layer_idx * 10_000) + i;
            files.push((
                format!(
                    "usr/share/runtime/mod_{layer_idx}/sub_{:02}/f_{bucket:05}.cfg",
                    i % 25
                ),
                text_small.clone(),
                0o644,
            ));
        }
        layers_raw.push((
            tar_entries(&files),
            format!("/bin/sh -c apt-get install -y runtime-part-{layer_idx}"),
        ));
    }

    // Layer 10: app deps + opaque whiteouts + ELFs + entrypoint
    {
        let mut files = Vec::with_capacity(2_500);
        for pkg in 0..30usize {
            files.push((
                format!("var/cache/pkg_{pkg:02}/.wh..wh..opq"),
                Vec::new(),
                0o644,
            ));
        }
        for i in 0..50usize {
            files.push((
                format!(
                    "usr/share/runtime/mod_1/sub_00/.wh.f_{:05}.cfg",
                    10_000 + i * 25
                ),
                Vec::new(),
                0o644,
            ));
        }
        files.push(("usr/bin/helper_10".to_string(), elf_bin.clone(), 0o755));
        files.push(("usr/bin/helper_10b".to_string(), elf_bin.clone(), 0o755));
        files.push((
            "usr/local/bin/entrypoint.sh".to_string(),
            b"#!/bin/sh\nexec /usr/local/bin/server \"$@\"\n".to_vec(),
            0o755,
        ));
        files.push(("usr/local/bin/server".to_string(), elf_bin.clone(), 0o755));
        files.push((
            "app/config/settings.yml".to_string(),
            format!("token: ghp_1234567890abcdefghijklmnopqrstuvwxyzABCD\nvariant: {variant}\n")
                .into_bytes(),
            0o644,
        ));
        files.push((
            "var/cache/apt/archives/deps.deb".to_string(),
            pseudo_pattern(0xcafebabe, 1_500_000),
            0o644,
        ));
        for i in 0..2_000usize {
            let mut payload = text_small.clone();
            if variant == 2 && i < 120 {
                // Same-size content modification in v2
                payload[0] = b'V';
            }
            files.push((
                format!("app/deps/pkg_{:02}/lib_{i:04}.js", i % 20),
                payload,
                0o644,
            ));
        }
        layers_raw.push((
            tar_entries(&files),
            format!("/bin/sh -c npm ci && build v{variant}"),
        ));
    }

    // Layer 11: app binary/assets + more opaque whiteouts + shared dup + modified files
    {
        let mut files = Vec::with_capacity(2_600);
        for pkg in 30..48usize {
            files.push((
                format!("var/cache/pkg_{pkg:02}/.wh..wh..opq"),
                Vec::new(),
                0o644,
            ));
        }
        files.push(("app/extra/shared_bundle.dat".to_string(), dup_blob, 0o644));
        for i in 0..100usize {
            let mod_payload = format!("override-v{variant}-{i:03}\n").into_bytes();
            files.push((
                format!("etc/conf.d/pkg_{:02}/file_{i:05}.txt", i % 40),
                mod_payload,
                0o644,
            ));
        }
        for i in 0..2_400usize {
            let data = if variant == 2 && i < 80 {
                format!("asset-v2-modified-{i:04}\n").into_bytes()
            } else {
                format!("asset-v1-content--{i:04}\n").into_bytes()
            };
            files.push((
                format!("app/static/dir_{:02}/asset_{i:04}.dat", i % 16),
                data,
                0o644,
            ));
        }
        if variant == 2 {
            files.push((
                "app/only_in_v2.bin".to_string(),
                vec![7u8; 128 * 1024],
                0o644,
            ));
        }
        layers_raw.push((
            tar_entries(&files),
            format!("COPY ./dist /app (v{variant})"),
        ));
    }

    let mut layers_gz = Vec::with_capacity(layers_raw.len());
    for (raw, cmd) in &layers_raw {
        let diff_id = digest_of(raw);
        let gz = gzip_bytes(raw);
        let gz_digest = digest_of(&gz);
        layers_gz.push((gz, gz_digest, diff_id));
        let _ = cmd;
    }

    let diff_ids: Vec<String> = layers_gz.iter().map(|(_, _, d)| d.clone()).collect();
    let history: Vec<_> = layers_raw
        .iter()
        .enumerate()
        .map(|(i, (_, cmd))| {
            json!({
                "created": format!("2024-06-01T00:{:02}:00Z", i),
                "created_by": cmd,
            })
        })
        .collect();
    let config_bytes = to_vec(&json!({
        "architecture": "amd64",
        "os": "linux",
        "created": "2024-06-01T00:15:00Z",
        "history": history,
        "rootfs": {
            "type": "layers",
            "diff_ids": diff_ids,
        },
        "config": {
            "User": "",
            "Env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"],
            "Entrypoint": ["/usr/local/bin/entrypoint.sh"],
            "Cmd": ["server"]
        }
    }))
    .unwrap();
    let config_digest = digest_of(&config_bytes);

    let manifest_layers: Vec<_> = layers_gz
        .iter()
        .map(|(gz, dig, _)| {
            json!({
                "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
                "digest": dig,
                "size": gz.len() as u64,
            })
        })
        .collect();
    let oci_manifest_bytes = to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": MANIFEST_TYPE,
        "config": {
            "mediaType": "application/vnd.oci.image.config.v1+json",
            "digest": config_digest,
            "size": config_bytes.len() as u64,
        },
        "layers": manifest_layers,
    }))
    .unwrap();
    let oci_manifest_digest = digest_of(&oci_manifest_bytes);

    // Build docker save tar (uncompressed layer tars)
    let docker_save_tar = {
        let mut layer_paths = Vec::with_capacity(layers_raw.len());
        let mut entries: Vec<(String, Vec<u8>, u32)> = Vec::new();
        for (i, (raw, _)) in layers_raw.iter().enumerate() {
            let p = format!("layer_{i:02}/layer.tar");
            layer_paths.push(p.clone());
            entries.push((p, raw.clone(), 0o644));
        }
        let manifest = to_vec(&json!([{
            "Config": "config.json",
            "RepoTags": [format!("bench/app:v{variant}")],
            "Layers": layer_paths,
        }]))
        .unwrap();
        entries.push(("manifest.json".to_string(), manifest, 0o644));
        entries.push(("config.json".to_string(), config_bytes.clone(), 0o644));
        tar_entries(&entries)
    };

    // Build OCI gzip tar
    let oci_gz_tar = {
        let index_bytes = to_vec(&json!({
            "schemaVersion": 2,
            "manifests": [{
                "mediaType": MANIFEST_TYPE,
                "digest": oci_manifest_digest,
                "size": oci_manifest_bytes.len() as u64,
                "platform": {"architecture": "amd64", "os": "linux"},
            }]
        }))
        .unwrap();
        let mut entries: Vec<(String, Vec<u8>, u32)> = vec![
            (
                "oci-layout".to_string(),
                br#"{"imageLayoutVersion":"1.0.0"}"#.to_vec(),
                0o644,
            ),
            ("index.json".to_string(), index_bytes, 0o644),
            (
                format!("blobs/{}", oci_manifest_digest.replacen(':', "/", 1)),
                oci_manifest_bytes.clone(),
                0o644,
            ),
            (
                format!("blobs/{}", config_digest.replacen(':', "/", 1)),
                config_bytes.clone(),
                0o644,
            ),
        ];
        for (gz, dig, _) in &layers_gz {
            entries.push((
                format!("blobs/{}", dig.replacen(':', "/", 1)),
                gz.clone(),
                0o644,
            ));
        }
        tar_entries(&entries)
    };

    ImageFixture {
        layers_raw,
        layers_gz,
        config_bytes,
        config_digest,
        oci_manifest_bytes,
        oci_manifest_digest,
        docker_save_tar,
        oci_gz_tar,
    }
}

struct RegistryData {
    manifests: HashMap<String, (String, Vec<u8>)>,
    blobs: HashMap<String, Vec<u8>>,
}

async fn get_manifest(
    State(data): State<Arc<RegistryData>>,
    AxumPath(ref_name): AxumPath<String>,
) -> Response {
    match data.manifests.get(&ref_name) {
        Some((digest, bytes)) => (
            [
                (header::CONTENT_TYPE, MANIFEST_TYPE.to_string()),
                (
                    HeaderName::from_static("docker-content-digest"),
                    digest.clone(),
                ),
            ],
            bytes.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn get_blob(
    State(data): State<Arc<RegistryData>>,
    AxumPath(digest): AxumPath<String>,
) -> Response {
    match data.blobs.get(&digest) {
        Some(bytes) => bytes.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

struct MockRegistry {
    addr: SocketAddr,
    _runtime: Runtime,
}

impl MockRegistry {
    fn start(v1: &ImageFixture, v2: &ImageFixture) -> Self {
        let mut manifests = HashMap::new();
        let mut blobs = HashMap::new();
        for (tag, fix) in [("v1", v1), ("v2", v2)] {
            manifests.insert(
                tag.to_string(),
                (
                    fix.oci_manifest_digest.clone(),
                    fix.oci_manifest_bytes.clone(),
                ),
            );
            manifests.insert(
                fix.oci_manifest_digest.clone(),
                (
                    fix.oci_manifest_digest.clone(),
                    fix.oci_manifest_bytes.clone(),
                ),
            );
            blobs.insert(fix.config_digest.clone(), fix.config_bytes.clone());
            for (gz, dig, _) in &fix.layers_gz {
                blobs.entry(dig.clone()).or_insert_with(|| gz.clone());
            }
        }
        let state = Arc::new(RegistryData { manifests, blobs });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let router = Router::new()
            .route("/v2/team/app/manifests/{reference}", get(get_manifest))
            .route("/v2/team/app/blobs/{digest}", get(get_blob))
            .with_state(state);
        let runtime = Runtime::new().unwrap();
        runtime.spawn(async move {
            let listener = TokioTcpListener::from_std(listener).unwrap();
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            addr,
            _runtime: runtime,
        }
    }

    fn image(&self, tag: &str) -> ImageInfo {
        ImageInfo {
            registry: format!("http://{}/v2", self.addr),
            user: "team".to_string(),
            name: "app".to_string(),
            tag: tag.to_string(),
            arch: "amd64".to_string(),
        }
    }
}

fn median_ms(mut samples: Vec<Duration>) -> f64 {
    samples.sort();
    samples[samples.len() / 2].as_secs_f64() * 1000.0
}

fn bench_cold_local(rt: &Runtime, path: &Path, runs: usize) -> (f64, Arc<DockerAnalyzeResult>) {
    let url = format!("file://{}", path.display());
    let mut times = Vec::with_capacity(runs);
    let mut last_res = None;
    for _ in 0..runs {
        let analyzer = Analyzer::builder().allow_local_file(true).build().unwrap();
        let start = Instant::now();
        let res = rt
            .block_on(analyzer.analyze(&url, AnalyzeOptions::default().verify_dup(true)))
            .unwrap();
        times.push(start.elapsed());
        last_res = Some(res);
    }
    (median_ms(times), last_res.unwrap())
}

fn main() {
    let t_setup = Instant::now();
    let v1 = build_fixture(1);
    let v2 = build_fixture(2);
    let dir = tempdir().unwrap();
    let v1_docker = dir.path().join("v1_docker.tar");
    let v1_oci = dir.path().join("v1_oci.tar");
    let v2_oci = dir.path().join("v2_oci.tar");
    write_file(&v1_docker, &v1.docker_save_tar).unwrap();
    write_file(&v1_oci, &v1.oci_gz_tar).unwrap();
    write_file(&v2_oci, &v2.oci_gz_tar).unwrap();
    let total_files_in_layers: usize =
        v1.layers_raw.iter().map(|(r, _)| r.len()).sum::<usize>() / 512;
    let _ = total_files_in_layers;
    let reg = MockRegistry::start(&v1, &v2);
    println!(
        "Fixture built in {:.1} ms (docker_save={} MiB, oci_gz={} MiB)",
        t_setup.elapsed().as_secs_f64() * 1000.0,
        v1.docker_save_tar.len() / (1024 * 1024),
        v1.oci_gz_tar.len() / (1024 * 1024)
    );

    let rt = RuntimeBuilder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    // 1. cold_docker_save_tar
    let (cold_docker_ms, v1_res) = bench_cold_local(&rt, &v1_docker, 3);
    // Sanity check fixture triggers all analyzers
    assert!(
        !v1_res.unstripped_binaries.is_empty(),
        "expected unstripped binaries"
    );
    assert!(
        !v1_res.duplicate_groups.is_empty(),
        "expected duplicate groups"
    );
    assert!(
        !v1_res.runtime_compat.entrypoint.is_empty(),
        "expected runtime compat entrypoint"
    );
    assert!(
        v1_res.base_os.contains("Debian"),
        "expected Debian base_os, got {}",
        v1_res.base_os
    );

    // 2. cold_oci_gzip_tar
    let (cold_oci_ms, _) = bench_cold_local(&rt, &v1_oci, 3);

    // 3. warm_incremental_oci_gzip (persistent cache has v1, analyze v2 sharing 10/12 base gzip layers)
    let mut inc_local_times = Vec::with_capacity(3);
    for run_idx in 0..3 {
        let cdir = dir.path().join(format!("inc_local_{run_idx}"));
        let ldir = cdir.join("layers");
        let adir = cdir.join("analysis");
        create_dir_all(&ldir).unwrap();
        create_dir_all(&adir).unwrap();
        let analyzer = Analyzer::builder()
            .cache(CacheConfig::persistent(&ldir, &adir))
            .allow_local_file(true)
            .build()
            .unwrap();
        rt.block_on(analyzer.analyze(
            &format!("file://{}", v1_oci.display()),
            AnalyzeOptions::default().verify_dup(true),
        ))
        .unwrap();
        let start = Instant::now();
        let _ = rt
            .block_on(analyzer.analyze(
                &format!("file://{}", v2_oci.display()),
                AnalyzeOptions::default().verify_dup(true),
            ))
            .unwrap();
        inc_local_times.push(start.elapsed());
    }
    let warm_inc_local_ms = median_ms(inc_local_times);

    // 4-6. Registry cold, incremental, and disk analysis cache hit
    let mut reg_cold_times = Vec::with_capacity(3);
    let mut reg_inc_times = Vec::with_capacity(3);
    let mut reg_cache_hit_times = Vec::with_capacity(5);
    let mut last_v2_res = None;
    let mut last_v1_reg_res = None;
    for run_idx in 0..3 {
        let cdir = dir.path().join(format!("reg_{run_idx}"));
        let ldir = cdir.join("layers");
        let adir = cdir.join("analysis");
        let analyzer = Analyzer::builder()
            .cache(CacheConfig::persistent(&ldir, &adir))
            .build()
            .unwrap();
        let t0 = Instant::now();
        let v1_r = rt
            .block_on(
                analyzer.analyze_info(reg.image("v1"), AnalyzeOptions::default().verify_dup(true)),
            )
            .unwrap();
        reg_cold_times.push(t0.elapsed());

        let t1 = Instant::now();
        let v2_r = rt
            .block_on(
                analyzer.analyze_info(reg.image("v2"), AnalyzeOptions::default().verify_dup(true)),
            )
            .unwrap();
        reg_inc_times.push(t1.elapsed());
        last_v1_reg_res = Some(v1_r);
        last_v2_res = Some((analyzer, ldir, adir, v2_r));
    }
    let reg_v1_res = last_v1_reg_res.unwrap();
    let (diff_analyzer, diff_ldir, diff_adir, v2_res) = last_v2_res.unwrap();
    for _ in 0..5 {
        let fresh_reader = Analyzer::builder()
            .cache(CacheConfig::persistent(&diff_ldir, &diff_adir))
            .build()
            .unwrap();
        let t2 = Instant::now();
        let _ = rt
            .block_on(
                fresh_reader.analyze_info(
                    reg.image("v1"),
                    AnalyzeOptions::default()
                        .verify_dup(true)
                        .skip_memory_cache(true),
                ),
            )
            .unwrap();
        reg_cache_hit_times.push(t2.elapsed());
    }

    // 7. compute_diff_v1_v2 (using local OCI v1 and v2 with cached blobs)
    let v1_ref = format!("http://{}/team/app:v1", reg.addr);
    let v2_ref = format!("http://{}/team/app:v2", reg.addr);
    let mut diff_full_times = Vec::with_capacity(3);
    for _ in 0..3 {
        let t = Instant::now();
        let diff = rt
            .block_on(diff_analyzer.compute_diff(
                &v1_ref,
                &v2_ref,
                Arc::clone(&reg_v1_res),
                Arc::clone(&v2_res),
                DiffOptions::default(),
            ))
            .unwrap();
        diff_full_times.push(t.elapsed());
        assert!(diff.content_verified);
        assert!(diff.content_verified_files > 0);
    }

    // 8. report_json_serialize
    let summary = v1_res.summary();
    let mut json_full_times = Vec::with_capacity(5);
    let mut json_notree_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let t = Instant::now();
        let buf = to_vec(&v1_res.report(&summary)).unwrap();
        black_box(buf.len());
        json_full_times.push(t.elapsed());

        let t2 = Instant::now();
        let buf2 = to_vec(&v1_res.report_without_trees(&summary)).unwrap();
        black_box(buf2.len());
        json_notree_times.push(t2.elapsed());
    }

    // 9. build_recommendations
    let mut rec_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let t = Instant::now();
        let recs = build_recommendations(&v1_res, Lang::En);
        black_box(recs.len());
        rec_times.push(t.elapsed());
    }

    // 10. final_filesystem
    let mut fs_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let t = Instant::now();
        let fs = final_filesystem(&v1_res.file_tree_list);
        black_box(fs.len());
        fs_times.push(t.elapsed());
    }

    // 11. diff_images (pure CPU)
    let mut diff_cpu_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let t = Instant::now();
        let d = diff_images(&reg_v1_res, &v2_res);
        black_box(d.changed.count);
        diff_cpu_times.push(t.elapsed());
    }

    println!("=== diving-core perf_bench (release, median ms) ===");
    println!("cold_docker_save_tar        : {:>8.2} ms", cold_docker_ms);
    println!("cold_oci_gzip_tar           : {:>8.2} ms", cold_oci_ms);
    println!(
        "warm_incremental_oci_gzip   : {:>8.2} ms",
        warm_inc_local_ms
    );
    println!(
        "registry_cold_v1            : {:>8.2} ms",
        median_ms(reg_cold_times)
    );
    println!(
        "registry_warm_inc_v2        : {:>8.2} ms",
        median_ms(reg_inc_times)
    );
    println!(
        "registry_analysis_cache_hit : {:>8.2} ms",
        median_ms(reg_cache_hit_times)
    );
    println!(
        "compute_diff_v1_v2          : {:>8.2} ms",
        median_ms(diff_full_times)
    );
    println!(
        "report_json_full            : {:>8.2} ms",
        median_ms(json_full_times)
    );
    println!(
        "report_json_no_tree         : {:>8.2} ms",
        median_ms(json_notree_times)
    );
    println!(
        "build_recommendations       : {:>8.2} ms",
        median_ms(rec_times)
    );
    println!(
        "final_filesystem            : {:>8.2} ms",
        median_ms(fs_times)
    );
    println!(
        "diff_images_cpu             : {:>8.2} ms",
        median_ms(diff_cpu_times)
    );
}
