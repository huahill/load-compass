//! Unified pure-Rust TLS (`rustls` + `ring`) and HTTP/3 (QUIC) client configuration.
//!
//! Replaces `native-tls` / vendored OpenSSL with a single consistent TLS stack across
//! HTTP/1.1, HTTP/2, gRPC, and HTTP/3 on Linux, macOS, and Windows, with optional
//! `--ca-cert <PEM>` trust anchors for non-production sandboxes (never disabling verification).

use rustls::pki_types::{CertificateDer, IpAddr, ServerName};
use rustls::{ClientConfig, RootCertStore};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use tokio_rustls::TlsConnector;

/// Shared TLS configuration for HTTP/1.1, HTTP/2 (ALPN `h2`), and HTTP/3 (QUIC ALPN `h3`).
#[derive(Clone)]
pub struct TlsContext {
    h1: Arc<ClientConfig>,
    h2: Arc<ClientConfig>,
    h3: Arc<quinn::ClientConfig>,
}

impl std::fmt::Debug for TlsContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsContext").finish_non_exhaustive()
    }
}

static DEFAULT_TLS: OnceLock<TlsContext> = OnceLock::new();

impl TlsContext {
    /// Returns the process-wide default TLS context (system roots + WebPKI roots).
    pub fn default_shared() -> Self {
        DEFAULT_TLS
            .get_or_init(|| Self::build(None).expect("valid default rustls configuration"))
            .clone()
    }

    /// Build a TLS context with optional extra PEM CA certificates (strictly validated).
    pub fn from_ca_cert(ca_cert: Option<&Path>) -> Result<Self, String> {
        match ca_cert {
            None => Ok(Self::default_shared()),
            Some(path) => Self::build(Some(path)),
        }
    }

    fn build(extra_ca: Option<&Path>) -> Result<Self, String> {
        let mut roots = RootCertStore::empty();
        // 1. Built-in WebPKI roots guarantee HTTPS works even inside minimal/scratch containers.
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // 2. Also load OS-trusted roots (macOS Keychain, Windows cert store, Linux /etc/ssl)
        //    so enterprise/internal CAs trusted by the host work automatically.
        let native = rustls_native_certs::load_native_certs();
        for cert in native.certs {
            let _ = roots.add(cert);
        }
        // 3. Optionally load explicit --ca-cert PEM file for isolated non-prod/self-signed targets.
        if let Some(path) = extra_ca {
            let file = File::open(path)
                .map_err(|_| format!("unable to open --ca-cert PEM file '{}'", path.display()))?;
            let mut reader = BufReader::new(file);
            let parsed: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut reader)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| {
                    format!("invalid PEM certificate in --ca-cert '{}'", path.display())
                })?;
            if parsed.is_empty() {
                return Err(format!(
                    "--ca-cert '{}' contains no PEM certificates",
                    path.display()
                ));
            }
            let (added, _) = roots.add_parsable_certificates(parsed);
            if added == 0 {
                return Err(format!(
                    "--ca-cert '{}' contains no valid X.509 certificates",
                    path.display()
                ));
            }
        }

        let roots = Arc::new(roots);
        // Intentionally use `ring` (zero CMake/NASM build requirements across Linux/macOS/Windows)
        // rather than `aws-lc-rs`; `default_provider()` is deprecated only for post-quantum notice.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());

        let mut h1 = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("rustls h1 init failed: {e}"))?
            .with_root_certificates(Arc::clone(&roots))
            .with_no_client_auth();
        h1.alpn_protocols = vec![b"http/1.1".to_vec()];

        let mut h2 = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("rustls h2 init failed: {e}"))?
            .with_root_certificates(Arc::clone(&roots))
            .with_no_client_auth();
        h2.alpn_protocols = vec![b"h2".to_vec()];

        let mut h3_tls = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| format!("rustls h3 TLS 1.3 init failed: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        h3_tls.alpn_protocols = vec![b"h3".to_vec()];
        let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(h3_tls)
            .map_err(|e| format!("QUIC rustls config failed: {e}"))?;
        let h3 = Arc::new(quinn::ClientConfig::new(Arc::new(quic_crypto)));

        Ok(Self {
            h1: Arc::new(h1),
            h2: Arc::new(h2),
            h3,
        })
    }

    pub fn h1_connector(&self) -> TlsConnector {
        TlsConnector::from(Arc::clone(&self.h1))
    }

    pub fn h2_connector(&self) -> TlsConnector {
        TlsConnector::from(Arc::clone(&self.h2))
    }

    pub fn h3_client_config(&self) -> quinn::ClientConfig {
        (*self.h3).clone()
    }
}

/// Convert a hostname or IP literal (IPv4/IPv6) into a `rustls` `ServerName`.
pub fn parse_server_name(host: &str) -> Result<ServerName<'static>, String> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(ServerName::IpAddress(IpAddr::from(ip)));
    }
    ServerName::try_from(host.to_string()).map_err(|_| format!("invalid TLS host '{host}'"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parse_server_name_handles_dns_ipv4_ipv6_and_rejects_empty() {
        assert!(matches!(
            parse_server_name("example.com"),
            Ok(ServerName::DnsName(_))
        ));
        assert!(matches!(
            parse_server_name("127.0.0.1"),
            Ok(ServerName::IpAddress(_))
        ));
        assert!(matches!(
            parse_server_name("::1"),
            Ok(ServerName::IpAddress(_))
        ));
        assert!(parse_server_name("").is_err());
    }

    #[test]
    fn default_tls_context_and_invalid_ca_cert_validation() {
        let _default = TlsContext::default_shared();
        let missing = Path::new("/nonexistent/load-compass-ca-cert.pem");
        assert!(TlsContext::from_ca_cert(Some(missing)).is_err());

        let tmp_path = std::env::temp_dir().join(format!(
            "lc-tls-empty-{}.pem",
            uuid::Uuid::new_v4().simple()
        ));
        {
            let mut f = File::create(&tmp_path).unwrap();
            writeln!(f, "not a valid pem").unwrap();
        }
        let res = TlsContext::from_ca_cert(Some(&tmp_path));
        let _ = std::fs::remove_file(&tmp_path);
        assert!(res.is_err());
    }
}
