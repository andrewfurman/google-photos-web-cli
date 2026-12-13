use assert_cmd::Command;

#[test]
fn help_explains_auth_search_download_and_refresh_without_authenticating() {
    let output = Command::new(assert_cmd::cargo::cargo_bin!("google-photos-web-cli"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    for phrase in [
        "auth chrome",
        "--person",
        "download PHOTO_ID",
        "GPHOTOS_SESSION",
        "inspect PHOTO_ID",
        "auth export",
        "auth keepalive",
        "EXAMPLES:",
        "FIRST-TIME SETUP",
        "SAFETY:",
        "help search",
        "--all",
        "--from",
        "upload FILE...",
        "album-create NAME",
        "album-rename NEW_TITLE",
        "set-date PHOTO_ID...",
        "--keep-spacing",
        "search-batch [QUERY]...",
        "summary [QUERY]",
    ] {
        assert!(text.contains(phrase), "missing {phrase}");
    }
    for command in [
        vec!["help", "search"],
        vec!["search-batch", "--help"],
        vec!["help", "search-batch"],
        vec!["summary", "--help"],
        vec!["day-summary", "--help"],
        vec!["help", "summary"],
        vec!["auth", "chrome", "--help"],
        vec!["download", "--help"],
        vec!["inspect", "--help"],
        vec!["people", "--help"],
        vec!["albums", "--help"],
        vec!["album-add", "--help"],
        vec!["album-create", "--help"],
        vec!["album-rename", "--help"],
        vec!["help", "album-rename"],
        vec!["upload", "--help"],
        vec!["help", "upload"],
        vec!["set-date", "--help"],
        vec!["help", "set-date"],
        vec!["tag", "--help"],
        vec!["auth", "export", "--help"],
        vec!["auth", "import", "--help"],
        vec!["auth", "keepalive", "--help"],
        vec!["help", "auth", "keepalive"],
    ] {
        Command::new(assert_cmd::cargo::cargo_bin!("google-photos-web-cli"))
            .args(command)
            .assert()
            .success();
    }
}
#[test]
fn invalid_inputs_fail_before_accessing_keychain() {
    for args in [
        vec!["search"],
        vec!["search", "beach", "--limit", "0"],
        vec!["download", "../../secret"],
        vec!["inspect", "../../secret"],
        vec!["tag", "../../secret", "--face", "0", "--person", "Alice"],
        vec!["tag", "AF1QipSyntheticPhoto", "--person", "Alice"],
        vec!["tag", "AF1QipSyntheticPhoto", "--face", "0"],
        vec![
            "tag",
            "AF1QipSyntheticPhoto",
            "--face",
            "0",
            "--face-id",
            "x",
            "--person",
            "A",
        ],
        vec![
            "tag",
            "AF1QipSyntheticPhoto",
            "--face",
            "0",
            "--person",
            "A",
            "--person-id",
            "B",
        ],
        vec!["auth", "export"],
        vec!["upload"],
        vec!["upload", "a.jpg", "--create-album"],
        vec!["upload", "a.jpg", "--album", "A", "--album-id", "B"],
        vec!["upload", "a.jpg", "--album-id", "../../secret"],
        vec!["album-create"],
        vec!["album-create", "Trip", "../../secret"],
        vec!["album-rename", "New"],
        vec!["album-rename", "--album", "Old"],
        vec![
            "album-rename",
            "--album",
            "Old",
            "--album-id",
            "AF1QipX",
            "New",
        ],
        vec!["album-rename", "--album-id", "../../secret", "New"],
        vec!["album-rename", "--album", "Old", "  "],
        vec!["set-date", "AF1QipSyntheticPhoto"],
        vec!["set-date", "--date", "2026-11-22"],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--date",
            "2026-11-22",
            "--shift",
            "+1d",
        ],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--album",
            "A",
            "--date",
            "2026-11-22",
        ],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--shift",
            "+1d",
            "--keep-spacing",
        ],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--shift",
            "+1d",
            "--tz",
            "UTC",
        ],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--date",
            "2026-11-22",
            "--tz",
            "UTC",
            "--offset",
            "Z",
        ],
        vec!["set-date", "AF1QipSyntheticPhoto", "--date", "22/11/2026"],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--date",
            "2026-11-22",
            "--tz",
            "Mars/Base",
        ],
        vec![
            "set-date",
            "AF1QipSyntheticPhoto",
            "--date",
            "2026-11-22-05:00",
            "--offset",
            "Z",
        ],
        vec!["set-date", "AF1QipSyntheticPhoto", "--shift", "+1x"],
        vec!["set-date", "../../secret", "--date", "2026-11-22"],
        vec![
            "set-date",
            "--album-id",
            "../../secret",
            "--date",
            "2026-11-22",
        ],
        vec!["search-batch"],
        vec!["search-batch", "receipt", "--year", "24"],
        vec!["search-batch", "receipt", "--limit", "0"],
        vec!["search-batch", "receipt", "--delay-ms", "60001"],
        vec!["search-batch", "receipt", "--min-hits", "0"],
        vec!["search-batch", "--cache-only", "--no-cache"],
        vec!["search-batch", "receipt", "--cache-only", "--refresh"],
        vec![
            "search-batch",
            "receipt",
            "--from",
            "2024-12-31",
            "--to",
            "2024-01-01",
        ],
    ] {
        Command::new(assert_cmd::cargo::cargo_bin!("google-photos-web-cli"))
            .args(args)
            .assert()
            .failure();
    }
}

#[test]
fn detailed_help_documents_filters_pagination_metadata_and_session_refresh() {
    for (args, phrases) in [
        (
            vec!["help", "search"],
            vec![
                "Advanced filters:",
                "Examples:",
                "ADVANCED SEARCH OPTIONS:",
                "google-photos-web-cli search \"birthday cake\"",
                "--page-token",
                "--sort",
                "An incomplete search reports why it stopped and how to resume",
                "--all",
                "YYYY-MM-DD",
                "--location",
                "--tag",
            ],
        ),
        (
            vec!["help", "inspect"],
            vec![
                "filename",
                "caption",
                "lens",
                "latitude/longitude",
                "timezone",
                "every detected face",
            ],
        ),
        (
            vec!["help", "tag"],
            vec![
                "--dry-run",
                "--force",
                "--person-id",
                "--face-id",
                "already tagged",
                "google-photos-web-cli inspect",
            ],
        ),
        (
            vec!["auth", "keepalive", "--help"],
            vec![
                "Examples:",
                "google-photos-web-cli auth keepalive --quiet",
                "--quiet",
                "--session-file",
                "RotateCookies",
                "every ~10 minutes",
                "auth status",
                "__Secure-1PSIDTS",
                "never cookie values",
                "docs/SESSION_REFRESH.md",
            ],
        ),
        (
            vec!["help", "upload"],
            vec![
                "Examples:",
                "google-photos-web-cli upload IMG_0001.jpg --dry-run",
                "--album",
                "--album-id",
                "--create-album",
                "--dry-run",
                "--json",
                "duplicate",
                "media key",
                "SHA-1",
                "modified time",
                "never a duplicate",
            ],
        ),
        (
            vec!["help", "set-date"],
            vec![
                "Examples",
                "google-photos-web-cli set-date PHOTO_ID --date 2026-11-22T10:00 --dry-run",
                "--album",
                "--album-id",
                "--date",
                "--tz",
                "--offset",
                "--keep-spacing",
                "--shift",
                "--dry-run",
                "--json",
                "daylight saving",
                "whole seconds",
                "re-read",
                "Undo",
            ],
        ),
        (
            vec!["help", "album-create"],
            vec![
                "Examples:",
                "google-photos-web-cli album-create \"Trip 2026\" --dry-run",
                "--dry-run",
                "--json",
                "Never makes a duplicate",
                "case-sensitive",
            ],
        ),
        (
            vec!["help", "album-rename"],
            vec![
                "Examples:",
                "google-photos-web-cli album-rename --album \"Family Photos 2026\" \"Family Photos 2025\" --dry-run",
                "google-photos-web-cli album-rename --album-id ALBUM_ID",
                "WRITES",
                "case-sensitive",
                "several albums",
                "--allow-duplicate",
                "exit 1",
            ],
        ),
        (
            vec!["help", "search-batch"],
            vec![
                "Examples:",
                "google-photos-web-cli search-batch",
                "--query-file",
                "--year",
                "--sort",
                "--limit",
                "--delay-ms",
                "--max-seconds",
                "--from",
                "--to",
                "--min-hits",
                "--cache",
                "--cache-ttl-hours",
                "--refresh",
                "--cache-only",
                "--no-cache",
                "--json",
                "RESOURCE_EXHAUSTED",
                "2500",
            ],
        ),
        (
            vec!["help", "auth"],
            vec![
                "No single guaranteed expiry",
                "refresh token",
                "auth cookies",
                "auth export",
                "auth keepalive",
            ],
        ),
    ] {
        let out = Command::new(assert_cmd::cargo::cargo_bin!("google-photos-web-cli"))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        for phrase in phrases {
            assert!(text.contains(phrase), "help missing {phrase}");
        }
    }
}

fn bin() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("google-photos-web-cli"))
}

#[test]
fn short_long_and_help_subcommand_give_identical_top_level_help() {
    let help = |args: &[&str]| bin().args(args).output().unwrap().stdout;
    let long = help(&["--help"]);
    assert!(!long.is_empty());
    assert_eq!(long, help(&["-h"]));
    assert_eq!(long, help(&["help"]));
    let text = String::from_utf8(long).unwrap();
    assert!(text.contains("EXAMPLES:"));
    assert_eq!(text.matches("Usage:").count(), 1);
}

#[test]
fn bare_invocation_shows_help_and_keeps_failure_exit_code() {
    let out = bin().output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8(out.stderr).unwrap().contains("EXAMPLES:"));
}

#[test]
fn mistakes_point_to_command_help() {
    let out = bin().args(["auth", "export"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("google-photos-web-cli auth export --help"),
        "{err}"
    );
    let out = bin().arg("bogus").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8(out.stderr).unwrap().contains("--help"));
}

#[test]
fn album_add_requires_explicit_action_and_deduplicates_the_dry_run() {
    let base = [
        "album-add",
        "AF1QipExamplePhoto",
        "AF1QipExamplePhoto",
        "--album-id",
        "AF1QipExampleAlbum",
    ];
    bin().args(base).assert().code(2);
    bin()
        .args(base)
        .args(["--dry-run", "--yes"])
        .assert()
        .code(2);
    let output = bin()
        .args(base)
        .args(["--dry-run", "--json"])
        .assert()
        .success();
    let result: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(result["status"], "dry_run");
    assert_eq!(result["album_id"], "AF1QipExampleAlbum");
    assert_eq!(
        result["photo_ids"],
        serde_json::json!(["AF1QipExamplePhoto"])
    );
}

#[test]
fn upload_and_album_create_are_listed_as_writes_and_document_every_flag() {
    let text = String::from_utf8(bin().arg("--help").output().unwrap().stdout).unwrap();
    let writes = text
        .split("Change (writes to your library)")
        .nth(1)
        .unwrap();
    let writes = writes.split("EXAMPLES:").next().unwrap();
    assert!(writes.contains("upload FILE..."));
    assert!(writes.contains("album-create NAME"));
    assert!(writes.contains("album-rename NEW_TITLE"));
    let reads = text
        .split("Read (never changes your library)")
        .nth(1)
        .unwrap();
    let reads = reads.split("Change (writes").next().unwrap();
    assert!(!reads.contains("album-rename"));
    for (command, flags) in [
        (
            "upload",
            vec![
                "--album ",
                "--album-id",
                "--create-album",
                "--dry-run",
                "--json",
            ],
        ),
        ("album-create", vec!["--dry-run", "--json"]),
        (
            "album-rename",
            vec![
                "<NEW_TITLE>",
                "--album <ALBUM>",
                "--album-id <ALBUM_ID>",
                "--allow-duplicate",
                "--dry-run",
                "--json",
                "--session-file",
            ],
        ),
    ] {
        let help =
            String::from_utf8(bin().args([command, "--help"]).output().unwrap().stdout).unwrap();
        for flag in flags {
            assert!(help.contains(flag), "{command} help missing {flag}");
        }
    }
}

#[test]
fn upload_rejects_missing_and_non_media_files_before_signing_in() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, b"hello").unwrap();
    let missing = dir.path().join("missing.jpg");
    for path in [&text, &missing] {
        let out = bin()
            .env("GPHOTOS_SESSION_FILE", dir.path().join("none.env"))
            .env_remove("GPHOTOS_SESSION")
            .args(["upload", "--dry-run"])
            .arg(path)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
    }
}

#[test]
fn album_rename_rejects_bad_input_before_reading_a_session() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["album-rename", "--album-id", "../../secret", "New"],
        vec!["album-rename", "--album", "Old", ""],
    ] {
        let out = bin()
            .env("GPHOTOS_SESSION_FILE", dir.path().join("none.env"))
            .env_remove("GPHOTOS_SESSION")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!err.contains("session file"), "{args:?}: {err}");
    }
}

#[test]
fn summary_validates_arguments_and_missing_openrouter_key_before_browser() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["summary", "a", "--query", "b"],
        vec!["summary", "--date", "2026-12-04", "--from", "2026-12-01"],
        vec!["summary", "--from", "2026-12-10", "--to", "2026-12-01"],
        vec!["summary", "--zoom", "0.05"],
        vec!["summary", "--viewport", "bad"],
    ] {
        let out = bin()
            .env("GPHOTOS_SESSION_FILE", dir.path().join("none.env"))
            .env_remove("GPHOTOS_SESSION")
            .env_remove("OPENROUTER_API_KEY")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
    }

    let missing_key = bin()
        .env("GPHOTOS_SESSION_FILE", dir.path().join("none.env"))
        .env_remove("GPHOTOS_SESSION")
        .env_remove("OPENROUTER_API_KEY")
        .args(["summary", "--date", "2026-12-04"])
        .output()
        .unwrap();
    assert_eq!(missing_key.status.code(), Some(1));
    let stderr = String::from_utf8(missing_key.stderr).unwrap();
    assert!(stderr.contains("OPENROUTER_API_KEY"), "{stderr}");
}

#[test]
fn search_batch_cache_only_works_without_session_and_is_listed_as_read() {
    let text = String::from_utf8(bin().arg("--help").output().unwrap().stdout).unwrap();
    let reads = text
        .split("Read (never changes your library)")
        .nth(1)
        .unwrap()
        .split("Change (writes")
        .next()
        .unwrap();
    assert!(reads.contains("search-batch [QUERY]..."));

    let dir = tempfile::tempdir().unwrap();
    let cache_file = dir.path().join("search-cache.json");
    let cache = serde_json::json!({
        "version": 1,
        "updated_at": "2024-08-20T00:00:00Z",
        "queries": {
            "recent|30|receipt 2024": {
                "query": "receipt 2024",
                "sort": "recent",
                "limit": 30,
                "fetched_at": "2024-08-20T00:00:00Z",
                "complete": true,
                "stop_reason": "complete",
                "next_page_token": null,
                "item_ids": ["AF1QipOne", "AF1QipTwo"]
            },
            "recent|30|invoice 2024": {
                "query": "invoice 2024",
                "sort": "recent",
                "limit": 30,
                "fetched_at": "2024-08-20T00:00:00Z",
                "complete": true,
                "stop_reason": "complete",
                "next_page_token": null,
                "item_ids": ["AF1QipOne"]
            }
        },
        "items": {
            "AF1QipOne": {
                "id": "AF1QipOne",
                "filename": "receipt_01.jpg",
                "taken_at": "2024-05-10T10:00:00Z",
                "width": 1000,
                "height": 800,
                "media_type": "image",
                "url": "https://photos.google.com/u/0/photo/AF1QipOne",
                "matched_queries": ["invoice 2024", "receipt 2024"]
            },
            "AF1QipTwo": {
                "id": "AF1QipTwo",
                "filename": "receipt_02.jpg",
                "taken_at": "2023-11-01T10:00:00Z",
                "width": 1000,
                "height": 800,
                "media_type": "image",
                "url": "https://photos.google.com/u/0/photo/AF1QipTwo",
                "matched_queries": ["receipt 2024"]
            }
        }
    });
    std::fs::write(&cache_file, serde_json::to_vec_pretty(&cache).unwrap()).unwrap();

    let out = bin()
        .env("GPHOTOS_SESSION_FILE", dir.path().join("missing.env"))
        .env_remove("GPHOTOS_SESSION")
        .args([
            "search-batch",
            "--cache-only",
            "--cache",
            cache_file.to_str().unwrap(),
            "--from",
            "2024-01-01",
            "--to",
            "2024-12-31",
            "--min-hits",
            "2",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["cache_only"], true);
    assert_eq!(result["rate_limited"], false);
    assert_eq!(result["total_matched"], 1);
    assert_eq!(result["items"][0]["id"], "AF1QipOne");
    assert_eq!(result["items"][0]["hit_count"], 2);
}
