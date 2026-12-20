//! Pure OCI / analysis result data structures and local runtime models.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ops::Bound::{Included, Unbounded};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::civil::{Date, DateTime};
use jiff::tz::Offset;
use jiff::Timestamp;
use rustc_hash::FxHashMap;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};
use serde_repr::{Deserialize_repr, Serialize_repr};

use crate::recommend::Recommendation;

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageFileInfo {
    pub path: String,
    pub link: String,
    pub size: u64,
    pub mode: String,
    pub uid: u64,
    pub gid: u64,
    pub is_whiteout: Option<bool>,
    #[serde(default)]
    pub is_opaque: Option<bool>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLayer {
    pub created: String,
    pub digest: String,
    pub cmd: String,
    pub size: u64,
    pub media_type: String,
    pub unpack_size: u64,
    pub empty: bool,
    #[serde(default)]
    pub diff_id: String,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageFileSummary {
    pub layer_index: usize,
    pub op: Op,
    pub info: ImageFileInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_in: Option<usize>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum Op {
    #[default]
    None,
    Removed,
    Modified,
    Added,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTreeItem {
    pub name: String,
    pub link: String,
    pub size: u64,
    pub mode: String,
    pub uid: u64,
    pub gid: u64,
    pub op: Op,
    pub children: Vec<FileTreeItem>,
}

/// One file as it ends up in the running container: the topmost copy.
#[derive(Debug, Clone, PartialEq)]
pub struct FinalFile {
    pub size: u64,
    /// 0-based index of the layer that wrote this copy.
    pub layer: usize,
    pub mode: String,
    pub link: String,
}

/// The filesystem a container sees, from the per-layer file trees.
pub fn final_filesystem(file_tree_list: &[Vec<FileTreeItem>]) -> BTreeMap<String, FinalFile> {
    let mut files: BTreeMap<String, FinalFile> = BTreeMap::new();
    let mut path_buf = String::with_capacity(128);
    let mut prefix_buf = String::with_capacity(128);
    let mut removed: Vec<String> = Vec::new();
    let mut added: Vec<(String, &FileTreeItem)> = Vec::new();
    for (layer, tree) in file_tree_list.iter().enumerate() {
        removed.clear();
        added.clear();
        path_buf.clear();
        collect_layer_entries(tree, &mut path_buf, &mut removed, &mut added);
        for path in removed.drain(..) {
            remove_subtree(&mut files, &path, &mut prefix_buf);
        }
        for (path, item) in added.drain(..) {
            files.insert(
                path,
                FinalFile {
                    size: item.size,
                    layer,
                    mode: item.mode.clone(),
                    link: item.link.clone(),
                },
            );
        }
    }
    files
}

fn remove_subtree(files: &mut BTreeMap<String, FinalFile>, path: &str, prefix_buf: &mut String) {
    files.remove(path);
    prefix_buf.clear();
    prefix_buf.push_str(path);
    prefix_buf.push('/');
    let doomed: Vec<String> = files
        .range::<str, _>((Included(prefix_buf.as_str()), Unbounded))
        .take_while(|(p, _)| p.starts_with(prefix_buf.as_str()))
        .map(|(p, _)| p.clone())
        .collect();
    for p in doomed {
        files.remove(&p);
    }
}

fn collect_layer_entries<'a>(
    items: &'a [FileTreeItem],
    path_buf: &mut String,
    removed: &mut Vec<String>,
    added: &mut Vec<(String, &'a FileTreeItem)>,
) {
    for item in items {
        let saved_len = path_buf.len();
        let is_root_dot = saved_len == 0 && item.name == ".";
        if !is_root_dot && !item.name.is_empty() {
            if saved_len > 0 {
                path_buf.push('/');
            }
            path_buf.push_str(&item.name);
        }
        if item.op == Op::Removed && !path_buf.is_empty() {
            removed.push(path_buf.clone());
        }
        if !item.children.is_empty() {
            collect_layer_entries(&item.children, path_buf, removed, added);
        } else if !path_buf.is_empty() && item.op != Op::Removed {
            added.push((path_buf.clone(), item));
        }
        path_buf.truncate(saved_len);
    }
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePath {
    pub layer_index: usize,
    pub path: String,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub hash: String,
    pub size: u64,
    pub count: usize,
    pub total_wasted: u64,
    pub paths: Vec<DuplicatePath>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnstrippedBinary {
    pub layer_index: usize,
    pub path: String,
    pub size: u64,
    pub debug_bytes: u64,
    pub symbol_bytes: u64,
}

impl UnstrippedBinary {
    pub fn savings(&self) -> u64 {
        self.debug_bytes + self.symbol_bytes
    }
}

/// Entrypoint runtime-compatibility summary against the detected base OS.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCompat {
    pub entrypoint: String,
    pub libc: String,
    pub required_glibc: String,
    pub needed_libs: Vec<String>,
    pub os_glibc: String,
    pub issue: String,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BigModifiedFileInfo {
    pub path: String,
    pub size: u64,
    pub digest: String,
    pub mode: String,
    pub uid: u64,
    pub gid: u64,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveFileInfo {
    pub path: String,
    pub size: u64,
    pub layer_index: usize,
    pub reason: String,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockerAnalyzeResult {
    pub name: String,
    pub arch: String,
    pub os: String,
    pub user: String,
    pub envs: Vec<String>,
    pub labels: Vec<String>,
    pub dockerfile: String,
    pub base_os: String,
    pub supported_archs: Vec<String>,
    pub layers: Vec<ImageLayer>,
    pub size: u64,
    pub total_size: u64,
    pub file_tree_list: Vec<Vec<FileTreeItem>>,
    pub file_summary_list: Vec<ImageFileSummary>,
    pub big_modified_file_list: Vec<BigModifiedFileInfo>,
    pub sensitive_files: Vec<SensitiveFileInfo>,
    pub tags: Vec<String>,
    pub recommendations: Vec<Recommendation>,
    #[serde(default)]
    pub duplicate_groups: Vec<DuplicateGroup>,
    #[serde(default)]
    pub runtime_compat: RuntimeCompat,
    #[serde(default)]
    pub unstripped_binaries: Vec<UnstrippedBinary>,
    #[serde(default)]
    pub has_healthcheck: bool,
    #[serde(default)]
    pub exposed_ports: Vec<String>,
    #[serde(default)]
    pub entrypoint: Vec<String>,
    #[serde(default)]
    pub cmd: Vec<String>,
    #[serde(default)]
    pub working_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_as_of: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageFileWastedSummary {
    pub path: String,
    pub total_size: u64,
    pub count: u32,
    pub changes: Vec<WasteChange>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WasteChange {
    pub written_in: Option<usize>,
    pub layer: usize,
    pub removed: bool,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DockerAnalyzeSummary {
    pub wasted_list: Vec<ImageFileWastedSummary>,
    pub wasted_size: u64,
    pub wasted_percent: f64,
    pub score: u64,
}

/// Borrowed full-analysis JSON report view without intermediate map buffering.
#[derive(Debug)]
pub struct AnalyzeReport<'a> {
    pub result: &'a DockerAnalyzeResult,
    pub efficiency_score: u64,
    pub wasted_size: u64,
    pub wasted_percent: f64,
}

/// Borrowed slim-analysis JSON report view omitting `fileTreeList` without cloning `DockerAnalyzeResult`.
#[derive(Debug)]
pub struct AnalyzeReportWithoutTrees<'a> {
    pub result: &'a DockerAnalyzeResult,
    pub efficiency_score: u64,
    pub wasted_size: u64,
    pub wasted_percent: f64,
}

fn serialize_analyze_report<S: Serializer>(
    res: &DockerAnalyzeResult,
    efficiency_score: u64,
    wasted_size: u64,
    wasted_percent: f64,
    include_trees: bool,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let field_count = 29 + usize::from(res.stale_as_of.is_some());
    let mut state = serializer.serialize_struct("AnalyzeReport", field_count)?;
    state.serialize_field("name", &res.name)?;
    state.serialize_field("arch", &res.arch)?;
    state.serialize_field("os", &res.os)?;
    state.serialize_field("user", &res.user)?;
    state.serialize_field("envs", &res.envs)?;
    state.serialize_field("labels", &res.labels)?;
    state.serialize_field("dockerfile", &res.dockerfile)?;
    state.serialize_field("baseOs", &res.base_os)?;
    state.serialize_field("supportedArchs", &res.supported_archs)?;
    state.serialize_field("layers", &res.layers)?;
    state.serialize_field("size", &res.size)?;
    state.serialize_field("totalSize", &res.total_size)?;
    if include_trees {
        state.serialize_field("fileTreeList", &res.file_tree_list)?;
    } else {
        const EMPTY_TREES: &[Vec<FileTreeItem>] = &[];
        state.serialize_field("fileTreeList", EMPTY_TREES)?;
    }
    state.serialize_field("fileSummaryList", &res.file_summary_list)?;
    state.serialize_field("bigModifiedFileList", &res.big_modified_file_list)?;
    state.serialize_field("sensitiveFiles", &res.sensitive_files)?;
    state.serialize_field("tags", &res.tags)?;
    state.serialize_field("recommendations", &res.recommendations)?;
    state.serialize_field("duplicateGroups", &res.duplicate_groups)?;
    state.serialize_field("runtimeCompat", &res.runtime_compat)?;
    state.serialize_field("unstrippedBinaries", &res.unstripped_binaries)?;
    state.serialize_field("hasHealthcheck", &res.has_healthcheck)?;
    state.serialize_field("exposedPorts", &res.exposed_ports)?;
    state.serialize_field("entrypoint", &res.entrypoint)?;
    state.serialize_field("cmd", &res.cmd)?;
    state.serialize_field("workingDir", &res.working_dir)?;
    if let Some(stale) = &res.stale_as_of {
        state.serialize_field("staleAsOf", stale)?;
    }
    state.serialize_field("efficiencyScore", &efficiency_score)?;
    state.serialize_field("wastedSize", &wasted_size)?;
    state.serialize_field("wastedPercent", &wasted_percent)?;
    state.end()
}

impl Serialize for AnalyzeReport<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_analyze_report(
            self.result,
            self.efficiency_score,
            self.wasted_size,
            self.wasted_percent,
            true,
            serializer,
        )
    }
}

impl Serialize for AnalyzeReportWithoutTrees<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_analyze_report(
            self.result,
            self.efficiency_score,
            self.wasted_size,
            self.wasted_percent,
            false,
            serializer,
        )
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ImagePreview {
    pub name: String,
    pub arch: String,
    pub os: String,
    pub layers: Vec<ImageLayer>,
    pub size: u64,
    pub supported_archs: Vec<String>,
}

impl DockerAnalyzeResult {
    /// Wrap `self` with derived efficiency numbers for JSON serialization.
    pub fn report<'a>(&'a self, summary: &DockerAnalyzeSummary) -> AnalyzeReport<'a> {
        AnalyzeReport {
            result: self,
            efficiency_score: summary.score,
            wasted_size: summary.wasted_size,
            wasted_percent: summary.wasted_percent,
        }
    }

    /// Wrap `self` with derived efficiency numbers while omitting `fileTreeList` without cloning.
    pub fn report_without_trees<'a>(
        &'a self,
        summary: &DockerAnalyzeSummary,
    ) -> AnalyzeReportWithoutTrees<'a> {
        AnalyzeReportWithoutTrees {
            result: self,
            efficiency_score: summary.score,
            wasted_size: summary.wasted_size,
            wasted_percent: summary.wasted_percent,
        }
    }

    /// Return a copy with `file_tree_list` cleared, avoiding cloning huge
    /// per-layer file trees for slim API/dashboard responses.
    pub fn without_file_trees(&self) -> Self {
        Self {
            name: self.name.clone(),
            arch: self.arch.clone(),
            os: self.os.clone(),
            user: self.user.clone(),
            envs: self.envs.clone(),
            labels: self.labels.clone(),
            dockerfile: self.dockerfile.clone(),
            base_os: self.base_os.clone(),
            supported_archs: self.supported_archs.clone(),
            layers: self.layers.clone(),
            size: self.size,
            total_size: self.total_size,
            file_tree_list: vec![],
            file_summary_list: self.file_summary_list.clone(),
            big_modified_file_list: self.big_modified_file_list.clone(),
            sensitive_files: self.sensitive_files.clone(),
            tags: self.tags.clone(),
            recommendations: self.recommendations.clone(),
            duplicate_groups: self.duplicate_groups.clone(),
            runtime_compat: self.runtime_compat.clone(),
            unstripped_binaries: self.unstripped_binaries.clone(),
            has_healthcheck: self.has_healthcheck,
            exposed_ports: self.exposed_ports.clone(),
            entrypoint: self.entrypoint.clone(),
            cmd: self.cmd.clone(),
            working_dir: self.working_dir.clone(),
            stale_as_of: self.stale_as_of.clone(),
        }
    }

    pub fn summary(&self) -> DockerAnalyzeSummary {
        let mut wasted_list: Vec<ImageFileWastedSummary> = vec![];
        let mut path_index: FxHashMap<&str, usize> =
            FxHashMap::with_capacity_and_hasher(self.file_summary_list.len(), Default::default());
        let mut wasted_size = 0;
        for file in self.file_summary_list.iter() {
            let info = &file.info;
            wasted_size += info.size;
            let change = WasteChange {
                written_in: file.written_in,
                layer: file.layer_index,
                removed: file.op == Op::Removed,
            };
            if let Some(&i) = path_index.get(info.path.as_str()) {
                wasted_list[i].count += 1;
                wasted_list[i].total_size += info.size;
                wasted_list[i].changes.push(change);
            } else {
                path_index.insert(&info.path, wasted_list.len());
                wasted_list.push(ImageFileWastedSummary {
                    path: info.path.clone(),
                    count: 1,
                    total_size: info.size,
                    changes: vec![change],
                });
            }
        }
        wasted_list.sort_by_key(|b| Reverse(b.total_size));

        let (score, wasted_percent) = match wasted_size
            .checked_mul(100)
            .and_then(|n| n.checked_div(self.total_size))
        {
            None => (100u64, 0.0f64),
            Some(wasted_pct) => {
                let mut score = 100 - wasted_pct;
                if wasted_size != 0 {
                    score = score.saturating_sub(1);
                }
                (score, (wasted_size as f64) / (self.total_size as f64))
            }
        };
        DockerAnalyzeSummary {
            wasted_list,
            wasted_size,
            wasted_percent,
            score,
        }
    }
}

/// Supported local container engine CLIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalRuntime {
    Docker,
    Podman,
    Container,
}

impl LocalRuntime {
    pub const ALL: [Self; 3] = [Self::Docker, Self::Podman, Self::Container];

    pub fn cli(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Container => "container",
        }
    }

    pub fn scheme(self) -> &'static str {
        match self {
            Self::Docker => "docker://",
            Self::Podman => "podman://",
            Self::Container => "container://",
        }
    }

    /// Orders runtimes with installed CLIs first while preserving `Docker, Podman, Container` order.
    pub fn ordered_by_installed_with(mut is_installed: impl FnMut(Self) -> bool) -> [Self; 3] {
        let mut installed = Vec::with_capacity(Self::ALL.len());
        let mut missing = Vec::with_capacity(Self::ALL.len());
        for rt in Self::ALL {
            if is_installed(rt) {
                installed.push(rt);
            } else {
                missing.push(rt);
            }
        }
        installed.extend(missing);
        [installed[0], installed[1], installed[2]]
    }
}

/// Summary of an image stored in a local Docker, Podman, or Apple Container engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalContainerImage {
    pub runtime: LocalRuntime,
    pub repository: String,
    pub tag: String,
    pub id: String,
    pub size: String,
    pub created: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub created_at: Option<i64>,
}

impl LocalContainerImage {
    /// Returns the human-readable `repository:tag` label (or `id` when untagged).
    pub fn display_name(&self) -> String {
        if !self.repository.is_empty() && self.repository != "<none>" {
            if !self.tag.is_empty() && self.tag != "<none>" {
                return format!("{}:{}", self.repository, self.tag);
            }
            return self.repository.clone();
        }
        self.id.clone()
    }

    /// Returns the `docker://`, `podman://`, or `container://` image reference suitable for `Analyzer::analyze`.
    pub fn reference(&self) -> String {
        let scheme = self.runtime.scheme();
        if !self.repository.is_empty() && self.repository != "<none>" {
            if !self.tag.is_empty() && self.tag != "<none>" {
                return format!("{scheme}{}:{}", self.repository, self.tag);
            }
            if !self.id.is_empty() {
                return format!("{scheme}{}", self.id);
            }
            return format!("{scheme}{}", self.repository);
        }
        format!("{scheme}{}", self.id)
    }

    /// Returns the CLI argument (`repository:tag` or short `id`) without its runtime URI scheme.
    pub fn cli_target(&self) -> String {
        let full = self.reference();
        full.strip_prefix(self.runtime.scheme())
            .unwrap_or(&full)
            .to_string()
    }

    /// Returns the exact image size in bytes when known, or parses the formatted size string.
    pub fn effective_size_bytes(&self) -> Option<u64> {
        self.size_bytes
            .or_else(|| parse_human_size_bytes(&self.size))
    }

    /// Returns the Unix creation timestamp in seconds when known, or parses the display timestamp.
    pub fn effective_created_at(&self) -> Option<i64> {
        self.created_at
            .or_else(|| parse_created_timestamp(&self.created))
    }
}

#[doc(hidden)]
pub fn parse_human_size_bytes(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let split_at = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    let num_part = trimmed[..split_at].trim();
    if num_part.is_empty() {
        return None;
    }
    let value: f64 = num_part.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let unit = trimmed[split_at..].trim().to_ascii_lowercase();
    let multiplier: f64 = match unit.as_str() {
        "" | "b" | "byte" | "bytes" => 1.0,
        "k" | "kb" => 1_000.0,
        "ki" | "kib" => 1024.0,
        "m" | "mb" => 1_000_000.0,
        "mi" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" => 1_000_000_000.0,
        "gi" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" => 1_000_000_000_000.0,
        "ti" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let scaled = (value * multiplier).round();
    if !scaled.is_finite() || scaled < 0.0 || scaled > u64::MAX as f64 {
        return None;
    }
    Some(scaled as u64)
}

fn parse_relative_quantity(body: &str, now_secs: i64) -> Option<i64> {
    let mut parts = body.split_whitespace();
    let qty_raw = parts.next()?;
    let unit_raw = parts.next()?;
    let qty: i64 = match qty_raw {
        "a" | "an" => 1,
        other => other.parse().ok()?,
    };
    let unit_secs: i64 = match unit_raw.trim_end_matches('s') {
        "second" | "sec" => 1,
        "minute" | "min" => 60,
        "hour" | "hr" => 3_600,
        "day" => 86_400,
        "week" | "wk" => 7 * 86_400,
        "month" | "mo" => 30 * 86_400,
        "year" | "yr" => 365 * 86_400,
        _ => return None,
    };
    Some(now_secs.saturating_sub(qty.saturating_mul(unit_secs)))
}

fn parse_relative_created_ago(lower: &str, now_secs: i64) -> Option<i64> {
    match lower {
        "just now" | "now" | "less than a second ago" | "today" => return Some(now_secs),
        "yesterday" => return Some(now_secs - 86_400),
        _ => {}
    }
    let body = lower.strip_suffix("ago")?.trim();
    if let Some(rest) = body.strip_prefix("about ") {
        return parse_relative_quantity(rest.trim(), now_secs);
    }
    parse_relative_quantity(body, now_secs)
}

#[cfg(not(target_arch = "wasm32"))]
fn current_unix_timestamp() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

#[cfg(target_arch = "wasm32")]
fn current_unix_timestamp() -> Option<i64> {
    None
}

#[doc(hidden)]
pub fn parse_created_timestamp(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(ts) = trimmed.parse::<Timestamp>() {
        return Some(ts.as_second());
    }
    let mut tokens = trimmed.split_whitespace();
    if let (Some(date), Some(time), Some(offset)) = (tokens.next(), tokens.next(), tokens.next()) {
        let candidate = format!("{date} {time} {offset}");
        for fmt in ["%Y-%m-%d %H:%M:%S %z", "%Y-%m-%d %H:%M:%S %:z"] {
            if let Ok(ts) = Timestamp::strptime(fmt, &candidate) {
                return Some(ts.as_second());
            }
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Some(ts) = DateTime::strptime(fmt, trimmed)
            .ok()
            .and_then(|dt| Offset::UTC.to_timestamp(dt).ok())
        {
            return Some(ts.as_second());
        }
    }
    if let Some(ts) = Date::strptime("%Y-%m-%d", trimmed)
        .ok()
        .and_then(|date| Offset::UTC.to_timestamp(DateTime::from(date)).ok())
    {
        return Some(ts.as_second());
    }
    current_unix_timestamp()
        .and_then(|now| parse_relative_created_ago(&trimmed.to_ascii_lowercase(), now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytesize::ByteSize;
    use serde_json::{from_str, to_string};

    fn leaf(name: &str, size: u64, op: Op) -> FileTreeItem {
        FileTreeItem {
            name: name.to_string(),
            size,
            op,
            ..Default::default()
        }
    }

    fn node(name: &str, children: Vec<FileTreeItem>) -> FileTreeItem {
        FileTreeItem {
            name: name.to_string(),
            children,
            ..Default::default()
        }
    }

    #[test]
    fn summary_handles_zero_total_size() {
        let result = DockerAnalyzeResult {
            total_size: 0,
            ..Default::default()
        };
        let summary = result.summary();
        assert_eq!(summary.score, 100);
        assert_eq!(summary.wasted_percent, 0.0);
        assert_eq!(summary.wasted_size, 0);
    }

    #[test]
    fn without_file_trees_drops_trees_only() {
        let result = DockerAnalyzeResult {
            name: "app:1".into(),
            total_size: 42,
            file_tree_list: vec![vec![FileTreeItem {
                name: "a".into(),
                ..Default::default()
            }]],
            ..Default::default()
        };
        let slim = result.without_file_trees();
        assert_eq!(slim.name, "app:1");
        assert_eq!(slim.total_size, 42);
        assert!(slim.file_tree_list.is_empty());
    }

    #[test]
    fn image_preview_roundtrips_json() {
        let preview = ImagePreview {
            name: "redis:alpine".into(),
            arch: "amd64".into(),
            os: "linux".into(),
            layers: vec![ImageLayer {
                digest: "sha256:abc".into(),
                cmd: "FROM alpine".into(),
                size: 1234,
                ..Default::default()
            }],
            size: 1234,
            supported_archs: vec!["amd64".into(), "arm64".into()],
        };
        let encoded = to_string(&preview).unwrap();
        let decoded: ImagePreview = from_str(&encoded).unwrap();
        assert_eq!(decoded, preview);
    }

    #[test]
    fn final_filesystem_applies_layers_in_order() {
        let layers = vec![
            vec![
                node(
                    "app",
                    vec![leaf("old.bin", 10, Op::None), leaf("keep.txt", 1, Op::None)],
                ),
                node(
                    "cache",
                    vec![leaf("a", 5, Op::None), leaf("b", 5, Op::None)],
                ),
                leaf("config.yml", 4, Op::None),
            ],
            vec![],
            vec![
                node("app", vec![leaf("old.bin", 0, Op::Removed)]),
                leaf("cache", 0, Op::Removed),
                node("cache", vec![leaf("c", 7, Op::None)]),
                leaf("config.yml", 9, Op::Modified),
            ],
        ];
        let fs = final_filesystem(&layers);
        let view: Vec<(&str, u64, usize)> = fs
            .iter()
            .map(|(p, f)| (p.as_str(), f.size, f.layer))
            .collect();
        assert_eq!(
            view,
            [
                ("app/keep.txt", 1, 0),
                ("cache/c", 7, 2),
                ("config.yml", 9, 2),
            ]
        );
    }

    #[test]
    fn final_filesystem_strips_a_dot_root() {
        let layers = vec![vec![node(
            ".",
            vec![node("etc", vec![leaf("hosts", 3, Op::None)])],
        )]];
        assert_eq!(
            final_filesystem(&layers).keys().collect::<Vec<_>>(),
            ["etc/hosts"]
        );
    }

    #[test]
    fn orders_runtimes_with_installed_first() {
        assert_eq!(
            LocalRuntime::ordered_by_installed_with(|rt| rt == LocalRuntime::Container),
            [
                LocalRuntime::Container,
                LocalRuntime::Docker,
                LocalRuntime::Podman
            ]
        );
        assert_eq!(
            LocalRuntime::ordered_by_installed_with(|rt| {
                matches!(rt, LocalRuntime::Podman | LocalRuntime::Container)
            }),
            [
                LocalRuntime::Podman,
                LocalRuntime::Container,
                LocalRuntime::Docker
            ]
        );
        assert_eq!(
            LocalRuntime::ordered_by_installed_with(|_| false),
            [
                LocalRuntime::Docker,
                LocalRuntime::Podman,
                LocalRuntime::Container
            ]
        );
    }

    #[test]
    fn parses_size_bytes_and_created_timestamps_for_sorting() {
        assert_eq!(parse_human_size_bytes("0B"), Some(0));
        assert_eq!(parse_human_size_bytes("46.4 MiB"), Some(48_653_926));
        assert_eq!(parse_human_size_bytes("222.2 MiB"), Some(232_993_587));
        assert_eq!(parse_human_size_bytes("41.2MB"), Some(41_200_000));
        assert_eq!(parse_human_size_bytes("1.5 GiB"), Some(1_610_612_736));
        assert_eq!(parse_human_size_bytes("unknown"), None);

        assert_eq!(
            parse_created_timestamp("2026-10-07T21:48:02Z"),
            Some(1_791_409_682)
        );
        assert_eq!(
            parse_created_timestamp("2026-10-07 21:48:02 +0000 UTC"),
            Some(1_791_409_682)
        );
        assert_eq!(
            parse_created_timestamp("2026-10-07 21:48"),
            Some(1_791_409_680)
        );
        assert_eq!(parse_created_timestamp("2026-10-07"), Some(1_791_331_200));
        if cfg!(not(target_arch = "wasm32")) {
            let two_hours = parse_created_timestamp("2 hours ago").unwrap();
            let two_days = parse_created_timestamp("2 days ago").unwrap();
            assert!(two_hours > two_days);
        }
        assert_eq!(parse_created_timestamp("not a date"), None);
    }

    #[test]
    fn analyze_report_serializes_matching_flattened_schema() {
        use serde_json::{to_value, Value};

        let result = DockerAnalyzeResult {
            name: "app:1".into(),
            arch: "amd64".into(),
            base_os: "Debian".into(),
            total_size: 100,
            file_tree_list: vec![vec![leaf("a", 50, Op::None)]],
            stale_as_of: Some("2025-01-01T00:00:00Z".into()),
            ..Default::default()
        };
        let summary = DockerAnalyzeSummary {
            score: 98,
            wasted_size: 2,
            wasted_percent: 0.02,
            ..Default::default()
        };
        let v_full: Value = to_value(result.report(&summary)).unwrap();
        let obj = v_full.as_object().unwrap();
        assert_eq!(obj["name"], "app:1");
        assert_eq!(obj["baseOs"], "Debian");
        assert_eq!(obj["efficiencyScore"], 98);
        assert_eq!(obj["wastedSize"], 2);
        assert_eq!(obj["staleAsOf"], "2025-01-01T00:00:00Z");
        assert_eq!(obj["fileTreeList"].as_array().unwrap().len(), 1);

        let v_notree: Value = to_value(result.report_without_trees(&summary)).unwrap();
        assert!(v_notree["fileTreeList"].as_array().unwrap().is_empty());

        let mut no_stale = result.clone();
        no_stale.stale_as_of = None;
        let v_clean: Value = to_value(no_stale.report(&summary)).unwrap();
        assert!(!v_clean.as_object().unwrap().contains_key("staleAsOf"));
    }

    #[test]
    fn registry_size_smoke() {
        assert!(ByteSize::b(1024).as_u64() == 1024);
    }
}
