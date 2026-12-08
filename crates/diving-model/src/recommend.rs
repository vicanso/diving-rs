//! Optimization advisor.
//!
//! Pure derived layer: turns the data already present in a
//! [`DockerAnalyzeResult`] into actionable recommendations across three
//! dimensions — image size, necessity of newly added files, and security.
//! It never re-fetches layers or changes collection; everything here is
//! computed from the analysis result that is already in memory.
//!
//! Limitations (documented on purpose): necessity checks are path/extension
//! heuristics, not runtime-reachability analysis, so they are flagged with
//! `heuristic = true`. Content-level secret scanning and CVE/package
//! vulnerability scanning are out of scope here because they need new data
//! collection.

use crate::heuristics::{is_dev_artifact, is_pkg_cache, is_root_user, MIN_PKG_CACHE_BYTES};
use crate::i18n::{self, Lang};
use crate::oci::{DockerAnalyzeResult, DockerAnalyzeSummary, FileTreeItem, Op};
use bytesize::ByteSize;
use chrono::DateTime;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

pub const CATEGORY_SIZE: &str = "size";
pub const CATEGORY_NECESSITY: &str = "necessity";
pub const CATEGORY_SECURITY: &str = "security";

pub const SEVERITY_HIGH: &str = "high";
pub const SEVERITY_MEDIUM: &str = "medium";
pub const SEVERITY_LOW: &str = "low";
pub const SEVERITY_INFO: &str = "info";

/// One optimization suggestion derived from the analysis result.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    /// Stable, language-independent rule id (`runasroot`, `secfiles`, …);
    /// what `ignore_recommendations` in config.yml refers to.
    #[serde(default)]
    pub id: String,
    /// `size` | `necessity` | `security`
    pub category: String,
    /// `high` | `medium` | `low` | `info`
    pub severity: String,
    pub title: String,
    pub detail: String,
    /// Concrete Dockerfile-level fix, empty when there is no one-liner.
    pub dockerfile_hint: String,
    /// Bytes that could be reclaimed if acted on; 0 when not quantifiable.
    pub est_saved_bytes: u64,
    /// True when this is a path/extension heuristic that needs human judgment
    /// (cannot prove the file is truly unused at runtime).
    pub heuristic: bool,
    /// A bounded sample of affected paths (full list lives in the raw data).
    pub paths: Vec<String>,
}

const PATH_SAMPLE_LIMIT: usize = 8;

fn severity_rank(s: &str) -> u8 {
    match s {
        SEVERITY_HIGH => 0,
        SEVERITY_MEDIUM => 1,
        SEVERITY_LOW => 2,
        _ => 3,
    }
}

/// Whether `severity` is `threshold` or worse (`high` > `medium` > `low` >
/// `info`). Backs the CI `fail_on_severity` gate.
pub fn severity_at_least(severity: &str, threshold: &str) -> bool {
    severity_rank(severity) <= severity_rank(threshold)
}

/// Recommendations that trip the CI `fail_on_severity` gate: at `threshold`
/// or worse, and not accepted via `ignore_recommendations` (rule ids).
pub fn gate_violations<'a>(
    recommendations: &'a [Recommendation],
    threshold: &str,
    ignored: &[String],
) -> Vec<&'a Recommendation> {
    recommendations
        .iter()
        .filter(|r| severity_at_least(&r.severity, threshold))
        .filter(|r| !ignored.contains(&r.id))
        .collect()
}

#[derive(Default)]
struct PathSampleBucket {
    size: u64,
    total: usize,
    sample: Vec<String>,
}

impl PathSampleBucket {
    fn record(&mut self, path: &str, size: u64) {
        self.size += size;
        self.total += 1;
        if self.sample.len() < PATH_SAMPLE_LIMIT {
            self.sample.push(path.to_owned());
        }
    }
}

struct WalkStats<'a> {
    pkg_size: u64,
    pkg_per_layer: FxHashMap<usize, u64>,
    pkg_top: Vec<(u64, usize, usize, String)>,
    pkg_total: usize,
    devart: PathSampleBucket,
    junk: PathSampleBucket,
    buildonly: PathSampleBucket,
    doclocale: PathSampleBucket,
    logtemp: PathSampleBucket,
    toolchain: PathSampleBucket,
    setid_total: usize,
    setid_sample: Vec<String>,
    ww_total: usize,
    ww_sample: Vec<String>,
    sensitive_modes: FxHashMap<&'a str, Option<&'a str>>,
    reclaim: FxHashMap<String, u64>,
}

impl<'a> WalkStats<'a> {
    fn new(result: &'a DockerAnalyzeResult) -> Self {
        let mut sensitive_modes =
            FxHashMap::with_capacity_and_hasher(result.sensitive_files.len(), Default::default());
        for s in &result.sensitive_files {
            sensitive_modes.entry(s.path.as_str()).or_insert(None);
        }
        Self {
            pkg_size: 0,
            pkg_per_layer: FxHashMap::default(),
            pkg_top: Vec::with_capacity(PATH_SAMPLE_LIMIT),
            pkg_total: 0,
            devart: PathSampleBucket::default(),
            junk: PathSampleBucket::default(),
            buildonly: PathSampleBucket::default(),
            doclocale: PathSampleBucket::default(),
            logtemp: PathSampleBucket::default(),
            toolchain: PathSampleBucket::default(),
            setid_total: 0,
            setid_sample: Vec::new(),
            ww_total: 0,
            ww_sample: Vec::new(),
            sensitive_modes,
            reclaim: FxHashMap::default(),
        }
    }

    fn visit_leaf<'b>(&mut self, path: &str, size: u64, mode: &'b str, layer: usize)
    where
        'b: 'a,
    {
        let pkg = is_pkg_cache(path);
        if pkg {
            self.pkg_size += size;
            *self.pkg_per_layer.entry(layer).or_default() += size;
            let seq = self.pkg_total;
            self.pkg_total += 1;
            if self.pkg_top.len() < PATH_SAMPLE_LIMIT {
                self.pkg_top.push((size, seq, layer, path.to_owned()));
                if self.pkg_top.len() == PATH_SAMPLE_LIMIT {
                    self.pkg_top.sort_by_key(|&(sz, q, _, _)| (Reverse(sz), q));
                }
            } else if size > self.pkg_top[PATH_SAMPLE_LIMIT - 1].0 {
                self.pkg_top[PATH_SAMPLE_LIMIT - 1] = (size, seq, layer, path.to_owned());
                self.pkg_top.sort_by_key(|&(sz, q, _, _)| (Reverse(sz), q));
            }
        }

        let dev = is_dev_artifact(path);
        if dev {
            self.devart.record(path, size);
        }
        let junk = is_editor_os_junk(path);
        if junk {
            self.junk.record(path, size);
        }
        let build = is_build_only(path);
        if build {
            self.buildonly.record(path, size);
        }
        let doc = is_doc_or_locale(path);
        if doc {
            self.doclocale.record(path, size);
        }
        let log = is_log_or_temp(path);
        if log {
            self.logtemp.record(path, size);
        }
        if is_toolchain_binary(path) {
            self.toolchain.record(path, size);
        }
        if is_setuid_or_setgid(mode) {
            self.setid_total += 1;
            if self.setid_sample.len() < PATH_SAMPLE_LIMIT {
                self.setid_sample.push(format!("{path} ({mode})"));
            }
        }
        if is_world_writable_file(mode) {
            self.ww_total += 1;
            if self.ww_sample.len() < PATH_SAMPLE_LIMIT {
                self.ww_sample.push(format!("{path} ({mode})"));
            }
        }
        if !self.sensitive_modes.is_empty() {
            if let Some(slot) = self.sensitive_modes.get_mut(path) {
                if slot.is_none() {
                    *slot = Some(mode);
                }
            }
        }
        if pkg || dev || build || doc || log || junk {
            if let Some(existing) = self.reclaim.get_mut(path) {
                *existing = (*existing).max(size);
            } else {
                self.reclaim.insert(path.to_owned(), size);
            }
        }
    }
}

fn walk_leaves_single_pass<'a>(
    items: &'a [FileTreeItem],
    path_buf: &mut String,
    layer: usize,
    stats: &mut WalkStats<'a>,
) {
    for item in items {
        let saved = path_buf.len();
        if saved > 0 {
            path_buf.push('/');
        }
        path_buf.push_str(&item.name);
        if item.children.is_empty() {
            // Removed entries are whiteouts, not real content — skip them.
            if item.op != Op::Removed {
                stats.visit_leaf(path_buf.as_str(), item.size, &item.mode, layer);
            }
        } else {
            walk_leaves_single_pass(&item.children, path_buf, layer, stats);
        }
        path_buf.truncate(saved);
    }
}

/// Build-time-only artifacts that almost never need to ship in a runtime image.
fn is_build_only(path: &str) -> bool {
    let f = path.rsplit('/').next().unwrap_or(path);
    f.ends_with(".a")
        || f.ends_with(".o")
        || f.ends_with(".la")
        || f.ends_with(".h")
        || f.ends_with(".hpp")
        || f.ends_with(".pyc")
        || f.ends_with(".pyo")
        || f.ends_with(".map") // JS source maps
}

fn is_doc_or_locale(path: &str) -> bool {
    path.starts_with("usr/share/doc/")
        || path.starts_with("usr/share/man/")
        || path.starts_with("usr/share/info/")
        || path.starts_with("usr/share/locale/")
}

fn is_log_or_temp(path: &str) -> bool {
    path.starts_with("var/log/")
        || path == "tmp"
        || path.starts_with("tmp/")
        || path.starts_with("var/tmp/")
        || path.ends_with(".log")
}

/// Compiler / build toolchain binaries that indicate a non-multi-stage build.
fn is_toolchain_binary(path: &str) -> bool {
    let f = path.rsplit('/').next().unwrap_or(path);
    let in_bin = path.starts_with("usr/bin/")
        || path.starts_with("usr/local/bin/")
        || path.starts_with("bin/")
        || path.starts_with("usr/local/go/bin/");
    if !in_bin {
        return false;
    }
    const TOOLS: &[&str] = &[
        // C/C++ compilers
        "gcc",
        "g++",
        "cc",
        "c++",
        "clang",
        "clang++",
        // assembler / linker
        "as",
        "ld",
        "ld.gold",
        "ld.lld",
        // binutils
        "ar",
        "nm",
        "objcopy",
        "objdump",
        "ranlib",
        "strip",
        "readelf",
        "addr2line",
        // build orchestration
        "make",
        "cmake",
        "ninja",
        "meson",
        // autotools
        "autoconf",
        "autoreconf",
        "automake",
        "libtool",
        "libtoolize",
        "m4",
        "bison",
        "flex",
        "yacc",
        "pkg-config",
        // language toolchains rarely needed at runtime
        "rustc",
        "cargo",
        "go",
        "gofmt",
        "javac",
        "jar",
        "mvn",
        "python3-config",
        "python-config",
    ];
    TOOLS.contains(&f)
}

fn is_setuid_or_setgid(mode: &str) -> bool {
    let b = mode.as_bytes();
    b.len() >= 10 && (matches!(b[3], b's' | b'S') || matches!(b[6], b's' | b'S'))
}

fn is_world_writable_file(mode: &str) -> bool {
    let b = mode.as_bytes();
    // regular file, "other" write bit set, not a sticky-bit dir
    b.len() >= 10 && b[0] == b'-' && b[8] == b'w'
}

/// Looks for an AWS access key id (`AKIA` + 16 uppercase alphanumerics).
fn has_aws_access_key(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while let Some(pos) = s[i..].find("AKIA") {
        let start = i + pos;
        let tail = &bytes[start + 4..];
        if tail.len() >= 16
            && tail[..16]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return true;
        }
        i = start + 4;
        if i >= s.len() {
            break;
        }
    }
    false
}

/// Truncate to `n` chars (char-boundary safe) with an ellipsis.
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let t: String = s.chars().take(n).collect();
        format!("{t}…")
    } else {
        s.to_string()
    }
}

/// Shannon entropy (bits/byte) of a string.
fn shannon_entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    for &b in s.as_bytes() {
        counts[b as usize] += 1;
    }
    let len = s.len() as f64;
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / len;
            -p * p.log2()
        })
        .sum()
}

/// Classify a value that looks like a hardcoded credential. Returns a short
/// label or None — never echoes the value itself.
fn token_kind(value: &str) -> Option<&'static str> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    if has_aws_access_key(v) {
        return Some("AWS access key");
    }
    if v.contains("-----BEGIN") {
        return Some("private key block");
    }
    // GitHub: ghp_/gho_/ghu_/ghs_/ghr_ + >=20 base62
    for p in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if let Some(idx) = v.find(p) {
            let rest: String = v[idx + p.len()..].chars().take(40).collect();
            if rest.len() >= 20 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Some("GitHub token");
            }
        }
    }
    // Slack: xox[baprs]-...
    let b = v.as_bytes();
    if v.len() >= 15
        && v.starts_with("xox")
        && b.get(3)
            .map(|c| matches!(c, b'b' | b'a' | b'p' | b'r' | b's'))
            .unwrap_or(false)
        && b.get(4) == Some(&b'-')
    {
        return Some("Slack token");
    }
    // JWT: three non-empty base64url segments, starts with eyJ
    if v.starts_with("eyJ") {
        let parts: Vec<&str> = v.split('.').collect();
        if parts.len() == 3
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '='))
            })
        {
            return Some("JWT");
        }
    }
    // Generic high-entropy token. Require BOTH upper and lower letters so that
    // lowercase hex/base32 checksums (sha256 sums etc.) are NOT flagged.
    let has_upper = v.chars().any(|c| c.is_ascii_uppercase());
    let has_lower = v.chars().any(|c| c.is_ascii_lowercase());
    let has_digit = v.chars().any(|c| c.is_ascii_digit());
    if v.len() >= 40
        && !v.contains(char::is_whitespace)
        && has_upper
        && has_lower
        && has_digit
        && shannon_entropy(v) > 4.3
    {
        return Some("high-entropy token");
    }
    None
}

/// Others-read bit set (`ls -l` slot 7).
fn is_world_readable(mode: &str) -> bool {
    let b = mode.as_bytes();
    b.len() >= 10 && b[7] == b'r'
}

/// Editor / OS junk that belongs in `.dockerignore`.
fn is_editor_os_junk(path: &str) -> bool {
    let f = path.rsplit('/').next().unwrap_or(path);
    f == ".DS_Store"
        || f == "Thumbs.db"
        || f == "desktop.ini"
        || f.ends_with(".swp")
        || f.ends_with(".swo")
        || f.ends_with('~')
        || path.starts_with(".vscode/")
        || path.contains("/.vscode/")
        || path.starts_with(".idea/")
        || path.contains("/.idea/")
}

/// Index of the first user layer, found via the largest (>1h) gap between
/// consecutive layer timestamps. None when no clear base/user boundary.
fn find_base_layer_split(result: &DockerAnalyzeResult) -> Option<usize> {
    let ts: Vec<i64> = result
        .layers
        .iter()
        .filter_map(|l| DateTime::parse_from_rfc3339(&l.created).ok())
        .map(|d| d.timestamp())
        .collect();
    if ts.len() < 2 {
        return None;
    }
    let (gap, cut) = ts
        .windows(2)
        .enumerate()
        .map(|(i, w)| (w[1] - w[0], i + 1))
        .max_by_key(|(g, _)| *g)?;
    if gap > 3600 {
        Some(cut)
    } else {
        None
    }
}

/// Lint the reconstructed Dockerfile for size / cache anti-patterns.
/// Returns the localized issue list plus a language-independent flag for
/// "apt install without cleanup" (used to pick the recommendation severity).
fn lint_dockerfile(lang: Lang, df: &str) -> (Vec<String>, bool) {
    let mut issues: Vec<String> = Vec::new();
    let mut has_apt_no_cleanup = false;
    let mut run_streak = 0u32;
    let mut max_streak = 0u32;
    for raw in df.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_lowercase();
        let is_run = lower.starts_with("run ");
        if is_run {
            run_streak += 1;
            max_streak = max_streak.max(run_streak);
        } else {
            run_streak = 0;
        }
        let snip = clip(line, 80);

        if lower.starts_with("add ")
            && (lower.contains("http://")
                || lower.contains("https://")
                || lower.contains(".tar")
                || lower.contains(".tgz"))
        {
            // Skip the base-image rootfs bootstrap (`ADD <rootfs>.tar.* /`):
            // it always uses ADD by design and is not user-controlled.
            let body = line.split('#').next().unwrap_or(line);
            let is_rootfs_bootstrap =
                lower.contains("rootfs") || body.split_whitespace().last() == Some("/");
            if !is_rootfs_bootstrap {
                issues.push(i18n::fill(i18n::tr(lang, "lint.add"), &[&snip]));
            }
        }
        if is_run
            && (lower.contains("apt-get install") || lower.contains("apt install"))
            && !lower.contains("rm -rf /var/lib/apt/lists")
        {
            has_apt_no_cleanup = true;
            issues.push(i18n::fill(i18n::tr(lang, "lint.apt"), &[&snip]));
        }
        if is_run && (lower.contains("apt-get upgrade") || lower.contains("dist-upgrade")) {
            issues.push(i18n::fill(i18n::tr(lang, "lint.upgrade"), &[&snip]));
        }
        if is_run && lower.contains("pip install") && !lower.contains("--no-cache-dir") {
            issues.push(i18n::fill(i18n::tr(lang, "lint.pip"), &[&snip]));
        }
        if is_run
            && (lower.contains("npm install")
                || lower.contains("npm i ")
                || lower.contains("yarn install"))
            && !lower.contains("cache clean")
            && !lower.contains("--production")
            && !lower.contains("npm ci")
        {
            issues.push(i18n::fill(i18n::tr(lang, "lint.npm"), &[&snip]));
        }
        if is_run && (lower.contains("chown -r") || lower.contains("chmod -r")) {
            issues.push(i18n::fill(i18n::tr(lang, "lint.chown"), &[&snip]));
        }
    }
    if max_streak >= 3 {
        issues.push(i18n::fill(
            i18n::tr(lang, "lint.runstreak"),
            &[&max_streak.to_string()],
        ));
    }
    (issues, has_apt_no_cleanup)
}

/// Detects a secret-looking `KEY=VALUE` assignment without echoing the value.
/// Returns the key name when it matches.
fn secret_env_key(entry: &str) -> Option<String> {
    let (key, value) = entry.split_once('=')?;
    if value.trim().is_empty() {
        return None;
    }
    let ku = key.to_uppercase();
    let sensitive = [
        "PASSWORD",
        "PASSWD",
        "SECRET",
        "TOKEN",
        "API_KEY",
        "APIKEY",
        "ACCESS_KEY",
        "ACCESS_TOKEN",
        "PRIVATE_KEY",
        "CREDENTIAL",
        "AUTH",
    ];
    if sensitive.iter().any(|s| ku.contains(s)) {
        return Some(key.to_string());
    }
    if token_kind(value).is_some() {
        return Some(key.to_string());
    }
    None
}

fn truncate_sample(mut paths: Vec<String>) -> (Vec<String>, usize) {
    let total = paths.len();
    if total > PATH_SAMPLE_LIMIT {
        paths.truncate(PATH_SAMPLE_LIMIT);
    }
    (paths, total)
}

fn more_note(lang: Lang, shown: usize, total: usize) -> String {
    if total > shown {
        i18n::fill(i18n::tr(lang, "frag.more"), &[&(total - shown).to_string()])
    } else {
        String::new()
    }
}

/// Produce all recommendations for an analysis result, ordered by severity
/// (high → info) so the most important items render first.
pub fn build_recommendations(result: &DockerAnalyzeResult, lang: Lang) -> Vec<Recommendation> {
    let mut out: Vec<Recommendation> = Vec::new();
    // Localization helpers: `t` = static catalog entry, `f` = entry with
    // `{0}`,`{1}`,… placeholders substituted.
    let t = |k: &str| -> String { i18n::tr(lang, k).to_string() };
    let f = |k: &str, args: &[&str]| -> String { i18n::fill(i18n::tr(lang, k), args) };

    let mut stats = WalkStats::new(result);
    let mut path_buf = String::with_capacity(128);
    for (layer, tree) in result.file_tree_list.iter().enumerate() {
        path_buf.clear();
        walk_leaves_single_pass(tree, &mut path_buf, layer, &mut stats);
    }

    // ---- SIZE ---------------------------------------------------------------

    // `summary()` divides by total_size; skip on degenerate/empty results.
    let summary = if result.total_size > 0 {
        result.summary()
    } else {
        DockerAnalyzeSummary::default()
    };
    if summary.wasted_size > 0 {
        let severity = if summary.wasted_percent > 0.10 {
            SEVERITY_HIGH
        } else {
            SEVERITY_MEDIUM
        };
        let paths: Vec<String> = summary
            .wasted_list
            .iter()
            .take(PATH_SAMPLE_LIMIT)
            .map(|w| w.path.clone())
            .collect();
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: severity.into(),
            id: "wasted".into(),
            title: t("rec.wasted.title"),
            detail: f(
                "rec.wasted.detail",
                &[
                    &ByteSize(summary.wasted_size).to_string(),
                    &format!("{:.1}", summary.wasted_percent * 100.0),
                ],
            ),
            dockerfile_hint: t("rec.wasted.hint"),
            est_saved_bytes: summary.wasted_size,
            heuristic: false,
            paths,
        });
    }

    // Package manager cache. Below MIN_PKG_CACHE_BYTES it is noise (a lone
    // empty lock file used to yield "0 B of package-manager cache").
    if stats.pkg_size >= MIN_PKG_CACHE_BYTES {
        // Name the layer holding most of it: that RUN is the one to fix.
        let (worst_layer, worst_bytes) = stats
            .pkg_per_layer
            .iter()
            .map(|(&l, &b)| (l, b))
            .max_by_key(|&(layer, bytes)| (bytes, Reverse(layer)))
            .unwrap_or_default();
        stats
            .pkg_top
            .sort_by_key(|&(sz, seq, _, _)| (Reverse(sz), seq));
        let sample: Vec<String> = stats
            .pkg_top
            .iter()
            .map(|(_, _, layer, path)| format!("L{} {}", layer + 1, path))
            .collect();
        let total = stats.pkg_total;
        let detail = f(
            "rec.pkgcache.detail",
            &[
                &ByteSize(stats.pkg_size).to_string(),
                &total.to_string(),
                &more_note(lang, sample.len(), total),
            ],
        ) + &f(
            "rec.pkgcache.layer",
            &[
                &ByteSize(worst_bytes).to_string(),
                &(worst_layer + 1).to_string(),
            ],
        );
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: SEVERITY_MEDIUM.into(),
            id: "pkgcache".into(),
            title: t("rec.pkgcache.title"),
            detail,
            dockerfile_hint: t("rec.pkgcache.hint"),
            est_saved_bytes: stats.pkg_size,
            heuristic: false,
            paths: sample,
        });
    }

    // Binaries that still carry debug info / symbol tables.
    if !result.unstripped_binaries.is_empty() {
        let binaries = &result.unstripped_binaries;
        let savings: u64 = binaries.iter().map(|b| b.savings()).sum();
        let severity = if savings >= 10 * 1024 * 1024 {
            SEVERITY_MEDIUM
        } else {
            SEVERITY_LOW
        };
        let total = binaries.len();
        let sample: Vec<String> = binaries
            .iter()
            .take(PATH_SAMPLE_LIMIT)
            .map(|b| {
                format!(
                    "L{} {} ({})",
                    b.layer_index + 1,
                    b.path,
                    ByteSize(b.savings())
                )
            })
            .collect();
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: severity.into(),
            id: "unstripped".into(),
            title: t("rec.unstripped.title"),
            detail: f(
                "rec.unstripped.detail",
                &[
                    &total.to_string(),
                    &ByteSize(savings).to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.unstripped.hint"),
            est_saved_bytes: savings,
            heuristic: false,
            paths: sample,
        });
    }

    // Development / build artifacts.
    if stats.devart.total > 0 {
        let total = stats.devart.total;
        let sample = stats.devart.sample;
        let size = stats.devart.size;
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: SEVERITY_MEDIUM.into(),
            id: "devart".into(),
            title: t("rec.devart.title"),
            detail: f(
                "rec.devart.detail",
                &[
                    &ByteSize(size).to_string(),
                    &total.to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.devart.hint"),
            est_saved_bytes: size,
            heuristic: false,
            paths: sample,
        });
    }

    // Cross-layer duplicate files (multi-stage builders that re-copied
    // node_modules, .so files, model weights, etc. into the runtime stage).
    // Populated by `detect_cross_layer_duplicates` during analysis; empty
    // when `--no-verify-dup` was set (or no large duplicates exist).
    if !result.duplicate_groups.is_empty() {
        let total_wasted: u64 = result.duplicate_groups.iter().map(|g| g.total_wasted).sum();
        let group_count = result.duplicate_groups.len();
        let severity = if total_wasted >= 50_000_000 {
            SEVERITY_HIGH
        } else if total_wasted >= 5_000_000 {
            SEVERITY_MEDIUM
        } else {
            SEVERITY_LOW
        };
        // Sample paths from the worst-offending groups, formatted with
        // their layer index so the user can jump to the offending stage.
        let mut paths: Vec<String> = Vec::new();
        for g in result.duplicate_groups.iter().take(PATH_SAMPLE_LIMIT) {
            let extra = g.count.saturating_sub(1);
            let sample_path = g
                .paths
                .first()
                .map(|p| format!("L{} {}", p.layer_index + 1, p.path))
                .unwrap_or_default();
            paths.push(format!(
                "{} × {} ({} extra) — {}",
                sample_path,
                ByteSize(g.size),
                extra,
                &g.hash[..g.hash.len().min(12)]
            ));
        }
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: severity.into(),
            id: "crossdup".into(),
            title: t("rec.crossdup.title"),
            detail: f(
                "rec.crossdup.detail",
                &[
                    &ByteSize(total_wasted).to_string(),
                    &group_count.to_string(),
                ],
            ),
            dockerfile_hint: t("rec.crossdup.hint"),
            est_saved_bytes: total_wasted,
            heuristic: false,
            paths,
        });
    }

    // Runtime libc compatibility — surfaces a fatal mismatch between the
    // entrypoint binary's libc requirements and the base OS. Driven by
    // `RuntimeCompat::issue` populated in docker.rs::analyze. Empty
    // `issue` means either no mismatch was detected or the probe could
    // not determine enough to judge — no card in that case.
    {
        let rc = &result.runtime_compat;
        if !rc.issue.is_empty() {
            let title_key = match rc.issue.as_str() {
                "glibc-on-musl" => "rec.runtimecompat.musltitle",
                "musl-on-glibc" => "rec.runtimecompat.glibcmusltitle",
                _ => "rec.runtimecompat.glibctitle",
            };
            // glibc-on-musl is a hard failure (binary literally cannot
            // execute); glibc-too-old also fails at startup. musl-on-glibc
            // usually works through the dynamic loader, so it's a warning.
            let severity = if rc.issue == "musl-on-glibc" {
                SEVERITY_MEDIUM
            } else {
                SEVERITY_HIGH
            };
            let detail = match rc.issue.as_str() {
                "glibc-on-musl" => f(
                    "rec.runtimecompat.musldetail",
                    &[&rc.entrypoint, &rc.required_glibc],
                ),
                "musl-on-glibc" => f("rec.runtimecompat.glibcmusldetail", &[&rc.entrypoint]),
                _ => f(
                    "rec.runtimecompat.glibcdetail",
                    &[&rc.entrypoint, &rc.required_glibc, &rc.os_glibc],
                ),
            };
            let hint = match rc.issue.as_str() {
                "glibc-on-musl" => t("rec.runtimecompat.muslhint"),
                "musl-on-glibc" => t("rec.runtimecompat.glibcmuslhint"),
                _ => t("rec.runtimecompat.glibchint"),
            };
            let mut paths: Vec<String> = vec![rc.entrypoint.clone()];
            for lib in rc.needed_libs.iter().take(PATH_SAMPLE_LIMIT - 1) {
                paths.push(format!("needs {lib}"));
            }
            out.push(Recommendation {
                category: CATEGORY_SECURITY.into(),
                severity: severity.into(),
                id: "runtimecompat".into(),
                title: t(title_key),
                detail,
                dockerfile_hint: hint,
                est_saved_bytes: 0,
                heuristic: false,
                paths,
            });
        }
    }

    // High layer count.
    if result.layers.len() > 30 {
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: SEVERITY_LOW.into(),
            id: "layercount".into(),
            title: t("rec.layercount.title"),
            detail: f("rec.layercount.detail", &[&result.layers.len().to_string()]),
            dockerfile_hint: t("rec.layercount.hint"),
            est_saved_bytes: 0,
            heuristic: false,
            paths: vec![],
        });
    }

    // Large files in recent layers (informational pointer to size hot spots).
    if !result.big_modified_file_list.is_empty() {
        let total_big: u64 = result.big_modified_file_list.iter().map(|f| f.size).sum();
        let mut sorted = result.big_modified_file_list.clone();
        sorted.sort_by_key(|b| Reverse(b.size));
        let paths: Vec<String> = sorted
            .iter()
            .take(PATH_SAMPLE_LIMIT)
            .map(|f| f.path.clone())
            .collect();
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: SEVERITY_INFO.into(),
            id: "bigfiles".into(),
            title: t("rec.bigfiles.title"),
            detail: f(
                "rec.bigfiles.detail",
                &[
                    &ByteSize(total_big).to_string(),
                    &result.big_modified_file_list.len().to_string(),
                ],
            ),
            dockerfile_hint: String::new(),
            est_saved_bytes: 0,
            heuristic: false,
            paths,
        });
    }

    // Editor / OS junk that should be in .dockerignore.
    if stats.junk.total > 0 {
        let total = stats.junk.total;
        let sample = stats.junk.sample;
        let size = stats.junk.size;
        out.push(Recommendation {
            category: CATEGORY_SIZE.into(),
            severity: SEVERITY_LOW.into(),
            id: "junk".into(),
            title: t("rec.junk.title"),
            detail: f(
                "rec.junk.detail",
                &[
                    &ByteSize(size).to_string(),
                    &total.to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.junk.hint"),
            est_saved_bytes: size,
            heuristic: false,
            paths: sample,
        });
    }

    // Slimmer base image opportunity.
    {
        let bo = result.base_os.to_lowercase();
        let full_distro = (bo.contains("debian")
            || bo.contains("ubuntu")
            || bo.contains("centos")
            || bo.contains("red hat")
            || bo.contains("fedora")
            || bo.contains("amazon linux")
            || bo.contains("opensuse"))
            && !bo.contains("slim")
            && !bo.contains("alpine")
            && !bo.contains("distroless");
        if full_distro {
            let mut detail = f("rec.slimbase.detail", &[&result.base_os]);
            if let Some(cut) = find_base_layer_split(result) {
                let n = cut.min(result.layers.len());
                let base_sz: u64 = result.layers[..n].iter().map(|l| l.size).sum();
                detail.push_str(&f(
                    "rec.slimbase.extra",
                    &[&ByteSize(base_sz).to_string(), &n.to_string()],
                ));
            }
            out.push(Recommendation {
                category: CATEGORY_SIZE.into(),
                severity: SEVERITY_LOW.into(),
                id: "slimbase".into(),
                title: t("rec.slimbase.title"),
                detail,
                dockerfile_hint: t("rec.slimbase.hint"),
                est_saved_bytes: 0,
                heuristic: true,
                paths: vec![],
            });
        }
    }

    // Oversized single layer(s).
    {
        let total = result.size.max(1);
        let threshold = std::cmp::max(50_000_000u64, total * 30 / 100);
        let mut big: Vec<(usize, u64, String)> = Vec::new();
        for (i, l) in result.layers.iter().enumerate() {
            if !l.empty && l.size >= threshold {
                big.push((i, l.size, l.cmd.clone()));
            }
        }
        if !big.is_empty() {
            big.sort_by_key(|(_, s, _)| Reverse(*s));
            let worst = big[0].1;
            let sev = if worst * 2 >= total {
                SEVERITY_MEDIUM
            } else {
                SEVERITY_LOW
            };
            let paths: Vec<String> = big
                .iter()
                .take(PATH_SAMPLE_LIMIT)
                .map(|(i, s, c)| format!("Layer {} — {}: {}", i + 1, ByteSize(*s), clip(c, 80)))
                .collect();
            out.push(Recommendation {
                category: CATEGORY_SIZE.into(),
                severity: sev.into(),
                id: "oversized".into(),
                title: t("rec.oversized.title"),
                detail: f(
                    "rec.oversized.detail",
                    &[&big.len().to_string(), &ByteSize(threshold).to_string()],
                ),
                dockerfile_hint: t("rec.oversized.hint"),
                est_saved_bytes: 0,
                heuristic: false,
                paths,
            });
        }
    }

    // Dockerfile anti-patterns (reconstructed from image history).
    {
        let (issues, has_apt_no_cleanup) = lint_dockerfile(lang, &result.dockerfile);
        if !issues.is_empty() {
            let severity = if has_apt_no_cleanup {
                SEVERITY_MEDIUM
            } else {
                SEVERITY_LOW
            };
            let (sample, total) = truncate_sample(issues);
            out.push(Recommendation {
                category: CATEGORY_SIZE.into(),
                severity: severity.into(),
                id: "dflint".into(),
                title: t("rec.dflint.title"),
                detail: f(
                    "rec.dflint.detail",
                    &[&total.to_string(), &more_note(lang, sample.len(), total)],
                ),
                dockerfile_hint: t("rec.dflint.hint"),
                est_saved_bytes: 0,
                heuristic: true,
                paths: sample,
            });
        }
    }

    // ---- NECESSITY (heuristic) ---------------------------------------------

    if stats.buildonly.total > 0 {
        let total = stats.buildonly.total;
        let sample = stats.buildonly.sample;
        let size = stats.buildonly.size;
        out.push(Recommendation {
            category: CATEGORY_NECESSITY.into(),
            severity: SEVERITY_LOW.into(),
            id: "buildonly".into(),
            title: t("rec.buildonly.title"),
            detail: f(
                "rec.buildonly.detail",
                &[
                    &ByteSize(size).to_string(),
                    &total.to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.buildonly.hint"),
            est_saved_bytes: size,
            heuristic: true,
            paths: sample,
        });
    }

    if stats.doclocale.size > 1_000_000 {
        let total = stats.doclocale.total;
        let sample = stats.doclocale.sample;
        let size = stats.doclocale.size;
        out.push(Recommendation {
            category: CATEGORY_NECESSITY.into(),
            severity: SEVERITY_LOW.into(),
            id: "doclocale".into(),
            title: t("rec.doclocale.title"),
            detail: f(
                "rec.doclocale.detail",
                &[
                    &ByteSize(size).to_string(),
                    &total.to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.doclocale.hint"),
            est_saved_bytes: size,
            heuristic: true,
            paths: sample,
        });
    }

    if stats.logtemp.total > 0 {
        let total = stats.logtemp.total;
        let sample = stats.logtemp.sample;
        let size = stats.logtemp.size;
        out.push(Recommendation {
            category: CATEGORY_NECESSITY.into(),
            severity: SEVERITY_LOW.into(),
            id: "logtemp".into(),
            title: t("rec.logtemp.title"),
            detail: f(
                "rec.logtemp.detail",
                &[
                    &ByteSize(size).to_string(),
                    &total.to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.logtemp.hint"),
            est_saved_bytes: size,
            heuristic: true,
            paths: sample,
        });
    }

    if stats.toolchain.total > 0 {
        let total = stats.toolchain.total;
        let sample = stats.toolchain.sample;
        let size = stats.toolchain.size;
        out.push(Recommendation {
            category: CATEGORY_NECESSITY.into(),
            severity: SEVERITY_LOW.into(),
            id: "toolchain".into(),
            title: t("rec.toolchain.title"),
            detail: f(
                "rec.toolchain.detail",
                &[
                    &ByteSize(size).to_string(),
                    &total.to_string(),
                    &more_note(lang, sample.len(), total),
                ],
            ),
            dockerfile_hint: t("rec.toolchain.hint"),
            est_saved_bytes: size,
            heuristic: true,
            paths: sample,
        });
    }

    // ---- SECURITY -----------------------------------------------------------

    if !result.sensitive_files.is_empty() {
        let paths: Vec<String> = result
            .sensitive_files
            .iter()
            .take(PATH_SAMPLE_LIMIT)
            .map(|s| format!("{} ({})", s.path, s.reason))
            .collect();
        out.push(Recommendation {
            category: CATEGORY_SECURITY.into(),
            severity: SEVERITY_HIGH.into(),
            id: "secfiles".into(),
            title: t("rec.secfiles.title"),
            detail: f(
                "rec.secfiles.detail",
                &[&result.sensitive_files.len().to_string()],
            ),
            dockerfile_hint: t("rec.secfiles.hint"),
            est_saved_bytes: 0,
            heuristic: false,
            paths,
        });
    }

    // Hardcoded secrets in ENV / labels / Dockerfile (names only, no values).
    {
        let mut hits: Vec<String> = Vec::new();
        for e in &result.envs {
            if let Some(k) = secret_env_key(e) {
                hits.push(format!("ENV {}", k));
            }
        }
        for l in &result.labels {
            if let Some(k) = secret_env_key(l) {
                hits.push(format!("LABEL {}", k));
            }
        }
        let df_secret = has_aws_access_key(&result.dockerfile)
            || result.dockerfile.contains("-----BEGIN")
            || result.dockerfile.split_whitespace().any(|t| {
                matches!(
                    token_kind(t),
                    Some("GitHub token") | Some("Slack token") | Some("JWT")
                )
            });
        if df_secret {
            hits.push("Dockerfile (inline credential)".into());
        }
        if !hits.is_empty() {
            let (sample, total) = truncate_sample(hits);
            let entword = if total == 1 {
                t("word.entry_sg")
            } else {
                t("word.entry_pl")
            };
            out.push(Recommendation {
                category: CATEGORY_SECURITY.into(),
                severity: SEVERITY_HIGH.into(),
                id: "secmeta".into(),
                title: t("rec.secmeta.title"),
                detail: f("rec.secmeta.detail", &[&total.to_string(), &entword]),
                dockerfile_hint: t("rec.secmeta.hint"),
                est_saved_bytes: 0,
                heuristic: false,
                paths: sample,
            });
        }
    }

    // Secret files that are world-readable (others can read them).
    if !result.sensitive_files.is_empty() {
        let mut wr_total = 0usize;
        let mut wr_sample: Vec<String> = Vec::new();
        for s in &result.sensitive_files {
            if let Some(Some(mode)) = stats.sensitive_modes.get(s.path.as_str()) {
                if is_world_readable(mode) {
                    wr_total += 1;
                    if wr_sample.len() < PATH_SAMPLE_LIMIT {
                        wr_sample.push(format!("{} ({}, {})", s.path, s.reason, mode));
                    }
                }
            }
        }
        if wr_total > 0 {
            out.push(Recommendation {
                category: CATEGORY_SECURITY.into(),
                severity: SEVERITY_HIGH.into(),
                id: "worldread".into(),
                title: t("rec.worldread.title"),
                detail: f("rec.worldread.detail", &[&wr_total.to_string()]),
                dockerfile_hint: t("rec.worldread.hint"),
                est_saved_bytes: 0,
                heuristic: false,
                paths: wr_sample,
            });
        }
    }

    if is_root_user(&result.user) {
        out.push(Recommendation {
            category: CATEGORY_SECURITY.into(),
            severity: SEVERITY_MEDIUM.into(),
            id: "runasroot".into(),
            title: t("rec.runasroot.title"),
            detail: t("rec.runasroot.detail"),
            dockerfile_hint: t("rec.runasroot.hint"),
            est_saved_bytes: 0,
            heuristic: false,
            paths: vec![],
        });
    }

    if stats.setid_total > 0 {
        let total = stats.setid_total;
        let binword = if total == 1 {
            t("word.binary_sg")
        } else {
            t("word.binary_pl")
        };
        out.push(Recommendation {
            category: CATEGORY_SECURITY.into(),
            severity: SEVERITY_MEDIUM.into(),
            id: "setuid".into(),
            title: t("rec.setuid.title"),
            detail: f("rec.setuid.detail", &[&total.to_string(), &binword]),
            dockerfile_hint: t("rec.setuid.hint"),
            est_saved_bytes: 0,
            heuristic: false,
            paths: stats.setid_sample,
        });
    }
    if stats.ww_total > 0 {
        let total = stats.ww_total;
        out.push(Recommendation {
            category: CATEGORY_SECURITY.into(),
            severity: SEVERITY_MEDIUM.into(),
            id: "worldwrite".into(),
            title: t("rec.worldwrite.title"),
            detail: f("rec.worldwrite.detail", &[&total.to_string()]),
            dockerfile_hint: t("rec.worldwrite.hint"),
            est_saved_bytes: 0,
            heuristic: false,
            paths: stats.ww_sample,
        });
    }

    // Exposed service without HEALTHCHECK.
    if !result.exposed_ports.is_empty() && !result.has_healthcheck {
        let ports = result
            .exposed_ports
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        out.push(Recommendation {
            category: CATEGORY_NECESSITY.into(),
            severity: SEVERITY_LOW.into(),
            id: "nohealthcheck".into(),
            title: t("rec.nohealthcheck.title"),
            detail: f("rec.nohealthcheck.detail", &[&ports]),
            dockerfile_hint:
                "HEALTHCHECK --interval=30s --timeout=3s CMD curl -f http://localhost/ || exit 1"
                    .into(),
            est_saved_bytes: 0,
            heuristic: false,
            paths: vec![],
        });
    }

    // Build-cache friendliness: `COPY .` / `ADD .` before a package-manager install.
    {
        let mut first_broad_copy: Option<usize> = None;
        let mut install_after_copy: Option<usize> = None;
        for (idx, layer) in result.layers.iter().enumerate() {
            let cmd = layer.cmd.to_ascii_lowercase();
            if first_broad_copy.is_none()
                && (cmd.contains("copy . ")
                    || cmd.contains("copy ./ ")
                    || cmd.contains("add . ")
                    || cmd.contains("add ./ "))
            {
                first_broad_copy = Some(idx);
            } else if first_broad_copy.is_some()
                && (cmd.contains("npm install")
                    || cmd.contains("npm ci")
                    || cmd.contains("yarn install")
                    || cmd.contains("pnpm install")
                    || cmd.contains("pip install")
                    || cmd.contains("pip3 install")
                    || cmd.contains("apt-get install")
                    || cmd.contains("apk add")
                    || cmd.contains("go mod download")
                    || cmd.contains("cargo fetch"))
            {
                install_after_copy = Some(idx);
                break;
            }
        }
        if let (Some(copy_idx), Some(inst_idx)) = (first_broad_copy, install_after_copy) {
            out.push(Recommendation {
                category: CATEGORY_NECESSITY.into(),
                severity: SEVERITY_LOW.into(),
                id: "cacheorder".into(),
                title: t("rec.cacheorder.title"),
                detail: f(
                    "rec.cacheorder.detail",
                    &[&(copy_idx + 1).to_string(), &(inst_idx + 1).to_string()],
                ),
                dockerfile_hint: "COPY package*.json ./\nRUN npm ci\nCOPY . .".into(),
                est_saved_bytes: 0,
                heuristic: true,
                paths: vec![],
            });
        }
    }

    // Net reclaimable estimate. Several size/necessity rules can match the
    // same file (e.g. a .pyc is both a dev artifact and a build-only file),
    // so naively summing each card's `estSavedBytes` over-counts. This rolls
    // every reclaimable byte up once, keyed by path, as a de-duplicated upper
    // bound — explicitly NOT the sum of the cards above.
    {
        let contributing = out
            .iter()
            .filter(|r| {
                (r.category == CATEGORY_SIZE || r.category == CATEGORY_NECESSITY)
                    && r.est_saved_bytes > 0
            })
            .count();
        if contributing >= 2 {
            let mut reclaim = stats.reclaim;
            for w in &summary.wasted_list {
                if let Some(existing) = reclaim.get_mut(w.path.as_str()) {
                    *existing = (*existing).max(w.total_size);
                } else {
                    reclaim.insert(w.path.clone(), w.total_size);
                }
            }
            let net: u64 = reclaim.values().sum();
            if net > 0 {
                out.push(Recommendation {
                    category: CATEGORY_SIZE.into(),
                    severity: SEVERITY_INFO.into(),
                    id: "netreclaim".into(),
                    title: t("rec.netreclaim.title"),
                    detail: f("rec.netreclaim.detail", &[&ByteSize(net).to_string()]),
                    dockerfile_hint: String::new(),
                    est_saved_bytes: net,
                    heuristic: true,
                    paths: vec![],
                });
            }
        }
    }

    // Stable, severity-first ordering.
    out.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| a.category.cmp(&b.category))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oci::{SensitiveFileInfo, UnstrippedBinary};

    #[test]
    fn severity_at_least_follows_severity_order() {
        assert!(severity_at_least(SEVERITY_HIGH, SEVERITY_HIGH));
        assert!(!severity_at_least(SEVERITY_MEDIUM, SEVERITY_HIGH));
        assert!(severity_at_least(SEVERITY_HIGH, SEVERITY_MEDIUM));
        assert!(severity_at_least(SEVERITY_MEDIUM, SEVERITY_MEDIUM));
        assert!(!severity_at_least(SEVERITY_LOW, SEVERITY_MEDIUM));
        assert!(!severity_at_least(SEVERITY_INFO, SEVERITY_LOW));
        // `info` as the threshold catches every recommendation.
        assert!(severity_at_least(SEVERITY_INFO, SEVERITY_INFO));
        assert!(severity_at_least(SEVERITY_LOW, SEVERITY_INFO));
    }

    /// A two-layer result whose second layer holds `cache_bytes` of apt
    /// package lists (plus a lone empty lock file in the first layer).
    fn result_with_apt_cache(cache_bytes: u64) -> DockerAnalyzeResult {
        let file = |name: &str, size: u64| FileTreeItem {
            name: name.to_string(),
            size,
            mode: "-rw-r--r--".to_string(),
            ..Default::default()
        };
        let dir = |name: &str, children: Vec<FileTreeItem>| FileTreeItem {
            name: name.to_string(),
            size: children.iter().map(|c| c.size).sum(),
            children,
            ..Default::default()
        };
        let lock = dir(
            "var",
            vec![dir("cache", vec![dir("apt", vec![file("lock", 0)])])],
        );
        let lists = dir(
            "var",
            vec![dir(
                "lib",
                vec![dir(
                    "apt",
                    vec![dir(
                        "lists",
                        vec![
                            file("big_Packages", cache_bytes - 100),
                            file("small_Release", 100),
                        ],
                    )],
                )],
            )],
        );
        DockerAnalyzeResult {
            user: "app".to_string(),
            total_size: cache_bytes * 10,
            file_tree_list: vec![vec![lock], vec![lists]],
            ..Default::default()
        }
    }

    #[test]
    fn unstripped_binaries_become_one_finding_with_the_savings() {
        let binary = |path: &str, debug: u64, symbols: u64| UnstrippedBinary {
            layer_index: 2,
            path: path.to_string(),
            size: 50 * 1024 * 1024,
            debug_bytes: debug,
            symbol_bytes: symbols,
        };
        let result = DockerAnalyzeResult {
            user: "app".to_string(),
            unstripped_binaries: vec![
                binary("usr/local/bin/server", 12 * 1024 * 1024, 2 * 1024 * 1024),
                binary("usr/lib/libbig.so", 0, 512 * 1024),
            ],
            ..Default::default()
        };
        let recs = build_recommendations(&result, Lang::En);
        let rec = recs.iter().find(|r| r.id == "unstripped").expect("finding");
        assert_eq!(rec.severity, SEVERITY_MEDIUM);
        assert_eq!(rec.est_saved_bytes, 14 * 1024 * 1024 + 512 * 1024);
        assert_eq!(
            rec.paths,
            [
                "L3 usr/local/bin/server (14.0 MiB)",
                "L3 usr/lib/libbig.so (512.0 KiB)"
            ]
        );
        assert!(
            build_recommendations(&DockerAnalyzeResult::default(), Lang::En)
                .iter()
                .all(|r| r.id != "unstripped")
        );
    }

    #[test]
    fn pkg_cache_below_the_floor_is_not_a_finding() {
        let recs = build_recommendations(&result_with_apt_cache(512 * 1024), Lang::En);
        assert!(!recs.iter().any(|r| r.id == "pkgcache"), "{recs:#?}");
    }

    #[test]
    fn pkg_cache_names_the_layer_and_lists_the_largest_files_first() {
        let recs = build_recommendations(&result_with_apt_cache(2 * 1024 * 1024), Lang::En);
        let rec = recs
            .iter()
            .find(|r| r.id == "pkgcache")
            .expect("pkgcache finding");
        assert_eq!(rec.est_saved_bytes, 2 * 1024 * 1024);
        assert!(
            rec.detail
                .ends_with("The largest share, 2.0 MiB, is in layer 2."),
            "{}",
            rec.detail
        );
        assert_eq!(
            rec.paths,
            [
                "L2 var/lib/apt/lists/big_Packages",
                "L2 var/lib/apt/lists/small_Release",
                "L1 var/cache/apt/lock",
            ]
        );
    }

    #[test]
    fn gate_violations_respects_threshold_and_ignore_list() {
        let rec = |id: &str, severity: &str| Recommendation {
            id: id.to_string(),
            severity: severity.to_string(),
            ..Default::default()
        };
        let recs = vec![
            rec("secfiles", SEVERITY_HIGH),
            rec("runasroot", SEVERITY_MEDIUM),
            rec("junk", SEVERITY_LOW),
        ];
        let ids = |threshold: &str, ignored: &[&str]| -> Vec<String> {
            let ignored: Vec<String> = ignored.iter().map(|s| s.to_string()).collect();
            gate_violations(&recs, threshold, &ignored)
                .iter()
                .map(|r| r.id.clone())
                .collect()
        };
        assert_eq!(ids(SEVERITY_HIGH, &[]), ["secfiles"]);
        assert_eq!(ids(SEVERITY_MEDIUM, &[]), ["secfiles", "runasroot"]);
        // An accepted finding no longer counts; the others still do.
        assert_eq!(ids(SEVERITY_MEDIUM, &["runasroot"]), ["secfiles"]);
        assert!(ids(SEVERITY_HIGH, &["secfiles"]).is_empty());
        // Ids that match nothing change nothing.
        assert_eq!(ids(SEVERITY_HIGH, &["run-as-root"]), ["secfiles"]);
    }

    #[test]
    fn aws_key_detection() {
        assert!(has_aws_access_key("x AKIAIOSFODNN7EXAMPLE y"));
        assert!(!has_aws_access_key("AKIAshort"));
        assert!(!has_aws_access_key("no key here"));
    }

    #[test]
    fn secret_env_key_matches_name_not_value() {
        assert_eq!(
            secret_env_key("DB_PASSWORD=hunter2"),
            Some("DB_PASSWORD".to_string())
        );
        assert_eq!(secret_env_key("PATH=/usr/bin"), None);
        assert_eq!(secret_env_key("API_KEY="), None);
    }

    #[test]
    fn mode_bit_checks() {
        assert!(is_setuid_or_setgid("-rwsr-xr-x"));
        assert!(is_setuid_or_setgid("-rwxr-sr-x"));
        assert!(!is_setuid_or_setgid("-rwxr-xr-x"));
        assert!(is_world_writable_file("-rw-rw-rw-"));
        assert!(!is_world_writable_file("drwxrwxrwt"));
        assert!(!is_world_writable_file("-rw-r--r--"));
    }

    #[test]
    fn empty_result_only_flags_root_user() {
        // A default result has no USER set, so the only finding should be the
        // "runs as root" security check — and it must not panic on total_size 0.
        let r = DockerAnalyzeResult::default();
        let recs = build_recommendations(&r, Lang::En);
        assert!(recs.iter().all(|x| x.category == CATEGORY_SECURITY));
        assert!(recs.iter().any(|x| x.title == "Container runs as root"));
    }

    #[test]
    fn token_kind_classifies_known_tokens() {
        assert_eq!(
            token_kind("ghp_0123456789abcdefghijklmnopqrstuvwx"),
            Some("GitHub token")
        );
        assert_eq!(token_kind("xoxb-12345-abcde"), Some("Slack token"));
        assert_eq!(
            token_kind("eyJhbGciOiJI.eyJzdWIiOiIxMjM0.SflKxwRJSMeKKF2QT4"),
            Some("JWT")
        );
        // Lowercase sha256 checksum must NOT be flagged (no uppercase letters).
        assert_eq!(
            token_kind("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            None
        );
        // Mixed-case high-entropy base64-ish secret is flagged.
        assert_eq!(
            token_kind("aB3xK9pQ2rL7mN4tV6wY8zC1dE5fG0hJ4kM7nP2qR9sT"),
            Some("high-entropy token")
        );
        assert_eq!(token_kind("/usr/local/bin"), None);
    }

    #[test]
    fn dockerfile_linter_flags_antipatterns() {
        let df = "RUN apt-get install -y curl\n\
                  ADD https://example.com/app.tar.gz /tmp/\n\
                  RUN pip install flask\n\
                  RUN chown -R app:app /srv";
        let (issues, has_apt) = lint_dockerfile(Lang::En, df);
        assert!(has_apt);
        assert!(issues.iter().any(|i| i.contains("apt install without")));
        assert!(issues.iter().any(|i| i.contains("ADD with URL/tarball")));
        assert!(issues.iter().any(|i| i.contains("--no-cache-dir")));
        assert!(issues.iter().any(|i| i.contains("recursive chown/chmod")));
        // A clean instruction sequence yields nothing.
        assert!(lint_dockerfile(Lang::En, "CMD [\"/app\"]\nEXPOSE 8080")
            .0
            .is_empty());
        // The base-image rootfs bootstrap must NOT be flagged (not user-controlled).
        assert!(lint_dockerfile(
            Lang::En,
            "ADD alpine-minirootfs-3.23.4-aarch64.tar.gz / # buildkit"
        )
        .0
        .is_empty());
        assert!(lint_dockerfile(Lang::En, "ADD file:abc123 in /")
            .0
            .is_empty());
    }

    #[test]
    fn net_reclaimable_deduplicates_overlapping_bytes() {
        // `__pycache__/x.pyc` matches BOTH the dev-artifact and build-only
        // rules, so each card counts 1000 bytes — but the net roll-up must
        // count those bytes only once.
        let leaf = FileTreeItem {
            name: "x.pyc".into(),
            size: 1000,
            ..Default::default()
        };
        let dir = FileTreeItem {
            name: "__pycache__".into(),
            size: 1000,
            children: vec![leaf],
            ..Default::default()
        };
        let r = DockerAnalyzeResult {
            file_tree_list: vec![vec![dir]],
            ..Default::default()
        };
        let recs = build_recommendations(&r, Lang::En);
        let net = recs
            .iter()
            .find(|x| x.title.starts_with("Net reclaimable"))
            .expect("net card present");
        let sum_cards: u64 = recs
            .iter()
            .filter(|x| {
                (x.category == CATEGORY_SIZE || x.category == CATEGORY_NECESSITY)
                    && x.est_saved_bytes > 0
                    && !x.title.starts_with("Net reclaimable")
            })
            .map(|x| x.est_saved_bytes)
            .sum();
        assert_eq!(net.est_saved_bytes, 1000);
        assert!(
            sum_cards > net.est_saved_bytes,
            "net must de-duplicate overlap"
        );
    }

    #[test]
    fn junk_and_world_readable_helpers() {
        assert!(is_editor_os_junk("src/.DS_Store"));
        assert!(is_editor_os_junk(".idea/workspace.xml"));
        assert!(is_editor_os_junk("a/b/.foo.swp"));
        assert!(!is_editor_os_junk("usr/bin/app"));
        assert!(is_world_readable("-rw-r--r--"));
        assert!(!is_world_readable("-rw-------"));
    }

    #[test]
    fn toolchain_binary_covers_binutils_autotools_and_langs() {
        // Existing.
        assert!(is_toolchain_binary("usr/bin/gcc"));
        assert!(is_toolchain_binary("usr/local/bin/clang"));
        // Binutils.
        assert!(is_toolchain_binary("usr/bin/ar"));
        assert!(is_toolchain_binary("usr/bin/nm"));
        assert!(is_toolchain_binary("usr/bin/strip"));
        assert!(is_toolchain_binary("usr/bin/objdump"));
        assert!(is_toolchain_binary("usr/bin/readelf"));
        // Autotools.
        assert!(is_toolchain_binary("usr/bin/autoconf"));
        assert!(is_toolchain_binary("usr/bin/automake"));
        assert!(is_toolchain_binary("usr/bin/libtool"));
        assert!(is_toolchain_binary("usr/bin/pkg-config"));
        assert!(is_toolchain_binary("usr/bin/m4"));
        assert!(is_toolchain_binary("usr/bin/bison"));
        // Build orchestration.
        assert!(is_toolchain_binary("usr/bin/ninja"));
        assert!(is_toolchain_binary("usr/bin/meson"));
        // Language toolchains.
        assert!(is_toolchain_binary("usr/local/go/bin/go"));
        assert!(is_toolchain_binary("usr/local/go/bin/gofmt"));
        assert!(is_toolchain_binary("usr/bin/javac"));
        assert!(is_toolchain_binary("usr/bin/mvn"));
        assert!(is_toolchain_binary("usr/local/bin/cargo"));
        assert!(is_toolchain_binary("usr/local/bin/rustc"));
        assert!(is_toolchain_binary("usr/bin/python3-config"));
        // Runtime tools must NOT be flagged (these legitimately ship in many
        // runtime images).
        assert!(!is_toolchain_binary("usr/bin/python3"));
        assert!(!is_toolchain_binary("usr/bin/node"));
        assert!(!is_toolchain_binary("usr/bin/curl"));
        assert!(!is_toolchain_binary("usr/bin/git"));
        // Outside known bin roots — never flag.
        assert!(!is_toolchain_binary("opt/myapp/gcc"));
        assert!(!is_toolchain_binary("home/dev/local/bin/gcc"));
    }

    #[test]
    fn root_user_formats_and_world_readable_secrets_are_detected() {
        for user in ["", "0", "0:0", "root:root", "0:*", "root:*"] {
            let result = DockerAnalyzeResult {
                user: user.to_string(),
                ..Default::default()
            };
            let recs = build_recommendations(&result, Lang::En);
            assert!(
                recs.iter().any(|r| r.id == "runasroot"),
                "expected runasroot for USER={user:?}"
            );
        }

        let non_root = DockerAnalyzeResult {
            user: "1000:1000".to_string(),
            file_tree_list: vec![vec![FileTreeItem {
                name: "app".into(),
                children: vec![FileTreeItem {
                    name: ".env".into(),
                    mode: "-rw-r--r--".into(),
                    size: 64,
                    ..Default::default()
                }],
                ..Default::default()
            }]],
            sensitive_files: vec![SensitiveFileInfo {
                path: "app/.env".into(),
                reason: "dotenv".into(),
                layer_index: 0,
                size: 64,
            }],
            ..Default::default()
        };
        let recs = build_recommendations(&non_root, Lang::En);
        assert!(!recs.iter().any(|r| r.id == "runasroot"));
        assert!(recs.iter().any(|r| r.id == "worldread"));
    }
}
