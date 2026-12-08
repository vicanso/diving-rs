use super::elf::{
    is_executable_bits, is_shared_object, strip_savings, EntrypointHints, MAX_BINARY_BYTES,
    MAX_STRIP_CANDIDATE_BYTES, MIN_STRIP_CANDIDATE_BYTES, MIN_STRIP_SAVINGS,
};
use super::oci_image::MIN_DUP_FILE_SIZE;
use super::ImageFileInfo;
use crate::error::{Error, IoSnafu, Result, TarSnafu};
use crate::sensitive::{scan_content_secrets, should_scan_content};
use crate::store::LayerUnstrippedEntry;
use flate2::read::MultiGzDecoder as GzipDecoder;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use snafu::ResultExt;
use std::collections::{HashMap, HashSet};
use std::fs::{read_dir, File};
use std::io::{BufReader, Read, Result as IoResult, Seek, SeekFrom, Take};
use std::path::Path;
use std::str::from_utf8;
use tar::{Archive, EntryType, Header};

pub(crate) const IO_BUF_SIZE: usize = 256 * 1024;
const MAX_TAR_ENTRIES: usize = 500_000;
const MAX_LAYER_UNPACK_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Wraps any `Read` and counts the total bytes read, letting us measure the
/// decompressed size without buffering the full output.
struct CountingReader<R: Read> {
    inner: R,
    count: u64,
}

impl<R: Read> CountingReader<R> {
    fn new(inner: R) -> Self {
        Self { inner, count: 0 }
    }
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
        let n = self.inner.read(buf)?;
        self.count = self.count.saturating_add(n as u64);
        if self.count > MAX_LAYER_UNPACK_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "layer decompressed size exceeds safety limit ({MAX_LAYER_UNPACK_BYTES} bytes)"
                ),
            ));
        }
        Ok(n)
    }
}

/// Reject tar entries whose paths could escape the conceptual layer root.
fn is_safe_tar_path(path: &str) -> bool {
    let p = path.trim_start_matches("./");
    if p.starts_with('/') || p.starts_with('\\') {
        return false;
    }
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return false;
    }
    for component in p.split(['/', '\\']) {
        if component == ".." {
            return false;
        }
    }
    true
}

fn file_type_bits(entry_type: EntryType) -> u32 {
    match entry_type {
        EntryType::Symlink => 0o120000,
        EntryType::Directory => 0o040000,
        EntryType::Char => 0o020000,
        EntryType::Block => 0o060000,
        EntryType::Fifo => 0o010000,
        _ => 0o100000,
    }
}

#[derive(Default)]
pub(crate) struct LayerScanOptions<'a> {
    pub(crate) compute_hashes: bool,
    pub(crate) entrypoint_hints: Option<&'a EntrypointHints>,
}

fn format_unix_mode(mode: u32) -> String {
    match mode {
        0o100644 => return "-rw-r--r--".to_owned(),
        0o100755 => return "-rwxr-xr-x".to_owned(),
        0o120777 => return "lrwxrwxrwx".to_owned(),
        0o100600 => return "-rw-------".to_owned(),
        0o100444 => return "-r--r--r--".to_owned(),
        0o100664 => return "-rw-rw-r--".to_owned(),
        0o100775 => return "-rwxrwxr-x".to_owned(),
        0o040755 => return "drwxr-xr-x".to_owned(),
        0o100640 => return "-rw-r-----".to_owned(),
        0o100750 => return "-rwxr-x---".to_owned(),
        0o104755 => return "-rwsr-xr-x".to_owned(),
        0o100666 => return "-rw-rw-rw-".to_owned(),
        0o100777 => return "-rwxrwxrwx".to_owned(),
        _ => {}
    }
    let mut out = [b'-'; 10];
    out[0] = match mode & 0o170000 {
        0o040000 => b'd',
        0o120000 => b'l',
        0o020000 => b'c',
        0o060000 => b'b',
        0o010000 => b'p',
        0o140000 => b's',
        _ => b'-',
    };
    let rwx = |dst: &mut [u8], bits: u32, special: bool, special_char: u8, special_upper: u8| {
        dst[0] = if (bits & 4) != 0 { b'r' } else { b'-' };
        dst[1] = if (bits & 2) != 0 { b'w' } else { b'-' };
        dst[2] = match ((bits & 1) != 0, special) {
            (true, true) => special_char,
            (false, true) => special_upper,
            (true, false) => b'x',
            (false, false) => b'-',
        };
    };
    rwx(
        &mut out[1..4],
        (mode >> 6) & 7,
        (mode & 0o4000) != 0,
        b's',
        b'S',
    );
    rwx(
        &mut out[4..7],
        (mode >> 3) & 7,
        (mode & 0o2000) != 0,
        b's',
        b'S',
    );
    rwx(&mut out[7..10], mode & 7, (mode & 0o1000) != 0, b't', b'T');
    String::from_utf8(out.to_vec()).unwrap_or_default()
}

struct CollectedLayer {
    files: Vec<ImageFileInfo>,
    os_release: Option<(String, Vec<u8>)>,
    content_secrets: Vec<(String, u64, String)>,
    file_hashes: Vec<(String, [u8; 32])>,
    unstripped_candidates: Vec<LayerUnstrippedEntry>,
    preloaded_probes: FxHashMap<String, Vec<u8>>,
}

const MAX_CONTENT_SECRETS_PER_LAYER: usize = 64;

pub(crate) fn is_os_release_entry(clean_path: &str) -> Option<&'static str> {
    match clean_path {
        "etc/os-release" => Some("etc/os-release"),
        "usr/lib/os-release" => Some("usr/lib/os-release"),
        "etc/alpine-release" => Some("etc/alpine-release"),
        "etc/debian_version" => Some("etc/debian_version"),
        "etc/redhat-release" => Some("etc/redhat-release"),
        _ => None,
    }
}

pub(crate) fn normalize_tar_path(path: &str) -> &str {
    path.trim_start_matches("./").trim_start_matches('/')
}

fn hash_reader(reader: &mut dyn Read, prefix: &[u8], buf: &mut [u8]) -> Result<[u8; 32]> {
    let mut hasher = blake3::Hasher::new();
    if !prefix.is_empty() {
        hasher.update(prefix);
    }
    loop {
        let n = reader.read(buf).context(IoSnafu {})?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(*hasher.finalize().as_bytes())
}

fn collect_tar_entries<R: Read>(
    archive: &mut Archive<R>,
    scan_opts: &LayerScanOptions<'_>,
) -> Result<CollectedLayer> {
    let mut files = vec![];
    let mut os_release: Option<(String, Vec<u8>)> = None;
    let mut content_secrets: Vec<(String, u64, String)> = vec![];
    let mut file_hashes: Vec<(String, [u8; 32])> = vec![];
    let mut unstripped_candidates: Vec<LayerUnstrippedEntry> = vec![];
    let mut preloaded_probes: FxHashMap<String, Vec<u8>> = FxHashMap::default();
    let mut scratch: Vec<u8> = Vec::new();
    let mut chunk_buf = [0u8; 64 * 1024];

    for entry in archive.entries().context(TarSnafu {})? {
        let mut file = entry.context(TarSnafu {})?;
        let header = file.header();
        let entry_type = header.entry_type();
        if entry_type.is_dir() {
            continue;
        }
        let link = if matches!(entry_type, EntryType::Symlink | EntryType::Link) {
            file.link_name()
                .context(TarSnafu {})?
                .map(|v| v.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let raw_cow = file.path().context(TarSnafu {})?;
        let raw_path = raw_cow.to_string_lossy();
        if !is_safe_tar_path(&raw_path) {
            continue;
        }
        let clean_raw = normalize_tar_path(&raw_path);
        if clean_raw.is_empty() || clean_raw == "." {
            continue;
        }
        let mut is_whiteout = None;
        let mut is_opaque = None;
        let path = match clean_raw.rsplit_once('/') {
            Some((parent, ".wh..wh..opq")) => {
                is_whiteout = Some(true);
                is_opaque = Some(true);
                normalize_tar_path(parent.trim_end_matches('/')).to_owned()
            }
            None if clean_raw == ".wh..wh..opq" => {
                is_whiteout = Some(true);
                is_opaque = Some(true);
                String::new()
            }
            Some((parent, name)) if name.starts_with(".wh.") => {
                is_whiteout = Some(true);
                let stripped = &name[4..];
                let clean_parent = normalize_tar_path(parent.trim_end_matches('/'));
                if clean_parent.is_empty() {
                    stripped.to_owned()
                } else {
                    format!("{clean_parent}/{stripped}")
                }
            }
            None if clean_raw.starts_with(".wh.") => {
                is_whiteout = Some(true);
                clean_raw[4..].to_owned()
            }
            _ => clean_raw.to_owned(),
        };

        let mode = (header.mode().context(TarSnafu {})? & 0o7777) | file_type_bits(entry_type);
        let uid = header.uid().context(TarSnafu {})?;
        let gid = header.gid().context(TarSnafu {})?;
        let size = file.size();

        // Single-pass capture of base-OS release, text secrets, blake3 hashes, unstripped ELFs, and entrypoint binary.
        if is_whiteout.is_none() && entry_type.is_file() {
            let os_canonical = if os_release.is_none() && size > 0 && size <= 32 * 1024 {
                is_os_release_entry(&path)
            } else {
                None
            };
            let want_os = os_canonical.is_some();
            let want_secret = !want_os
                && content_secrets.len() < MAX_CONTENT_SECRETS_PER_LAYER
                && should_scan_content(&path, size);
            let want_strip = link.is_empty()
                && (MIN_STRIP_CANDIDATE_BYTES..=MAX_STRIP_CANDIDATE_BYTES).contains(&size)
                && (is_executable_bits(mode) || is_shared_object(&path));
            let want_hash =
                scan_opts.compute_hashes && link.is_empty() && size >= MIN_DUP_FILE_SIZE;
            let want_probe = link.is_empty()
                && size > 0
                && size <= MAX_BINARY_BYTES as u64
                && scan_opts
                    .entrypoint_hints
                    .is_some_and(|hints| hints.matches(&path));

            if want_strip {
                let mut head = [0u8; 64];
                let head_len = (size as usize).min(head.len());
                file.read_exact(&mut head[..head_len]).context(IoSnafu {})?;
                if head[..head_len].starts_with(b"\x7fELF") {
                    scratch.clear();
                    let cap = (size as usize).min(4 * 1024 * 1024);
                    if scratch.capacity() < cap {
                        scratch.reserve(cap - scratch.len());
                    }
                    scratch.extend_from_slice(&head[..head_len]);
                    if file.read_to_end(&mut scratch).is_ok() {
                        if let Some((debug_bytes, symbol_bytes)) = strip_savings(&scratch) {
                            if debug_bytes + symbol_bytes >= MIN_STRIP_SAVINGS {
                                unstripped_candidates.push(LayerUnstrippedEntry {
                                    path: path.clone(),
                                    size: scratch.len() as u64,
                                    debug_bytes,
                                    symbol_bytes,
                                });
                            }
                        }
                        if want_hash {
                            file_hashes.push((path.clone(), *blake3::hash(&scratch).as_bytes()));
                        }
                        if want_probe {
                            preloaded_probes.insert(path.clone(), scratch.clone());
                        }
                        if want_secret {
                            if let Some(reason) = scan_content_secrets(&path, &scratch) {
                                content_secrets.push((path.clone(), size, reason.to_string()));
                            }
                        }
                    }
                    if scratch.capacity() > 4 * 1024 * 1024 {
                        scratch = Vec::new();
                    }
                } else if want_probe || want_secret {
                    scratch.clear();
                    let cap = (size as usize).min(4 * 1024 * 1024);
                    if scratch.capacity() < cap {
                        scratch.reserve(cap - scratch.len());
                    }
                    scratch.extend_from_slice(&head[..head_len]);
                    if file.read_to_end(&mut scratch).is_ok() {
                        if want_hash {
                            file_hashes.push((path.clone(), *blake3::hash(&scratch).as_bytes()));
                        }
                        if want_probe {
                            preloaded_probes.insert(path.clone(), scratch.clone());
                        }
                        if want_secret {
                            if let Some(reason) = scan_content_secrets(&path, &scratch) {
                                content_secrets.push((path.clone(), size, reason.to_string()));
                            }
                        }
                    }
                    if scratch.capacity() > 4 * 1024 * 1024 {
                        scratch = Vec::new();
                    }
                } else if want_hash {
                    if let Ok(hash) = hash_reader(&mut file, &head[..head_len], &mut chunk_buf) {
                        file_hashes.push((path.clone(), hash));
                    }
                }
            } else if want_os || want_secret || want_probe {
                scratch.clear();
                let cap = (size as usize).min(4 * 1024 * 1024);
                if scratch.capacity() < cap {
                    scratch.reserve(cap - scratch.len());
                }
                if file.read_to_end(&mut scratch).is_ok() {
                    if let Some(canonical) = os_canonical {
                        os_release = Some((canonical.to_string(), scratch.clone()));
                    }
                    if want_secret {
                        if let Some(reason) = scan_content_secrets(&path, &scratch) {
                            content_secrets.push((path.clone(), size, reason.to_string()));
                        }
                    }
                    if want_hash {
                        file_hashes.push((path.clone(), *blake3::hash(&scratch).as_bytes()));
                    }
                    if want_probe {
                        preloaded_probes.insert(path.clone(), scratch.clone());
                    }
                }
                if scratch.capacity() > 4 * 1024 * 1024 {
                    scratch = Vec::new();
                }
            } else if want_hash {
                if let Ok(hash) = hash_reader(&mut file, &[], &mut chunk_buf) {
                    file_hashes.push((path.clone(), hash));
                }
            }
        }

        if files.len() >= MAX_TAR_ENTRIES {
            return Err(Error::Other {
                message: format!("layer exceeds maximum tar entry count ({MAX_TAR_ENTRIES})"),
            });
        }
        files.push(ImageFileInfo {
            path,
            link,
            size,
            mode: format_unix_mode(mode),
            uid,
            gid,
            is_whiteout,
            is_opaque,
        });
    }
    Ok(CollectedLayer {
        files,
        os_release,
        content_secrets,
        file_hashes,
        unstripped_candidates,
        preloaded_probes,
    })
}

/// Whether `path` is under directory `dir` (or is `dir` itself).
#[cfg(test)]
pub fn path_under_dir(path: &str, dir: &str) -> bool {
    dir.is_empty()
        || path == dir
        || (path.len() > dir.len() && path.as_bytes()[dir.len()] == b'/' && path.starts_with(dir))
}

fn tar_checksum_valid(block: &[u8; 512], header: &Header) -> bool {
    let Ok(expected) = header.cksum() else {
        return false;
    };
    let mut sum = 256u32;
    for &b in &block[..148] {
        sum = sum.wrapping_add(u32::from(b));
    }
    for &b in &block[156..] {
        sum = sum.wrapping_add(u32::from(b));
    }
    sum == expected
}

fn parse_pax_records(data: &[u8], pax_path: &mut Option<String>, pax_size: &mut Option<u64>) {
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(sp) = data[pos..].iter().position(|&b| b == b' ') else {
            break;
        };
        let Ok(len_str) = from_utf8(&data[pos..pos + sp]) else {
            break;
        };
        let Ok(rec_len) = len_str.parse::<usize>() else {
            break;
        };
        if rec_len == 0 || pos + rec_len > data.len() || sp + 1 >= rec_len {
            break;
        }
        let rec = &data[pos + sp + 1..pos + rec_len];
        let trimmed = rec.strip_suffix(b"\n").unwrap_or(rec);
        if let Some(eq) = trimmed.iter().position(|&b| b == b'=') {
            let key = &trimmed[..eq];
            let val = &trimmed[eq + 1..];
            if key == b"path" {
                *pax_path = Some(String::from_utf8_lossy(val).into_owned());
            } else if key == b"size" {
                if let Ok(s) = from_utf8(val) {
                    if let Ok(sz) = s.parse::<u64>() {
                        *pax_size = Some(sz);
                    }
                }
            }
        }
        pos += rec_len;
    }
}

fn try_build_tar_index_seek(tar: &str) -> Option<HashMap<String, (u64, u64)>> {
    let mut file = File::open(tar).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut entries = HashMap::new();
    let mut block = [0u8; 512];
    let mut zero_blocks = 0u8;
    let mut pax_path: Option<String> = None;
    let mut pax_size: Option<u64> = None;
    let mut gnu_long_path: Option<String> = None;

    loop {
        let mut read_len = 0usize;
        while read_len < 512 {
            let n = file.read(&mut block[read_len..]).ok()?;
            if n == 0 {
                if read_len == 0 {
                    return Some(entries);
                }
                return None;
            }
            read_len += n;
        }
        if block == [0u8; 512] {
            zero_blocks += 1;
            if zero_blocks >= 2 {
                break;
            }
            continue;
        }
        zero_blocks = 0;

        let header = Header::from_byte_slice(&block);
        if !tar_checksum_valid(&block, header) {
            return None;
        }
        let entry_type = header.entry_type();
        let raw_size = header.entry_size().ok()?;
        let size = pax_size.take().unwrap_or(raw_size);
        let padded = size.div_ceil(512).checked_mul(512)?;
        let pos = file.stream_position().ok()?;
        if pos.checked_add(padded)? > file_len {
            return None;
        }

        if entry_type == EntryType::XGlobalHeader {
            return None;
        }
        if entry_type == EntryType::XHeader {
            if size > 64 * 1024 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            file.read_exact(&mut buf).ok()?;
            parse_pax_records(&buf, &mut pax_path, &mut pax_size);
            if padded > size {
                file.seek(SeekFrom::Current((padded - size) as i64)).ok()?;
            }
            continue;
        }
        if entry_type == EntryType::GNULongName {
            if size > 64 * 1024 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            file.read_exact(&mut buf).ok()?;
            while buf.last() == Some(&0) {
                buf.pop();
            }
            gnu_long_path = Some(String::from_utf8_lossy(&buf).into_owned());
            if padded > size {
                file.seek(SeekFrom::Current((padded - size) as i64)).ok()?;
            }
            continue;
        }
        if entry_type == EntryType::GNULongLink {
            if padded > 0 {
                file.seek(SeekFrom::Current(padded as i64)).ok()?;
            }
            continue;
        }

        let path = gnu_long_path
            .take()
            .or_else(|| pax_path.take())
            .or_else(|| header.path().ok().map(|p| p.to_string_lossy().into_owned()))?;
        entries.insert(path, (pos, size));
        if padded > 0 {
            file.seek(SeekFrom::Current(padded as i64)).ok()?;
        }
    }
    Some(entries)
}

/// One-pass index of a local image archive: entry path → (data offset, size).
#[derive(Debug)]
pub struct TarIndex {
    tar_path: String,
    is_dir: bool,
    entries: HashMap<String, (u64, u64)>,
}

fn index_directory(
    root: &Path,
    dir: &Path,
    entries: &mut HashMap<String, (u64, u64)>,
) -> Result<()> {
    for entry in read_dir(dir).context(IoSnafu {})? {
        let entry = entry.context(IoSnafu {})?;
        let path = entry.path();
        let meta = entry.metadata().context(IoSnafu {})?;
        if meta.is_dir() {
            index_directory(root, &path, entries)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            entries.insert(rel, (0, meta.len()));
        }
    }
    Ok(())
}

impl TarIndex {
    /// Scan the archive once and record every entry's data offset + size.
    pub fn build(tar: &str) -> Result<TarIndex> {
        let root = Path::new(tar);
        if root.is_dir() {
            let mut entries = HashMap::new();
            index_directory(root, root, &mut entries)?;
            return Ok(TarIndex {
                tar_path: tar.to_string(),
                is_dir: true,
                entries,
            });
        }
        if let Some(entries) = try_build_tar_index_seek(tar) {
            return Ok(TarIndex {
                tar_path: tar.to_string(),
                is_dir: false,
                entries,
            });
        }
        let file = File::open(tar).context(TarSnafu {})?;
        let mut archive = Archive::new(BufReader::with_capacity(IO_BUF_SIZE, file));
        let mut entries = HashMap::new();
        for entry in archive.entries().context(TarSnafu {})? {
            let entry = entry.context(TarSnafu {})?;
            let path = entry
                .path()
                .context(TarSnafu {})?
                .to_string_lossy()
                .to_string();
            entries.insert(path, (entry.raw_file_position(), entry.size()));
        }
        Ok(TarIndex {
            tar_path: tar.to_string(),
            is_dir: false,
            entries,
        })
    }

    pub fn size_of(&self, filename: &str) -> Option<u64> {
        self.entries.get(filename).map(|&(_, size)| size)
    }

    pub fn open_reader(&self, filename: &str) -> Result<(Take<File>, u64)> {
        let &(offset, size) = self.entries.get(filename).ok_or(Error::FileNotFound)?;
        let path = if self.is_dir {
            Path::new(&self.tar_path).join(filename)
        } else {
            Path::new(&self.tar_path).to_path_buf()
        };
        let mut file = File::open(path).context(TarSnafu {})?;
        file.seek(SeekFrom::Start(offset)).context(IoSnafu {})?;
        Ok((file.take(size), size))
    }

    pub fn read(&self, filename: &str) -> Result<Vec<u8>> {
        let (mut reader, size) = self.open_reader(filename)?;
        let mut content = Vec::with_capacity(size as usize);
        reader.read_to_end(&mut content).context(IoSnafu {})?;
        Ok(content)
    }
}

/// Scan a layer archive once and return the content of the first OS-release file found.
pub fn get_os_release_from_layer<R: Read>(
    reader: R,
    media_type: &str,
) -> Option<(&'static str, Vec<u8>)> {
    const CANDIDATES: &[&str] = &[
        "etc/os-release",
        "usr/lib/os-release",
        "etc/alpine-release",
        "etc/debian_version",
        "etc/redhat-release",
    ];

    macro_rules! scan {
        ($rdr:expr) => {{
            let mut archive = Archive::new($rdr);
            let entries = archive.entries().ok()?;
            for entry in entries {
                let mut entry = entry.ok()?;
                let raw = entry.path().ok()?;
                let name = raw.to_string_lossy();
                let name = normalize_tar_path(&name);
                if let Some(&hit) = CANDIDATES.iter().find(|&&c| c == name) {
                    let mut buf = Vec::new();
                    entry.read_to_end(&mut buf).ok()?;
                    return Some((hit, buf));
                }
            }
            None
        }};
    }

    if media_type.contains("gzip") {
        scan!(GzipDecoder::new(reader))
    } else if media_type.contains("zstd") {
        scan!(zstd::Decoder::new(reader).ok()?)
    } else {
        scan!(reader)
    }
}

fn decode_layer<'a, R: Read + 'a>(reader: R, media_type: &str) -> Result<Box<dyn Read + 'a>> {
    Ok(if media_type.contains("gzip") {
        Box::new(GzipDecoder::new(reader))
    } else if media_type.contains("zstd") {
        Box::new(
            zstd::Decoder::new(reader).map_err(|source| Error::Decompress {
                message: format!("Zstd decode fail: {source}"),
            })?,
        )
    } else {
        Box::new(reader)
    })
}

/// One pass over a layer, optionally extracting files in `strip_targets` (spelled
/// without `./` or leading `/`) for `on_strip` and blake3-hashing files in `dup_targets`.
pub(crate) fn scan_blob_targets<R: Read>(
    reader: R,
    media_type: &str,
    strip_targets: &HashSet<String>,
    dup_targets: &HashSet<String>,
    max_strip_bytes: u64,
    mut on_strip: impl FnMut(&str, &[u8]),
) -> Result<HashMap<String, String>> {
    if strip_targets.is_empty() && dup_targets.is_empty() {
        return Ok(HashMap::new());
    }
    let mut archive = Archive::new(decode_layer(reader, media_type)?);
    let mut dup_hashes: HashMap<String, String> = HashMap::new();
    let mut seen_strip = 0usize;
    for entry in archive.entries().context(TarSnafu {})? {
        let mut entry = entry.context(TarSnafu {})?;
        let raw = entry
            .path()
            .context(TarSnafu {})?
            .to_string_lossy()
            .into_owned();
        let normalized = normalize_tar_path(&raw);
        let want_strip = strip_targets.contains(normalized);
        let dup_key = if dup_targets.contains(&raw) {
            Some(raw.clone())
        } else if dup_targets.contains(normalized) {
            Some(normalized.to_string())
        } else {
            None
        };
        if !want_strip && dup_key.is_none() {
            continue;
        }
        let size = entry.size();
        if want_strip {
            seen_strip += 1;
            if size <= max_strip_bytes {
                let mut content = Vec::with_capacity(size as usize);
                entry.read_to_end(&mut content).context(IoSnafu {})?;
                on_strip(normalized, &content);
                if let Some(k) = dup_key {
                    dup_hashes.insert(k, blake3::hash(&content).to_hex().to_string());
                }
            } else if let Some(k) = dup_key {
                let mut hasher = blake3::Hasher::new();
                hasher.update_reader(&mut entry).context(IoSnafu {})?;
                dup_hashes.insert(k, hasher.finalize().to_hex().to_string());
            }
        } else if let Some(k) = dup_key {
            let mut hasher = blake3::Hasher::new();
            hasher.update_reader(&mut entry).context(IoSnafu {})?;
            dup_hashes.insert(k, hasher.finalize().to_hex().to_string());
        }
        if seen_strip >= strip_targets.len() && dup_hashes.len() >= dup_targets.len() {
            break;
        }
    }
    Ok(dup_hashes)
}

fn with_layer_entry<'a, R: Read + 'a, T>(
    reader: R,
    media_type: &str,
    filename: &str,
    on_match: impl FnOnce(&mut dyn Read, u64) -> Result<T>,
) -> Result<T> {
    let want = normalize_tar_path(filename);
    let mut archive = Archive::new(decode_layer(reader, media_type)?);
    for entry in archive.entries().context(TarSnafu {})? {
        let mut entry = entry.context(TarSnafu {})?;
        let name = entry
            .path()
            .context(TarSnafu {})?
            .to_string_lossy()
            .to_string();
        if normalize_tar_path(&name) == want {
            let size = entry.size();
            return on_match(&mut entry, size);
        }
    }
    Err(Error::FileNotFound)
}

pub fn get_file_content_from_layer<R: Read>(
    reader: R,
    media_type: &str,
    filename: &str,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    with_layer_entry(reader, media_type, filename, |entry, size| {
        if size > max_bytes {
            return Err(Error::FileTooLarge {
                file: filename.trim_start_matches("./").to_string(),
                size,
                limit: max_bytes,
            });
        }
        let mut content = Vec::with_capacity(size as usize);
        entry.read_to_end(&mut content).context(IoSnafu {})?;
        Ok(content)
    })
}

/// Stream a file out of a layer in chunks without buffering the entire file in RAM.
pub fn stream_file_from_layer<R: Read, F>(
    reader: R,
    media_type: &str,
    filename: &str,
    max_bytes: u64,
    mut on_chunk: F,
) -> Result<()>
where
    F: FnMut(&[u8]) -> Result<()>,
{
    with_layer_entry(reader, media_type, filename, |entry, size| {
        if size > max_bytes {
            return Err(Error::FileTooLarge {
                file: filename.trim_start_matches("./").to_string(),
                size,
                limit: max_bytes,
            });
        }
        let mut buf = [0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let n = entry.read(&mut buf).context(IoSnafu {})?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > max_bytes {
                return Err(Error::FileTooLarge {
                    file: filename.trim_start_matches("./").to_string(),
                    size: total,
                    limit: max_bytes,
                });
            }
            on_chunk(&buf[..n])?;
        }
        Ok(())
    })
}

pub fn get_file_head_from_layer<R: Read>(
    reader: R,
    media_type: &str,
    filename: &str,
    limit: u64,
) -> Result<(Vec<u8>, u64)> {
    with_layer_entry(reader, media_type, filename, |entry, size| {
        let mut head = Vec::with_capacity(size.min(limit) as usize);
        entry
            .take(limit)
            .read_to_end(&mut head)
            .context(IoSnafu {})?;
        Ok((head, size))
    })
}

pub fn hash_files_from_layer<R: Read>(
    reader: R,
    media_type: &str,
    targets: &HashSet<String>,
) -> Result<HashMap<String, String>> {
    let empty = HashSet::new();
    scan_blob_targets(reader, media_type, &empty, targets, 0, |_, _| {})
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageLayerInfo {
    pub size: u64,
    pub unpack_size: u64,
    pub files: Vec<ImageFileInfo>,
    #[serde(default, skip_serializing)]
    pub os_release: Option<(String, Vec<u8>)>,
    #[serde(default, skip_serializing)]
    pub content_secrets: Vec<(String, u64, String)>,
    #[serde(skip)]
    pub(crate) file_hashes: Vec<(String, [u8; 32])>,
    #[serde(skip)]
    pub(crate) unstripped_candidates: Vec<LayerUnstrippedEntry>,
    #[serde(skip)]
    pub(crate) preloaded_probes: FxHashMap<String, Vec<u8>>,
}

pub(crate) fn get_files_from_layer_with_opts<R: Read>(
    reader: R,
    media_type: &str,
    compressed_size: u64,
    scan_opts: &LayerScanOptions<'_>,
) -> Result<ImageLayerInfo> {
    macro_rules! parse_layer {
        ($reader:expr) => {{
            let mut counting = CountingReader::new($reader);
            let collected = collect_tar_entries(&mut Archive::new(&mut counting), scan_opts)?;
            (collected, counting.count)
        }};
    }

    let (collected, unpack_size) = if media_type.contains("gzip") {
        parse_layer!(GzipDecoder::new(reader))
    } else if media_type.contains("zstd") {
        let dec = zstd::Decoder::new(reader).map_err(|source| Error::Decompress {
            message: format!("Zstd decode fail: {source}"),
        })?;
        parse_layer!(dec)
    } else {
        parse_layer!(reader)
    };

    Ok(ImageLayerInfo {
        files: collected.files,
        size: compressed_size,
        unpack_size,
        os_release: collected.os_release,
        content_secrets: collected.content_secrets,
        file_hashes: collected.file_hashes,
        unstripped_candidates: collected.unstripped_candidates,
        preloaded_probes: collected.preloaded_probes,
    })
}

#[cfg(test)]
pub fn get_files_from_layer<R: Read>(
    reader: R,
    media_type: &str,
    compressed_size: u64,
) -> Result<ImageLayerInfo> {
    get_files_from_layer_with_opts(
        reader,
        media_type,
        compressed_size,
        &LayerScanOptions::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_tar_paths_accept_normal_entries() {
        assert!(is_safe_tar_path("usr/bin/app"));
        assert!(is_safe_tar_path("./etc/os-release"));
        assert!(is_safe_tar_path("var/lib/dpkg/status"));
        assert!(is_safe_tar_path("a/b/c/d.txt"));
    }

    #[test]
    fn safe_tar_paths_reject_traversal_and_absolute() {
        assert!(!is_safe_tar_path("/etc/passwd"));
        assert!(!is_safe_tar_path("\\windows\\system32\\cmd.exe"));
        assert!(!is_safe_tar_path("../etc/shadow"));
        assert!(!is_safe_tar_path("a/../../etc/shadow"));
        assert!(!is_safe_tar_path("foo/../bar"));
        assert!(!is_safe_tar_path("C:\\windows\\system32"));
        assert!(!is_safe_tar_path("./../etc/shadow"));
    }

    #[test]
    fn path_under_dir_matches_prefix() {
        assert!(path_under_dir("usr/bin/app", "usr"));
        assert!(path_under_dir("usr", "usr"));
        assert!(!path_under_dir("usrbin", "usr"));
        assert!(path_under_dir("anything", ""));
    }

    fn append(builder: &mut tar::Builder<Vec<u8>>, path: &str, data: &[u8]) {
        let mut h = tar::Header::new_gnu();
        h.set_path(path).unwrap();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_uid(0);
        h.set_gid(0);
        h.set_cksum();
        builder.append(&h, data).unwrap();
    }

    #[test]
    fn modes_carry_the_file_type_character() {
        use std::io::Cursor;
        use tar::{Builder, Header};

        let mut builder = Builder::new(Vec::new());
        append(&mut builder, "etc/app.conf", b"a: 1");
        let mut suid = Header::new_gnu();
        suid.set_path("usr/bin/su").unwrap();
        suid.set_size(2);
        suid.set_mode(0o4755);
        suid.set_uid(0);
        suid.set_gid(0);
        suid.set_cksum();
        builder.append(&suid, &b"su"[..]).unwrap();
        let mut link = Header::new_gnu();
        link.set_entry_type(EntryType::Symlink);
        link.set_path("bin/sh").unwrap();
        link.set_link_name("/bin/busybox").unwrap();
        link.set_size(0);
        link.set_mode(0o777);
        link.set_uid(0);
        link.set_gid(0);
        link.set_cksum();
        builder.append(&link, &b""[..]).unwrap();
        let data = builder.into_inner().unwrap();

        let info = get_files_from_layer(Cursor::new(data), "application/tar", 0).unwrap();
        let modes: Vec<(&str, &str)> = info
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.mode.as_str()))
            .collect();
        assert_eq!(
            modes,
            [
                ("etc/app.conf", "-rw-r--r--"),
                ("usr/bin/su", "-rwsr-xr-x"),
                ("bin/sh", "lrwxrwxrwx"),
            ]
        );
    }

    #[test]
    fn tar_index_reads_entries_after_one_scan() {
        use tar::Builder;

        let dir = tempfile::tempdir().unwrap();
        let tar_path = dir.path().join("sample.tar");
        let mut builder = Builder::new(Vec::new());
        append(&mut builder, "manifest.json", b"[]");
        append(&mut builder, "abc/layer.tar", b"layer-bytes-here");
        let data = builder.into_inner().unwrap();
        std::fs::write(&tar_path, &data).unwrap();

        let index = TarIndex::build(tar_path.to_str().unwrap()).unwrap();
        assert_eq!(index.size_of("manifest.json"), Some(2));
        assert_eq!(index.size_of("abc/layer.tar"), Some(16));
        assert_eq!(index.size_of("missing"), None);
        assert_eq!(index.read("manifest.json").unwrap(), b"[]");
        assert_eq!(index.read("abc/layer.tar").unwrap(), b"layer-bytes-here");
        assert!(matches!(index.read("missing"), Err(Error::FileNotFound)));

        let (mut reader, size) = index.open_reader("abc/layer.tar").unwrap();
        assert_eq!(size, 16);
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).unwrap();
        assert_eq!(buf, b"layer-bytes-here");
    }

    #[test]
    fn layer_file_lookup_matches_dot_slash_spellings() {
        use std::io::Cursor;
        use tar::Builder;

        let mut builder = Builder::new(Vec::new());
        append(&mut builder, "./etc/hostname", b"web-1");
        append(&mut builder, "usr/bin/app", b"ELF!");
        let data = builder.into_inner().unwrap();

        let content =
            get_file_content_from_layer(Cursor::new(&data), "tar", "etc/hostname", u64::MAX)
                .unwrap();
        assert_eq!(content, b"web-1");
        let content =
            get_file_content_from_layer(Cursor::new(&data), "tar", "./usr/bin/app", u64::MAX)
                .unwrap();
        assert_eq!(content, b"ELF!");
        assert!(
            get_file_content_from_layer(Cursor::new(&data), "tar", "missing", u64::MAX).is_err()
        );
        let (head, size) =
            get_file_head_from_layer(Cursor::new(&data), "tar", "etc/hostname", 3).unwrap();
        assert_eq!((head.as_slice(), size), (&b"web"[..], 5));
        assert!(matches!(
            get_file_content_from_layer(Cursor::new(&data), "tar", "etc/hostname", 3),
            Err(Error::FileTooLarge {
                size: 5,
                limit: 3,
                ..
            })
        ));
    }

    #[test]
    fn whiteout_rename_only_touches_last_segment() {
        use std::io::Cursor;
        use tar::Builder;

        let mut builder = Builder::new(Vec::new());
        append(&mut builder, "x/.wh.f/.wh.f", &[]);
        append(&mut builder, "app/.wh.a.wh.b", &[]);
        let data = builder.into_inner().unwrap();

        let mut archive = Archive::new(Cursor::new(data));
        let files = collect_tar_entries(&mut archive, &LayerScanOptions::default())
            .unwrap()
            .files;

        let nested = files.iter().find(|f| f.path == "x/.wh.f/f").unwrap();
        assert_eq!(nested.is_whiteout, Some(true));
        let interior = files.iter().find(|f| f.path == "app/a.wh.b").unwrap();
        assert_eq!(interior.is_whiteout, Some(true));
    }

    #[test]
    fn collect_tar_entries_parses_whiteout_and_opaque() {
        use std::io::Cursor;
        use tar::Builder;

        let mut builder = Builder::new(Vec::new());
        append(&mut builder, "app/config.json", b"{}");
        append(&mut builder, "app/.wh.secret", &[]);
        append(&mut builder, "cache/.wh..wh..opq", &[]);
        let data = builder.into_inner().unwrap();

        let mut archive = Archive::new(Cursor::new(data));
        let files = collect_tar_entries(&mut archive, &LayerScanOptions::default())
            .unwrap()
            .files;
        assert_eq!(files.len(), 3);

        let normal = files.iter().find(|f| f.path == "app/config.json").unwrap();
        assert!(normal.is_whiteout.is_none());
        assert!(normal.is_opaque.is_none());

        let wh = files.iter().find(|f| f.path == "app/secret").unwrap();
        assert_eq!(wh.is_whiteout, Some(true));
        assert!(wh.is_opaque.is_none());

        let opq = files.iter().find(|f| f.path == "cache").unwrap();
        assert_eq!(opq.is_whiteout, Some(true));
        assert_eq!(opq.is_opaque, Some(true));
    }

    #[test]
    fn content_secrets_scanned_before_and_without_os_release() {
        use std::io::Cursor;
        use tar::Builder;

        let mut builder = Builder::new(Vec::new());
        // Alphabetically before `etc/os-release`, previously skipped when os_release was None
        // or scanned out of order.
        append(
            &mut builder,
            "./app/.env",
            b"AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE\n",
        );
        append(
            &mut builder,
            "./etc/os-release",
            b"PRETTY_NAME=\"Alpine Linux v3.20\"\n",
        );
        append(
            &mut builder,
            "./z/token.txt",
            b"GH_TOKEN=ghp_1234567890abcdefghijklmnopqrstuvwxyz\n",
        );
        let data = builder.into_inner().unwrap();

        let info = get_files_from_layer(Cursor::new(data), "tar", 0).unwrap();
        assert!(info.os_release.is_some());
        let paths: Vec<&str> = info
            .content_secrets
            .iter()
            .map(|(p, _, _)| p.as_str())
            .collect();
        assert!(paths.contains(&"app/.env"), "{paths:?}");
        assert!(paths.contains(&"z/token.txt"), "{paths:?}");
        assert!(info.files.iter().all(|f| !f.path.starts_with("./")));
    }

    #[test]
    fn dot_root_and_root_opaque_whiteout_are_normalized() {
        use std::fs::write as fs_write;
        use std::io::Cursor;
        use tar::Builder;
        use tempfile::tempdir;

        let mut builder = Builder::new(Vec::new());
        append(&mut builder, ".", &[]);
        append(&mut builder, "./", &[]);
        append(&mut builder, "./.wh..wh..opq", &[]);
        append(&mut builder, "./etc/conf.d/app.conf", b"ok");
        let data = builder.into_inner().unwrap();

        let mut archive = Archive::new(Cursor::new(data));
        let files = collect_tar_entries(&mut archive, &LayerScanOptions::default())
            .unwrap()
            .files;
        assert!(!files.iter().any(|f| f.path == "."));
        let root_opq = files.iter().find(|f| f.is_opaque == Some(true)).unwrap();
        assert_eq!(root_opq.path, "");
        assert!(files.iter().any(|f| f.path == "etc/conf.d/app.conf"));
        let _ = (fs_write::<&Path, &[u8]>, tempdir);
    }

    #[test]
    fn format_unix_mode_matches_unix_mode_crate() {
        let file_types = [
            0o100000, 0o040000, 0o120000, 0o020000, 0o060000, 0o010000, 0o140000,
        ];
        let perm_samples = [
            0o0000, 0o0644, 0o0755, 0o0777, 0o4755, 0o4644, 0o2755, 0o2640, 0o1777, 0o1644, 0o7777,
        ];
        for ft in file_types {
            for perm in perm_samples {
                let m = ft | perm;
                assert_eq!(format_unix_mode(m), unix_mode::to_string(m), "mode={m:o}");
            }
        }
    }

    #[test]
    fn seek_tar_index_matches_archive_on_long_paths_and_large_files() {
        use std::fs::write as fs_write;
        use tar::Builder;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let tar_path = dir.path().join("long.tar");
        let long_path = format!("{}/file.txt", "deep_segment_0123456789/".repeat(6));
        let payload = vec![0x55u8; 4096];
        let mut builder = Builder::new(Vec::new());
        append(&mut builder, "short.txt", b"hi");
        let mut h = Header::new_gnu();
        h.set_size(payload.len() as u64);
        h.set_mode(0o644);
        h.set_uid(0);
        h.set_gid(0);
        h.set_cksum();
        builder
            .append_data(&mut h, &long_path, &payload[..])
            .unwrap();
        fs_write(&tar_path, builder.into_inner().unwrap()).unwrap();

        let idx = TarIndex::build(tar_path.to_str().unwrap()).unwrap();
        assert_eq!(idx.size_of("short.txt"), Some(2));
        assert_eq!(idx.size_of(&long_path), Some(4096));
        assert_eq!(idx.read("short.txt").unwrap(), b"hi");
        assert_eq!(idx.read(&long_path).unwrap(), payload);
    }
}
