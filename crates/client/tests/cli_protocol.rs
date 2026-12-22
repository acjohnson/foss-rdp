use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::FramedConnection;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::net::TcpListener;

#[test]
fn help_version_and_invalid_arguments() {
    let binary = env!("CARGO_BIN_EXE_foss-rdp-client");
    let help = Command::new(binary).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--display"));
    let version = Command::new(binary).arg("--version").output().unwrap();
    assert!(version.status.success());
    let bad = Command::new(binary)
        .args(["--frames", "0"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--frames"));
}

#[tokio::test]
async fn smoke_options_reach_the_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let child = Command::new(env!("CARGO_BIN_EXE_foss-rdp-client"))
        .args([
            "127.0.0.1",
            "--port",
            &port,
            "--display",
            "7",
            "--name",
            "cli-test",
            "--smoke",
            "--pings",
            "2",
            "--timeout",
            "10",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut connection = FramedConnection::from_stream(stream);
        let hello = connection.recv_message::<ClientMessage>().await.unwrap();
        assert!(matches!(hello, Some(ClientMessage::Hello { client_name, .. }) if client_name == "cli-test"));
        connection.send(&ServerMessage::Hello { version: PROTOCOL_VERSION, server_name: "test".into(), auth_required: false, audio: None, resumption: None, clipboard: None, }).await.unwrap();
        for _ in 0..2 {
            let Some(ClientMessage::Ping { seq }) = connection.recv_message::<ClientMessage>().await.unwrap() else { panic!("expected ping") };
            connection.send(&ServerMessage::Pong { seq }).await.unwrap();
        }
        assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::StartStream { display: 7 })));
        connection.send(&ServerMessage::Error { message: "no desktop in test".into() }).await.unwrap();
        assert!(matches!(connection.recv_message::<ClientMessage>().await.unwrap(), Some(ClientMessage::Bye)));
        let result = tokio::task::spawn_blocking(move || child.wait_with_output()).await.unwrap().unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        assert!(String::from_utf8_lossy(&result.stdout).contains("ping 2"));
    }).await.expect("client smoke test timed out");
}
