#[path = "ca_bundle/support.rs"]
mod support;

use std::fs;

use anyhow::Result;
use rstest::rstest;
use termlens::Terminal;

use crate::support::{quit, ConnectProxy, TestApp, TlsS3Fixture};

#[derive(Debug)]
enum CaSource {
    Cli,
    Environment,
    Profile,
    DefaultProfile,
    EnvironmentProfile,
}

#[rstest]
#[case::cli(CaSource::Cli)]
#[case::environment(CaSource::Environment)]
#[case::profile(CaSource::Profile)]
#[case::default_profile(CaSource::DefaultProfile)]
#[case::environment_profile(CaSource::EnvironmentProfile)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lists_objects_with_a_custom_ca(#[case] source: CaSource) -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let app = TestApp::new()?;
    let ca_bundle = app.directory.path().join("ca.pem");
    fs::write(&ca_bundle, &fixture.ca_pem)?;
    let ca_bundle = ca_bundle.to_str().unwrap();
    let (args, env) = match source {
        CaSource::Cli => (vec!["--ca-bundle", ca_bundle], vec![]),
        CaSource::Environment => (vec![], vec![("AWS_CA_BUNDLE", ca_bundle)]),
        CaSource::Profile | CaSource::EnvironmentProfile => {
            fs::write(
                app.directory.path().join("aws-config"),
                format!(
                    r#"
[default]
ca_bundle = missing.pem

[profile custom-ca]
ca_bundle = {ca_bundle}

[profile other]
ca_bundle = missing.pem
"#
                ),
            )?;
            if matches!(source, CaSource::Profile) {
                (
                    vec!["--profile", "custom-ca"],
                    vec![("AWS_PROFILE", "other")],
                )
            } else {
                (vec![], vec![("AWS_PROFILE", "custom-ca")])
            }
        }
        CaSource::DefaultProfile => {
            fs::write(
                app.directory.path().join("aws-config"),
                format!(
                    r#"
[default]
ca_bundle = {ca_bundle}
"#
                ),
            )?;
            (vec![], vec![])
        }
    };
    let mut terminal = app.spawn(&fixture.endpoint, &args, &env)?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert!(fixture.requests() > 0);
    quit(terminal)
}

#[rstest]
#[case::cli_over_environment_and_profile(true)]
#[case::environment_over_profile(false)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uses_the_highest_priority_ca_bundle(#[case] cli_override: bool) -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let app = TestApp::new()?;
    let ca_bundle = app.directory.path().join("ca.pem");
    fs::write(&ca_bundle, &fixture.ca_pem)?;
    fs::write(
        app.directory.path().join("aws-config"),
        r#"
[default]
ca_bundle = missing-profile.pem
"#,
    )?;
    let ca_bundle = ca_bundle.to_str().unwrap();
    let (args, env) = if cli_override {
        (
            vec!["--ca-bundle", ca_bundle],
            vec![("AWS_CA_BUNDLE", "missing-environment.pem")],
        )
    } else {
        (vec![], vec![("AWS_CA_BUNDLE", ca_bundle)])
    };
    let mut terminal = app.spawn(&fixture.endpoint, &args, &env)?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert!(fixture.requests() > 0);
    quit(terminal)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reads_all_certificates_in_a_ca_bundle() -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let app = TestApp::new()?;
    let ca_bundle = app.directory.path().join("bundle.pem");
    let other_ca = rcgen::generate_simple_self_signed(vec!["other.invalid".into()])?;
    fs::write(
        &ca_bundle,
        format!("{}{}", other_ca.cert.pem(), fixture.ca_pem),
    )?;
    let mut terminal = app.spawn(
        &fixture.endpoint,
        &["--ca-bundle", ca_bundle.to_str().unwrap()],
        &[],
    )?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert!(fixture.requests() > 0);
    quit(terminal)
}

#[rstest]
#[case::proxy(false)]
#[case::no_proxy(true)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn honors_proxy_settings_with_a_custom_ca(#[case] bypass_proxy: bool) -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let proxy = ConnectProxy::start(fixture.endpoint.strip_prefix("https://").unwrap()).await?;
    let app = TestApp::new()?;
    fs::write(app.directory.path().join("ca.pem"), &fixture.ca_pem)?;
    let mut env = vec![("HTTPS_PROXY", proxy.endpoint.as_str())];
    if bypass_proxy {
        env.push(("NO_PROXY", "127.0.0.1"));
    }
    let mut terminal = app.spawn(&fixture.endpoint, &["--ca-bundle", "ca.pem"], &env)?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert_eq!(proxy.connections(), usize::from(!bypass_proxy));
    quit(terminal)
}

#[rstest]
#[case::default_tls(false)]
#[case::custom_tls(true)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preserves_sdk_handling_of_malformed_profiles(#[case] custom_ca: bool) -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let app = TestApp::new()?;
    fs::write(app.directory.path().join("ca.pem"), &fixture.ca_pem)?;
    fs::write(
        app.directory.path().join("aws-config"),
        r#"[default
region = us-east-1
"#,
    )?;
    let args = if custom_ca {
        vec!["--ca-bundle", "ca.pem"]
    } else {
        vec![]
    };
    let mut terminal = app.spawn(&fixture.endpoint, &args, &[("SSL_CERT_FILE", "ca.pem")])?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert!(fixture.requests() > 0);
    quit(terminal)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uses_the_custom_ca_when_loading_credentials_over_https() -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let app = TestApp::new()?;
    fs::write(app.directory.path().join("ca.pem"), &fixture.ca_pem)?;
    // Enable signing so that the SDK must fetch credentials before listing objects.
    let mut terminal = termlens::bin!(
        "stu",
        size(100, 30),
        current_dir(app.directory.path()),
        // Winsock needs SystemRoot even when termlens clears the environment.
        envs(std::env::var_os("SystemRoot").map(|value| ("SystemRoot", value))),
        env("STU_ROOT_DIR", app.directory.path()),
        env("AWS_CONFIG_FILE", app.directory.path().join("aws-config")),
        env(
            "AWS_SHARED_CREDENTIALS_FILE",
            app.directory.path().join("aws-credentials")
        ),
        env("AWS_EC2_METADATA_DISABLED", "true"),
        env("AWS_MAX_ATTEMPTS", "1"),
        env(
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            format!("{}/credentials", fixture.endpoint)
        ),
        args([
            "--endpoint-url",
            &fixture.endpoint,
            "--region",
            "us-east-1",
            "--bucket",
            "tls-test",
            "--ca-bundle",
            "ca.pem",
            "--debug"
        ])
    )?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert!(fixture.credential_requests() > 0);
    assert!(fixture.requests() > 0);
    quit(terminal)
}

#[rstest]
#[case::missing_ca(false)]
#[case::unrelated_ca(true)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_an_untrusted_server(#[case] supply_unrelated_ca: bool) -> Result<()> {
    let fixture = TlsS3Fixture::start().await?;
    let app = TestApp::new()?;
    let ca_bundle = app.directory.path().join("other.pem");
    let args = if supply_unrelated_ca {
        let other_ca = rcgen::generate_simple_self_signed(vec!["other.invalid".into()])?;
        fs::write(&ca_bundle, other_ca.cert.pem())?;
        vec!["--ca-bundle", ca_bundle.to_str().unwrap()]
    } else {
        vec![]
    };
    let terminal = app.spawn(&fixture.endpoint, &args, &[])?;
    assert_tls_error(&fixture, &app, terminal, "UnknownIssuer")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_a_certificate_for_a_different_server_name() -> Result<()> {
    let fixture = TlsS3Fixture::with_server_name("other.invalid").await?;
    let app = TestApp::new()?;
    let ca_bundle = app.directory.path().join("ca.pem");
    fs::write(&ca_bundle, &fixture.ca_pem)?;
    let terminal = app.spawn(
        &fixture.endpoint,
        &["--ca-bundle", ca_bundle.to_str().unwrap()],
        &[],
    )?;
    assert_tls_error(&fixture, &app, terminal, "NotValidForName")
}

fn assert_tls_error(
    fixture: &TlsS3Fixture,
    app: &TestApp,
    mut terminal: Terminal,
    reason: &str,
) -> Result<()> {
    terminal.wait_until(|screen| screen.contains("ERROR: Failed to load objects"))?;
    assert!(!terminal.screen().contains("tls-ok.txt"));
    let log = fs::read_to_string(app.directory.path().join("error.log"))?;
    assert!(log.contains("InvalidCertificate"), "{log}");
    assert!(log.contains(reason), "{log}");
    assert_eq!(fixture.requests(), 0);
    quit(terminal)
}

#[rstest]
#[case::missing(None, "Failed to read CA bundle")]
#[case::invalid(Some("not a certificate"), "Invalid CA bundle")]
fn reports_ca_bundle_errors_before_starting_the_ui(
    #[case] contents: Option<&str>,
    #[case] message: &str,
) -> Result<()> {
    let app = TestApp::new()?;
    let ca_bundle = app.directory.path().join("invalid.pem");
    if let Some(contents) = contents {
        fs::write(&ca_bundle, contents)?;
    }
    let terminal = app.spawn("https://127.0.0.1:1", &["--ca-bundle", "invalid.pem"], &[])?;
    assert_startup_error(terminal, message)
}

#[rstest]
#[case::cli(true)]
#[case::environment(false)]
fn does_not_fall_back_from_an_invalid_ca_bundle(#[case] cli_override: bool) -> Result<()> {
    let app = TestApp::new()?;
    let other_ca = rcgen::generate_simple_self_signed(vec!["other.invalid".into()])?;
    fs::write(app.directory.path().join("valid.pem"), other_ca.cert.pem())?;
    fs::write(
        app.directory.path().join("aws-config"),
        r#"
[default]
ca_bundle = valid.pem
"#,
    )?;
    let (args, env) = if cli_override {
        (
            vec!["--ca-bundle", "invalid.pem"],
            vec![("AWS_CA_BUNDLE", "valid.pem")],
        )
    } else {
        (vec![], vec![("AWS_CA_BUNDLE", "invalid.pem")])
    };
    let terminal = app.spawn("https://127.0.0.1:1", &args, &env)?;
    assert_startup_error(terminal, "Failed to read CA bundle")
}

fn assert_startup_error(mut terminal: Terminal, message: &str) -> Result<()> {
    assert!(!terminal.wait_exit()?.success());
    let screen = terminal.screen();
    assert!(screen.contains(message), "{screen}");
    assert!(screen.contains("invalid.pem"), "{screen}");
    assert!(!screen.alternate_screen(), "{screen}");
    Ok(())
}
