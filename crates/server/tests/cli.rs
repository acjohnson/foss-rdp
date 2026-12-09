use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::FramedConnection;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::net::TcpStream;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn help_version_and_invalid_arguments() {
    let binary = env!("CARGO_BIN_EXE_foss-rdp-server");
    let help = Command::new(binary).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--fps"));
    let version = Command::new(binary).arg("--version").output().unwrap();
    assert!(version.status.success());
    let bad = Command::new(binary).args(["--fps", "0"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--fps"));
}

#[tokio::test]
async fn listen_port_and_name_are_applied() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);
    let _server = Server(
        Command::new(env!("CARGO_BIN_EXE_foss-rdp-server"))
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port,
                "--name",
                "configured",
                "--fps",
                "12",
                "--bitrate",
                "1000000",
                "--no-input",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    tokio::time::timeout(Duration::from_secs(15), async {
        let stream = loop {
            match TcpStream::connect(format!("127.0.0.1:{port}")).await {
                Ok(stream) => break stream,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
        let mut client = FramedConnection::from_stream(stream);
        client.send(&ClientMessage::Hello { version: PROTOCOL_VERSION, client_name: "cli-test".into() }).await.unwrap();
        let hello = client.recv_message::<ServerMessage>().await.unwrap();
        assert!(matches!(hello, Some(ServerMessage::Hello { server_name, .. }) if server_name == "configured"));
        client.send(&ClientMessage::Bye).await.unwrap();
    }).await.expect("server did not start on configured port");
}
