//! Outbound SSRF protection and provider base URL normalization.
//! Pure standard-library implementation compatible with rustc 1.63.0.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

/// Default base URL for built-in providers.
pub fn default_provider_base_url(provider: &str) -> Option<&'static str> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "deepseek" => Some("https://api.deepseek.com/v1"),
        "dashscope" => Some("https://dashscope.aliyuncs.com/compatible-mode/v1"),
        "openai" => Some("https://api.openai.com/v1"),
        "ollama" => Some("http://127.0.0.1:11434/v1"),
        _ => None,
    }
}

/// Normalize a provider's base URL:
/// - Applies default URLs for `deepseek` / `dashscope` / `openai` / `ollama` when `base_url` is absent or blank.
/// - Prepends `https://` when a bare host is provided without a scheme.
/// - Normalizes DashScope bare host or `/api/v1` suffix to `/compatible-mode/v1`.
/// - Strips trailing slashes and rejects malformed URLs (userinfo `@`, empty host, unsupported scheme).
pub fn normalize_provider_base_url(
    provider: &str,
    base_url: Option<&str>,
) -> Result<String, String> {
    let prov = provider.trim().to_ascii_lowercase();
    let is_known = matches!(
        prov.as_str(),
        "deepseek" | "dashscope" | "openai" | "ollama" | "custom"
    );
    if !is_known {
        return Err(format!("INVALID_PLATFORM: unsupported provider '{}'", prov));
    }

    let raw = match base_url.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(v) => v.to_string(),
        None => match default_provider_base_url(&prov) {
            Some(def) => return Ok(def.to_string()),
            None => {
                return Err(
                    "INVALID_BASE_URL: custom provider requires a non-empty base_url".to_string(),
                )
            }
        },
    };

    let with_scheme = if raw.contains("://") {
        raw
    } else if prov == "ollama" {
        format!("http://{}", raw)
    } else {
        format!("https://{}", raw)
    };

    let parsed = parse_http_url(&with_scheme)?;
    let mut normalized = format!(
        "{}://{}{}",
        parsed.scheme,
        parsed.authority,
        parsed.path.trim_end_matches('/')
    );

    if prov == "dashscope" {
        let lower = normalized.to_ascii_lowercase();
        if lower == "https://dashscope.aliyuncs.com"
            || lower == "https://dashscope.aliyuncs.com/api/v1"
        {
            normalized = "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string();
        }
    }

    Ok(normalized)
}

/// Validate an outbound HTTP(S) URL against SSRF targets:
/// - Only allows `http://` and `https://`.
/// - Rejects userinfo (`@`), empty host, control characters, and `.local`/`.internal` suffixes.
/// - Resolves host via `std::net::ToSocketAddrs` and blocks loopback, private, link-local / cloud
///   metadata, unspecified, CGNAT, multicast, broadcast, and IPv4-mapped private IPv6 addresses.
/// - Only when `allow_local_ollama == true` are `127.0.0.1` / `localhost` / `::1` permitted.
pub fn validate_outbound_url(url: &str, allow_local_ollama: bool) -> Result<String, String> {
    let parsed = parse_http_url(url)?;
    let host_lc = parsed.host.to_ascii_lowercase();

    if host_lc.ends_with(".local") || host_lc.ends_with(".internal") {
        return Err(format!(
            "INVALID_BASE_URL: internal hostname '{}' is forbidden",
            parsed.host
        ));
    }

    // Fast path for literal IP addresses (avoids unnecessary DNS lookup and handles IPv6 cleanly).
    if let Ok(ip) = parsed.host.parse::<IpAddr>() {
        validate_ip_address(ip, allow_local_ollama)?;
        return Ok(parsed.normalized_url());
    }

    // Special-case `localhost` before DNS lookup so behavior is deterministic regardless of /etc/hosts.
    if host_lc == "localhost" {
        if allow_local_ollama {
            return Ok(parsed.normalized_url());
        }
        return Err("INVALID_BASE_URL: loopback host 'localhost' is forbidden".to_string());
    }

    let lookup_target = (parsed.host.as_str(), parsed.port);
    let addrs = lookup_target.to_socket_addrs().map_err(|e| {
        format!(
            "INVALID_BASE_URL: failed to resolve host '{}': {}",
            parsed.host, e
        )
    })?;

    let mut resolved_any = false;
    for sock_addr in addrs {
        resolved_any = true;
        validate_ip_address(sock_addr.ip(), allow_local_ollama)?;
    }

    if !resolved_any {
        return Err(format!(
            "INVALID_BASE_URL: host '{}' resolved to no addresses",
            parsed.host
        ));
    }

    Ok(parsed.normalized_url())
}

/// Check whether an IP address is safe for outbound requests.
pub fn validate_ip_address(ip: IpAddr, allow_local_ollama: bool) -> Result<(), String> {
    if is_blocked_ip(ip, allow_local_ollama) {
        Err(format!(
            "INVALID_BASE_URL: destination IP '{}' is blocked by SSRF policy",
            ip
        ))
    } else {
        Ok(())
    }
}

/// Returns `true` if `ip` must be blocked by SSRF policy.
pub fn is_blocked_ip(ip: IpAddr, allow_local_ollama: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4, allow_local_ollama),
        IpAddr::V6(v6) => is_blocked_ipv6(v6, allow_local_ollama),
    }
}

fn is_blocked_ipv4(v4: Ipv4Addr, allow_local_ollama: bool) -> bool {
    let o = v4.octets();

    // Loopback: 127.0.0.0/8 (only 127.0.0.1 allowed when allow_local_ollama == true)
    if v4.is_loopback() {
        return !(allow_local_ollama && v4 == Ipv4Addr::new(127, 0, 0, 1));
    }

    // Unspecified / "this network": 0.0.0.0/8
    if o[0] == 0 {
        return true;
    }

    // Private networks: 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
    if o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
    {
        return true;
    }

    // Link-local & cloud metadata: 169.254.0.0/16
    if v4.is_link_local() {
        return true;
    }

    // Carrier-grade NAT (RFC 6598): 100.64.0.0/10
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return true;
    }

    // Broadcast, multicast, documentation, reserved (240.0.0.0/4)
    if v4.is_broadcast() || v4.is_multicast() || v4.is_documentation() || o[0] >= 240 {
        return true;
    }

    false
}

fn is_blocked_ipv6(v6: Ipv6Addr, allow_local_ollama: bool) -> bool {
    // Loopback: ::1
    if v6.is_loopback() {
        return !allow_local_ollama;
    }

    // Unspecified: ::
    if v6.is_unspecified() {
        return true;
    }

    // IPv4-mapped (::ffff:a.b.c.d) or IPv4-compatible IPv6 addresses
    if let Some(v4) = v6.to_ipv4() {
        return is_blocked_ipv4(v4, allow_local_ollama);
    }

    let segs = v6.segments();

    // Unique local address (ULA): fc00::/7
    if (segs[0] & 0xfe00) == 0xfc00 {
        return true;
    }

    // Link-local: fe80::/10
    if (segs[0] & 0xffc0) == 0xfe80 {
        return true;
    }

    // Multicast: ff00::/8
    if v6.is_multicast() {
        return true;
    }

    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedHttpUrl {
    scheme: String,
    authority: String,
    host: String,
    port: u16,
    path: String,
}

impl ParsedHttpUrl {
    fn normalized_url(&self) -> String {
        format!("{}://{}{}", self.scheme, self.authority, self.path)
    }
}

fn parse_http_url(raw: &str) -> Result<ParsedHttpUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("INVALID_BASE_URL: URL cannot be empty".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("INVALID_BASE_URL: URL contains whitespace or control characters".to_string());
    }

    let (scheme_raw, rest) = trimmed
        .split_once("://")
        .ok_or_else(|| "INVALID_BASE_URL: URL must start with http:// or https://".to_string())?;
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!(
            "INVALID_BASE_URL: unsupported scheme '{}', only http and https are allowed",
            scheme
        ));
    }

    let default_port: u16 = if scheme == "https" { 443 } else { 80 };

    // Split authority from path/query/fragment.
    let auth_end = rest
        .find(|c| c == '/' || c == '?' || c == '#')
        .unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let path = &rest[auth_end..];

    if authority.is_empty() {
        return Err("INVALID_BASE_URL: URL host is empty".to_string());
    }
    if authority.contains('@') {
        return Err("INVALID_BASE_URL: userinfo ('@') is not allowed in URL".to_string());
    }

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (ipv6_host, rem) = after_bracket
            .split_once(']')
            .ok_or_else(|| "INVALID_BASE_URL: unterminated IPv6 literal".to_string())?;
        if ipv6_host.is_empty() {
            return Err("INVALID_BASE_URL: empty IPv6 host".to_string());
        }
        let port = if rem.is_empty() {
            default_port
        } else if let Some(p_str) = rem.strip_prefix(':') {
            parse_port(p_str)?
        } else {
            return Err("INVALID_BASE_URL: invalid characters after IPv6 literal".to_string());
        };
        (ipv6_host.to_string(), port)
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let port = parse_port(p_str)?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err("INVALID_BASE_URL: URL host is empty".to_string());
    }

    Ok(ParsedHttpUrl {
        scheme,
        authority: authority.to_string(),
        host,
        port,
        path: path.to_string(),
    })
}

fn parse_port(s: &str) -> Result<u16, String> {
    if s.is_empty() {
        return Err("INVALID_BASE_URL: port cannot be empty".to_string());
    }
    let p = s
        .parse::<u16>()
        .map_err(|_| format!("INVALID_BASE_URL: invalid port '{}'", s))?;
    if p == 0 {
        return Err("INVALID_BASE_URL: port 0 is forbidden".to_string());
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_private_and_unspecified_addresses() {
        let blocked = [
            "http://10.0.0.1/v1",
            "https://10.255.255.254:8080/v1",
            "http://172.16.0.1/v1",
            "http://172.31.255.254/v1",
            "http://192.168.1.100:11434/v1",
            "http://0.0.0.0:8000/v1",
            "http://[::]/v1",
            "http://[fc00::1]/v1",
            "http://[fd12:3456::1]/v1",
            "http://[::ffff:10.0.0.1]/v1",
            "http://[::ffff:192.168.1.1]/v1",
        ];
        for url in blocked {
            assert!(
                validate_outbound_url(url, false).is_err(),
                "expected SSRF block for {}",
                url
            );
            // Even when local Ollama is allowed, non-loopback private networks stay blocked.
            assert!(
                validate_outbound_url(url, true).is_err(),
                "expected SSRF block (even with allow_local_ollama) for {}",
                url
            );
        }
    }

    #[test]
    fn rejects_link_local_and_cloud_metadata() {
        let metadata_urls = [
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.0.1/v1",
            "http://[fe80::1]/v1",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://printer.local/v1",
        ];
        for url in metadata_urls {
            assert!(
                validate_outbound_url(url, false).is_err(),
                "expected metadata/link-local block for {}",
                url
            );
            assert!(
                validate_outbound_url(url, true).is_err(),
                "expected metadata/link-local block with allow_local_ollama for {}",
                url
            );
        }
    }

    #[test]
    fn rejects_invalid_schemes_userinfo_and_empty_host() {
        let bad = [
            "",
            "   ",
            "ftp://8.8.8.8/v1",
            "file:///etc/passwd",
            "gopher://127.0.0.1:6379/_INFO",
            "https://user:pass@8.8.8.8/v1",
            "https://@8.8.8.8/v1",
            "https:///v1",
            "https://:443/v1",
            "https://8.8.8.8:0/v1",
            "https://8.8.8.8/v1\r\nX-Injected: 1",
        ];
        for url in bad {
            assert!(
                validate_outbound_url(url, false).is_err(),
                "expected invalid URL rejection for {:?}",
                url
            );
        }
    }

    #[test]
    fn allows_local_ollama_only_when_explicitly_enabled() {
        let local_urls = [
            "http://127.0.0.1:11434/v1",
            "http://localhost:11434/v1",
            "http://[::1]:11434/v1",
        ];
        for url in local_urls {
            assert!(
                validate_outbound_url(url, false).is_err(),
                "expected loopback blocked by default for {}",
                url
            );
            assert!(
                validate_outbound_url(url, true).is_ok(),
                "expected local ollama allowed for {}",
                url
            );
        }
        // Non-127.0.0.1 loopback (e.g. 127.0.0.2) remains blocked even with allow_local_ollama.
        assert!(validate_outbound_url("http://127.0.0.2:11434/v1", true).is_err());
    }

    #[test]
    fn allows_valid_public_endpoints() {
        assert_eq!(
            validate_outbound_url("https://8.8.8.8/v1", false).unwrap(),
            "https://8.8.8.8/v1"
        );
        assert_eq!(
            validate_outbound_url("HTTPS://1.1.1.1:443/v1", false).unwrap(),
            "https://1.1.1.1:443/v1"
        );
        assert_eq!(
            validate_outbound_url("https://[2606:4700:4700::1111]/v1", false).unwrap(),
            "https://[2606:4700:4700::1111]/v1"
        );
    }

    #[test]
    fn normalizes_provider_base_urls() {
        assert_eq!(
            normalize_provider_base_url("deepseek", None).unwrap(),
            "https://api.deepseek.com/v1"
        );
        assert_eq!(
            normalize_provider_base_url("dashscope", Some("")).unwrap(),
            "https://dashscope.aliyuncs.com/compatible-mode/v1"
        );
        assert_eq!(
            normalize_provider_base_url("dashscope", Some("https://dashscope.aliyuncs.com/api/v1/"))
                .unwrap(),
            "https://dashscope.aliyuncs.com/compatible-mode/v1"
        );
        assert_eq!(
            normalize_provider_base_url("openai", None).unwrap(),
            "https://api.openai.com/v1"
        );
        assert_eq!(
            normalize_provider_base_url("ollama", None).unwrap(),
            "http://127.0.0.1:11434/v1"
        );
        assert_eq!(
            normalize_provider_base_url("custom", Some("https://my.gateway.example/v1///"))
                .unwrap(),
            "https://my.gateway.example/v1"
        );
        assert_eq!(
            normalize_provider_base_url("custom", Some("my.gateway.example/v1/")).unwrap(),
            "https://my.gateway.example/v1"
        );
        assert!(normalize_provider_base_url("custom", None).is_err());
        assert!(normalize_provider_base_url("unknown_vendor", None).is_err());
    }
}
