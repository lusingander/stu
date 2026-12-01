use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use aws_smithy_http_client::tls::{TlsContext, TrustStore};
use rustls::{
    pki_types::{pem::PemObject, CertificateDer},
    RootCertStore,
};

pub async fn load_path(cli: Option<PathBuf>, profile: Option<&str>) -> Result<Option<PathBuf>> {
    if let Some(path) = cli.or_else(|| std::env::var_os("AWS_CA_BUNDLE").map(PathBuf::from)) {
        return Ok(Some(path));
    }

    let profiles = aws_config::profile::load(
        &Default::default(),
        &Default::default(),
        &Default::default(),
        profile.map(|name| name.to_owned().into()),
    )
    .await
    .context("Failed to load AWS profiles")?;
    Ok(profiles.get("ca_bundle").map(PathBuf::from))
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
