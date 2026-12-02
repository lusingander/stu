use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use aws_smithy_http_client::tls::{TlsContext, TrustStore};
use rustls::{
    pki_types::{pem::PemObject, CertificateDer},
    RootCertStore,
};

pub async fn load_path(cli: Option<PathBuf>, profile: Option<&str>) -> Option<PathBuf> {
    if let Some(path) = cli.or_else(|| std::env::var_os("AWS_CA_BUNDLE").map(PathBuf::from)) {
        return Some(path);
    }

    let profiles = aws_config::profile::load(
        &Default::default(),
        &Default::default(),
        &Default::default(),
        profile.map(|name| name.to_owned().into()),
    )
    // Preserve the SDK's handling of profiles that cannot be loaded or parsed.
    .await
    .ok()?;
    profiles.get("ca_bundle").map(PathBuf::from)
}

pub fn tls_context(path: &Path) -> Result<TlsContext> {
    let pem = std::fs::read(path)
        .with_context(|| format!("Failed to read CA bundle '{}'", path.display()))?;
    tls_context_from_pem(pem).with_context(|| format!("Invalid CA bundle '{}'", path.display()))
}

fn tls_context_from_pem(pem: Vec<u8>) -> Result<TlsContext> {
    // The SDK defers certificate parsing to the TLS provider, where invalid
    // certificates can panic. Validate the bundle before passing it to the SDK.
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(&pem) {
        roots.add(cert?)?;
    }
    ensure!(!roots.is_empty(), "No certificates found in CA bundle");

    Ok(TlsContext::builder()
        .with_trust_store(TrustStore::empty().with_pem_certificate(pem))
        .build()?)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::empty("")]
    #[case::not_pem("not a certificate")]
    #[case::invalid_base64(
        r#"-----BEGIN CERTIFICATE-----
!!!!
-----END CERTIFICATE-----
"#
    )]
    #[case::invalid_der(
        r#"-----BEGIN CERTIFICATE-----
AAAA
-----END CERTIFICATE-----
"#
    )]
    fn rejects_invalid_certificates(#[case] pem: &str) {
        assert!(tls_context_from_pem(pem.as_bytes().to_vec()).is_err());
    }

    #[test]
    fn rejects_an_invalid_certificate_after_a_valid_certificate() {
        let valid = rcgen::generate_simple_self_signed(vec!["example.test".into()]).unwrap();
        let pem = format!(
            "{}{}",
            valid.cert.pem(),
            r#"-----BEGIN CERTIFICATE-----
AAAA
-----END CERTIFICATE-----
"#
        );
        assert!(tls_context_from_pem(pem.into_bytes()).is_err());
    }

    #[test]
    fn reports_the_path_of_an_unreadable_bundle() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing.pem");
        let error = tls_context(&path).unwrap_err().to_string();
        assert!(error.contains("Failed to read CA bundle"), "{error}");
        assert!(error.contains("missing.pem"), "{error}");
    }
}
