//! foss-rdp server daemon.
//!
//! Scaffold stage: accepts connections, performs the versioned handshake,
//! answers liveness pings, and reports clearly that the streaming pipeline
//! is not implemented yet. The capture → encode → send loop lands with M1
//! (see `ARCHITECTURE.md` §9).

use std::env;

use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::{FramedConnection, TransportError};
use tokio::net::TcpListener;
use tokio::net::TcpStream;
use tracing::{info, warn};

/// Default listen address: all interfaces, port 4891.
/// Override with `FOSS_RDP_ADDR=host:port`.
const DEFAULT_ADDR: &str = "0.0.0.0:4891";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            env::var("RUST_LOG").unwrap_or_else(|_| "foss_rdp_server=info,info".to_string()),
        )
        .init();

    let addr = env::var("FOSS_RDP_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_string());
    let listener = TcpListener::bind(&addr).await?;
    info!("foss-rdp server listening on {addr}");

    loop {
        let (stream, peer) = listener.accept().await?;
        tokio::spawn(async move {
            if let Err(err) = handle_client(stream).await {
                warn!("connection from {peer} ended with error: {err}");
            } else {
                info!("connection from {peer} closed");
            }
        });
    }
}

/// Serve one client connection: handshake, then the session loop.
async fn handle_client(stream: TcpStream) -> Result<(), TransportError> {
    let mut conn = FramedConnection::from_stream(stream);

    // --- Handshake -----------------------------------------------------
    match conn.recv_message::<ClientMessage>().await? {
        Some(ClientMessage::Hello {
            version,
            client_name,
        }) => {
            info!("hello from client '{client_name}' (protocol v{version})");
            if version != PROTOCOL_VERSION {
                conn.send(&ServerMessage::Error {
                    message: format!(
                        "unsupported protocol version {version}; server speaks v{PROTOCOL_VERSION}"
                    ),
                })
                .await?;
                return Ok(());
            }
            conn.send(&ServerMessage::Hello {
                version: PROTOCOL_VERSION,
                server_name: server_name(),
                // Pairing/token authentication is planned (ARCHITECTURE.md §5).
                auth_required: false,
            })
            .await?;
        }
        other => {
            warn!("expected hello as first message, got: {other:?}");
            conn.send(&ServerMessage::Error {
                message: "expected hello as first message".into(),
            })
            .await?;
            return Ok(());
        }
    }

    // --- Session loop --------------------------------------------------
    while let Some(msg) = conn.recv_message::<ClientMessage>().await? {
        match msg {
            ClientMessage::Ping { seq } => {
                conn.send(&ServerMessage::Pong { seq }).await?;
            }
            ClientMessage::StartStream {
                display: display_index,
            } => {
                // Capture → encode pipeline lands in M1 (ARCHITECTURE.md §9).
                warn!(
                    "start_stream(display={}) requested but streaming is not implemented yet",
                    display_index
                );
                conn.send(&ServerMessage::Error {
                    message: "streaming pipeline not implemented yet (scaffold)".into(),
                })
                .await?;
            }
            ClientMessage::StopStream => {
                conn.send(&ServerMessage::StreamStopped).await?;
            }
            ClientMessage::Input { event } => {
                // Input routing arrives with the streaming pipeline (M1).
                tracing::debug!("input event (ignored for now): {event:?}");
            }
            ClientMessage::Auth { .. } => {
                conn.send(&ServerMessage::AuthDenied {
                    reason: "authentication not implemented yet (scaffold)".into(),
                })
                .await?;
            }
            ClientMessage::Hello { .. } => {
                warn!("duplicate hello ignored");
            }
            ClientMessage::Bye => {
                conn.send(&ServerMessage::Bye).await?;
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Server display name: hostname, falling back to a generic label.
fn server_name() -> String {
    env::var("FOSS_RDP_NAME")
        .or_else(|_| env::var("HOSTNAME"))
        .or_else(|_| env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "foss-rdp server".into())
}
