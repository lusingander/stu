use std::{
    fs,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use anyhow::{ensure, Result};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use tempfile::{tempdir, TempDir};
use termlens::{Key, Terminal};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use tokio_rustls::{
    rustls::{self, pki_types::PrivatePkcs8KeyDer, ServerConfig},
    TlsAcceptor,
};

const OBJECT_LIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>tls-test</Name>
  <Prefix></Prefix>
  <KeyCount>1</KeyCount>
  <MaxKeys>1000</MaxKeys>
  <IsTruncated>false</IsTruncated>
  <Contents>
    <Key>tls-ok.txt</Key>
    <LastModified>2026-01-01T00:00:00.000Z</LastModified>
    <ETag>"test"</ETag>
    <Size>4</Size>
    <StorageClass>STANDARD</StorageClass>
  </Contents>
</ListBucketResult>"#;

const CREDENTIALS: &str = r#"{
  "AccessKeyId": "fixture-access-key",
  "SecretAccessKey": "fixture-secret-key",
  "Token": "fixture-session-token",
  "Expiration": "2099-01-01T00:00:00Z"
}"#;

pub struct TlsS3Fixture {
    pub endpoint: String,
    pub ca_pem: String,
    requests: Arc<AtomicUsize>,
    credential_requests: Arc<AtomicUsize>,
    server: JoinHandle<Result<()>>,
}

impl TlsS3Fixture {
    pub async fn start() -> Result<Self> {
        Self::with_server_name("127.0.0.1").await
    }

    pub async fn with_server_name(server_name: &str) -> Result<Self> {
        let mut ca = CertificateParams::default();
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        ca.distinguished_name
            .push(rcgen::DnType::CommonName, "STU test CA");
        let ca_key = KeyPair::generate()?;
        let ca_pem = ca.self_signed(&ca_key)?.pem();
        let issuer = Issuer::new(ca, ca_key);
        let key = KeyPair::generate()?;
        let cert = CertificateParams::new(vec![server_name.into()])?.signed_by(&key, &issuer)?;
        let config = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )?;
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let endpoint = format!("https://{}", listener.local_addr()?);
        let requests = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&requests);
        let credential_requests = Arc::new(AtomicUsize::new(0));
        let credential_count = Arc::clone(&credential_requests);
        let server = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await?;
                // Untrusted clients are expected in the negative test cases.
                let Ok(stream) = acceptor.accept(socket).await else {
                    continue;
                };
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await?;
                let credentials_request = line.starts_with("GET /credentials ");
                ensure!(
                    credentials_request
                        || (line.starts_with("GET /tls-test") && line.contains("list-type=2")),
                    "Unexpected S3 request: {line}"
                );
                loop {
                    line.clear();
                    if stream.read_line(&mut line).await? == 0 || line == "\r\n" {
                        break;
                    }
                }
                let (body, content_type) = if credentials_request {
                    credential_count.fetch_add(1, Ordering::SeqCst);
                    (CREDENTIALS, "application/json")
                } else {
                    count.fetch_add(1, Ordering::SeqCst);
                    (OBJECT_LIST, "application/xml")
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                );
                stream.write_all(response.as_bytes()).await?;
                stream.flush().await?;
                stream.shutdown().await?;
            }
        });
        Ok(Self {
            endpoint,
            ca_pem,
            requests,
            credential_requests,
            server,
        })
    }

    pub fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    pub fn credential_requests(&self) -> usize {
        self.credential_requests.load(Ordering::SeqCst)
    }
}

impl Drop for TlsS3Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

pub struct ConnectProxy {
    pub endpoint: String,
    connections: Arc<AtomicUsize>,
    server: JoinHandle<Result<()>>,
}

impl ConnectProxy {
    pub async fn start(target: &str) -> Result<Self> {
        let target = target.to_owned();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let connections = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&connections);
        let server = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await?;
                let mut socket = BufReader::new(socket);
                let mut line = String::new();
                socket.read_line(&mut line).await?;
                ensure!(
                    line == format!("CONNECT {target} HTTP/1.1\r\n"),
                    "Unexpected proxy request: {line}"
                );
                loop {
                    line.clear();
                    if socket.read_line(&mut line).await? == 0 || line == "\r\n" {
                        break;
                    }
                }
                let mut upstream = TcpStream::connect(&target).await?;
                socket
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await?;
                socket.flush().await?;
                count.fetch_add(1, Ordering::SeqCst);
                tokio::io::copy_bidirectional(&mut socket, &mut upstream).await?;
            }
        });
        Ok(Self {
            endpoint,
            connections,
            server,
        })
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

impl Drop for ConnectProxy {
    fn drop(&mut self) {
        self.server.abort();
    }
}

pub struct TestApp {
    pub directory: TempDir,
}

impl TestApp {
    pub fn new() -> Result<Self> {
        let directory = tempdir()?;
        fs::write(directory.path().join("aws-config"), "")?;
        fs::write(directory.path().join("aws-credentials"), "")?;
        Ok(Self { directory })
    }

    pub fn spawn(&self, endpoint: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Terminal> {
        Ok(termlens::bin!(
            "stu",
            size(100, 30),
            current_dir(self.directory.path()),
            // Winsock needs SystemRoot even when termlens clears the environment.
            envs(std::env::var_os("SystemRoot").map(|value| ("SystemRoot", value))),
            env("STU_ROOT_DIR", self.directory.path()),
            env("AWS_CONFIG_FILE", self.directory.path().join("aws-config")),
            env(
                "AWS_SHARED_CREDENTIALS_FILE",
                self.directory.path().join("aws-credentials")
            ),
            env("AWS_EC2_METADATA_DISABLED", "true"),
            env("AWS_MAX_ATTEMPTS", "1"),
            envs(env.iter().copied()),
            args([
                "--endpoint-url",
                endpoint,
                "--region",
                "us-east-1",
                "--bucket",
                "tls-test",
                "--no-sign-request",
                "--debug"
            ]),
            args(args)
        )?)
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        if let Ok(log) = fs::read_to_string(self.directory.path().join("error.log")) {
            eprintln!("stu error.log:\n{log}");
        }
    }
}

pub fn quit(mut terminal: Terminal) -> Result<()> {
    terminal.send(Key::Ctrl('c'))?;
    ensure!(terminal.wait_exit()?.success(), "STU failed to exit");
    Ok(())
}
