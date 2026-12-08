//! foss-rdp client core library.
//!
//! Drives a server connection: handshake, liveness, stream control, and
//! (from M1) the receive → decode → render loop. This crate is consumed by
//! the CLI binary in this package and, via `crates/ffi`, by the Flutter
//! clients on all five platforms.

use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::{FramedConnection, TransportError};
use std::time::Instant;
use thiserror::Error;

/// Client-side failures.
#[derive(Debug, Error)]
pub enum ClientError {
    #[error("transport: {0}")]
    Transport(#[from] TransportError),
    #[error("server speaks protocol v{0}, client speaks v{PROTOCOL_VERSION}")]
    VersionMismatch(u16),
    #[error("server error: {0}")]
    Server(String),
    #[error("unexpected server message: {0:?}")]
    Unexpected(ServerMessage),
    #[error("connection closed by server")]
    Closed,
}

/// A connection to a foss-rdp server.
pub struct Client {
    conn: FramedConnection,
    next_seq: u64,
    /// Name announced by the server in the handshake.
    pub server_name: String,
}

impl Client {
    /// Connect and complete the versioned handshake.
    pub async fn connect(addr: &str, client_name: &str) -> Result<Self, ClientError> {
        let mut conn = FramedConnection::connect(addr).await?;
        conn.send(&ClientMessage::Hello {
            version: PROTOCOL_VERSION,
            client_name: client_name.to_string(),
        })
        .await?;

        match conn.recv_message::<ServerMessage>().await? {
            Some(ServerMessage::Hello {
                version,
                server_name,
                ..
            }) => {
                if version != PROTOCOL_VERSION {
                    return Err(ClientError::VersionMismatch(version));
                }
                Ok(Self {
                    conn,
                    next_seq: 0,
                    server_name,
                })
            }
            Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
            Some(other) => Err(ClientError::Unexpected(other)),
            None => Err(ClientError::Closed),
        }
    }

    /// Round-trip ping; returns the RTT in milliseconds.
    pub async fn ping(&mut self) -> Result<u128, ClientError> {
        let seq = self.next_seq;
        self.next_seq += 1;

        let start = Instant::now();
        self.conn.send(&ClientMessage::Ping { seq }).await?;
        loop {
            match self.conn.recv_message::<ServerMessage>().await? {
                Some(ServerMessage::Pong { seq: echoed }) if echoed == seq => {
                    return Ok(start.elapsed().as_millis());
                }
                Some(ServerMessage::Error { message }) => {
                    return Err(ClientError::Server(message));
                }
                Some(_) => continue, // interleaved traffic; keep waiting for our pong
                None => return Err(ClientError::Closed),
            }
        }
    }

    /// Request a video stream for `display`. Errors with
    /// [`ClientError::Server`] until the streaming pipeline lands (M1).
    pub async fn request_stream(&mut self, display: u32) -> Result<(), ClientError> {
        self.conn
            .send(&ClientMessage::StartStream { display })
            .await?;
        match self.conn.recv_message::<ServerMessage>().await? {
            Some(ServerMessage::StreamStarted { .. }) => Ok(()),
            Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
            Some(other) => Err(ClientError::Unexpected(other)),
            None => Err(ClientError::Closed),
        }
    }

    /// Gracefully say goodbye to the server.
    pub async fn bye(&mut self) -> Result<(), ClientError> {
        self.conn.send(&ClientMessage::Bye).await?;
        Ok(())
    }
}
