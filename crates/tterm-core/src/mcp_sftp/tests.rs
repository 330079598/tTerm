use super::ops::{
    binary_content_error, effective_max_bytes, list_path, looks_binary, prepare_entries,
    required_path,
};
use super::{MAX_READ_BYTES, MIN_READ_BYTES, McpSftpEntry, McpSftpEntryKind};

fn entry(name: &str, kind: McpSftpEntryKind) -> McpSftpEntry {
    McpSftpEntry {
        name: name.to_string(),
        kind,
        size: 0,
        permissions: None,
        modified_at: None,
        symlink_target: None,
    }
}

#[test]
fn list_defaults_an_empty_path_to_dot_and_other_paths_are_trimmed() {
    assert_eq!(list_path(""), ".");
    assert_eq!(list_path("   "), ".");
    assert_eq!(list_path(" /var/log "), "/var/log");
}

#[test]
fn stat_and_read_require_a_non_empty_path() {
    assert_eq!(
        required_path(" /etc/hosts ", "sftp_stat").unwrap(),
        "/etc/hosts"
    );
    for path in ["", "   "] {
        let error = required_path(path, "sftp_read").unwrap_err();
        assert!(error.contains("remote path is required"), "{error}");
        assert!(error.contains("sftp_read"), "{error}");
    }
}

#[test]
fn read_budget_is_clamped_to_one_byte_through_one_mebibyte() {
    assert_eq!(effective_max_bytes(0), MIN_READ_BYTES);
    assert_eq!(effective_max_bytes(4096), 4096);
    assert_eq!(effective_max_bytes(MAX_READ_BYTES), MAX_READ_BYTES);
    assert_eq!(effective_max_bytes(MAX_READ_BYTES + 1), MAX_READ_BYTES);
    assert_eq!(MAX_READ_BYTES, 1_048_576);
}

#[test]
fn binary_detection_uses_the_nul_byte_ratio() {
    assert!(!looks_binary(b""));
    assert!(!looks_binary(b"hello\nworld\n"));
    assert!(!looks_binary("中文文本".as_bytes()));
    assert!(!looks_binary(&{
        let mut bytes = vec![b'a'; 100];
        bytes[0] = 0;
        bytes
    }));
    assert!(looks_binary(&{
        let mut bytes = vec![b'a'; 100];
        bytes[..11].fill(0);
        bytes
    }));
    assert!(looks_binary(b"\0abc"));
    assert!(looks_binary(&[0; 512]));
}

#[test]
fn binary_refusal_explains_the_path_and_offset() {
    let error = binary_content_error("/var/log/app.bin", 64);
    assert!(error.contains("/var/log/app.bin"), "{error}");
    assert!(error.contains("offset 64"), "{error}");
    assert!(error.contains("binary"), "{error}");
    assert!(error.contains("text files"), "{error}");
}

#[test]
fn hidden_entries_are_filtered_and_directories_sort_first() {
    let entries = vec![
        entry("zeta.txt", McpSftpEntryKind::File),
        entry(".env", McpSftpEntryKind::File),
        entry("Alpha", McpSftpEntryKind::Directory),
        entry("beta", McpSftpEntryKind::Directory),
        entry("link", McpSftpEntryKind::Symlink),
    ];
    let (visible, truncated) = prepare_entries(entries.clone(), false, 10);
    assert!(!truncated);
    let names: Vec<&str> = visible.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "beta", "link", "zeta.txt"]);

    let (with_hidden, truncated) = prepare_entries(entries, true, 10);
    assert!(!truncated);
    assert!(with_hidden.iter().any(|entry| entry.name == ".env"));
}

#[test]
fn listing_limit_truncates_after_filtering_and_reports_more_entries() {
    let entries = vec![
        entry("a", McpSftpEntryKind::File),
        entry(".hidden", McpSftpEntryKind::File),
        entry("b", McpSftpEntryKind::File),
        entry("c", McpSftpEntryKind::File),
    ];
    let (visible, truncated) = prepare_entries(entries, false, 2);
    assert!(truncated);
    let names: Vec<&str> = visible.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);

    let (all_visible, not_truncated) = prepare_entries(
        vec![
            entry("a", McpSftpEntryKind::File),
            entry("b", McpSftpEntryKind::File),
        ],
        false,
        2,
    );
    assert!(!not_truncated);
    assert_eq!(all_visible.len(), 2);
}

#[test]
fn entry_kind_labels_match_the_mcp_wire_names() {
    assert_eq!(McpSftpEntryKind::File.as_str(), "file");
    assert_eq!(McpSftpEntryKind::Directory.as_str(), "directory");
    assert_eq!(McpSftpEntryKind::Symlink.as_str(), "symlink");
    assert_eq!(McpSftpEntryKind::Other.as_str(), "other");
}

mod write_ops {
    use super::super::write::{
        MAX_WRITE_BYTES, NEW_FILE_MODE, mkdir, prepare_write, remove, rename, write,
    };
    use super::super::write_types::SftpWriteInput;
    use crate::sftp::internal::transfer::test_server::{ServerOptions, TestServer};
    use std::sync::{Arc, Mutex};

    fn new_file_input(path: &str, content: &str) -> SftpWriteInput {
        SftpWriteInput {
            path: path.to_string(),
            content: content.to_string(),
            create_only: false,
            expected_mtime: None,
            baseline: super::super::write_types::SftpWriteBaseline {
                exists: false,
                size: 0,
                modified_at: None,
            },
        }
    }

    #[tokio::test]
    async fn prepare_write_previews_existing_text_and_reports_a_new_file() {
        let server = TestServer::start(ServerOptions::default()).await;
        std::fs::write(server.root().join("notes.txt"), "old\n").expect("write file");
        let sftp = server.sftp_session().await;

        let existing = prepare_write(&sftp, "/notes.txt", false, None)
            .await
            .expect("prepare existing");
        assert_eq!(existing.path, "/notes.txt");
        assert!(existing.baseline.exists);
        assert_eq!(existing.baseline.size, 4);
        assert_eq!(existing.previous_text.as_deref(), Some("old\n"));

        let created = prepare_write(&sftp, "/new.txt", false, None)
            .await
            .expect("prepare new");
        assert_eq!(created.path, "/new.txt");
        assert!(!created.baseline.exists);
        assert!(created.previous_text.is_none());
    }

    #[tokio::test]
    async fn a_new_file_is_created_with_mode_0644() {
        let opens = Arc::new(Mutex::new(Vec::new()));
        let server = TestServer::start(ServerOptions {
            recorded_open_modes: Some(Arc::clone(&opens)),
            ..ServerOptions::default()
        })
        .await;
        let sftp = server.sftp_session().await;
        let outcome = write(&sftp, new_file_input("/new.txt", "hello\n"))
            .await
            .expect("write new file");
        assert!(outcome.created);
        assert_eq!(outcome.bytes_written, 6);
        assert_eq!(outcome.size, 6);
        assert_eq!(
            std::fs::read_to_string(server.root().join("new.txt")).expect("read file"),
            "hello\n"
        );
        let modes = opens.lock().expect("opens");
        assert!(
            modes
                .iter()
                .any(|(path, mode)| path == "/new.txt" && *mode == Some(NEW_FILE_MODE))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn writing_an_existing_file_preserves_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let server = TestServer::start(ServerOptions::default()).await;
        let path = server.root().join("script.sh");
        std::fs::write(&path, "old\n").expect("write file");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("set mode");
        let sftp = server.sftp_session().await;
        let preview = prepare_write(&sftp, "/script.sh", false, None)
            .await
            .expect("prepare");
        let outcome = write(
            &sftp,
            SftpWriteInput {
                path: "/script.sh".to_string(),
                content: "new\n".to_string(),
                create_only: false,
                expected_mtime: None,
                baseline: preview.baseline,
            },
        )
        .await
        .expect("overwrite");
        assert!(!outcome.created);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "new\n");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o600);
    }

    #[tokio::test]
    async fn create_only_refuses_an_existing_path() {
        let server = TestServer::start(ServerOptions::default()).await;
        std::fs::write(server.root().join("exists.txt"), "old\n").expect("write file");
        let sftp = server.sftp_session().await;
        let error = prepare_write(&sftp, "/exists.txt", true, None)
            .await
            .expect_err("create_only must fail");
        assert!(error.contains("create_only"), "{error}");
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(server.root().join("exists.txt")).expect("read"),
            "old\n"
        );
    }

    #[tokio::test]
    async fn expected_mtime_mismatch_refuses_the_write() {
        let server = TestServer::start(ServerOptions::default()).await;
        std::fs::write(server.root().join("notes.txt"), "old\n").expect("write file");
        let sftp = server.sftp_session().await;
        let preview = prepare_write(&sftp, "/notes.txt", false, None)
            .await
            .expect("prepare");
        let wrong = preview
            .baseline
            .modified_at
            .map(|seconds| seconds.saturating_add(60))
            .unwrap_or(60);
        let error = prepare_write(&sftp, "/notes.txt", false, Some(wrong))
            .await
            .expect_err("prepare expected mtime mismatch");
        assert!(error.contains("expected_mtime"), "{error}");
        assert!(error.contains("modification time"), "{error}");

        let error = write(
            &sftp,
            SftpWriteInput {
                path: "/notes.txt".to_string(),
                content: "new\n".to_string(),
                create_only: false,
                expected_mtime: Some(wrong),
                baseline: preview.baseline,
            },
        )
        .await
        .expect_err("commit expected mtime mismatch");
        assert!(error.contains("expected_mtime"), "{error}");
        assert_eq!(
            std::fs::read_to_string(server.root().join("notes.txt")).expect("read"),
            "old\n"
        );
    }

    #[tokio::test]
    async fn a_baseline_change_between_preview_and_commit_refuses_the_write() {
        let server = TestServer::start(ServerOptions::default()).await;
        let path = server.root().join("notes.txt");
        std::fs::write(&path, "old\n").expect("write file");
        let sftp = server.sftp_session().await;
        let preview = prepare_write(&sftp, "/notes.txt", false, None)
            .await
            .expect("prepare");
        std::fs::write(&path, "someone else changed this\n").expect("change file");

        let error = write(
            &sftp,
            SftpWriteInput {
                path: "/notes.txt".to_string(),
                content: "mine\n".to_string(),
                create_only: false,
                expected_mtime: None,
                baseline: preview.baseline,
            },
        )
        .await
        .expect_err("baseline change must fail");
        assert!(error.contains("changed"), "{error}");
        assert!(error.contains("sftp_read"), "{error}");
        assert!(error.contains("again"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "someone else changed this\n"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn writing_a_symlink_is_refused_without_touching_its_target() {
        use std::os::unix::fs::symlink;
        let server = TestServer::start(ServerOptions::default()).await;
        let target = server.root().join("target.txt");
        std::fs::write(&target, "target\n").expect("write target");
        symlink("target.txt", server.root().join("link.txt")).expect("create symlink");
        let sftp = server.sftp_session().await;

        let error = prepare_write(&sftp, "/link.txt", false, None)
            .await
            .expect_err("symlink prepare must fail");
        assert!(error.contains("symlink"), "{error}");
        assert!(error.contains("never replaces or follows"), "{error}");

        let preview = prepare_write(&sftp, "/target.txt", false, None)
            .await
            .expect("prepare target");
        std::fs::remove_file(&target).expect("remove target");
        std::fs::write(server.root().join("other.txt"), "other\n").expect("write other");
        symlink("other.txt", &target).expect("replace target with symlink");
        let error = write(
            &sftp,
            SftpWriteInput {
                path: "/target.txt".to_string(),
                content: "new\n".to_string(),
                create_only: false,
                expected_mtime: None,
                baseline: preview.baseline,
            },
        )
        .await
        .expect_err("symlink commit must fail");
        assert!(error.contains("symlink"), "{error}");
        assert_eq!(
            std::fs::read_to_string(server.root().join("other.txt")).expect("read other"),
            "other\n"
        );
    }

    #[tokio::test]
    async fn binary_and_oversized_content_are_refused() {
        let server = TestServer::start(ServerOptions::default()).await;
        let sftp = server.sftp_session().await;
        let error = write(&sftp, new_file_input("/binary.bin", "bad\0text"))
            .await
            .expect_err("binary content must fail");
        assert!(error.contains("binary"), "{error}");
        assert!(!server.root().join("binary.bin").exists());

        let huge = "x".repeat(MAX_WRITE_BYTES + 1);
        let error = write(&sftp, new_file_input("/huge.txt", &huge))
            .await
            .expect_err("oversized content must fail");
        assert!(error.contains("above the"), "{error}");
        assert!(!server.root().join("huge.txt").exists());
    }

    #[tokio::test]
    async fn mkdir_creates_one_directory_and_fails_when_it_exists() {
        let server = TestServer::start(ServerOptions::default()).await;
        let sftp = server.sftp_session().await;
        let outcome = mkdir(&sftp, "/folder").await.expect("mkdir");
        assert_eq!(outcome.path, "/folder");
        assert!(server.root().join("folder").is_dir());
        let error = mkdir(&sftp, "/folder").await.expect_err("existing dir");
        assert!(error.contains("already exists"), "{error}");
        let error = mkdir(&sftp, "/missing/child")
            .await
            .expect_err("missing parent");
        assert!(error.contains("Failed to create directory"), "{error}");
        assert!(!server.root().join("missing").exists());
    }

    #[tokio::test]
    async fn remove_refuses_non_empty_directories_and_dangerous_paths() {
        let server = TestServer::start(ServerOptions::default()).await;
        std::fs::create_dir(server.root().join("full")).expect("dir");
        std::fs::write(server.root().join("full/file.txt"), "data").expect("file");
        std::fs::create_dir(server.root().join("empty")).expect("empty dir");
        std::fs::write(server.root().join("solo.txt"), "data").expect("solo file");
        let sftp = server.sftp_session().await;

        let error = remove(&sftp, "/full").await.expect_err("non-empty dir");
        assert!(error.contains("non-empty"), "{error}");
        assert!(error.contains("empty directories"), "{error}");
        assert!(server.root().join("full/file.txt").exists());
        for path in ["/", ".", "..", "", " / "] {
            let error = remove(&sftp, path).await.expect_err("dangerous path");
            assert!(error.contains("dangerous"), "{path}: {error}");
        }
        remove(&sftp, "/empty").await.expect("remove empty dir");
        assert!(!server.root().join("empty").exists());
        remove(&sftp, "/solo.txt").await.expect("remove file");
        assert!(!server.root().join("solo.txt").exists());
    }

    #[tokio::test]
    async fn rename_refuses_an_existing_destination_and_dangerous_paths() {
        let server = TestServer::start(ServerOptions::default()).await;
        std::fs::write(server.root().join("source.txt"), "source").expect("source");
        std::fs::write(server.root().join("dest.txt"), "dest").expect("dest");
        let sftp = server.sftp_session().await;

        let error = rename(&sftp, "/source.txt", "/dest.txt")
            .await
            .expect_err("existing destination");
        assert!(error.contains("destination"), "{error}");
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(server.root().join("source.txt")).expect("source"),
            "source"
        );
        assert_eq!(
            std::fs::read_to_string(server.root().join("dest.txt")).expect("dest"),
            "dest"
        );
        for (source, destination) in [("/", "/new.txt"), ("/source.txt", ".."), ("", "/new.txt")] {
            let error = rename(&sftp, source, destination)
                .await
                .expect_err("dangerous path");
            assert!(
                error.contains("dangerous"),
                "{source}->{destination}: {error}"
            );
        }
        let outcome = rename(&sftp, "/source.txt", "/moved.txt")
            .await
            .expect("rename");
        assert_eq!(outcome.source, "/source.txt");
        assert_eq!(outcome.destination, "/moved.txt");
        assert!(!server.root().join("source.txt").exists());
        assert_eq!(
            std::fs::read_to_string(server.root().join("moved.txt")).expect("moved"),
            "source"
        );
    }
}
