use std::fs;
use std::path::{Path, PathBuf};

use super::{
    normalize_allowed_roots, validate_local_download_target, validate_local_upload_source,
};

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("canonical path")
}

fn allowed(dir: &Path) -> Vec<String> {
    vec![dir.to_string_lossy().into_owned()]
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn empty_allowlist_returns_an_actionable_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let source = dir.path().join("source.txt");
    fs::write(&source, "data").expect("write source");

    let upload_error =
        validate_local_upload_source(&path_string(&source), &[]).expect_err("upload denied");
    assert_eq!(
        upload_error,
        "No local directories are allowed for MCP file transfers. Ask the user to add an allowed folder under AI access (MCP) in tTerm's settings."
    );
    let download_error =
        validate_local_download_target(&path_string(&dir.path().join("target.txt")), &[], true)
            .expect_err("download denied");
    assert_eq!(download_error, upload_error);
}

#[test]
fn invalid_configured_roots_are_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let missing = dir.path().join("missing");
    let not_dir = dir.path().join("file.txt");
    fs::write(&not_dir, "not a directory").expect("write file");

    for roots in [allowed(&missing), allowed(&not_dir)] {
        let error = validate_local_download_target(
            &path_string(&dir.path().join("target.txt")),
            &roots,
            true,
        )
        .expect_err("invalid roots denied");
        assert!(
            error.contains("do not exist or are not directories"),
            "{error}"
        );
    }
    assert!(
        normalize_allowed_roots(&[
            "relative/folder".to_string(),
            path_string(&missing),
            path_string(&not_dir),
        ])
        .is_empty()
    );
}

#[test]
fn relative_empty_and_nul_paths_are_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let roots = allowed(dir.path());

    for bad in ["", "   "] {
        let error = validate_local_upload_source(bad, &roots).expect_err("empty upload denied");
        assert!(error.contains("must not be empty"), "{error}");
    }
    let relative_upload = validate_local_upload_source("relative/file.txt", &roots)
        .expect_err("relative upload denied");
    assert!(relative_upload.contains("absolute"), "{relative_upload}");
    let relative =
        validate_local_download_target("relative/file.txt", &roots, true).expect_err("relative");
    assert!(relative.contains("absolute"), "{relative}");

    let nul = format!("{}\0/file.txt", dir.path().display());
    let nul_error = validate_local_upload_source(&nul, &roots).expect_err("nul denied");
    assert!(nul_error.contains("NUL"), "{nul_error}");
}

#[test]
fn upload_accepts_a_regular_file_inside_an_allowed_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("allow");
    fs::create_dir(&root).expect("create root");
    let source = root.join("source.txt");
    fs::write(&source, "payload").expect("write source");

    let canonical_source = canonical(&source);
    let resolved =
        validate_local_upload_source(&path_string(&source), &allowed(&root)).expect("allowed");
    assert_eq!(resolved, canonical_source);
}

#[test]
fn upload_rejects_prefix_collisions_and_parent_traversal() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("allow");
    let sibling = dir.path().join("allow2");
    fs::create_dir(&root).expect("create root");
    fs::create_dir(&sibling).expect("create sibling");
    let outside = sibling.join("secret.txt");
    fs::write(&outside, "secret").expect("write outside file");

    let prefix_error =
        validate_local_upload_source(&path_string(&outside), &allowed(&root)).expect_err("prefix");
    assert!(
        prefix_error.contains("outside the allowed"),
        "{prefix_error}"
    );

    let traversal = root.join("..").join("allow2").join("secret.txt");
    let traversal_error = validate_local_upload_source(&path_string(&traversal), &allowed(&root))
        .expect_err("traversal");
    assert!(
        traversal_error.contains("outside the allowed"),
        "{traversal_error}"
    );
}

#[test]
fn download_accepts_new_files_and_requires_overwrite_for_existing_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("allow");
    fs::create_dir(&root).expect("create root");
    let canonical_root = canonical(&root);
    let target = root.join("target.txt");

    let fresh = validate_local_download_target(&path_string(&target), &allowed(&root), false)
        .expect("new target allowed");
    assert_eq!(fresh.parent_dir, canonical_root);
    assert_eq!(fresh.target_path, canonical_root.join("target.txt"));
    assert!(!fresh.exists);
    assert_eq!(fresh.existing_size, None);

    fs::write(&target, "hello").expect("write target");
    let overwrite_error =
        validate_local_download_target(&path_string(&target), &allowed(&root), false)
            .expect_err("existing target denied");
    assert!(
        overwrite_error.contains("overwrite: true"),
        "{overwrite_error}"
    );

    let replaced = validate_local_download_target(&path_string(&target), &allowed(&root), true)
        .expect("overwrite allowed");
    assert!(replaced.exists);
    assert_eq!(replaced.existing_size, Some(5));
    assert_eq!(replaced.target_path, canonical_root.join("target.txt"));
}

#[test]
fn download_rejects_directories_and_unresolved_components() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("allow");
    let outside = dir.path().join("outside");
    fs::create_dir(&root).expect("create root");
    fs::create_dir(&outside).expect("create outside");

    let existing_dir = root.join("folder");
    fs::create_dir(&existing_dir).expect("create folder");
    let directory_error =
        validate_local_download_target(&path_string(&existing_dir), &allowed(&root), true)
            .expect_err("directory denied");
    assert!(
        directory_error.contains("not a regular file"),
        "{directory_error}"
    );

    for trailing in [root.join("."), root.join("..")] {
        let error = validate_local_download_target(&path_string(&trailing), &allowed(&root), true)
            .expect_err("trailing component denied");
        assert!(error.contains("must name a file"), "{error}");
    }

    let traversal = root.join("..").join("outside").join("target.txt");
    let traversal_error =
        validate_local_download_target(&path_string(&traversal), &allowed(&root), true)
            .expect_err("traversal denied");
    assert!(
        traversal_error.contains("outside the allowed"),
        "{traversal_error}"
    );
}

#[cfg(unix)]
#[test]
fn symlinks_are_rejected_and_cannot_escape_the_allowlist() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("allow");
    let outside = dir.path().join("outside");
    fs::create_dir(&root).expect("create root");
    fs::create_dir(&outside).expect("create outside");
    let real_file = root.join("real.txt");
    fs::write(&real_file, "content").expect("write real file");

    let file_link = root.join("link.txt");
    symlink(&real_file, &file_link).expect("file symlink");
    let upload_error = validate_local_upload_source(&path_string(&file_link), &allowed(&root))
        .expect_err("symlink upload denied");
    assert!(upload_error.contains("symbolic link"), "{upload_error}");
    let download_error =
        validate_local_download_target(&path_string(&file_link), &allowed(&root), true)
            .expect_err("symlink target denied");
    assert!(download_error.contains("symbolic link"), "{download_error}");

    let secret = outside.join("secret.txt");
    fs::write(&secret, "secret").expect("write secret");
    symlink(&outside, root.join("escape")).expect("directory symlink");
    let escaped_upload = root.join("escape").join("secret.txt");
    let escaped_upload_error =
        validate_local_upload_source(&path_string(&escaped_upload), &allowed(&root))
            .expect_err("escaped upload denied");
    assert!(
        escaped_upload_error.contains("outside the allowed"),
        "{escaped_upload_error}"
    );
    let escaped_download = root.join("escape").join("target.txt");
    let escaped_download_error =
        validate_local_download_target(&path_string(&escaped_download), &allowed(&root), true)
            .expect_err("escaped download denied");
    assert!(
        escaped_download_error.contains("outside the allowed"),
        "{escaped_download_error}"
    );
}
