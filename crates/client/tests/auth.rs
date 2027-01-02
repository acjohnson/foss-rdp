//! The `Auth` handshake step, driven through the real CLI binary.
//!
//! The server-side gate is covered in `crates/server`; these tests prove the
//! viewer presents the token from `--auth-token-file`, refuses to run without
//! one when the server demands it, and reports a rejection instead of hanging.

use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::FramedConnection;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::net::TcpListener;

fn token_file(name: &str, contents: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "foss-rdp-client-auth-{}-{name}.token",
        std::process::id()
    ));
    std::fs::write(&path, contents).unwrap();
    path
}

fn server_hello(auth_required: bool) -> ServerMessage {
    ServerMessage::Hello {
        version: PROTOCOL_VERSION,
        server_name: "auth-test".into(),
        auth_required,
        audio: None,
        resumption: None,
        clipboard: None,
    }
}

fn spawn_client(port: &str, token: Option<&PathBuf>) -> std::process::Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_foss-rdp-client"));
    command.args([
        "127.0.0.1",
        "--port",
        port,
        "--smoke",
        "--pings",
        "1",
        "--timeout",
        "10",
    ]);
    if let Some(token) = token {
        command.args(["--auth-token-file", token.to_str().unwrap()]);
    }
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[tokio::test]
async fn the_cli_presents_the_configured_token_and_streams() {
    let token = token_file("accepted", "shared-secret\n");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let child = spawn_client(&port, Some(&token));

    tokio::time::timeout(Duration::from_secs(30), async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut connection = FramedConnection::from_stream(stream);
        assert!(matches!(
            connection.recv_message::<ClientMessage>().await.unwrap(),
            Some(ClientMessage::Hello { .. })
        ));
        connection.send(&server_hello(true)).await.unwrap();
        match connection.recv_message::<ClientMessage>().await.unwrap() {
            // The trailing newline in the file is not part of the token.
            Some(ClientMessage::Auth { token: presented }) => {
                assert_eq!(presented, "shared-secret")
            }
            other => panic!("expected an auth message, got {other:?}"),
        }
        connection
            .send(&ServerMessage::AuthOk {
                session_id: "session-1".into(),
            })
            .await
            .unwrap();
        let Some(ClientMessage::Ping { seq }) =
            connection.recv_message::<ClientMessage>().await.unwrap()
        else {
            panic!("expected a ping after authentication");
        };
        connection.send(&ServerMessage::Pong { seq }).await.unwrap();
        assert!(matches!(
            connection.recv_message::<ClientMessage>().await.unwrap(),
            Some(ClientMessage::StartStream { .. })
        ));
        connection
            .send(&ServerMessage::Error {
                message: "no desktop in test".into(),
            })
            .await
            .unwrap();
        assert!(matches!(
            connection.recv_message::<ClientMessage>().await.unwrap(),
            Some(ClientMessage::Bye)
        ));
        let result = tokio::task::spawn_blocking(move || child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    })
    .await
    .unwrap();
    std::fs::remove_file(token).ok();
}

#[tokio::test]
async fn a_missing_token_fails_before_any_command() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let child = spawn_client(&port, None);

    tokio::time::timeout(Duration::from_secs(30), async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut connection = FramedConnection::from_stream(stream);
        assert!(matches!(
            connection.recv_message::<ClientMessage>().await.unwrap(),
            Some(ClientMessage::Hello { .. })
        ));
        connection.send(&server_hello(true)).await.unwrap();
        // Nothing may follow: the client has no token to present.
        assert!(connection
            .recv_message::<ClientMessage>()
            .await
            .unwrap()
            .is_none());
        let result = tokio::task::spawn_blocking(move || child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("--auth-token-file"), "{stderr}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_rejected_token_is_reported_not_hung() {
    let token = token_file("rejected", "stale-secret");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let child = spawn_client(&port, Some(&token));

    tokio::time::timeout(Duration::from_secs(30), async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut connection = FramedConnection::from_stream(stream);
        assert!(matches!(
            connection.recv_message::<ClientMessage>().await.unwrap(),
            Some(ClientMessage::Hello { .. })
        ));
        connection.send(&server_hello(true)).await.unwrap();
        assert!(matches!(
            connection.recv_message::<ClientMessage>().await.unwrap(),
            Some(ClientMessage::Auth { .. })
        ));
        connection
            .send(&ServerMessage::AuthDenied {
                reason: "invalid auth token".into(),
            })
            .await
            .unwrap();
        let result = tokio::task::spawn_blocking(move || child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("invalid auth token"), "{stderr}");
    })
    .await
    .unwrap();
    std::fs::remove_file(token).ok();
}
