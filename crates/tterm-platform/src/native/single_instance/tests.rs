//! Unit tests for the single-instance lock and its launch forwarding.

use super::*;

fn test_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tterm-single-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("the test folder must be writable");
    dir
}

fn identifier(label: &str) -> String {
    format!("tterm-single-test-{label}-{}", uuid::Uuid::new_v4())
}

fn acquire(identifier: &str, dir: &Path, args: &[&str], cwd: &str) -> SingleInstanceOutcome {
    let args = args.iter().map(|arg| arg.to_string()).collect();
    acquire_single_instance(identifier, dir, args, cwd.to_string())
        .expect("the lock must be available")
}

fn primary(identifier: &str, dir: &Path) -> SingleInstanceGuard {
    match acquire(identifier, dir, &["tterm"], "/tmp") {
        SingleInstanceOutcome::Primary(guard) => guard,
        SingleInstanceOutcome::Forwarded => panic!("the first acquire must be primary"),
    }
}

fn is_forwarded(outcome: SingleInstanceOutcome) -> bool {
    matches!(outcome, SingleInstanceOutcome::Forwarded)
}

fn receive(receiver: &mut mpsc::UnboundedReceiver<SecondInstanceMessage>) -> SecondInstanceMessage {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a test runtime");
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), receiver.recv())
            .await
            .expect("the forwarded launch must arrive")
            .expect("the primary must still listen")
    })
}

#[test]
fn the_first_acquire_owns_the_endpoint() {
    let dir = test_dir();
    let id = identifier("first");
    let mut guard = primary(&id, &dir);
    let path = guard.endpoint_path().to_path_buf();
    assert!(path.exists(), "the endpoint file must be published");
    assert!(guard.take_receiver().is_some());
    assert!(guard.take_receiver().is_none());
    drop(guard);
    assert!(!path.exists(), "the endpoint file must be removed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_acquire_forwards_the_exact_launch() {
    let dir = test_dir();
    let id = identifier("forward");
    let mut guard = primary(&id, &dir);
    let mut receiver = guard
        .take_receiver()
        .expect("the primary receives launches");
    let args = vec![
        "tterm".to_string(),
        r#"C:\Users\someone 用户\a "quoted" folder"#.to_string(),
        "--flag=a b".to_string(),
        "line\nbreak".to_string(),
        String::new(),
        "中文".to_string(),
    ];
    let cwd = r#"C:\Users\someone 用户\projects "x""#.to_string();
    let outcome = acquire_single_instance(&id, &dir, args.clone(), cwd.clone())
        .expect("the second instance forwards its launch");
    assert!(is_forwarded(outcome));
    assert_eq!(
        receive(&mut receiver),
        SecondInstanceMessage {
            args: args.clone(),
            cwd: cwd.clone(),
        }
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dropping_the_guard_releases_the_identifier() {
    let dir = test_dir();
    let id = identifier("release");
    let guard = primary(&id, &dir);
    drop(guard);
    let again = acquire(&id, &dir, &["tterm"], "/tmp");
    match again {
        SingleInstanceOutcome::Primary(mut guard) => {
            assert!(guard.take_receiver().is_some());
        }
        SingleInstanceOutcome::Forwarded => panic!("the lock must be free again"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn different_identifiers_do_not_collide() {
    let dir = test_dir();
    let first_id = format!("com.stone.tTerm.check-{}", uuid::Uuid::new_v4());
    let second_id = format!("com.stone.tTerm.gpui-dev.check-{}", uuid::Uuid::new_v4());
    let mut first = primary(&first_id, &dir);
    let mut second = primary(&second_id, &dir);
    assert_ne!(first.endpoint_path(), second.endpoint_path());
    let mut first_receiver = first.take_receiver().expect("the first primary listens");
    let mut second_receiver = second.take_receiver().expect("the second primary listens");
    assert!(is_forwarded(acquire(&first_id, &dir, &["first"], "/first")));
    assert!(is_forwarded(acquire(
        &second_id,
        &dir,
        &["second"],
        "/second"
    )));
    assert_eq!(receive(&mut first_receiver).args, vec!["first"]);
    assert_eq!(receive(&mut second_receiver).args, vec!["second"]);
    drop(first);
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn endpoint_names_keep_identifiers_apart() {
    let release = "com.stone.tTerm";
    assert_eq!(endpoint_name(release), release.to_ascii_lowercase());
    assert_ne!(
        endpoint_name(release),
        endpoint_name(&format!("{release}.gpui-dev"))
    );
    assert_ne!(endpoint_name("a/b"), endpoint_name("a-b"));
    assert_eq!(endpoint_name("A B"), "a_20b");
    assert_eq!(endpoint_name("   "), "default");
    assert_eq!(
        endpoint_name(&format!("{release}.check-1")),
        format!("{release}.check-1").to_ascii_lowercase()
    );
}

#[test]
fn wire_messages_round_trip_every_byte() {
    let message = SecondInstanceMessage {
        args: vec![
            "plain".to_string(),
            "with spaces".to_string(),
            r#"with "quotes""#.to_string(),
            "中文 path".to_string(),
            "line\nbreak".to_string(),
            String::new(),
        ],
        cwd: r#"C:\Users\someone 用户\工作"#.to_string(),
    };
    let encoded = encode_message("token-123", &message).expect("the launch encodes");
    let decoded = decode_message(&encoded).expect("the launch decodes");
    assert_eq!(decoded.token, "token-123");
    assert_eq!(decoded.message, message);
    assert!(decode_message(b"not a launch").is_none());
    assert!(decode_message(&encoded[..encoded.len() - 1]).is_none());
}
