mod support;

use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::Result;
use rstest::rstest;
use termlens::Key;

use support::{
    at_path, content_rows, footer_contains, list_rows, selected_item, selected_version, Storage,
    TestApp,
};

// Keep runtime workers available while termlens waits synchronously for the PTY.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn starts_with_a_bucket_list_and_restores_the_terminal_on_quit() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-beta"]).await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;

    app.terminal.wait_until(|screen| {
        screen.contains("stu-alpha")
            && screen.contains("stu-beta")
            && !screen.contains("Loading...")
    })?;
    assert!(app.terminal.screen().alternate_screen());

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opens_the_only_bucket_automatically() -> Result<()> {
    let storage = Storage::new(&["stu-only"]).await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;

    app.terminal
        .wait_until(|screen| at_path(screen, "stu-only"))?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browses_previews_and_downloads_without_a_config_file() -> Result<()> {
    let storage = Storage::new(&["stu-no-config"]).await?;
    let content = b"preview without configuration\r\noriginal bytes\r\n";
    storage
        .put_object("stu-no-config", "notes.txt", content)
        .await?;
    let mut app = TestApp::spawn_without_config(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-no-config") && selected_item(screen, "notes.txt")
    })?;

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-no-config") && screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('p'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]")
            && screen.contains("preview without configuration")
            && screen.contains("original bytes")
            && !screen.contains("Loading...")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]")
            && footer_contains(screen, "Download completed successfully:")
            && !screen.contains("Loading...")
    })?;
    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(PathBuf::from("notes.txt"), content.to_vec())])
    );

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-no-config")
            && screen.contains("Content-Type:")
            && !screen.contains("Preview [")
    })?;
    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-no-config")
            && selected_item(screen, "notes.txt")
            && footer_contains(screen, "Open")
            && !screen.contains("Content-Type:")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shows_stored_headers_and_user_metadata_in_object_details() -> Result<()> {
    let storage = Storage::new(&["stu-metadata"]).await?;
    storage
        .client
        .put_object()
        .bucket("stu-metadata")
        .key("report.json")
        .content_type("application/json")
        .cache_control("no-store")
        .metadata("mtime", "1731830400.123456789")
        .body(b"{}".to_vec().into())
        .send()
        .await?;

    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "report.json"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Cache-Control:")
            && screen.contains("no-store")
            && screen.contains("mtime = 1731830400.123456789")
    })?;
    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn returns_from_an_empty_bucket_and_opens_an_object_in_another_bucket() -> Result<()> {
    let storage = Storage::new(&["stu-empty", "stu-populated"]).await?;
    storage
        .put_object("stu-populated", "available.txt", b"available")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "")
            && selected_item(screen, "stu-empty")
            && screen.contains("stu-populated")
    })?;

    app.terminal.send(Key::Enter)?;
    let empty = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-empty") && footer_contains(screen, "Go back")
    })?;
    assert!(list_rows(&empty).is_empty(), "{empty}");

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "")
            && selected_item(screen, "stu-empty")
            && screen.contains("stu-populated")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "stu-populated"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-populated") && selected_item(screen, "available.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-populated")
            && screen.contains("Content-Type:")
            && screen.contains("9 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn navigates_into_nested_directories_and_back_to_the_bucket_list() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-beta"]).await?;
    for key in ["root.txt", "docs/readme.txt", "docs/nested/deep.txt"] {
        storage.put_object("stu-alpha", key, b"fixture\n").await?;
    }
    storage
        .put_object("stu-beta", "other.txt", b"other bucket\n")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;

    app.terminal.wait_until(|screen| {
        screen.contains("stu-alpha")
            && screen.contains("stu-beta")
            && !screen.contains("Loading...")
    })?;

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-alpha") && screen.contains("docs/") && screen.contains("root.txt")
    })?;

    app.terminal.send(Key::Enter)?;
    let directory = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-alpha / docs")
            && screen.contains("nested/")
            && screen.contains("readme.txt")
    })?;
    assert!(!directory.contains("root.txt"), "{directory}");

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-alpha / docs / nested") && screen.contains("deep.txt")
    })?;

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-alpha / docs") && screen.contains("readme.txt")
    })?;

    app.terminal.send(Key::Backspace)?;
    app.terminal
        .wait_until(|screen| at_path(screen, "stu-alpha") && screen.contains("root.txt"))?;

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        screen.contains("stu-alpha")
            && screen.contains("stu-beta")
            && !screen.contains("Loading...")
    })?;

    app.terminal.send(Key::Char('j'))?;
    app.terminal.send(Key::Enter)?;
    let other_bucket = app
        .terminal
        .snapshot_after(|screen| at_path(screen, "stu-beta") && screen.contains("other.txt"))?;
    assert!(!other_bucket.contains("root.txt"), "{other_bucket}");

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browses_filters_previews_and_downloads_names_with_japanese_and_spaces() -> Result<()> {
    let storage = Storage::new(&["stu-japanese-names"]).await?;
    let directory = "共有 資料";
    let name = "売上 2026.txt";
    let content = "2026 年の売上レポートです。\r\n金額: 12345 円\r\n";
    for (key, body) in [
        ("outside.txt", "outside directory"),
        ("共有 資料/メモ.txt", "another file"),
        ("共有 資料/売上 2025.txt", "previous year"),
        ("共有 資料/売上 2026.txt", content),
    ] {
        storage
            .put_object("stu-japanese-names", key, body.as_bytes())
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-japanese-names")
            && selected_item(screen, "outside.txt")
            && screen.contains(&format!("{directory}/"))
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, &format!("{directory}/")))?;

    app.terminal.send(Key::Enter)?;
    let path = format!("stu-japanese-names / {directory}");
    app.terminal.wait_until(|screen| {
        at_path(screen, &path)
            && screen.contains("メモ.txt")
            && screen.contains("売上 2025.txt")
            && screen.contains(name)
    })?;
    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str("売上 2026")?;
    app.terminal.send(Key::Enter)?;
    let filtered = app.terminal.snapshot_after(|screen| {
        at_path(screen, &path)
            && selected_item(screen, name)
            && footer_contains(screen, "Clear filter")
    })?;
    assert_eq!(list_rows(&filtered).len(), 1, "{filtered}");
    assert!(!filtered.contains("売上 2025.txt"), "{filtered}");
    assert!(!filtered.contains("メモ.txt"), "{filtered}");
    assert!(!filtered.contains("outside.txt"), "{filtered}");

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, &path)
            && screen.contains("Content-Type:")
            && screen.contains(&format!("{} B", content.len()))
    })?;
    app.terminal.send(Key::Char('p'))?;
    app.terminal.wait_until(|screen| {
        screen.contains(&format!("Preview [{name}]"))
            && screen.contains("2026 年の売上レポートです。")
            && screen.contains("金額: 12345 円")
            && !screen.contains("Loading...")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains(&format!("Preview [{name}]"))
            && footer_contains(screen, "Download completed successfully:")
            && !screen.contains("Loading...")
    })?;
    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(PathBuf::from(name), content.as_bytes().to_vec())])
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn returns_directly_from_a_nested_directory_and_opens_another_bucket() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-beta"]).await?;
    storage
        .put_object("stu-alpha", "docs/nested/deep.txt", b"nested object")
        .await?;
    storage
        .put_object("stu-beta", "other.txt", b"other bucket")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "") && selected_item(screen, "stu-alpha") && screen.contains("stu-beta")
    })?;

    app.terminal.send(Key::Enter)?;
    app.terminal
        .wait_until(|screen| at_path(screen, "stu-alpha") && selected_item(screen, "docs/"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-alpha / docs") && selected_item(screen, "nested/")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-alpha / docs / nested") && selected_item(screen, "deep.txt")
    })?;

    app.terminal.send(Key::Char('~'))?;
    let buckets = app.terminal.snapshot_after(|screen| {
        at_path(screen, "") && selected_item(screen, "stu-alpha") && screen.contains("stu-beta")
    })?;
    assert!(!buckets.contains("deep.txt"), "{buckets}");

    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "stu-beta"))?;
    app.terminal.send(Key::Enter)?;
    let objects = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-beta") && selected_item(screen, "other.txt")
    })?;
    assert!(!objects.contains("deep.txt"), "{objects}");
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-beta") && screen.contains("Content-Type:") && screen.contains("12 B")
    })?;

    app.quit()
}

#[rstest]
#[case::bucket(
    &["--bucket", "stu-alpha"],
    "stu-alpha",
    "root.txt",
    "readme.txt"
)]
#[case::prefix(
    &["--bucket", "stu-alpha", "--prefix", "docs/"],
    "stu-alpha / docs",
    "readme.txt",
    "root.txt"
)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn starts_at_the_requested_bucket_or_prefix(
    #[case] args: &[&str],
    #[case] path: &str,
    #[case] visible: &str,
    #[case] hidden: &str,
) -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-beta"]).await?;
    for key in ["root.txt", "docs/readme.txt"] {
        storage.put_object("stu-alpha", key, b"fixture\n").await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, args)?;

    let screen = app
        .terminal
        .snapshot_after(|screen| at_path(screen, path) && screen.contains(visible))?;
    assert!(!screen.contains(hidden), "{screen}");
    assert!(!screen.contains("stu-beta"), "{screen}");

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refreshes_buckets_and_opens_a_newly_created_bucket() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-charlie"]).await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "") && selected_item(screen, "stu-alpha") && screen.contains("stu-charlie")
    })?;

    storage.create_bucket("stu-bravo").await?;
    storage
        .put_object("stu-bravo", "added.txt", b"new bucket")
        .await?;
    app.terminal.send(Key::Char('R'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "")
            && selected_item(screen, "stu-alpha")
            && screen.contains("stu-bravo")
            && screen.contains("stu-charlie")
    })?;

    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "stu-bravo"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal
        .wait_until(|screen| at_path(screen, "stu-bravo") && selected_item(screen, "added.txt"))?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refreshes_objects_and_preserves_the_path_filter_sort_and_selection() -> Result<()> {
    let storage = Storage::new(&["stu-refresh"]).await?;
    for (key, body) in [
        ("outside.txt", "outside"),
        ("docs/alpha.txt", "a"),
        ("docs/bravo.log", "log"),
        ("docs/charlie.txt", "charlie"),
    ] {
        storage
            .put_object("stu-refresh", key, body.as_bytes())
            .await?;
    }
    let mut app = TestApp::spawn(
        &storage.endpoint,
        &["--bucket", "stu-refresh", "--prefix", "docs/"],
    )?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-refresh / docs") && selected_item(screen, "alpha.txt")
    })?;

    app.terminal.send(Key::Char('o'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Last Modified (Asc)"))?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        selected_item(screen, "charlie.txt") && !screen.contains("Last Modified (Asc)")
    })?;

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str(".txt")?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        footer_contains(screen, "Clear filter") && selected_item(screen, "charlie.txt")
    })?;

    // Insert ahead of the selection so retaining its index would select the wrong file.
    storage
        .put_object("stu-refresh", "docs/delta.txt", b"new delta")
        .await?;
    app.terminal.send(Key::Char('R'))?;
    let refreshed = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-refresh / docs")
            && footer_contains(screen, "Clear filter")
            && selected_item(screen, "charlie.txt")
            && screen.contains("delta.txt")
    })?;
    let rows = list_rows(&refreshed);
    assert_eq!(rows.len(), 3, "{refreshed}");
    for (row, name) in rows.iter().zip(["delta.txt", "charlie.txt", "alpha.txt"]) {
        assert!(row.starts_with(name), "{refreshed}");
    }
    assert!(!refreshed.contains("bravo.log"), "{refreshed}");
    assert!(!refreshed.contains("outside.txt"), "{refreshed}");

    app.terminal.send(Key::Char('k'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "delta.txt"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-refresh / docs")
            && screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains("9 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovers_from_a_deleted_objects_detail_error_and_opens_another_object() -> Result<()> {
    let storage = Storage::new(&["stu-detail-recovery"]).await?;
    storage
        .put_object("stu-detail-recovery", "alpha.txt", b"deleted")
        .await?;
    storage
        .put_object("stu-detail-recovery", "bravo.txt", b"available")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-detail-recovery")
            && selected_item(screen, "alpha.txt")
            && screen.contains("bravo.txt")
    })?;

    // Delete after listing, before the details have been fetched or cached.
    storage
        .delete_object("stu-detail-recovery", "alpha.txt")
        .await?;
    app.terminal.send(Key::Enter)?;
    let failed = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-detail-recovery")
            && selected_item(screen, "alpha.txt")
            && footer_contains(screen, "ERROR: Failed to load object detail")
    })?;
    assert!(!failed.contains("Content-Type:"), "{failed}");

    // Error notifications consume the dismissal key; refresh separately.
    app.terminal.send(Key::Esc)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-detail-recovery")
            && selected_item(screen, "alpha.txt")
            && footer_contains(screen, "Open")
            && !footer_contains(screen, "ERROR:")
    })?;
    app.terminal.send(Key::Char('R'))?;
    let refreshed = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-detail-recovery")
            && selected_item(screen, "bravo.txt")
            && footer_contains(screen, "Open")
    })?;
    assert!(!refreshed.contains("alpha.txt"), "{refreshed}");
    let rows = list_rows(&refreshed);
    assert_eq!(rows.len(), 1, "{refreshed}");
    assert!(rows[0].starts_with("bravo.txt"), "{refreshed}");

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-detail-recovery")
            && screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains("9 B")
    })?;

    app.quit()
}

#[rstest]
#[case::preview('p')]
#[case::download('s')]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovers_from_a_deleted_objects_transfer_error_and_opens_another_object(
    #[case] action: char,
) -> Result<()> {
    let storage = Storage::new(&["stu-transfer-recovery"]).await?;
    let content = b"available after a transfer error\n";
    storage
        .put_object(
            "stu-transfer-recovery",
            "alpha.txt",
            b"deleted after details",
        )
        .await?;
    storage
        .put_object("stu-transfer-recovery", "bravo.txt", content)
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-transfer-recovery")
            && selected_item(screen, "alpha.txt")
            && screen.contains("bravo.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-transfer-recovery")
            && screen.contains("Content-Type:")
            && footer_contains(screen, "Preview")
    })?;

    // Keep the cached details, but make fetching the object's body fail.
    storage
        .delete_object("stu-transfer-recovery", "alpha.txt")
        .await?;
    app.terminal.send(Key::Char(action))?;
    let failed = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-transfer-recovery")
            && screen.contains("Content-Type:")
            && footer_contains(screen, "ERROR: Failed to download object")
    })?;
    assert!(!failed.contains("Preview ["), "{failed}");
    assert!(
        !footer_contains(&failed, "Download completed successfully:"),
        "{failed}"
    );

    // Dismiss the error before navigating; the dismissal key is consumed.
    app.terminal.send(Key::Esc)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-transfer-recovery")
            && screen.contains("Content-Type:")
            && footer_contains(screen, "Preview")
            && !footer_contains(screen, "ERROR:")
    })?;
    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-transfer-recovery")
            && selected_item(screen, "alpha.txt")
            && footer_contains(screen, "Open")
            && !screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "bravo.txt"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-transfer-recovery")
            && screen.contains("Content-Type:")
            && screen.contains(&format!("{} B", content.len()))
    })?;

    app.terminal.send(Key::Char(action))?;
    if action == 'p' {
        app.terminal.wait_until(|screen| {
            screen.contains("Preview [bravo.txt]")
                && screen.contains("available after a transfer error")
                && !screen.contains("Loading...")
        })?;
        assert!(app.downloaded_files()?.is_empty());
    } else {
        app.terminal.wait_until(|screen| {
            at_path(screen, "stu-transfer-recovery")
                && footer_contains(screen, "Download completed successfully:")
        })?;
        assert_eq!(
            app.downloaded_files()?.get(&PathBuf::from("bravo.txt")),
            Some(&content.to_vec())
        );
    }

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opens_help_and_restores_the_filtered_object_list() -> Result<()> {
    let storage = Storage::new(&["stu-list-help"]).await?;
    for (key, content) in [
        ("alpha.txt", "a"),
        ("bravo.log", "excluded"),
        ("charlie.txt", "charlie"),
    ] {
        storage
            .put_object("stu-list-help", key, content.as_bytes())
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-list-help") && selected_item(screen, "alpha.txt")
    })?;

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str(".txt")?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        footer_contains(screen, "Clear filter") && selected_item(screen, "alpha.txt")
    })?;
    app.terminal.send(Key::Char('j'))?;
    let filtered = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-list-help")
            && footer_contains(screen, "Clear filter")
            && selected_item(screen, "charlie.txt")
    })?;
    assert!(!filtered.contains("bravo.log"), "{filtered}");

    app.terminal.send(Key::Char('?'))?;
    app.terminal.wait_until(|screen| {
        footer_contains(screen, "Close help")
            && screen.contains("Open file or folder")
            && screen.contains("Clear filter")
    })?;

    app.terminal.send(Key::Char('?'))?;
    let restored = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-list-help")
            && footer_contains(screen, "Clear filter")
            && selected_item(screen, "charlie.txt")
            && !footer_contains(screen, "Close help")
    })?;
    assert_eq!(list_rows(&restored), list_rows(&filtered), "{restored}");

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-list-help")
            && screen.contains("Content-Type:")
            && screen.contains("7 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opens_help_and_resumes_editing_a_save_as_name() -> Result<()> {
    let storage = Storage::new(&["stu-save-help"]).await?;
    let content = b"save after help\0\xff";
    storage
        .put_object("stu-save-help", "payload.bin", content)
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-help") && selected_item(screen, "payload.bin")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal
        .wait_until(|screen| screen.contains("Content-Type:") && !screen.contains("Loading..."))?;

    app.terminal.send(Key::Char('S'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && footer_contains(screen, "Close"))?;
    app.terminal.send(Key::Ctrl('u'))?;
    app.terminal.send_str("renamed")?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && screen.contains("renamed"))?;

    app.terminal.send(Key::Char('?'))?;
    let help = app.terminal.snapshot_after(|screen| {
        footer_contains(screen, "Close help")
            && screen.contains("Close save dialog")
            && screen.contains("Download object")
    })?;
    assert!(!help.contains("Preview object"), "{help}");

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Save As")
            && screen.contains("renamed")
            && !footer_contains(screen, "Close help")
    })?;
    app.terminal.send_str(".bin")?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && screen.contains("renamed.bin"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-help")
            && footer_contains(screen, "Download completed successfully:")
    })?;
    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(PathBuf::from("renamed.bin"), content.to_vec())])
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uses_custom_navigation_keys_and_keeps_unspecified_bindings() -> Result<()> {
    let storage = Storage::new(&["stu-custom-keys"]).await?;
    for (key, content) in [
        ("alpha.txt", "first object"),
        ("bravo.txt", "chosen with custom keybindings"),
        ("charlie.txt", "last object"),
    ] {
        storage
            .put_object("stu-custom-keys", key, content.as_bytes())
            .await?;
    }
    let mut app = TestApp::spawn_with_keybindings(
        &storage.endpoint,
        &[],
        r#"
[object_list]
down = ["down"]
up = ["up"]
"#,
    )?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-custom-keys") && selected_item(screen, "alpha.txt")
    })?;

    app.terminal.send(Key::Down)?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "bravo.txt"))?;
    app.terminal.send(Key::Up)?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "alpha.txt"))?;
    app.terminal.send(Key::Down)?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "bravo.txt"))?;

    app.terminal.send(Key::Char('?'))?;
    let help = app.terminal.snapshot_after(|screen| {
        footer_contains(screen, "Close help")
            && screen.contains("<Down>: Select next item")
            && screen.contains("<Up>: Select previous item")
    })?;
    assert!(!help.contains("<j>"), "{help}");
    assert!(!help.contains("<k>"), "{help}");
    app.terminal.send(Key::Char('?'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-custom-keys")
            && selected_item(screen, "bravo.txt")
            && !footer_contains(screen, "Close help")
    })?;

    // Unspecified actions keep their default keys, including opening and previewing.
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-custom-keys") && screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('p'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [bravo.txt]")
            && screen.contains("chosen with custom keybindings")
            && !screen.contains("Loading...")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn filters_buckets_and_restores_the_full_list_after_returning() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-beta", "stu-gamma"]).await?;
    storage
        .put_object("stu-beta", "chosen.txt", b"chosen bucket")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "stu-alpha") && screen.contains("stu-gamma"))?;

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str("beta")?;
    app.terminal.send(Key::Enter)?;
    let filtered = app.terminal.snapshot_after(|screen| {
        footer_contains(screen, "Clear filter") && selected_item(screen, "stu-beta")
    })?;
    assert!(!filtered.contains("stu-alpha"), "{filtered}");
    assert!(!filtered.contains("stu-gamma"), "{filtered}");

    app.terminal.send(Key::Enter)?;
    app.terminal
        .wait_until(|screen| at_path(screen, "stu-beta") && screen.contains("chosen.txt"))?;

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        footer_contains(screen, "Clear filter") && selected_item(screen, "stu-beta")
    })?;
    app.terminal.send(Key::Esc)?;
    app.terminal.wait_until(|screen| {
        screen.contains("stu-alpha")
            && screen.contains("stu-beta")
            && screen.contains("stu-gamma")
            && !footer_contains(screen, "Clear filter")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clears_a_bucket_filter_with_no_matches_and_opens_a_bucket() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-beta"]).await?;
    storage
        .put_object("stu-beta", "chosen.txt", b"chosen bucket")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "") && selected_item(screen, "stu-alpha") && screen.contains("stu-beta")
    })?;

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str("no-match")?;
    app.terminal.send(Key::Enter)?;
    let filtered = app
        .terminal
        .snapshot_after(|screen| at_path(screen, "") && footer_contains(screen, "Clear filter"))?;
    assert!(list_rows(&filtered).is_empty(), "{filtered}");

    app.terminal.send(Key::Esc)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "")
            && !footer_contains(screen, "Clear filter")
            && selected_item(screen, "stu-alpha")
            && screen.contains("stu-beta")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "stu-beta"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal
        .wait_until(|screen| at_path(screen, "stu-beta") && selected_item(screen, "chosen.txt"))?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sorts_buckets_by_descending_name_and_opens_the_selected_bucket() -> Result<()> {
    let storage = Storage::new(&["stu-alpha", "stu-bravo", "stu-charlie"]).await?;
    for (bucket, key, content) in [
        ("stu-alpha", "alpha.txt", "a"),
        ("stu-bravo", "bravo.txt", "bravo"),
        ("stu-charlie", "charlie.txt", "charlie"),
    ] {
        storage.put_object(bucket, key, content.as_bytes()).await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "")
            && selected_item(screen, "stu-alpha")
            && screen.contains("stu-bravo")
            && screen.contains("stu-charlie")
    })?;

    app.terminal.send(Key::Char('o'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Name (Desc)") && footer_contains(screen, "Sort"))?;
    // Name (Asc) is the test default; the next entry is Name (Desc).
    app.terminal.send(Key::Char('j'))?;
    app.terminal.send(Key::Enter)?;
    let sorted = app.terminal.snapshot_after(|screen| {
        at_path(screen, "")
            && selected_item(screen, "stu-charlie")
            && !screen.contains("Name (Desc)")
    })?;
    let rows = list_rows(&sorted);
    assert_eq!(rows.len(), 3, "{sorted}");
    for (row, name) in rows.iter().zip(["stu-charlie", "stu-bravo", "stu-alpha"]) {
        assert!(row.starts_with(name), "{sorted}");
    }

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-charlie") && selected_item(screen, "charlie.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-charlie") && screen.contains("Content-Type:") && screen.contains("7 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sorts_and_filters_objects_before_opening_the_selected_details() -> Result<()> {
    let storage = Storage::new(&["stu-objects"]).await?;
    for (key, body) in [
        ("alpha.txt", "a"),
        ("bravo.log", "log"),
        ("charlie.txt", "charlie"),
    ] {
        storage
            .put_object("stu-objects", key, body.as_bytes())
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-objects") && selected_item(screen, "alpha.txt")
    })?;

    app.terminal.send(Key::Char('o'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Last Modified (Asc)"))?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        selected_item(screen, "charlie.txt") && !screen.contains("Last Modified (Asc)")
    })?;

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str(".txt")?;
    app.terminal.send(Key::Enter)?;
    let filtered = app.terminal.snapshot_after(|screen| {
        footer_contains(screen, "Clear filter")
            && selected_item(screen, "charlie.txt")
            && screen.contains("alpha.txt")
    })?;
    assert!(!filtered.contains("bravo.log"), "{filtered}");

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains("7 B")
            && !screen.contains("Loading...")
    })?;

    app.terminal.send(Key::Backspace)?;
    let restored = app.terminal.snapshot_after(|screen| {
        footer_contains(screen, "Clear filter") && selected_item(screen, "charlie.txt")
    })?;
    assert!(!restored.contains("bravo.log"), "{restored}");
    assert!(!restored.contains("Content-Type:"), "{restored}");

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sorts_objects_by_size_before_opening_the_selected_details() -> Result<()> {
    let storage = Storage::new(&["stu-size-sort"]).await?;
    // Size order differs from both ascending and descending name order.
    for (key, size) in [("alpha.txt", 3), ("bravo.txt", 17), ("charlie.txt", 9)] {
        storage
            .put_object("stu-size-sort", key, &vec![b'x'; size])
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-size-sort")
            && selected_item(screen, "alpha.txt")
            && screen.contains("charlie.txt")
    })?;

    app.terminal.send(Key::Char('o'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Size (Desc)"))?;
    // The test configuration starts at Name (Asc); advance to Size (Desc).
    for _ in 0..5 {
        app.terminal.send(Key::Char('j'))?;
    }
    app.terminal.send(Key::Enter)?;
    let sorted = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-size-sort")
            && selected_item(screen, "bravo.txt")
            && !screen.contains("Size (Desc)")
    })?;
    let rows = list_rows(&sorted);
    assert_eq!(rows.len(), 3, "{sorted}");
    for (row, name) in rows.iter().zip(["bravo.txt", "charlie.txt", "alpha.txt"]) {
        assert!(row.starts_with(name), "{sorted}");
    }

    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "charlie.txt"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-size-sort")
            && screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains("9 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sorts_objects_by_last_modified_before_opening_the_selected_details() -> Result<()> {
    let storage = Storage::new(&["stu-date-sort"]).await?;
    // Date order differs from both name and size order in either direction.
    for (index, (key, content)) in [
        ("charlie.txt", "old-entry"),
        ("alpha.txt", "middle-entry-body"),
        ("bravo.txt", "newest"),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            // S3 Last-Modified values have second precision.
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        storage
            .put_object("stu-date-sort", key, content.as_bytes())
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-date-sort")
            && selected_item(screen, "alpha.txt")
            && screen.contains("charlie.txt")
    })?;

    app.terminal.send(Key::Char('o'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Last Modified (Desc)"))?;
    // The test configuration starts at Name (Asc); advance to Last Modified (Desc).
    for _ in 0..3 {
        app.terminal.send(Key::Char('j'))?;
    }
    app.terminal.send(Key::Enter)?;
    let sorted = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-date-sort")
            && selected_item(screen, "bravo.txt")
            && !screen.contains("Last Modified (Desc)")
    })?;
    let rows = list_rows(&sorted);
    assert_eq!(rows.len(), 3, "{sorted}");
    for (row, name) in rows.iter().zip(["bravo.txt", "alpha.txt", "charlie.txt"]) {
        assert!(row.starts_with(name), "{sorted}");
    }

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-date-sort")
            && screen.contains("Content-Type:")
            && screen.contains("6 B")
    })?;
    app.terminal.send(Key::Char('p'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [bravo.txt]")
            && screen.contains("newest")
            && !screen.contains("Loading...")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clears_an_object_filter_with_no_matches_and_opens_an_object() -> Result<()> {
    let storage = Storage::new(&["stu-filter"]).await?;
    storage.put_object("stu-filter", "alpha.txt", b"a").await?;
    storage
        .put_object("stu-filter", "bravo.log", b"bravo")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-filter")
            && selected_item(screen, "alpha.txt")
            && screen.contains("bravo.log")
    })?;

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str("no-match")?;
    app.terminal.send(Key::Enter)?;
    let filtered = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-filter") && footer_contains(screen, "Clear filter")
    })?;
    assert!(list_rows(&filtered).is_empty(), "{filtered}");

    app.terminal.send(Key::Esc)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-filter")
            && !footer_contains(screen, "Clear filter")
            && selected_item(screen, "alpha.txt")
            && screen.contains("bravo.log")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "bravo.log"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-filter")
            && screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains("5 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pages_to_an_offscreen_object_and_restores_the_list_after_details() -> Result<()> {
    let storage = Storage::new(&["stu-scroll"]).await?;
    for number in 1..=40 {
        let key = format!("file{number:02}.txt");
        let content = vec![b'x'; number];
        storage.put_object("stu-scroll", &key, &content).await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    let first_page = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-scroll") && selected_item(screen, "file01.txt")
    })?;
    let target_number = list_rows(&first_page).len() + 1;
    let target = format!("file{target_number:02}.txt");
    assert!(target_number <= 40, "{first_page}");
    assert!(!first_page.contains(&target), "{first_page}");

    app.terminal.send(Key::Ctrl('f'))?;
    let next_page = app
        .terminal
        .snapshot_after(|screen| at_path(screen, "stu-scroll") && selected_item(screen, &target))?;
    assert!(!next_page.contains("file01.txt"), "{next_page}");

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-scroll")
            && screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains(&format!("{target_number} B"))
    })?;

    app.terminal.send(Key::Backspace)?;
    let restored = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-scroll")
            && selected_item(screen, &target)
            && !screen.contains("Content-Type:")
    })?;
    assert_eq!(list_rows(&restored), list_rows(&next_page), "{restored}");

    app.terminal.send(Key::Ctrl('b'))?;
    let previous_page = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-scroll") && selected_item(screen, "file01.txt")
    })?;
    assert_eq!(
        list_rows(&previous_page),
        list_rows(&first_page),
        "{previous_page}"
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opens_an_object_from_a_later_s3_list_page() -> Result<()> {
    let storage = Storage::new(&["stu-list-pages"]).await?;
    let fixture_start = Instant::now();
    for number in 0..1000 {
        storage
            .put_object(
                "stu-list-pages",
                &format!("file{number:04}.txt"),
                b"first page",
            )
            .await?;
    }
    storage
        .put_object("stu-list-pages", "file1000.txt", b"second-page object")
        .await?;
    eprintln!(
        "Paginated list fixture creation: {:?}",
        fixture_start.elapsed()
    );
    storage
        .assert_key_on_second_page("stu-list-pages", "", Some("/"), "file1000.txt")
        .await?;
    let list_start = Instant::now();
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-list-pages") && selected_item(screen, "file0000.txt")
    })?;
    eprintln!(
        "Paginated list startup and loading: {:?}",
        list_start.elapsed()
    );

    app.terminal.send(Key::Char('/'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Filter") && footer_contains(screen, "Close"))?;
    app.terminal.send_str("file1000.txt")?;
    app.terminal.send(Key::Enter)?;
    let filtered = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-list-pages")
            && selected_item(screen, "file1000.txt")
            && footer_contains(screen, "Clear filter")
    })?;
    assert_eq!(list_rows(&filtered).len(), 1, "{filtered}");
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-list-pages")
            && screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && screen.contains("18 B")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shows_only_versions_of_the_selected_object() -> Result<()> {
    let storage = Storage::new(&["stu-version-prefix"]).await?;
    storage.enable_versioning("stu-version-prefix").await?;
    let previous_id = storage
        .put_object_version("stu-version-prefix", "notes.txt", b"previous revision")
        .await?;
    let current_id = storage
        .put_object_version("stu-version-prefix", "notes.txt", b"current revision")
        .await?;
    let other_id = storage
        .put_object_version("stu-version-prefix", "notes.txt.bak", b"backup content")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.resize(140, 30)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-prefix")
            && selected_item(screen, "notes.txt")
            && screen.contains("notes.txt.bak")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-prefix") && screen.contains("Content-Type:")
    })?;

    app.terminal.send(Key::Char('l'))?;
    let versions = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-version-prefix")
            && screen.contains(&previous_id)
            && screen.contains(&current_id)
    })?;
    assert!(!versions.contains(&other_id), "{versions}");

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn previews_the_selected_previous_object_version() -> Result<()> {
    let storage = Storage::new(&["stu-version-preview"]).await?;
    storage.enable_versioning("stu-version-preview").await?;
    storage
        .put_object("stu-version-preview", "alpha.txt", b"another object")
        .await?;
    let previous_id = storage
        .put_object_version(
            "stu-version-preview",
            "notes.txt",
            b"previous preview content",
        )
        .await?;
    let current_content = b"current revision has different content";
    let current_id = storage
        .put_object_version("stu-version-preview", "notes.txt", current_content)
        .await?;
    assert_ne!(previous_id, current_id);
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    // Keep complete version IDs visible in the right half of the detail page.
    app.terminal.resize(140, 30)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-preview")
            && selected_item(screen, "alpha.txt")
            && screen.contains("notes.txt")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-preview") && selected_item(screen, "notes.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-preview") && screen.contains("Content-Type:")
    })?;

    app.terminal.send(Key::Char('l'))?;
    let versions = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-version-preview")
            && screen.contains(&previous_id)
            && screen.contains(&current_id)
    })?;
    // Either revision may be first; identify the selection by its ID.
    if !selected_version(&versions, &previous_id) {
        app.terminal.send(Key::Char('j'))?;
    }
    app.terminal
        .wait_until(|screen| selected_version(screen, &previous_id))?;
    app.terminal.send(Key::Char('p'))?;
    let preview = app.terminal.snapshot_after(|screen| {
        screen.contains(&format!("Preview [notes.txt (Version ID: {previous_id})]"))
            && screen.contains("previous preview content")
            && !screen.contains("Loading...")
    })?;
    assert!(!preview.contains("current revision"), "{preview}");

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-preview")
            && selected_version(screen, &previous_id)
            && screen.contains(&current_id)
            && !screen.contains("Preview [")
    })?;

    app.terminal.send(Key::Char('h'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-preview")
            && screen.contains("Content-Type:")
            && screen.contains(&format!("{} B", current_content.len()))
            && !screen.contains("Version ID:")
    })?;
    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-preview")
            && selected_item(screen, "notes.txt")
            && screen.contains("alpha.txt")
            && footer_contains(screen, "Open")
            && !screen.contains("Content-Type:")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_the_selected_previous_object_version() -> Result<()> {
    let storage = Storage::new(&["stu-version-download"]).await?;
    storage.enable_versioning("stu-version-download").await?;
    let content = b"previous download content\0\xff";
    let previous_id = storage
        .put_object_version("stu-version-download", "notes.txt", content)
        .await?;
    let current_id = storage
        .put_object_version(
            "stu-version-download",
            "notes.txt",
            b"current revision has different content",
        )
        .await?;
    assert_ne!(previous_id, current_id);
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.resize(140, 30)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-download") && selected_item(screen, "notes.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-download") && screen.contains("Content-Type:")
    })?;

    app.terminal.send(Key::Char('l'))?;
    let versions = app.terminal.snapshot_after(|screen| {
        at_path(screen, "stu-version-download")
            && screen.contains(&previous_id)
            && screen.contains(&current_id)
    })?;
    if !selected_version(&versions, &previous_id) {
        app.terminal.send(Key::Char('j'))?;
    }
    app.terminal
        .wait_until(|screen| selected_version(screen, &previous_id))?;
    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-version-download")
            && footer_contains(screen, "Download completed successfully:")
    })?;
    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(PathBuf::from("notes.txt"), content.to_vec())])
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn previews_text_and_returns_to_the_selected_object() -> Result<()> {
    let storage = Storage::new(&["stu-preview"]).await?;
    storage
        .put_object("stu-preview", "alpha.txt", b"another object")
        .await?;
    let content = (1..=60)
        .map(|line| format!("preview line {line:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    storage
        .put_object("stu-preview", "notes.txt", content.as_bytes())
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview") && selected_item(screen, "alpha.txt")
    })?;

    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "notes.txt"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Content-Type:")
            && screen.contains("text/plain")
            && !screen.contains("Loading...")
    })?;

    app.terminal.send(Key::Char('p'))?;
    let first_page = app.terminal.snapshot_after(|screen| {
        screen.contains("Preview [notes.txt]")
            && screen.contains("preview line 01")
            && !screen.contains("Loading...")
    })?;
    let first_rows = content_rows(&first_page);
    let next_line = first_rows.len() + 1;
    assert!(next_line < 60, "{first_page}");
    let target = format!("preview line {next_line:02}");

    app.terminal.send(Key::Ctrl('f'))?;
    let next_page = app.terminal.snapshot_after(|screen| {
        screen.contains("Preview [notes.txt]") && content_rows(screen)[0].ends_with(&target)
    })?;
    assert!(!next_page.contains("preview line 01"), "{next_page}");

    app.terminal.send(Key::Ctrl('b'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]") && content_rows(screen) == first_rows
    })?;

    app.terminal.send(Key::Char('G'))?;
    let bottom = app
        .terminal
        .snapshot_after(|screen| screen.contains("preview line 60"))?;
    assert!(!bottom.contains("preview line 01"), "{bottom}");

    app.terminal.send(Key::Char('g'))?;
    let top = app
        .terminal
        .snapshot_after(|screen| screen.contains("preview line 01"))?;
    assert!(!top.contains("preview line 60"), "{top}");

    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Content-Type:") && !screen.contains("Preview [notes.txt]")
    })?;
    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview")
            && selected_item(screen, "notes.txt")
            && !screen.contains("Content-Type:")
    })?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wraps_preview_text_and_scrolls_horizontally_after_unwrapping() -> Result<()> {
    let storage = Storage::new(&["stu-preview-wrap"]).await?;
    let content = format!("BEGIN-{}-END", "0123456789".repeat(12));
    storage
        .put_object("stu-preview-wrap", "long.txt", content.as_bytes())
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview-wrap") && selected_item(screen, "long.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview-wrap") && screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('p'))?;
    let wrapped = app.terminal.snapshot_after(|screen| {
        let rows = content_rows(screen);
        screen.contains("Preview [long.txt]")
            && !screen.contains("Loading...")
            && rows[0].starts_with("1 BEGIN-")
            && rows[1].ends_with("-END")
    })?;
    let wrapped_rows = content_rows(&wrapped);

    app.terminal.send(Key::Char('w'))?;
    let unwrapped = app.terminal.snapshot_after(|screen| {
        let rows = content_rows(screen);
        screen.contains("Preview [long.txt]")
            && rows[0].starts_with("1 BEGIN-")
            && rows[1].is_empty()
    })?;
    assert!(!unwrapped.contains("-END"), "{unwrapped}");
    let unwrapped_rows = content_rows(&unwrapped);

    app.terminal.send(Key::Char('l'))?;
    let right = app.terminal.snapshot_after(|screen| {
        let rows = content_rows(screen);
        rows[0].starts_with("1 EGIN-") && rows[1].is_empty()
    })?;
    assert!(!right.contains("BEGIN-"), "{right}");

    app.terminal.send(Key::Char('h'))?;
    app.terminal
        .wait_until(|screen| content_rows(screen) == unwrapped_rows)?;

    // Re-enable wrapping while scrolled away from the beginning of the line.
    app.terminal.send(Key::Char('l'))?;
    app.terminal
        .wait_until(|screen| content_rows(screen)[0].starts_with("1 EGIN-"))?;
    app.terminal.send(Key::Char('w'))?;
    app.terminal
        .wait_until(|screen| content_rows(screen) == wrapped_rows)?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hides_and_restores_preview_line_numbers_without_changing_the_text() -> Result<()> {
    let storage = Storage::new(&["stu-preview-numbers"]).await?;
    storage
        .put_object(
            "stu-preview-numbers",
            "notes.txt",
            b"alpha body\nbravo body\ncharlie body",
        )
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview-numbers") && selected_item(screen, "notes.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview-numbers") && screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('p'))?;
    let numbered = ["1 alpha body", "2 bravo body", "3 charlie body"].map(str::to_owned);
    let initial = app.terminal.snapshot_after(|screen| {
        screen.contains("Preview [notes.txt]")
            && !screen.contains("Loading...")
            && content_rows(screen).starts_with(&numbered)
    })?;
    let numbered_rows = content_rows(&initial);

    app.terminal.send(Key::Char('n'))?;
    let unnumbered = ["alpha body", "bravo body", "charlie body"].map(str::to_owned);
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]") && content_rows(screen).starts_with(&unnumbered)
    })?;

    app.terminal.send(Key::Char('n'))?;
    app.terminal
        .wait_until(|screen| content_rows(screen) == numbered_rows)?;

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn previews_text_after_selecting_its_encoding() -> Result<()> {
    let storage = Storage::new(&["stu-encoding"]).await?;
    let text = "文字コードを選択してプレビューします。";
    // Build UTF-16LE without a BOM so decoding cannot override the selection.
    let content: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    storage
        .put_object("stu-encoding", "notes.txt", &content)
        .await?;
    let mut app = TestApp::spawn_with_config(
        &storage.endpoint,
        &[],
        r#"
[preview]
encodings = ["utf-8", "utf-16le"]
auto_detect_encoding = false
highlight = false
image = false
"#,
    )?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-encoding") && selected_item(screen, "notes.txt")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal
        .wait_until(|screen| at_path(screen, "stu-encoding") && screen.contains("Content-Type:"))?;
    app.terminal.send(Key::Char('p'))?;
    let initial = app.terminal.snapshot_after(|screen| {
        screen.contains("Preview [notes.txt]") && !screen.contains("Loading...")
    })?;
    assert!(!initial.contains(text), "{initial}");

    app.terminal.send(Key::Char('e'))?;
    app.terminal
        .wait_until(|screen| screen.contains("UTF-8") && screen.contains("UTF-16LE"))?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]")
            && screen.contains(text)
            && !screen.contains("UTF-16LE")
            && !screen.contains("Loading...")
    })?;

    app.quit()
}

#[rstest]
#[case::save(None)]
#[case::save_as(Some("renamed.txt"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saves_the_previewed_bytes_after_the_object_changes(
    #[case] save_as: Option<&str>,
) -> Result<()> {
    let storage = Storage::new(&["stu-preview-save"]).await?;
    storage
        .put_object("stu-preview-save", "alpha.txt", b"another object")
        .await?;
    let content = b"original preview content\r\nraw byte: \xff\r\n";
    storage
        .put_object("stu-preview-save", "notes.txt", content)
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview-save") && selected_item(screen, "alpha.txt")
    })?;

    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "notes.txt"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-preview-save") && screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('p'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]")
            && screen.contains("original preview content")
            && !screen.contains("Loading...")
    })?;

    // Saving the preview must retain the original bytes, not fetch the new object
    // or encode the displayed text (which contains a replacement character).
    storage
        .put_object(
            "stu-preview-save",
            "notes.txt",
            b"updated after opening the preview\n",
        )
        .await?;

    if let Some(name) = save_as {
        app.terminal.send(Key::Char('S'))?;
        app.terminal
            .wait_until(|screen| screen.contains("Save As"))?;
        app.terminal.send(Key::Ctrl('u'))?;
        app.terminal.send_str(name)?;
        app.terminal
            .wait_until(|screen| screen.contains("Save As") && screen.contains(name))?;
        app.terminal.send(Key::Enter)?;
    } else {
        app.terminal.send(Key::Char('s'))?;
    }
    app.terminal.wait_until(|screen| {
        screen.contains("Preview [notes.txt]")
            && footer_contains(screen, "Download completed successfully:")
            && !screen.contains("Loading...")
    })?;

    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(
            PathBuf::from(save_as.unwrap_or("notes.txt")),
            content.to_vec(),
        )])
    );

    app.quit()
}

#[rstest]
#[case::from_list(false, None)]
#[case::from_details(true, None)]
#[case::save_as_from_list(false, Some("renamed.bin"))]
#[case::save_as_from_details(true, Some("renamed.bin"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_an_object_to_the_expected_file(
    #[case] open_details: bool,
    #[case] save_as: Option<&str>,
) -> Result<()> {
    let storage = Storage::new(&["stu-download"]).await?;
    let content = b"download fixture\0\xff";
    storage
        .put_object("stu-download", "payload.bin", content)
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-download") && selected_item(screen, "payload.bin")
    })?;

    if open_details {
        app.terminal.send(Key::Enter)?;
        app.terminal.wait_until(|screen| {
            screen.contains("Content-Type:")
                && screen.contains("text/plain")
                && !screen.contains("Loading...")
        })?;
    }

    if let Some(name) = save_as {
        app.terminal.send(Key::Char('S'))?;
        app.terminal
            .wait_until(|screen| screen.contains("Save As"))?;
        app.terminal.send(Key::Ctrl('u'))?;
        app.terminal.send_str(name)?;
        app.terminal
            .wait_until(|screen| screen.contains("Save As") && screen.contains(name))?;
        app.terminal.send(Key::Enter)?;
    } else {
        app.terminal.send(Key::Char('s'))?;
    }
    app.terminal.wait_until(|screen| {
        footer_contains(screen, "Download completed successfully:")
            && !screen.contains("Loading...")
    })?;

    let name = save_as.unwrap_or("payload.bin");
    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(PathBuf::from(name), content.to_vec())])
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_an_object_only_to_the_configured_directory() -> Result<()> {
    let storage = Storage::new(&["stu-download-config"]).await?;
    let content = b"configured destination\0\xff";
    storage
        .put_object("stu-download-config", "payload.bin", content)
        .await?;
    let mut app = TestApp::spawn_with_config(
        &storage.endpoint,
        &[],
        r#"download_dir = "$STU_ROOT_DIR/export""#,
    )?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-download-config") && selected_item(screen, "payload.bin")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-download-config")
            && footer_contains(screen, "Download completed successfully:")
    })?;

    assert_eq!(
        app.files_in("export")?,
        BTreeMap::from([(PathBuf::from("payload.bin"), content.to_vec())])
    );
    assert!(app.downloaded_files()?.is_empty());

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_a_directory_with_its_relative_paths_and_contents() -> Result<()> {
    let storage = Storage::new(&["stu-download"]).await?;
    let intro = b"documentation";
    let config = br#"{"enabled":true}"#;
    storage
        .put_object("stu-download", "docs/intro.txt", intro)
        .await?;
    storage
        .put_object("stu-download", "docs/nested/config.json", config)
        .await?;
    storage
        .put_object("stu-download", "outside.txt", b"excluded")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-download")
            && selected_item(screen, "docs/")
            && screen.contains("outside.txt")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("2 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        footer_contains(screen, "Download completed successfully:")
            && !screen.contains("Loading...")
    })?;

    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([
            (PathBuf::from("docs/intro.txt"), intro.to_vec()),
            (PathBuf::from("docs/nested/config.json"), config.to_vec()),
        ])
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_a_directory_across_s3_pages_with_its_paths_and_contents() -> Result<()> {
    let storage = Storage::new(&["stu-download-pages"]).await?;
    let fixture_start = Instant::now();
    let mut objects: Vec<_> = (0..1000)
        .map(|number| {
            (
                format!("docs/file{number:04}.txt"),
                format!("fixture {number:04}\n").into_bytes(),
            )
        })
        .collect();
    objects.push((
        "docs/nested/payload.bin".to_string(),
        b"second-page payload\0\xff".to_vec(),
    ));
    for (key, content) in &objects {
        storage
            .put_object("stu-download-pages", key, content)
            .await?;
    }
    storage
        .put_object("stu-download-pages", "outside.txt", b"excluded")
        .await?;
    eprintln!(
        "Paginated download fixture creation: {:?}",
        fixture_start.elapsed()
    );
    storage
        .assert_key_on_second_page(
            "stu-download-pages",
            "docs/",
            None,
            "docs/nested/payload.bin",
        )
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-download-pages")
            && selected_item(screen, "docs/")
            && screen.contains("outside.txt")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("1001 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    let download_start = Instant::now();
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until_for(
        |screen| {
            at_path(screen, "stu-download-pages")
                && footer_contains(screen, "Download completed successfully:")
        },
        Duration::from_secs(30),
    )?;
    eprintln!(
        "Paginated directory download: {:?}",
        download_start.elapsed()
    );

    let expected = objects
        .into_iter()
        .map(|(key, content)| (PathBuf::from(key), content))
        .collect();
    assert_eq!(app.downloaded_files()?, expected);

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_a_directory_as_a_new_name_with_its_relative_paths_and_contents() -> Result<()> {
    let storage = Storage::new(&["stu-directory-save-as"]).await?;
    let objects: [(&str, &[u8]); 2] = [
        ("docs/intro.txt", b"documentation"),
        ("docs/nested/payload.bin", b"nested\0\xff"),
    ];
    for (key, content) in objects {
        storage
            .put_object("stu-directory-save-as", key, content)
            .await?;
    }
    storage
        .put_object("stu-directory-save-as", "outside.txt", b"excluded")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-directory-save-as")
            && selected_item(screen, "docs/")
            && screen.contains("outside.txt")
    })?;

    app.terminal.send(Key::Char('S'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("2 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Save As")
            && footer_contains(screen, "Close")
            && !screen.contains("Do you want to proceed?")
    })?;
    app.terminal.send(Key::Ctrl('u'))?;
    app.terminal.send_str("renamed-docs")?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && screen.contains("renamed-docs"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-directory-save-as")
            && footer_contains(screen, "Download completed successfully:")
    })?;

    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([
            (
                PathBuf::from("renamed-docs/intro.txt"),
                b"documentation".to_vec(),
            ),
            (
                PathBuf::from("renamed-docs/nested/payload.bin"),
                b"nested\0\xff".to_vec(),
            ),
        ])
    );

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_an_entire_bucket_with_its_relative_paths_and_contents() -> Result<()> {
    let storage = Storage::new(&["stu-bucket", "stu-other"]).await?;
    let objects: [(&str, &[u8]); 3] = [
        ("root.txt", b"bucket root"),
        ("docs/intro.txt", b"introduction"),
        ("docs/nested/payload.bin", b"nested\0\xff"),
    ];
    for (key, content) in objects {
        storage.put_object("stu-bucket", key, content).await?;
    }
    for key in ["root.txt", "docs/nested/payload.bin", "other-only.txt"] {
        storage
            .put_object("stu-other", key, b"excluded bucket")
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "") && selected_item(screen, "stu-bucket") && screen.contains("stu-other")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("3 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "") && footer_contains(screen, "Download completed successfully:")
    })?;

    let expected: BTreeMap<_, _> = objects
        .into_iter()
        .map(|(key, content)| (PathBuf::from("stu-bucket").join(key), content.to_vec()))
        .collect();
    assert_eq!(app.downloaded_files()?, expected);

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_a_bucket_as_a_new_name_with_its_relative_paths_and_contents() -> Result<()> {
    let storage = Storage::new(&["stu-bucket-save-as", "stu-other"]).await?;
    let objects: [(&str, &[u8]); 3] = [
        ("root.txt", b"bucket root"),
        ("docs/intro.txt", b"introduction"),
        ("docs/nested/payload.bin", b"nested\0\xff"),
    ];
    for (key, content) in objects {
        storage
            .put_object("stu-bucket-save-as", key, content)
            .await?;
    }
    for key in ["root.txt", "docs/nested/payload.bin", "other-only.txt"] {
        storage
            .put_object("stu-other", key, b"excluded bucket")
            .await?;
    }
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "")
            && selected_item(screen, "stu-bucket-save-as")
            && screen.contains("stu-other")
    })?;

    app.terminal.send(Key::Char('S'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("3 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        screen.contains("Save As")
            && footer_contains(screen, "Close")
            && !screen.contains("Do you want to proceed?")
    })?;
    app.terminal.send(Key::Ctrl('u'))?;
    app.terminal.send_str("renamed-bucket")?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && screen.contains("renamed-bucket"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "") && footer_contains(screen, "Download completed successfully:")
    })?;

    let expected: BTreeMap<_, _> = objects
        .into_iter()
        .map(|(key, content)| (PathBuf::from("renamed-bucket").join(key), content.to_vec()))
        .collect();
    assert_eq!(app.downloaded_files()?, expected);

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancels_a_directory_download_and_can_download_it_afterwards() -> Result<()> {
    let storage = Storage::new(&["stu-cancel"]).await?;
    let objects: [(&str, &[u8]); 2] = [
        ("docs/intro.txt", b"documentation"),
        ("docs/nested/payload.bin", b"nested\0\xff"),
    ];
    for (key, content) in objects {
        storage.put_object("stu-cancel", key, content).await?;
    }
    storage
        .put_object("stu-cancel", "outside.txt", b"excluded")
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-cancel")
            && selected_item(screen, "docs/")
            && screen.contains("outside.txt")
    })?;

    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("2 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    app.terminal.send(Key::Char('l'))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-cancel")
            && selected_item(screen, "docs/")
            && footer_contains(screen, "Open")
            && !screen.contains("Do you want to proceed?")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-cancel") && selected_item(screen, "outside.txt")
    })?;
    assert!(app.downloaded_files()?.is_empty());

    app.terminal.send(Key::Char('k'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "docs/"))?;
    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        screen.contains("2 objects (Total size:")
            && screen.contains("Do you want to proceed?")
            && !screen.contains("Loading...")
    })?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-cancel") && footer_contains(screen, "Download completed successfully:")
    })?;

    let expected: BTreeMap<_, _> = objects
        .into_iter()
        .map(|(key, content)| (PathBuf::from(key), content.to_vec()))
        .collect();
    assert_eq!(app.downloaded_files()?, expected);

    app.quit()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancels_save_as_and_downloads_the_selected_object_with_its_original_name() -> Result<()> {
    let storage = Storage::new(&["stu-save-cancel"]).await?;
    let content = b"download after cancellation\0\xff";
    storage
        .put_object("stu-save-cancel", "alpha.txt", b"another object")
        .await?;
    storage
        .put_object("stu-save-cancel", "payload.bin", content)
        .await?;
    let mut app = TestApp::spawn(&storage.endpoint, &[])?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-cancel")
            && selected_item(screen, "alpha.txt")
            && screen.contains("payload.bin")
    })?;
    app.terminal.send(Key::Char('j'))?;
    app.terminal
        .wait_until(|screen| selected_item(screen, "payload.bin"))?;
    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-cancel") && screen.contains("Content-Type:")
    })?;

    app.terminal.send(Key::Char('S'))?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && footer_contains(screen, "Close"))?;
    app.terminal.send(Key::Ctrl('u'))?;
    app.terminal.send_str("cancelled.bin")?;
    app.terminal
        .wait_until(|screen| screen.contains("Save As") && screen.contains("cancelled.bin"))?;
    app.terminal.send(Key::Esc)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-cancel")
            && screen.contains("Content-Type:")
            && footer_contains(screen, "Preview")
            && !screen.contains("Save As")
    })?;
    app.terminal.send(Key::Backspace)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-cancel")
            && selected_item(screen, "payload.bin")
            && !screen.contains("Content-Type:")
    })?;
    assert!(app.downloaded_files()?.is_empty());

    app.terminal.send(Key::Enter)?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-cancel") && screen.contains("Content-Type:")
    })?;
    app.terminal.send(Key::Char('s'))?;
    app.terminal.wait_until(|screen| {
        at_path(screen, "stu-save-cancel")
            && footer_contains(screen, "Download completed successfully:")
    })?;
    assert_eq!(
        app.downloaded_files()?,
        BTreeMap::from([(PathBuf::from("payload.bin"), content.to_vec())])
    );

    app.quit()
}
