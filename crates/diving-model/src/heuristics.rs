//! Pure path and Dockerfile-line heuristics shared across model/core crates.

/// Package-manager cache smaller than this is not worth a finding: a lone
/// empty `var/cache/apt/archives/lock` would otherwise produce a
/// "0 B of package-manager cache" recommendation and a risk tag.
pub const MIN_PKG_CACHE_BYTES: u64 = 1024 * 1024;

/// Segment-boundary substring match (match at index 0 or immediately after `/`).
#[doc(hidden)]
pub fn has_path_frag(path: &str, frag: &str) -> bool {
    let bytes = path.as_bytes();
    let mut start = 0;
    while let Some(pos) = path[start..].find(frag) {
        let abs = start + pos;
        if abs == 0 || bytes[abs - 1] == b'/' {
            return true;
        }
        start = abs + 1;
    }
    false
}

/// Case-insensitive substring check where `needle_lower` is already lowercased.
/// Zero heap allocations for all ASCII needles and ASCII haystacks.
pub fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle_lower.as_bytes();
        if hb.len() < nb.len() {
            return false;
        }
        let first_lo = nb[0];
        let first_hi = first_lo.to_ascii_uppercase();
        let tail = &nb[1..];
        for i in 0..=hb.len() - nb.len() {
            let b = hb[i];
            if (b == first_lo || b == first_hi)
                && hb[i + 1..i + 1 + tail.len()].eq_ignore_ascii_case(tail)
            {
                return true;
            }
        }
        return false;
    }
    if haystack.is_ascii() {
        return false;
    }
    haystack.to_lowercase().contains(needle_lower)
}

/// Package-manager cache paths that should not ship in production images.
#[doc(hidden)]
pub fn is_pkg_cache(path: &str) -> bool {
    let bytes = path.as_bytes();
    match bytes.first().copied() {
        Some(b'v')
            if path.starts_with("var/cache/apt/")
                || path.starts_with("var/lib/apt/lists/")
                || path.starts_with("var/cache/apk/")
                || path.starts_with("var/cache/yum/")
                || path.starts_with("var/cache/dnf/")
                || path.starts_with("var/cache/pacman/")
                || path.starts_with("var/cache/zypp/") =>
        {
            return true;
        }
        Some(b'u')
            if path.starts_with("usr/local/bundle/cache/")
                || path.starts_with("usr/local/cargo/registry/") =>
        {
            return true;
        }
        Some(b'o') if path.starts_with("opt/conda/pkgs/") => {
            return true;
        }
        _ => {}
    }

    let mut start = 0usize;
    while start < path.len() {
        let rest = &path[start..];
        match rest.as_bytes()[0] {
            b'.' => {
                if let Some(after) = rest.strip_prefix(".cache/") {
                    if after.starts_with("pip/")
                        || after.starts_with("uv/")
                        || after.starts_with("pypoetry/cache/")
                        || after.starts_with("pypoetry/artifacts/")
                        || after.starts_with("yarn/")
                        || after.starts_with("go-build/")
                    {
                        return true;
                    }
                } else if let Some(after) = rest.strip_prefix(".cargo/") {
                    if after.starts_with("registry/") || after.starts_with("git/db/") {
                        return true;
                    }
                } else if rest.starts_with(".npm/_cacache/")
                    || rest.starts_with(".yarn/cache/")
                    || rest.starts_with(".composer/cache/")
                    || rest.starts_with(".gem/cache/")
                {
                    return true;
                }
            }
            b'g' if rest.starts_with("go/pkg/mod/cache/") => return true,
            _ => {}
        }
        let Some(slash) = rest.find('/') else {
            break;
        };
        start += slash + 1;
    }
    false
}

/// Development / build artifacts that are usually dead weight in runtime images.
#[doc(hidden)]
pub fn is_dev_artifact(path: &str) -> bool {
    let mut start = 0usize;
    while start < path.len() {
        let rest = &path[start..];
        match rest.as_bytes()[0] {
            b'.' if rest.starts_with(".git/")
                || rest.starts_with(".gradle/")
                || rest.starts_with(".m2/")
                || rest.starts_with(".pytest_cache/")
                || rest.starts_with(".mypy_cache/")
                || rest.starts_with(".ruff_cache/")
                || rest.starts_with(".tox/")
                || rest.starts_with(".next/cache/")
                || rest.starts_with(".nuxt/cache/")
                || rest.starts_with(".angular/cache/")
                || rest.starts_with(".parcel-cache/")
                || rest.starts_with(".ipynb_checkpoints/")
                || rest.starts_with(".eslintcache") =>
            {
                return true;
            }
            b'n' if rest.starts_with("node_modules/.cache/") => return true,
            b't' if rest.starts_with("target/debug/") => return true,
            b'_' if rest.starts_with("__pycache__/") => return true,
            _ => {}
        }
        let Some(slash) = rest.find('/') else {
            break;
        };
        start += slash + 1;
    }
    false
}

/// Whether a `USER` config value resolves to UID 0 (`""`, `"root"`, `"0"`,
/// `"0:0"`, `"root:root"`, `"0:*"`, `"root:*"`, etc.).
#[doc(hidden)]
pub fn is_root_user(user: &str) -> bool {
    let trimmed = user.trim();
    if trimmed.is_empty() {
        return true;
    }
    let name = trimmed.split(':').next().unwrap_or(trimmed).trim();
    name == "root" || name == "0"
}

/// Normalizes a single OCI history `created_by` command into a Dockerfile line.
///
/// Strips trailing `# buildkit`, unwraps `|<N> ... /bin/{sh,bash,ash} -c`
/// (with or without a leading `RUN `), and preserves `#(nop)` directives.
#[doc(hidden)]
pub fn clean_dockerfile_history_line(raw: &str) -> Option<String> {
    let mut trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(without_bk) = strip_buildkit_comment_suffix(trimmed) {
        trimmed = without_bk;
        if trimmed.is_empty() {
            return None;
        }
    }
    let after_run = strip_ci_prefix(trimmed, "RUN ")
        .map(str::trim_start)
        .unwrap_or(trimmed);
    let unwrapped = if starts_with_buildkit_pipe_prefix(after_run) {
        find_shell_c_segment(after_run).unwrap_or(trimmed)
    } else if has_shell_c_prefix(after_run) {
        after_run
    } else {
        trimmed
    };
    if let Some(body) = strip_shell_c_prefix(unwrapped) {
        if let Some(nop_rest) = strip_nop_directive(body) {
            let clean = nop_rest.trim();
            return (!clean.is_empty()).then(|| clean.to_owned());
        }
        let body = body.trim();
        return (!body.is_empty()).then(|| format!("RUN {body}"));
    }
    Some(trimmed.to_owned())
}

fn strip_ci_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn strip_buildkit_comment_suffix(s: &str) -> Option<&str> {
    let trimmed = s.trim_end();
    let suffix = "# buildkit";
    if trimmed.len() < suffix.len() {
        return None;
    }
    let pos = trimmed.len() - suffix.len();
    if !trimmed.is_char_boundary(pos) || !trimmed[pos..].eq_ignore_ascii_case(suffix) {
        return None;
    }
    if pos == 0 || trimmed[..pos].ends_with(char::is_whitespace) {
        Some(trimmed[..pos].trim_end())
    } else {
        None
    }
}

fn starts_with_buildkit_pipe_prefix(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('|') else {
        return false;
    };
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    digits > 0 && rest[digits..].starts_with(char::is_whitespace)
}

fn strip_shell_c_prefix(s: &str) -> Option<&str> {
    for prefix in ["/bin/sh -c ", "/bin/bash -c ", "/bin/ash -c "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return Some(rest);
        }
    }
    None
}

fn has_shell_c_prefix(s: &str) -> bool {
    strip_shell_c_prefix(s).is_some()
}

fn find_shell_c_segment(s: &str) -> Option<&str> {
    for marker in [" /bin/sh -c ", " /bin/bash -c ", " /bin/ash -c "] {
        if let Some(pos) = s.find(marker) {
            return Some(&s[pos + 1..]);
        }
    }
    None
}

fn strip_nop_directive(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    trimmed.strip_prefix("#(nop)").map(|rest| rest.trim_start())
}

/// Returns `true` when `message` indicates an image is still used by a container or multiple tags
/// and requires `--force` to remove.
pub fn is_image_in_use_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "using its referenced image",
        "image is being used by",
        "(must force)",
        "(must be forced)",
        "referenced in multiple repositories",
        "in use by a container",
        "in use by container",
        "currently in use",
        "known by multiple tags",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkg_cache_covers_os_and_language_ecosystems() {
        assert!(is_pkg_cache("var/cache/apt/archives/foo.deb"));
        assert!(is_pkg_cache("var/lib/apt/lists/foo"));
        assert!(is_pkg_cache("var/cache/apk/index"));
        assert!(is_pkg_cache("var/cache/dnf/x"));
        assert!(is_pkg_cache("var/cache/zypp/packages/foo"));
        assert!(is_pkg_cache("root/.cache/pip/wheels/abc.whl"));
        assert!(is_pkg_cache("home/app/.cache/pip/http/00/aa"));
        assert!(is_pkg_cache("root/.npm/_cacache/index-v5/00/foo"));
        assert!(is_pkg_cache("root/.cache/yarn/v6/npm-foo"));
        assert!(is_pkg_cache("usr/local/share/.cache/yarn/v6/x"));
        assert!(is_pkg_cache("app/.yarn/cache/foo.zip"));
        assert!(is_pkg_cache("root/.cache/go-build/00/aa"));
        assert!(is_pkg_cache("go/pkg/mod/cache/download/sumdb/x"));
        assert!(is_pkg_cache("root/.cargo/registry/cache/index/foo.crate"));
        assert!(is_pkg_cache("usr/local/cargo/registry/cache/foo"));
        assert!(is_pkg_cache("root/.composer/cache/files/x"));
        assert!(is_pkg_cache("usr/local/bundle/cache/foo.gem"));
        assert!(is_pkg_cache("opt/conda/pkgs/numpy-1.26.0/x"));
        assert!(is_pkg_cache("root/.cache/uv/archive-v0/abc/x.py"));
        assert!(is_pkg_cache("root/.cache/pypoetry/cache/repositories/x"));
        assert!(!is_pkg_cache("usr/bin/python3"));
        assert!(!is_pkg_cache("app/main.py"));
        assert!(!is_pkg_cache("usr/lib/x86_64-linux-gnu/libc.so.6"));
        assert!(!is_pkg_cache("app/my.cache/pipx/foo"));
        assert!(!is_pkg_cache(
            "root/.cache/pypoetry/virtualenvs/app-py3.12/x"
        ));
        assert!(!is_pkg_cache("usr/bin/apt"));
    }

    #[test]
    fn dev_artifact_covers_framework_caches() {
        assert!(is_dev_artifact("app/.git/HEAD"));
        assert!(is_dev_artifact("srv/__pycache__/foo.cpython-311.pyc"));
        assert!(is_dev_artifact("usr/src/app/node_modules/.cache/babel/foo"));
        assert!(is_dev_artifact("app/.pytest_cache/v/cache/lastfailed"));
        assert!(is_dev_artifact("app/.mypy_cache/3.11/foo.json"));
        assert!(is_dev_artifact("app/.ruff_cache/0.1.0/foo"));
        assert!(is_dev_artifact("app/.tox/py311/lib/x"));
        assert!(is_dev_artifact("web/.next/cache/webpack/foo.pack"));
        assert!(is_dev_artifact("web/.nuxt/cache/foo"));
        assert!(is_dev_artifact("web/.angular/cache/16.0.0/foo"));
        assert!(is_dev_artifact("web/.parcel-cache/foo"));
        assert!(is_dev_artifact("nb/.ipynb_checkpoints/foo.ipynb"));
        assert!(is_dev_artifact(".eslintcache"));
        assert!(!is_dev_artifact("web/.next/server/pages/index.js"));
        assert!(!is_dev_artifact("usr/lib/foo.so"));
        assert!(!is_dev_artifact("app/not.git/config"));
        assert!(!is_dev_artifact("app/my_target/debug/bin"));
        assert!(is_pkg_cache("root/.cache/pip/wheel.whl"));
        assert!(is_pkg_cache("home/u/go/pkg/mod/cache/download/a"));
        assert!(!is_pkg_cache("home/u/ago/pkg/mod/cache/a"));
        assert!(!is_pkg_cache("home/u/my.cache/pip/a"));
    }

    #[test]
    fn path_frag_matches_only_at_segment_boundaries() {
        assert!(has_path_frag(".cache/pip/x", ".cache/pip/"));
        assert!(has_path_frag("home/app/.cache/pip/x", ".cache/pip/"));
        assert!(!has_path_frag("app/my.cache/pip/x", ".cache/pip/"));
        assert!(has_path_frag("etc/ssl/certs/ca.crt", "etc/ssl/certs/"));
        assert!(has_path_frag(
            "usr/local/etc/ssl/certs/ca.crt",
            "etc/ssl/certs/"
        ));
        assert!(!has_path_frag("fetc/ssl/certs/ca.crt", "etc/ssl/certs/"));
        assert!(!has_path_frag("", "x"));
    }

    #[test]
    fn is_root_user_handles_numeric_and_group_forms() {
        for user in ["", "root", "0", "0:0", "root:root", "0:*", "root:wheel"] {
            assert!(is_root_user(user), "{user:?} should be treated as root");
        }
        for user in ["1000", "1000:0", "nobody", "app:root"] {
            assert!(
                !is_root_user(user),
                "{user:?} should not be treated as root"
            );
        }
    }

    #[test]
    fn clean_dockerfile_history_line_strips_buildkit_run_pipe_and_nop() {
        assert_eq!(
            clean_dockerfile_history_line("RUN |2 A=1 B=2 /bin/sh -c echo hi # buildkit"),
            Some("RUN echo hi".to_string())
        );
        assert_eq!(
            clean_dockerfile_history_line("|1 FLAG=on /bin/bash -c apk add curl # buildkit"),
            Some("RUN apk add curl".to_string())
        );
        assert_eq!(
            clean_dockerfile_history_line("/bin/sh -c #(nop)  ENV APP_ENV=prod"),
            Some("ENV APP_ENV=prod".to_string())
        );
        assert_eq!(
            clean_dockerfile_history_line("/bin/sh -c apt-get update"),
            Some("RUN apt-get update".to_string())
        );
        assert_eq!(
            clean_dockerfile_history_line("ENV TOKEN=foo# buildkit"),
            Some("ENV TOKEN=foo# buildkit".to_string())
        );
        assert_eq!(clean_dockerfile_history_line("   "), None);
    }

    #[test]
    fn detects_in_use_errors() {
        assert!(is_image_in_use_error(
            "Error response from daemon: conflict: unable to remove repository reference \"redis:7\" (must force) - container abc123 is using its referenced image 71da9275c5f3"
        ));
        assert!(is_image_in_use_error(
            "Error: Image used by 1234567890ab: image is being used by a container"
        ));
        assert!(is_image_in_use_error(
            "container image delete mysql:8.4 failed: image is in use by container cyberapi-mysql"
        ));
        assert!(!is_image_in_use_error("No such image: missing:latest"));
    }

    #[test]
    fn contains_ignore_case_handles_ascii_and_unicode() {
        assert!(contains_ignore_case("Usr/Lib/LibZ.so", ""));
        assert!(contains_ignore_case("Usr/Lib/LibZ.so", "libz"));
        assert!(contains_ignore_case("Usr/Lib/LibZ.so", "usr/lib/libz.so"));
        assert!(!contains_ignore_case("usr/bin/sh", "libz"));
        assert!(!contains_ignore_case("a", "ab"));
        assert!(contains_ignore_case("data/Übung.txt", "übung"));
        assert!(!contains_ignore_case("data/plain.txt", "übung"));
    }
}
