#[path = "ca_bundle/support.rs"]
mod support;

use std::fs;

use anyhow::Result;
use rstest::rstest;

use crate::support::{quit, TestApp, TlsS3Fixture};

#[derive(Debug)]
enum CaSource {
    Cli,
    Environment,
    Profile,
}

#[rstest]
#[case::cli(CaSource::Cli)]
#[case::environment(CaSource::Environment)]
#[case::profile(CaSource::Profile)]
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
        CaSource::Profile => {
            fs::write(
                app.directory.path().join("aws-config"),
                format!(
                    r#"
[profile custom-ca]
ca_bundle = {ca_bundle}
"#
                ),
            )?;
            (vec!["--profile", "custom-ca"], vec![])
        }
    };
    let mut terminal = app.spawn(&fixture.endpoint, &args, &env)?;
    terminal
        .wait_until(|screen| screen.contains("tls-ok.txt") && !screen.contains("Loading..."))?;
    assert!(fixture.requests() > 0);
    quit(terminal)
}
