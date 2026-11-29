//! Pure URL query parsing, routing target formatting, and browser API base resolution.

use diving_model::BaseLayerMode;

/// Initial or navigated application route parsed from page URL query parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTarget {
    Landing,
    Inspect {
        image: String,
        arch: Option<String>,
    },
    Diff {
        base: String,
        target: String,
        arch: Option<String>,
        base_layer_mode: BaseLayerMode,
    },
}

/// Validates an architecture query parameter (`[a-z0-9_]+(/[a-z0-9]+)?`).
pub fn is_valid_arch_param(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    let Some((os_arch, variant)) = raw.split_once('/') else {
        return raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    };
    !os_arch.is_empty()
        && !variant.is_empty()
        && os_arch
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && variant
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Parses `baseMode` query values identically to `diving-web`'s `parse_diff_options`.
pub fn parse_base_layer_mode_param(raw: &str) -> BaseLayerMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "false" | "0" => BaseLayerMode::Off,
        "force" | "forceauto" | "force-auto" | "true" | "1" => BaseLayerMode::ForceAuto,
        other => other
            .strip_prefix("skip:")
            .and_then(|n| n.trim().parse::<usize>().ok())
            .map_or(BaseLayerMode::Auto, BaseLayerMode::Skip),
    }
}

/// Serializes [`BaseLayerMode`] back to its URL query parameter representation.
pub fn format_base_layer_mode_param(mode: BaseLayerMode) -> String {
    match mode {
        BaseLayerMode::Auto => "auto".to_owned(),
        BaseLayerMode::ForceAuto => "force".to_owned(),
        BaseLayerMode::Off => "off".to_owned(),
        BaseLayerMode::Skip(n) => format!("skip:{n}"),
    }
}

/// Percent-encodes a query key or value using RFC 3986 unreserved characters.
pub fn encode_query_component(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// Decodes a `application/x-www-form-urlencoded` or percent-encoded query component.
pub fn decode_query_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                decoded.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    decoded.push((hi << 4) | lo);
                    i += 3;
                } else {
                    decoded.push(b'%');
                    i += 1;
                }
            }
            byte => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parses a page URL or relative query URL into a [`LaunchTarget`].
pub fn parse_launch_target(url: &str) -> LaunchTarget {
    let before_fragment = url.split('#').next().unwrap_or("");
    let Some((_, query)) = before_fragment.split_once('?') else {
        return LaunchTarget::Landing;
    };

    let mut image = String::new();
    let mut base = String::new();
    let mut target = String::new();
    let mut arch: Option<String> = None;
    let mut base_layer_mode = BaseLayerMode::Auto;

    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_query_component(raw_k);
        let value = decode_query_component(raw_v);
        match key.as_str() {
            "image" => image = value.trim().to_owned(),
            "base" => base = value.trim().to_owned(),
            "target" => target = value.trim().to_owned(),
            "arch" => {
                let candidate = value.trim().to_ascii_lowercase();
                if is_valid_arch_param(&candidate) {
                    arch = Some(candidate);
                }
            }
            "baseMode" => {
                base_layer_mode = parse_base_layer_mode_param(&value);
            }
            _ => {}
        }
    }

    if !base.is_empty() && !target.is_empty() {
        return LaunchTarget::Diff {
            base,
            target,
            arch,
            base_layer_mode,
        };
    }
    if !image.is_empty() {
        return LaunchTarget::Inspect { image, arch };
    }
    LaunchTarget::Landing
}

/// Formats a [`LaunchTarget`] into a relative URL (`./` or `./?...`) for browser history sync.
pub fn format_launch_url(target: &LaunchTarget) -> String {
    let mut pairs: Vec<String> = Vec::new();
    match target {
        LaunchTarget::Landing => return "./".to_owned(),
        LaunchTarget::Inspect { image, arch } => {
            pairs.push(format!("image={}", encode_query_component(image)));
            if let Some(arch) = arch.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
                pairs.push(format!("arch={}", encode_query_component(arch)));
            }
        }
        LaunchTarget::Diff {
            base,
            target,
            arch,
            base_layer_mode,
        } => {
            pairs.push(format!("base={}", encode_query_component(base)));
            pairs.push(format!("target={}", encode_query_component(target)));
            if let Some(arch) = arch.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
                pairs.push(format!("arch={}", encode_query_component(arch)));
            }
            if *base_layer_mode != BaseLayerMode::Auto {
                let encoded =
                    encode_query_component(&format_base_layer_mode_param(*base_layer_mode));
                pairs.push(format!("baseMode={encoded}"));
            }
        }
    }
    format!("./?{}", pairs.join("&"))
}

fn parse_http_page_dir(page_url: &str) -> Option<(&str, &str, &str)> {
    let trimmed = page_url.trim();
    let without_fragment = trimmed.split('#').next().unwrap_or("");
    let without_query = without_fragment.split('?').next().unwrap_or("");

    let (scheme, rest) =
        if without_query.len() >= 8 && without_query[..8].eq_ignore_ascii_case("https://") {
            ("https", &without_query[8..])
        } else if without_query.len() >= 7 && without_query[..7].eq_ignore_ascii_case("http://") {
            ("http", &without_query[7..])
        } else {
            return None;
        };

    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return None;
    }

    let last_slash = path_part.rfind('/').unwrap_or(0);
    let dir = &path_part[..=last_slash];
    Some((scheme, authority, dir))
}

/// Resolves the `./api/` base URL from an HTTP/HTTPS page URL (`None` for non-HTTP or empty URLs).
pub fn resolve_api_base(page_url: &str) -> Option<String> {
    let (scheme, authority, dir) = parse_http_page_dir(page_url)?;
    Some(format!("{scheme}://{authority}{dir}api/"))
}

/// Resolves `(mcp_endpoint_url, host_authority)` from an HTTP/HTTPS page URL (`./mcp`).
pub fn resolve_mcp_endpoint(page_url: &str) -> Option<(String, String)> {
    let (scheme, authority, dir) = parse_http_page_dir(page_url)?;
    Some((
        format!("{scheme}://{authority}{dir}mcp"),
        authority.to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_arch_parameters() {
        assert!(is_valid_arch_param("amd64"));
        assert!(is_valid_arch_param("arm64"));
        assert!(is_valid_arch_param("arm/v7"));
        assert!(is_valid_arch_param("ppc64le"));
        assert!(is_valid_arch_param("386"));
        assert!(is_valid_arch_param("s390x"));
        assert!(is_valid_arch_param("riscv64"));

        assert!(!is_valid_arch_param(""));
        assert!(!is_valid_arch_param("AMD64"));
        assert!(!is_valid_arch_param("/arm64"));
        assert!(!is_valid_arch_param("arm/"));
        assert!(!is_valid_arch_param("arm/v7/extra"));
        assert!(!is_valid_arch_param("arm/v_7"));
        assert!(!is_valid_arch_param("bad arch"));
    }

    #[test]
    fn encodes_and_decodes_query_components() {
        let raw = "ghcr.io/org/app:v1.2.3+build 1&foo=bar/中文";
        let encoded = encode_query_component(raw);
        assert_eq!(
            encoded,
            "ghcr.io%2Forg%2Fapp%3Av1.2.3%2Bbuild%201%26foo%3Dbar%2F%E4%B8%AD%E6%96%87"
        );
        assert_eq!(decode_query_component(&encoded), raw);
        assert_eq!(decode_query_component("a+b%2B%ZZ"), "a b+%ZZ");
    }

    #[test]
    fn parses_base_layer_mode_variants() {
        assert_eq!(parse_base_layer_mode_param("auto"), BaseLayerMode::Auto);
        assert_eq!(parse_base_layer_mode_param("off"), BaseLayerMode::Off);
        assert_eq!(parse_base_layer_mode_param("0"), BaseLayerMode::Off);
        assert_eq!(parse_base_layer_mode_param("FALSE"), BaseLayerMode::Off);
        assert_eq!(
            parse_base_layer_mode_param("force"),
            BaseLayerMode::ForceAuto
        );
        assert_eq!(
            parse_base_layer_mode_param("force-auto"),
            BaseLayerMode::ForceAuto
        );
        assert_eq!(parse_base_layer_mode_param("1"), BaseLayerMode::ForceAuto);
        assert_eq!(
            parse_base_layer_mode_param("skip:3"),
            BaseLayerMode::Skip(3)
        );
        assert_eq!(
            parse_base_layer_mode_param("skip:invalid"),
            BaseLayerMode::Auto
        );
    }

    #[test]
    fn parses_and_formats_launch_targets() {
        assert_eq!(
            parse_launch_target("https://diving.example.com/"),
            LaunchTarget::Landing
        );
        assert_eq!(
            parse_launch_target("./?image=redis%3Aalpine&arch=ARM%2FV7#top"),
            LaunchTarget::Inspect {
                image: "redis:alpine".to_owned(),
                arch: Some("arm/v7".to_owned()),
            }
        );
        assert_eq!(
            parse_launch_target("./?image=nginx:alpine&arch=bad/arch/v1"),
            LaunchTarget::Inspect {
                image: "nginx:alpine".to_owned(),
                arch: None,
            }
        );
        assert_eq!(
            parse_launch_target(
                "https://diving.example.com/?base=alpine%3A3.19&target=alpine%3A3.20&arch=arm64&baseMode=skip%3A2"
            ),
            LaunchTarget::Diff {
                base: "alpine:3.19".to_owned(),
                target: "alpine:3.20".to_owned(),
                arch: Some("arm64".to_owned()),
                base_layer_mode: BaseLayerMode::Skip(2),
            }
        );

        assert_eq!(format_launch_url(&LaunchTarget::Landing), "./");
        assert_eq!(
            format_launch_url(&LaunchTarget::Inspect {
                image: "redis:alpine".to_owned(),
                arch: Some("arm64".to_owned()),
            }),
            "./?image=redis%3Aalpine&arch=arm64"
        );
        let diff = LaunchTarget::Diff {
            base: "alpine:3.19".to_owned(),
            target: "alpine:3.20".to_owned(),
            arch: None,
            base_layer_mode: BaseLayerMode::Off,
        };
        let encoded_diff = format_launch_url(&diff);
        assert_eq!(
            encoded_diff,
            "./?base=alpine%3A3.19&target=alpine%3A3.20&baseMode=off"
        );
        assert_eq!(parse_launch_target(&encoded_diff), diff);
    }

    #[test]
    fn resolves_api_base_across_root_and_subpath_urls() {
        assert_eq!(
            resolve_api_base("https://diving.example.com/?image=redis:alpine").as_deref(),
            Some("https://diving.example.com/api/")
        );
        assert_eq!(
            resolve_api_base("https://diving.example.com").as_deref(),
            Some("https://diving.example.com/api/")
        );
        assert_eq!(
            resolve_api_base("https://diving.example.com/tools/diving/?image=nginx").as_deref(),
            Some("https://diving.example.com/tools/diving/api/")
        );
        assert_eq!(
            resolve_api_base("https://diving.example.com/tools/diving/index.html#sec").as_deref(),
            Some("https://diving.example.com/tools/diving/api/")
        );
        assert_eq!(
            resolve_api_base("HTTP://localhost:7001/reports").as_deref(),
            Some("http://localhost:7001/api/")
        );
        assert_eq!(resolve_api_base(""), None);
        assert_eq!(resolve_api_base("./?image=redis:alpine"), None);
        assert_eq!(resolve_api_base("file:///tmp/index.html"), None);
        assert_eq!(resolve_api_base("https:///missing-host"), None);
    }

    #[test]
    fn resolves_mcp_endpoint_across_root_and_subpath_urls() {
        assert_eq!(
            resolve_mcp_endpoint("https://diving.example.com/?image=redis:alpine"),
            Some((
                "https://diving.example.com/mcp".to_owned(),
                "diving.example.com".to_owned()
            ))
        );
        assert_eq!(
            resolve_mcp_endpoint("https://diving.example.com/tools/diving/?image=redis"),
            Some((
                "https://diving.example.com/tools/diving/mcp".to_owned(),
                "diving.example.com".to_owned()
            ))
        );
        assert_eq!(
            resolve_mcp_endpoint("http://127.0.0.1:7001/"),
            Some((
                "http://127.0.0.1:7001/mcp".to_owned(),
                "127.0.0.1:7001".to_owned()
            ))
        );
        assert_eq!(resolve_mcp_endpoint("file:///tmp/index.html"), None);
        assert_eq!(resolve_mcp_endpoint(""), None);
    }
}
