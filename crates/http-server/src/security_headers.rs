//! Baseline browser security headers for every HTTP response.
//!
//! Closes common scanner findings (HSTS, XCTO, clickjacking, CSP) without
//! requiring cookie changes — Otto1890 Flow auth is Bearer JWT, not cookies.

use axum::{
    extract::Request,
    http::{header, HeaderMap, HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};

/// Tunables applied by [`security_headers_middleware`].
#[derive(Debug, Clone)]
pub struct SecurityHeadersConfig {
    /// When set, emit `Strict-Transport-Security` with this max-age (seconds).
    /// Use `None` / env `BOTFLOW_HSTS_MAX_AGE=0` for plain-HTTP local loops.
    pub hsts_max_age: Option<u64>,
    pub hsts_include_subdomains: bool,
    /// Full CSP header value. Must include `frame-ancestors` (no default-src fallback).
    pub content_security_policy: String,
}

impl Default for SecurityHeadersConfig {
    fn default() -> Self {
        Self {
            // Safe behind TLS-terminating proxies; disable locally via env.
            hsts_max_age: Some(31_536_000),
            hsts_include_subdomains: true,
            content_security_policy: default_csp(),
        }
    }
}

impl SecurityHeadersConfig {
    /// Resolve from process environment (call once at boot).
    ///
    /// - `BOTFLOW_HSTS_MAX_AGE` — seconds; `0` / empty / `off` disables HSTS
    /// - `BOTFLOW_HSTS_INCLUDE_SUBDOMAINS` — `0`/`false` to omit includeSubDomains
    /// - `BOTFLOW_CSP` — override full Content-Security-Policy value
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        match std::env::var("BOTFLOW_HSTS_MAX_AGE") {
            Ok(raw) => {
                let v = raw.trim();
                if v.is_empty()
                    || v == "0"
                    || v.eq_ignore_ascii_case("off")
                    || v.eq_ignore_ascii_case("false")
                {
                    cfg.hsts_max_age = None;
                } else if let Ok(secs) = v.parse::<u64>() {
                    cfg.hsts_max_age = Some(secs);
                }
            }
            Err(_) => {}
        }
        if let Ok(raw) = std::env::var("BOTFLOW_HSTS_INCLUDE_SUBDOMAINS") {
            let v = raw.trim();
            cfg.hsts_include_subdomains =
                !(v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"));
        }
        if let Ok(csp) = std::env::var("BOTFLOW_CSP") {
            let csp = csp.trim();
            if !csp.is_empty() {
                cfg.content_security_policy = csp.to_string();
            }
        }
        cfg
    }
}

/// CSP that covers `/ui`, form HTML (inline CSS), Swagger (unpkg + inline JS),
/// and local Monaco/CodeMirror workers — while locking down framing and plugins.
pub fn default_csp() -> String {
    [
        "default-src 'self'",
        "base-uri 'self'",
        "object-src 'none'",
        "frame-ancestors 'none'",
        "form-action 'self'",
        "img-src 'self' data: blob: https:",
        "font-src 'self' data: https:",
        "style-src 'self' 'unsafe-inline' https://unpkg.com",
        "script-src 'self' 'unsafe-inline' https://unpkg.com",
        "connect-src 'self' https: wss: ws:",
        "frame-src 'self'",
        "worker-src 'self' blob:",
        "manifest-src 'self'",
    ]
    .join("; ")
}

fn insert_if_absent(headers: &mut HeaderMap, name: HeaderName, value: HeaderValue) {
    headers.entry(name).or_insert(value);
}

/// Apply security headers to a response map (testable without a full server).
pub fn apply_security_headers(cfg: &SecurityHeadersConfig, headers: &mut HeaderMap) {
    insert_if_absent(
        headers,
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    insert_if_absent(
        headers,
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("DENY"),
    );
    insert_if_absent(
        headers,
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    insert_if_absent(
        headers,
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(
            "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()",
        ),
    );
    if let Ok(csp) = HeaderValue::from_str(&cfg.content_security_policy) {
        insert_if_absent(headers, header::CONTENT_SECURITY_POLICY, csp);
    }
    if let Some(max_age) = cfg.hsts_max_age {
        let value = if cfg.hsts_include_subdomains {
            format!("max-age={max_age}; includeSubDomains")
        } else {
            format!("max-age={max_age}")
        };
        if let Ok(hv) = HeaderValue::from_str(&value) {
            insert_if_absent(headers, header::STRICT_TRANSPORT_SECURITY, hv);
        }
    }
    // Defense in depth if a proxy/framework injects fingerprint headers.
    headers.remove("x-powered-by");
    headers.remove("server");
}

pub async fn security_headers_middleware(
    axum::extract::State(cfg): axum::extract::State<SecurityHeadersConfig>,
    req: Request,
    next: Next,
) -> Response {
    let mut res = next.run(req).await;
    apply_security_headers(&cfg, res.headers_mut());
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_baseline_headers() {
        let cfg = SecurityHeadersConfig::default();
        let mut headers = HeaderMap::new();
        apply_security_headers(&cfg, &mut headers);

        assert_eq!(
            headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
        assert_eq!(headers.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
        assert!(headers
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'"));
        assert!(headers
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("form-action 'self'"));
        assert_eq!(
            headers.get(header::STRICT_TRANSPORT_SECURITY).unwrap(),
            "max-age=31536000; includeSubDomains"
        );
        assert!(headers.get(header::REFERRER_POLICY).is_some());
        assert!(headers.get("permissions-policy").is_some());
    }

    #[test]
    fn hsts_can_be_disabled() {
        let cfg = SecurityHeadersConfig {
            hsts_max_age: None,
            ..SecurityHeadersConfig::default()
        };
        let mut headers = HeaderMap::new();
        apply_security_headers(&cfg, &mut headers);
        assert!(headers.get(header::STRICT_TRANSPORT_SECURITY).is_none());
    }

    #[test]
    fn does_not_override_existing_values() {
        let cfg = SecurityHeadersConfig::default();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("SAMEORIGIN"),
        );
        apply_security_headers(&cfg, &mut headers);
        assert_eq!(headers.get(header::X_FRAME_OPTIONS).unwrap(), "SAMEORIGIN");
    }

    #[test]
    fn strips_fingerprint_headers() {
        let cfg = SecurityHeadersConfig::default();
        let mut headers = HeaderMap::new();
        headers.insert("x-powered-by", HeaderValue::from_static("Express"));
        headers.insert(header::SERVER, HeaderValue::from_static("secret-stack"));
        apply_security_headers(&cfg, &mut headers);
        assert!(headers.get("x-powered-by").is_none());
        assert!(headers.get(header::SERVER).is_none());
    }
}
