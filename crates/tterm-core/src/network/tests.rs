use super::*;
use crate::core::session::normalize_connection;
use tokio::{io::AsyncWriteExt, net::TcpListener};

#[test]
fn plans_have_no_shell_or_ssh_credentials() {
    for kind in [SessionKind::Telnet, SessionKind::RawTcp] {
        let mut options = PtyConnectionOptions {
            connection_type: Some(kind.as_str().into()),
            host: Some("[::1]".into()),
            username: Some("user".into()),
            password: Some("secret".into()),
            ..Default::default()
        };
        if kind == SessionKind::RawTcp {
            assert!(normalize_connection(Some(options.clone())).is_err());
            options.port = Some(9000);
        }
        let plan = normalize_connection(Some(options.clone())).unwrap();
        assert_eq!(plan.kind, kind);
        assert_eq!(plan.port, options.port.unwrap_or(23));
        assert_eq!(plan.host.as_deref(), Some("::1"));
        assert!(
            plan.password.is_none() && plan.username.is_none() && plan.terminal_shell.is_none()
        );
        assert!(
            !kind.capabilities().sftp
                && !kind.capabilities().shell
                && kind.capabilities().reconnect
        );
        options.port = Some(0);
        assert!(normalize_connection(Some(options.clone())).is_err());
        options.host = None;
        options.port = Some(23);
        assert!(normalize_connection(Some(options)).is_err());
    }
}

#[test]
fn fragmented_commands_negotiate_once_and_never_reach_the_screen() {
    let mut codec = Telnet::default();
    let mut reply = vec![];
    let wire = [
        b'a', 255, 251, 1, 255, 251, 1, 255, 253, 24, 255, 250, 24, 1, 255, 240, 255, 253, 222,
        255, 251, 222, 255, 255, b'\r', 0, b'b',
    ];
    let data: Vec<_> = wire
        .iter()
        .flat_map(|byte| codec.receive(&[*byte], &mut reply))
        .collect();
    assert_eq!(data, b"a\xff\rb");
    assert_eq!(
        reply,
        b"\xff\xfd\x01\xff\xfb\x18\xff\xfa\x18\x00xterm-256color\xff\xf0\xff\xfc\xde\xff\xfe\xde"
    );
    reply.clear();
    codec.receive(&[255, 252, 1, 255, 252, 1], &mut reply);
    assert_eq!(reply, [255, 254, 1]);
}

#[tokio::test]
async fn raw_socket_preserves_bytes_and_telnet_negotiates_window_changes() {
    for kind in [SessionKind::RawTcp, SessionKind::Telnet] {
        tokio::time::timeout(Duration::from_secs(5), exchange(kind))
            .await
            .unwrap();
    }
}

async fn exchange(kind: SessionKind) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::unbounded_channel();
    let (resize, sizes) = watch::channel((24, 80));
    let mut screen = vec![];
    let client = run(
        ("127.0.0.1", port),
        kind,
        rx,
        sizes,
        || {},
        |data| screen.extend(data),
    );
    let server = async {
        let (mut peer, _) = listener.accept().await.unwrap();
        peer.write_all(b"\xff\xfd\x1fhello").await.unwrap();
        if kind == SessionKind::Telnet {
            let mut answer = [0; 12];
            peer.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, [255, 251, 31, 255, 250, 31, 0, 80, 0, 24, 255, 240]);
            resize.send((42, 255)).unwrap();
            let mut update = [0; 10];
            peer.read_exact(&mut update).await.unwrap();
            assert_eq!(update, [255, 250, 31, 0, 255, 255, 0, 42, 255, 240]);
        }
        tx.send(b"\xff\r".to_vec()).unwrap();
        let expected: &[u8] = if kind == SessionKind::Telnet {
            b"\xff\xff\r\n"
        } else {
            b"\xff\r"
        };
        let mut received = vec![0; expected.len()];
        peer.read_exact(&mut received).await.unwrap();
        assert_eq!(received, expected);
    };
    let (result, ()) = tokio::join!(client, server);
    result.unwrap();
    let expected: &[u8] = if kind == SessionKind::Telnet {
        b"hello"
    } else {
        b"\xff\xfd\x1fhello"
    };
    assert_eq!(screen, expected);
}
