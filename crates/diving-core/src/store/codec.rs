use diving_model::{
    BigModifiedFileInfo, DockerAnalyzeResult, DuplicateGroup, DuplicatePath, FileTreeItem,
    ImageFileInfo, ImageFileSummary, ImageLayer, Op, Recommendation, RuntimeCompat,
    SensitiveFileInfo, UnixMode, UnstrippedBinary,
};
use rustc_hash::FxHashMap;
use std::result::Result as StdResult;
use std::str::from_utf8;

/// Lightweight unstripped ELF summary recorded during Pass 1 layer scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerUnstrippedEntry {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) debug_bytes: u64,
    pub(crate) symbol_bytes: u64,
}

/// Cached per-layer parsed filesystem, security, hashing, and ELF strip data.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CachedLayerData {
    pub(crate) schema_version: u32,
    pub(crate) size: u64,
    pub(crate) unpack_size: u64,
    pub(crate) files: Vec<ImageFileInfo>,
    pub(crate) os_release: Option<(String, Vec<u8>)>,
    pub(crate) content_secrets: Vec<(String, u64, String)>,
    pub(crate) file_hashes: Vec<(String, [u8; 32])>,
    pub(crate) unstripped_candidates: Vec<LayerUnstrippedEntry>,
}

/// Cached full-image analysis envelope for binary serialization.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CachedAnalysisData {
    pub(crate) schema_version: u32,
    pub(crate) diving_version: String,
    pub(crate) digest: String,
    pub(crate) arch: String,
    pub(crate) cached_at: i64,
    pub(crate) result: DockerAnalyzeResult,
}

/// Cached entrypoint probe summary attached to a layer blob + normalized path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CachedProbeData {
    NonElf,
    Script(Vec<u8>),
    Elf {
        libc: String,
        required_glibc: Option<String>,
        needed_libs: Vec<String>,
    },
}

#[derive(Debug)]
pub(crate) struct DecodeError;

type DecodeResult<T> = StdResult<T, DecodeError>;

const COMMON_MODES: [&str; 14] = [
    "",
    "-rw-r--r--",
    "-rwxr-xr-x",
    "lrwxrwxrwx",
    "-rw-------",
    "-r--r--r--",
    "-rw-rw-r--",
    "-rwxrwxr-x",
    "drwxr-xr-x",
    "-rwsr-xr-x",
    "-rw-r-----",
    "-rwxr-x---",
    "-rw-rw-rw-",
    "-rwxrwxrwx",
];

struct BinWriter {
    buf: Vec<u8>,
}

impl BinWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_bool(&mut self, v: bool) {
        self.write_u8(u8::from(v));
    }

    fn write_u32(&mut self, v: u32) {
        self.write_varint(u64::from(v));
    }

    fn write_usize(&mut self, v: usize) {
        self.write_varint(v as u64);
    }

    fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    fn write_bytes(&mut self, data: &[u8]) {
        self.write_usize(data.len());
        self.buf.extend_from_slice(data);
    }

    fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }

    fn write_fixed32(&mut self, hash: &[u8; 32]) {
        self.buf.extend_from_slice(hash);
    }

    fn write_opt_bool(&mut self, v: Option<bool>) {
        match v {
            None => self.write_u8(0),
            Some(false) => self.write_u8(1),
            Some(true) => self.write_u8(2),
        }
    }

    fn write_opt_usize(&mut self, v: Option<usize>) {
        match v {
            None => self.write_u8(0),
            Some(n) => {
                self.write_u8(1);
                self.write_usize(n);
            }
        }
    }

    fn write_opt_str(&mut self, v: Option<&str>) {
        match v {
            None => self.write_u8(0),
            Some(s) => {
                self.write_u8(1);
                self.write_str(s);
            }
        }
    }

    fn write_mode(&mut self, mode: &str) {
        if let Some(tag) = COMMON_MODES.iter().position(|&m| m == mode) {
            self.write_u8(tag as u8);
        } else {
            self.write_u8(255);
            self.write_str(mode);
        }
    }

    fn write_str_slice(&mut self, items: &[String]) {
        self.write_usize(items.len());
        for s in items {
            self.write_str(s);
        }
    }

    fn write_file_info(&mut self, f: &ImageFileInfo) {
        self.write_str(&f.path);
        self.write_str(&f.link);
        self.write_varint(f.size);
        self.write_mode(f.mode.as_str());
        self.write_varint(u64::from(f.uid));
        self.write_varint(u64::from(f.gid));
        self.write_opt_bool(f.is_whiteout);
        self.write_opt_bool(f.is_opaque);
    }

    fn write_file_tree(&mut self, items: &[FileTreeItem]) {
        self.write_usize(items.len());
        for item in items {
            self.write_str(&item.name);
            self.write_str(&item.link);
            self.write_varint(item.size);
            self.write_mode(item.mode.as_str());
            self.write_varint(u64::from(item.uid));
            self.write_varint(u64::from(item.gid));
            self.write_u8(op_to_u8(&item.op));
            self.write_file_tree(&item.children);
        }
    }
}

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_u8(&mut self) -> DecodeResult<u8> {
        let &b = self.data.get(self.pos).ok_or(DecodeError)?;
        self.pos += 1;
        Ok(b)
    }

    fn read_bool(&mut self) -> DecodeResult<bool> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError),
        }
    }

    fn read_varint(&mut self) -> DecodeResult<u64> {
        let mut out = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            if shift == 63 && b > 1 {
                return Err(DecodeError);
            }
            out |= u64::from(b & 0x7f) << shift;
            if (b & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
            if shift > 63 {
                return Err(DecodeError);
            }
        }
    }

    fn read_u32(&mut self) -> DecodeResult<u32> {
        u32::try_from(self.read_varint()?).map_err(|_| DecodeError)
    }

    fn read_usize(&mut self) -> DecodeResult<usize> {
        usize::try_from(self.read_varint()?).map_err(|_| DecodeError)
    }

    fn read_i64(&mut self) -> DecodeResult<i64> {
        let end = self.pos.checked_add(8).ok_or(DecodeError)?;
        let slice = self.data.get(self.pos..end).ok_or(DecodeError)?;
        self.pos = end;
        Ok(i64::from_le_bytes(
            slice.try_into().map_err(|_| DecodeError)?,
        ))
    }

    fn read_vec_len(&mut self) -> DecodeResult<usize> {
        let len = self.read_usize()?;
        if len > self.remaining() {
            return Err(DecodeError);
        }
        Ok(len)
    }

    fn read_bytes(&mut self) -> DecodeResult<Vec<u8>> {
        let len = self.read_vec_len()?;
        let end = self.pos + len;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice.to_vec())
    }

    fn read_str(&mut self) -> DecodeResult<String> {
        let len = self.read_vec_len()?;
        let end = self.pos + len;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        from_utf8(slice).map(str::to_owned).map_err(|_| DecodeError)
    }

    fn read_fixed32(&mut self) -> DecodeResult<[u8; 32]> {
        let end = self.pos.checked_add(32).ok_or(DecodeError)?;
        let slice = self.data.get(self.pos..end).ok_or(DecodeError)?;
        self.pos = end;
        slice.try_into().map_err(|_| DecodeError)
    }

    fn read_opt_bool(&mut self) -> DecodeResult<Option<bool>> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(false)),
            2 => Ok(Some(true)),
            _ => Err(DecodeError),
        }
    }

    fn read_opt_usize(&mut self) -> DecodeResult<Option<usize>> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_usize()?)),
            _ => Err(DecodeError),
        }
    }

    fn read_opt_str(&mut self) -> DecodeResult<Option<String>> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_str()?)),
            _ => Err(DecodeError),
        }
    }

    fn read_mode(&mut self) -> DecodeResult<UnixMode> {
        let tag = self.read_u8()?;
        if tag == 255 {
            let len = self.read_vec_len()?;
            let end = self.pos + len;
            let slice = &self.data[self.pos..end];
            self.pos = end;
            let s = from_utf8(slice).map_err(|_| DecodeError)?;
            Ok(UnixMode::from_mode_str(s))
        } else if let Some(&mode) = COMMON_MODES.get(tag as usize) {
            Ok(UnixMode::from_mode_str(mode))
        } else {
            Err(DecodeError)
        }
    }

    fn read_str_vec(&mut self) -> DecodeResult<Vec<String>> {
        let len = self.read_vec_len()?;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.read_str()?);
        }
        Ok(out)
    }

    fn read_file_info(&mut self) -> DecodeResult<ImageFileInfo> {
        Ok(ImageFileInfo {
            path: self.read_str()?,
            link: self.read_str()?,
            size: self.read_varint()?,
            mode: self.read_mode()?,
            uid: u32::try_from(self.read_varint()?).unwrap_or(u32::MAX),
            gid: u32::try_from(self.read_varint()?).unwrap_or(u32::MAX),
            is_whiteout: self.read_opt_bool()?,
            is_opaque: self.read_opt_bool()?,
        })
    }

    fn read_file_tree(&mut self, depth: usize) -> DecodeResult<Vec<FileTreeItem>> {
        if depth > 256 {
            return Err(DecodeError);
        }
        let len = self.read_vec_len()?;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(FileTreeItem {
                name: self.read_str()?,
                link: self.read_str()?,
                size: self.read_varint()?,
                mode: self.read_mode()?,
                uid: u32::try_from(self.read_varint()?).unwrap_or(u32::MAX),
                gid: u32::try_from(self.read_varint()?).unwrap_or(u32::MAX),
                op: op_from_u8(self.read_u8()?)?,
                children: self.read_file_tree(depth + 1)?,
            });
        }
        Ok(out)
    }

    fn finish(&self) -> DecodeResult<()> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(DecodeError)
        }
    }
}

fn op_to_u8(op: &Op) -> u8 {
    match op {
        Op::None => 0,
        Op::Removed => 1,
        Op::Modified => 2,
        Op::Added => 3,
    }
}

fn op_from_u8(v: u8) -> DecodeResult<Op> {
    match v {
        0 => Ok(Op::None),
        1 => Ok(Op::Removed),
        2 => Ok(Op::Modified),
        3 => Ok(Op::Added),
        _ => Err(DecodeError),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_layer_data_ref(
    schema_version: u32,
    size: u64,
    unpack_size: u64,
    files: &[ImageFileInfo],
    os_release: Option<&(String, Vec<u8>)>,
    content_secrets: &[(String, u64, String)],
    file_hashes: &[(String, [u8; 32])],
    unstripped_candidates: &[LayerUnstrippedEntry],
) -> Vec<u8> {
    let est = 128 + files.len() * 48 + file_hashes.len() * 64;
    let mut w = BinWriter::with_capacity(est);
    w.write_u32(schema_version);
    w.write_varint(size);
    w.write_varint(unpack_size);
    w.write_usize(files.len());
    for f in files {
        w.write_file_info(f);
    }
    match os_release {
        None => w.write_u8(0),
        Some((path, bytes)) => {
            w.write_u8(1);
            w.write_str(path);
            w.write_bytes(bytes);
        }
    }
    w.write_usize(content_secrets.len());
    for (p, sz, reason) in content_secrets {
        w.write_str(p);
        w.write_varint(*sz);
        w.write_str(reason);
    }
    w.write_usize(file_hashes.len());
    for (p, h) in file_hashes {
        w.write_str(p);
        w.write_fixed32(h);
    }
    w.write_usize(unstripped_candidates.len());
    for u in unstripped_candidates {
        w.write_str(&u.path);
        w.write_varint(u.size);
        w.write_varint(u.debug_bytes);
        w.write_varint(u.symbol_bytes);
    }
    w.buf
}

#[cfg(test)]
pub(crate) fn encode_layer_data(data: &CachedLayerData) -> Vec<u8> {
    encode_layer_data_ref(
        data.schema_version,
        data.size,
        data.unpack_size,
        &data.files,
        data.os_release.as_ref(),
        &data.content_secrets,
        &data.file_hashes,
        &data.unstripped_candidates,
    )
}

pub(crate) fn decode_layer_data(bytes: &[u8]) -> DecodeResult<CachedLayerData> {
    let mut r = BinReader::new(bytes);
    let schema_version = r.read_u32()?;
    let size = r.read_varint()?;
    let unpack_size = r.read_varint()?;
    let files_len = r.read_vec_len()?;
    let mut files = Vec::with_capacity(files_len);
    for _ in 0..files_len {
        files.push(r.read_file_info()?);
    }
    let os_release = match r.read_u8()? {
        0 => None,
        1 => Some((r.read_str()?, r.read_bytes()?)),
        _ => return Err(DecodeError),
    };
    let secrets_len = r.read_vec_len()?;
    let mut content_secrets = Vec::with_capacity(secrets_len);
    for _ in 0..secrets_len {
        content_secrets.push((r.read_str()?, r.read_varint()?, r.read_str()?));
    }
    let hashes_len = r.read_vec_len()?;
    let mut file_hashes = Vec::with_capacity(hashes_len);
    for _ in 0..hashes_len {
        file_hashes.push((r.read_str()?, r.read_fixed32()?));
    }
    let unstripped_len = r.read_vec_len()?;
    let mut unstripped_candidates = Vec::with_capacity(unstripped_len);
    for _ in 0..unstripped_len {
        unstripped_candidates.push(LayerUnstrippedEntry {
            path: r.read_str()?,
            size: r.read_varint()?,
            debug_bytes: r.read_varint()?,
            symbol_bytes: r.read_varint()?,
        });
    }
    r.finish()?;
    Ok(CachedLayerData {
        schema_version,
        size,
        unpack_size,
        files,
        os_release,
        content_secrets,
        file_hashes,
        unstripped_candidates,
    })
}

pub(crate) fn encode_analysis_ref(
    schema_version: u32,
    diving_version: &str,
    digest: &str,
    arch: &str,
    cached_at: i64,
    result: &DockerAnalyzeResult,
) -> Vec<u8> {
    let est = 4096 + result.layers.len() * 256 + result.file_summary_list.len() * 64;
    let mut w = BinWriter::with_capacity(est);
    w.write_u32(schema_version);
    w.write_str(diving_version);
    w.write_str(digest);
    w.write_str(arch);
    w.write_i64(cached_at);

    w.write_str(&result.name);
    w.write_str(&result.arch);
    w.write_str(&result.os);
    w.write_str(&result.user);
    w.write_str_slice(&result.envs);
    w.write_str_slice(&result.labels);
    w.write_str(&result.dockerfile);
    w.write_str(&result.base_os);
    w.write_str_slice(&result.supported_archs);

    w.write_usize(result.layers.len());
    for l in &result.layers {
        w.write_str(&l.created);
        w.write_str(&l.digest);
        w.write_str(&l.cmd);
        w.write_varint(l.size);
        w.write_str(&l.media_type);
        w.write_varint(l.unpack_size);
        w.write_bool(l.empty);
        w.write_str(&l.diff_id);
    }

    w.write_varint(result.size);
    w.write_varint(result.total_size);

    w.write_usize(result.file_tree_list.len());
    for tree in &result.file_tree_list {
        w.write_file_tree(tree);
    }

    w.write_usize(result.file_summary_list.len());
    for s in &result.file_summary_list {
        w.write_usize(s.layer_index);
        w.write_u8(op_to_u8(&s.op));
        w.write_file_info(&s.info);
        w.write_opt_usize(s.written_in);
    }

    w.write_usize(result.big_modified_file_list.len());
    for b in &result.big_modified_file_list {
        w.write_str(&b.path);
        w.write_varint(b.size);
        w.write_str(&b.digest);
        w.write_mode(b.mode.as_str());
        w.write_varint(u64::from(b.uid));
        w.write_varint(u64::from(b.gid));
    }

    w.write_usize(result.sensitive_files.len());
    for s in &result.sensitive_files {
        w.write_str(&s.path);
        w.write_varint(s.size);
        w.write_usize(s.layer_index);
        w.write_str(&s.reason);
    }

    w.write_str_slice(&result.tags);

    w.write_usize(result.recommendations.len());
    for rec in &result.recommendations {
        w.write_str(&rec.id);
        w.write_str(&rec.category);
        w.write_str(&rec.severity);
        w.write_str(&rec.title);
        w.write_str(&rec.detail);
        w.write_str(&rec.dockerfile_hint);
        w.write_varint(rec.est_saved_bytes);
        w.write_bool(rec.heuristic);
        w.write_str_slice(&rec.paths);
    }

    w.write_usize(result.duplicate_groups.len());
    for g in &result.duplicate_groups {
        w.write_str(&g.hash);
        w.write_varint(g.size);
        w.write_usize(g.count);
        w.write_varint(g.total_wasted);
        w.write_usize(g.paths.len());
        for p in &g.paths {
            w.write_usize(p.layer_index);
            w.write_str(&p.path);
        }
    }

    w.write_str(&result.runtime_compat.entrypoint);
    w.write_str(&result.runtime_compat.libc);
    w.write_str(&result.runtime_compat.required_glibc);
    w.write_str_slice(&result.runtime_compat.needed_libs);
    w.write_str(&result.runtime_compat.os_glibc);
    w.write_str(&result.runtime_compat.issue);

    w.write_usize(result.unstripped_binaries.len());
    for u in &result.unstripped_binaries {
        w.write_usize(u.layer_index);
        w.write_str(&u.path);
        w.write_varint(u.size);
        w.write_varint(u.debug_bytes);
        w.write_varint(u.symbol_bytes);
    }

    w.write_bool(result.has_healthcheck);
    w.write_str_slice(&result.exposed_ports);
    w.write_str_slice(&result.entrypoint);
    w.write_str_slice(&result.cmd);
    w.write_str(&result.working_dir);
    w.write_opt_str(result.stale_as_of.as_deref());

    w.buf
}

pub(crate) fn decode_analysis(bytes: &[u8]) -> DecodeResult<CachedAnalysisData> {
    let mut r = BinReader::new(bytes);
    let schema_version = r.read_u32()?;
    let diving_version = r.read_str()?;
    let digest = r.read_str()?;
    let arch = r.read_str()?;
    let cached_at = r.read_i64()?;

    let name = r.read_str()?;
    let res_arch = r.read_str()?;
    let os = r.read_str()?;
    let user = r.read_str()?;
    let envs = r.read_str_vec()?;
    let labels = r.read_str_vec()?;
    let dockerfile = r.read_str()?;
    let base_os = r.read_str()?;
    let supported_archs = r.read_str_vec()?;

    let layers_len = r.read_vec_len()?;
    let mut layers = Vec::with_capacity(layers_len);
    for _ in 0..layers_len {
        layers.push(ImageLayer {
            created: r.read_str()?,
            digest: r.read_str()?,
            cmd: r.read_str()?,
            size: r.read_varint()?,
            media_type: r.read_str()?,
            unpack_size: r.read_varint()?,
            empty: r.read_bool()?,
            diff_id: r.read_str()?,
        });
    }

    let size = r.read_varint()?;
    let total_size = r.read_varint()?;

    let tree_list_len = r.read_vec_len()?;
    let mut file_tree_list = Vec::with_capacity(tree_list_len);
    for _ in 0..tree_list_len {
        file_tree_list.push(r.read_file_tree(0)?);
    }

    let summary_len = r.read_vec_len()?;
    let mut file_summary_list = Vec::with_capacity(summary_len);
    for _ in 0..summary_len {
        file_summary_list.push(ImageFileSummary {
            layer_index: r.read_usize()?,
            op: op_from_u8(r.read_u8()?)?,
            info: r.read_file_info()?,
            written_in: r.read_opt_usize()?,
        });
    }

    let big_len = r.read_vec_len()?;
    let mut big_modified_file_list = Vec::with_capacity(big_len);
    for _ in 0..big_len {
        big_modified_file_list.push(BigModifiedFileInfo {
            path: r.read_str()?,
            size: r.read_varint()?,
            digest: r.read_str()?,
            mode: r.read_mode()?,
            uid: u32::try_from(r.read_varint()?).unwrap_or(u32::MAX),
            gid: u32::try_from(r.read_varint()?).unwrap_or(u32::MAX),
        });
    }

    let sec_len = r.read_vec_len()?;
    let mut sensitive_files = Vec::with_capacity(sec_len);
    for _ in 0..sec_len {
        sensitive_files.push(SensitiveFileInfo {
            path: r.read_str()?,
            size: r.read_varint()?,
            layer_index: r.read_usize()?,
            reason: r.read_str()?,
        });
    }

    let tags = r.read_str_vec()?;

    let rec_len = r.read_vec_len()?;
    let mut recommendations = Vec::with_capacity(rec_len);
    for _ in 0..rec_len {
        recommendations.push(Recommendation {
            id: r.read_str()?,
            category: r.read_str()?,
            severity: r.read_str()?,
            title: r.read_str()?,
            detail: r.read_str()?,
            dockerfile_hint: r.read_str()?,
            est_saved_bytes: r.read_varint()?,
            heuristic: r.read_bool()?,
            paths: r.read_str_vec()?,
        });
    }

    let dup_len = r.read_vec_len()?;
    let mut duplicate_groups = Vec::with_capacity(dup_len);
    for _ in 0..dup_len {
        let hash = r.read_str()?;
        let g_size = r.read_varint()?;
        let count = r.read_usize()?;
        let total_wasted = r.read_varint()?;
        let paths_len = r.read_vec_len()?;
        let mut paths = Vec::with_capacity(paths_len);
        for _ in 0..paths_len {
            paths.push(DuplicatePath {
                layer_index: r.read_usize()?,
                path: r.read_str()?,
            });
        }
        duplicate_groups.push(DuplicateGroup {
            hash,
            size: g_size,
            count,
            total_wasted,
            paths,
        });
    }

    let runtime_compat = RuntimeCompat {
        entrypoint: r.read_str()?,
        libc: r.read_str()?,
        required_glibc: r.read_str()?,
        needed_libs: r.read_str_vec()?,
        os_glibc: r.read_str()?,
        issue: r.read_str()?,
    };

    let unstripped_len = r.read_vec_len()?;
    let mut unstripped_binaries = Vec::with_capacity(unstripped_len);
    for _ in 0..unstripped_len {
        unstripped_binaries.push(UnstrippedBinary {
            layer_index: r.read_usize()?,
            path: r.read_str()?,
            size: r.read_varint()?,
            debug_bytes: r.read_varint()?,
            symbol_bytes: r.read_varint()?,
        });
    }

    let has_healthcheck = r.read_bool()?;
    let exposed_ports = r.read_str_vec()?;
    let entrypoint = r.read_str_vec()?;
    let cmd = r.read_str_vec()?;
    let working_dir = r.read_str()?;
    let stale_as_of = r.read_opt_str()?;
    r.finish()?;

    Ok(CachedAnalysisData {
        schema_version,
        diving_version,
        digest,
        arch,
        cached_at,
        result: DockerAnalyzeResult {
            name,
            arch: res_arch,
            os,
            user,
            envs,
            labels,
            dockerfile,
            base_os,
            supported_archs,
            layers,
            size,
            total_size,
            file_tree_list,
            file_summary_list,
            big_modified_file_list,
            sensitive_files,
            tags,
            recommendations,
            duplicate_groups,
            runtime_compat,
            unstripped_binaries,
            has_healthcheck,
            exposed_ports,
            entrypoint,
            cmd,
            working_dir,
            stale_as_of,
        },
    })
}

pub(crate) fn encode_probe_data(schema_version: u32, probe: &CachedProbeData) -> Vec<u8> {
    let mut w = BinWriter::with_capacity(128);
    w.write_u32(schema_version);
    match probe {
        CachedProbeData::NonElf => w.write_u8(0),
        CachedProbeData::Script(bytes) => {
            w.write_u8(1);
            w.write_bytes(bytes);
        }
        CachedProbeData::Elf {
            libc,
            required_glibc,
            needed_libs,
        } => {
            w.write_u8(2);
            w.write_str(libc);
            w.write_opt_str(required_glibc.as_deref());
            w.write_str_slice(needed_libs);
        }
    }
    w.buf
}

pub(crate) fn decode_probe_data(bytes: &[u8]) -> DecodeResult<(u32, CachedProbeData)> {
    let mut r = BinReader::new(bytes);
    let schema_version = r.read_u32()?;
    let probe = match r.read_u8()? {
        0 => CachedProbeData::NonElf,
        1 => CachedProbeData::Script(r.read_bytes()?),
        2 => CachedProbeData::Elf {
            libc: r.read_str()?,
            required_glibc: r.read_opt_str()?,
            needed_libs: r.read_str_vec()?,
        },
        _ => return Err(DecodeError),
    };
    r.finish()?;
    Ok((schema_version, probe))
}

pub(crate) fn encode_diff_hashes(
    schema_version: u32,
    hashes: &FxHashMap<String, String>,
) -> Vec<u8> {
    let mut w = BinWriter::with_capacity(32 + hashes.len() * 96);
    w.write_u32(schema_version);
    w.write_usize(hashes.len());
    for (path, hex) in hashes {
        w.write_str(path);
        w.write_str(hex);
    }
    w.buf
}

pub(crate) fn decode_diff_hashes(bytes: &[u8]) -> DecodeResult<(u32, FxHashMap<String, String>)> {
    let mut r = BinReader::new(bytes);
    let schema_version = r.read_u32()?;
    let len = r.read_vec_len()?;
    let mut out = FxHashMap::with_capacity_and_hasher(len, Default::default());
    for _ in 0..len {
        let path = r.read_str()?;
        let hex = r.read_str()?;
        out.insert(path, hex);
    }
    r.finish()?;
    Ok((schema_version, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_data_codec_round_trips() {
        let data = CachedLayerData {
            schema_version: 1,
            size: 123_456,
            unpack_size: 999_000,
            files: vec![
                ImageFileInfo {
                    path: "usr/bin/app".into(),
                    link: String::new(),
                    size: 4096,
                    mode: "-rwxr-xr-x".into(),
                    uid: 0,
                    gid: 0,
                    is_whiteout: None,
                    is_opaque: None,
                },
                ImageFileInfo {
                    path: "etc/custom".into(),
                    link: "../target".into(),
                    size: 0,
                    mode: "lrwxr-s--t".into(),
                    uid: 1000,
                    gid: 1000,
                    is_whiteout: Some(true),
                    is_opaque: Some(false),
                },
            ],
            os_release: Some(("etc/os-release".into(), b"ID=debian\n".to_vec())),
            content_secrets: vec![("app/.env".into(), 42, "Hardcoded secret".into())],
            file_hashes: vec![("usr/bin/app".into(), [0xab; 32])],
            unstripped_candidates: vec![LayerUnstrippedEntry {
                path: "usr/bin/app".into(),
                size: 4096,
                debug_bytes: 1024,
                symbol_bytes: 512,
            }],
        };
        let enc = encode_layer_data(&data);
        let dec = decode_layer_data(&enc).unwrap();
        assert_eq!(dec, data);
    }

    #[test]
    fn analysis_codec_round_trips_and_rejects_truncation() {
        let result = DockerAnalyzeResult {
            name: "app:latest".into(),
            arch: "amd64".into(),
            os: "linux".into(),
            user: "app".into(),
            envs: vec!["A=1".into()],
            labels: vec!["org=test".into()],
            dockerfile: "FROM scratch".into(),
            base_os: "Alpine".into(),
            supported_archs: vec!["amd64".into(), "arm64".into()],
            layers: vec![ImageLayer {
                created: "2024-01-01T00:00:00Z".into(),
                digest: "sha256:abc".into(),
                cmd: "COPY . /".into(),
                size: 100,
                media_type: "application/vnd.oci.image.layer.v1.tar+gzip".into(),
                unpack_size: 200,
                empty: false,
                diff_id: "sha256:def".into(),
            }],
            size: 100,
            total_size: 200,
            file_tree_list: vec![vec![FileTreeItem {
                name: "app".into(),
                link: String::new(),
                size: 200,
                mode: UnixMode::default(),
                uid: 0,
                gid: 0,
                op: Op::Added,
                children: vec![FileTreeItem {
                    name: "bin".into(),
                    link: String::new(),
                    size: 200,
                    mode: "-rwxr-xr-x".into(),
                    uid: 100,
                    gid: 100,
                    op: Op::Modified,
                    children: vec![],
                }],
            }]],
            file_summary_list: vec![ImageFileSummary {
                layer_index: 1,
                op: Op::Removed,
                info: ImageFileInfo {
                    path: "old".into(),
                    mode: "-rw-r--r--".into(),
                    size: 50,
                    ..Default::default()
                },
                written_in: Some(0),
            }],
            big_modified_file_list: vec![BigModifiedFileInfo {
                path: "big".into(),
                size: 2_000_000,
                digest: "sha256:1".into(),
                mode: "-rw-r--r--".into(),
                uid: 0,
                gid: 0,
            }],
            sensitive_files: vec![SensitiveFileInfo {
                path: ".env".into(),
                size: 10,
                layer_index: 0,
                reason: ".env file".into(),
            }],
            tags: vec!["[Tag]".into()],
            recommendations: vec![Recommendation {
                id: "wasted".into(),
                category: "size".into(),
                severity: "medium".into(),
                title: "t".into(),
                detail: "d".into(),
                dockerfile_hint: "h".into(),
                est_saved_bytes: 50,
                heuristic: false,
                paths: vec!["old".into()],
            }],
            duplicate_groups: vec![DuplicateGroup {
                hash: "h".into(),
                size: 64,
                count: 2,
                total_wasted: 64,
                paths: vec![DuplicatePath {
                    layer_index: 0,
                    path: "a".into(),
                }],
            }],
            runtime_compat: RuntimeCompat {
                entrypoint: "app/bin".into(),
                libc: "glibc".into(),
                required_glibc: "2.34".into(),
                needed_libs: vec!["libc.so.6".into()],
                os_glibc: "2.36".into(),
                issue: String::new(),
            },
            unstripped_binaries: vec![UnstrippedBinary {
                layer_index: 0,
                path: "app/bin".into(),
                size: 1_500_000,
                debug_bytes: 400_000,
                symbol_bytes: 100_000,
            }],
            has_healthcheck: true,
            exposed_ports: vec!["80/tcp".into()],
            entrypoint: vec!["/app/bin".into()],
            cmd: vec!["serve".into()],
            working_dir: "/app".into(),
            stale_as_of: Some("2025-01-01T00:00:00Z".into()),
        };
        let enc = encode_analysis_ref(7, "0.13.0", "sha256:aaa", "amd64", 1_700_000_000, &result);
        let dec = decode_analysis(&enc).unwrap();
        assert_eq!(dec.schema_version, 7);
        assert_eq!(dec.result, result);
        assert!(decode_analysis(&enc[..enc.len() - 1]).is_err());
        assert!(decode_analysis(&enc[..10]).is_err());
    }

    #[test]
    fn probe_codec_round_trips() {
        for probe in [
            CachedProbeData::NonElf,
            CachedProbeData::Script(b"#!/bin/sh\nexec /bin/app\n".to_vec()),
            CachedProbeData::Elf {
                libc: "glibc".into(),
                required_glibc: Some("2.34".into()),
                needed_libs: vec!["libc.so.6".into()],
            },
        ] {
            let enc = encode_probe_data(1, &probe);
            let (ver, dec) = decode_probe_data(&enc).unwrap();
            assert_eq!(ver, 1);
            assert_eq!(dec, probe);
        }
    }

    #[test]
    fn diff_hashes_codec_round_trips() {
        let mut hashes = FxHashMap::default();
        hashes.insert("usr/bin/a".into(), "deadbeef".repeat(8));
        hashes.insert("etc/conf".into(), "01234567".repeat(8));
        let enc = encode_diff_hashes(1, &hashes);
        let (ver, dec) = decode_diff_hashes(&enc).unwrap();
        assert_eq!(ver, 1);
        assert_eq!(dec, hashes);
        assert!(decode_diff_hashes(&enc[..enc.len() - 1]).is_err());
    }
}
