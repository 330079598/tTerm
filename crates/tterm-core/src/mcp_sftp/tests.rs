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
