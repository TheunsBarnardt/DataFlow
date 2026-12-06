//! MongoDB client construction with OS-trusted CA roots (corporate TLS inspection / private CAs)
//! and an explicit opt-in for self-signed certificates.

use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use mongodb::{
    options::{ClientOptions, Tls, TlsOptions},
    Client,
};
use std::{path::PathBuf, sync::OnceLock};

/// Write the OS trust store to a PEM file once so clients (Mongo driver, Node-based CLIs via
/// `NODE_EXTRA_CA_CERTS`) trust the same roots as the browser, including corporate TLS inspection CAs.
pub fn native_ca_bundle() -> Option<&'static PathBuf> {
    static BUNDLE: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            let loaded = rustls_native_certs::load_native_certs();
            if loaded.certs.is_empty() {
                return None;
            }
            let mut pem = String::new();
            for cert in &loaded.certs {
                let b64 = STANDARD.encode(cert.as_ref());
                pem.push_str("-----BEGIN CERTIFICATE-----\n");
                for chunk in b64.as_bytes().chunks(64) {
                    pem.push_str(std::str::from_utf8(chunk).unwrap_or_default());
                    pem.push('\n');
                }
                pem.push_str("-----END CERTIFICATE-----\n");
            }
            let path = std::env::temp_dir().join("botflow-mongo-ca-bundle.pem");
            std::fs::write(&path, pem).ok()?;
            Some(path)
        })
        .as_ref()
}

fn uri_has_tls_ca(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    lower.contains("tlscafile=") || lower.contains("sslcafile=")
}

/// Build a client. `allow_invalid_certs` skips certificate validation (self-signed servers).
pub async fn connect_client(uri: &str, allow_invalid_certs: bool) -> Result<Client> {
    let mut opts = ClientOptions::parse(uri)
        .await
        .map_err(|e| anyhow::anyhow!("invalid MongoDB URI: {e}"))?;

    let allow = allow_invalid_certs
        || matches!(
            &opts.tls,
            Some(Tls::Enabled(t)) if t.allow_invalid_certificates == Some(true)
        );

    if let Some(Tls::Enabled(tls)) = opts.tls.as_mut() {
        if allow {
            tls.allow_invalid_certificates = Some(true);
        }
    } else if allow_invalid_certs && opts.tls.is_none() {
        // Atlas / mongodb+srv enable TLS implicitly; plain mongodb:// only when asked.
        if uri.starts_with("mongodb+srv://") {
            opts.tls = Some(Tls::Enabled(
                TlsOptions::builder().allow_invalid_certificates(true).build(),
            ));
        }
    }

    if let Some(Tls::Enabled(tls)) = opts.tls.as_mut() {
        if tls.ca_file_path.is_none() && !uri_has_tls_ca(uri) {
            if let Some(path) = native_ca_bundle() {
                tls.ca_file_path = Some(path.clone());
            }
        }
    }

    Client::with_options(opts).context("mongodb connect")
}

/// Turn raw driver / TLS errors into something an operator can act on.
pub fn friendly_mongo_error(err: &anyhow::Error) -> String {
    let full = format!("{err:#}");
    let lower = full.to_ascii_lowercase();
    let tls = lower.contains("self-signed")
        || lower.contains("self signed")
        || lower.contains("unknownissuer")
        || lower.contains("unknown issuer")
        || lower.contains("certificate");
    if tls {
        format!(
            "TLS certificate not trusted ({full}). Turn on \"Allow self-signed certificate\" or add the CA to the Windows trust store."
        )
    } else {
        full
    }
}
