//! URL validation, domain extraction, and relative URL resolution for bookmarks.

use super::BookmarkError;

/// Maximum accepted URL length (prevents pathological inputs in UI and storage).
pub const MAX_URL_LEN: usize = 4096;

/// Validate and normalize a bookmark URL.
///
/// Only `http://` and `https://` URLs with a non-empty, syntactically valid host
/// are accepted. Dangerous schemes (`javascript:`, `file:`, `data:`, etc.),
/// whitespace inside the URL, and control characters are rejected.
pub fn validate_url(raw: &str) -> Result<String, BookmarkError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BookmarkError::InvalidUrl("URL cannot be empty".into()));
    }
    if trimmed.len() > MAX_URL_LEN {
        return Err(BookmarkError::InvalidUrl("URL is too long".into()));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(BookmarkError::InvalidUrl(
            "URL cannot contain spaces or control characters".into(),
        ));
    }

    let Some(scheme_end) = trimmed.find("://") else {
        return Err(BookmarkError::InvalidUrl(
            "URL must start with http:// or https://".into(),
        ));
    };
    let scheme = trimmed[..scheme_end].to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(BookmarkError::InvalidUrl(format!(
            "unsupported URL scheme: {scheme}"
        )));
    }

    let rest = &trimmed[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(BookmarkError::InvalidUrl("URL is missing a host".into()));
    }

    // Strip optional userinfo (`user:pass@host`) when validating host/port.
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return Err(BookmarkError::InvalidUrl("URL is missing a host".into()));
    }

    let (host, port) = split_host_port(host_port)?;
    validate_host(host)?;
    if let Some(port_str) = port
        && (port_str.is_empty() || port_str.parse::<u16>().is_err())
    {
        return Err(BookmarkError::InvalidUrl(format!(
            "invalid port: {port_str}"
        )));
    }

    Ok(format!("{scheme}://{rest}"))
}

fn split_host_port(host_port: &str) -> Result<(&str, Option<&str>), BookmarkError> {
    if let Some(rest) = host_port.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(BookmarkError::InvalidUrl(
                "unterminated IPv6 host literal".into(),
            ));
        };
        let host = &host_port[..=end + 1];
        let after = &rest[end + 1..];
        if after.is_empty() {
            Ok((host, None))
        } else if let Some(port) = after.strip_prefix(':') {
            Ok((host, Some(port)))
        } else {
            Err(BookmarkError::InvalidUrl(
                "unexpected characters after IPv6 host".into(),
            ))
        }
    } else if let Some((host, port)) = host_port.rsplit_once(':') {
        Ok((host, Some(port)))
    } else {
        Ok((host_port, None))
    }
}

fn validate_host(host: &str) -> Result<(), BookmarkError> {
    if host.is_empty() {
        return Err(BookmarkError::InvalidUrl("URL is missing a host".into()));
    }
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        if inner.is_empty()
            || !inner
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        {
            return Err(BookmarkError::InvalidUrl("invalid IPv6 host".into()));
        }
        return Ok(());
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return Err(BookmarkError::InvalidUrl("invalid host name".into()));
    }
    for label in host.split('.') {
        if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
            return Err(BookmarkError::InvalidUrl("invalid host label".into()));
        }
        if !label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || !c.is_ascii())
        {
            return Err(BookmarkError::InvalidUrl(
                "host contains invalid characters".into(),
            ));
        }
    }
    Ok(())
}

/// Extract a clean, human-readable domain from a URL (lowercase, without `www.` or port).
pub fn extract_domain(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .find("://")
        .map_or(trimmed, |idx| &trimmed[idx + 3..]);
    let authority_end = without_scheme
        .find(['/', '?', '#'])
        .unwrap_or(without_scheme.len());
    let authority = &without_scheme[..authority_end];
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    let host = if host_port.starts_with('[') {
        host_port
            .find(']')
            .map_or(host_port, |end| &host_port[..=end])
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    let lower = host.to_ascii_lowercase();
    lower.strip_prefix("www.").unwrap_or(&lower).to_owned()
}

/// Resolve an `href` or `src` attribute against `base_url`, returning a validated
/// `http://` or `https://` URL when possible.
pub fn resolve_relative_url(base_url: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return validate_url(href).ok();
    }
    if lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || lower.starts_with("mailto:")
        || lower.starts_with("file:")
    {
        return None;
    }

    let scheme_end = base_url.find("://")?;
    let scheme = &base_url[..scheme_end];
    let after_scheme = &base_url[scheme_end + 3..];
    let path_start = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let origin = format!("{scheme}://{}", &after_scheme[..path_start]);

    if let Some(protocol_rel) = href.strip_prefix("//") {
        return validate_url(&format!("{scheme}://{protocol_rel}")).ok();
    }
    if href.starts_with('/') {
        return validate_url(&format!("{origin}{href}")).ok();
    }

    let base_path = &after_scheme[path_start..];
    let base_path_only = base_path
        .find(['?', '#'])
        .map_or(base_path, |idx| &base_path[..idx]);
    let base_dir = match base_path_only.rfind('/') {
        Some(idx) => &base_path_only[..=idx],
        None => "/",
    };
    validate_url(&format!("{origin}{base_dir}{href}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_urls_pass_and_normalize_scheme() {
        assert_eq!(
            validate_url("  HTTPS://Example.COM/path?q=1#top  ").unwrap(),
            "https://Example.COM/path?q=1#top"
        );
        assert_eq!(
            validate_url("http://localhost:8080/docs").unwrap(),
            "http://localhost:8080/docs"
        );
        assert_eq!(
            validate_url("https://[::1]:8443/app").unwrap(),
            "https://[::1]:8443/app"
        );
    }

    #[test]
    fn invalid_and_dangerous_urls_are_rejected() {
        for bad in [
            "",
            "   ",
            "example.com",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://example.com/file",
            "data:text/html,hi",
            "https://",
            "https://example.com/with space",
            "https://.example.com",
            "https://example..com",
            "https://-bad.com",
            "https://example.com:99999/test",
            "https://[::1/bad",
        ] {
            assert!(validate_url(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn extract_domain_strips_scheme_www_port_and_path() {
        assert_eq!(
            extract_domain("https://www.Rust-Lang.org:443/learn"),
            "rust-lang.org"
        );
        assert_eq!(extract_domain("http://docs.rs/serde"), "docs.rs");
        assert_eq!(extract_domain("https://[::1]:8080/test"), "[::1]");
    }

    #[test]
    fn resolve_relative_urls() {
        let base = "https://example.com/blog/post.html?ref=1";
        assert_eq!(
            resolve_relative_url(base, "/img/og.png").as_deref(),
            Some("https://example.com/img/og.png")
        );
        assert_eq!(
            resolve_relative_url(base, "cover.jpg").as_deref(),
            Some("https://example.com/blog/cover.jpg")
        );
        assert_eq!(
            resolve_relative_url(base, "//cdn.example.com/a.png").as_deref(),
            Some("https://cdn.example.com/a.png")
        );
        assert_eq!(
            resolve_relative_url(base, "https://other.org/pic.webp").as_deref(),
            Some("https://other.org/pic.webp")
        );
        assert_eq!(resolve_relative_url(base, "javascript:void(0)"), None);
        assert_eq!(
            resolve_relative_url(base, "data:image/png;base64,AAA"),
            None
        );
    }
}
