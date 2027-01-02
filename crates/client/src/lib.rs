//! foss-rdp client core library.
//!
//! Drives a server connection: handshake, liveness, stream control, and
//! (from M1) the receive → decode → render loop. This crate is consumed by
//! the CLI binary in this package and, via `crates/ffi`, by the Flutter
//! clients on all five platforms.

use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use foss_rdp_transport::{FramedConnection, FramedReader, FramedWriter, TransportError};
use std::time::Instant;
use thiserror::Error;

/// Client-side failures.
///
/// `Debug` deliberately renders the `Display` text: the CLI reports failures by
/// returning this from `main`, which prints the `Debug` form, and an operator
/// needs "server requires an auth token; pass --auth-token-file" rather than a
/// variant name.
#[derive(Error)]
pub enum ClientError {
    #[error("transport: {0}")]
    Transport(#[from] TransportError),
    #[error("server speaks protocol v{0}, client speaks v{PROTOCOL_VERSION}")]
    VersionMismatch(u16),
    #[error("server error: {0}")]
    Server(String),
    #[error("server requires an auth token; pass --auth-token-file")]
    AuthRequired,
    #[error("server rejected the auth token: {0}")]
    AuthDenied(String),
    #[error("unexpected server message: {0:?}")]
    Unexpected(ServerMessage),
    #[error("connection closed by server")]
    Closed,
}

impl std::fmt::Debug for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, formatter)
    }
}

/// Parameters of a started stream (from the server's `StreamStarted`).
#[derive(Debug, Clone)]
pub struct StreamInfo {
    pub session_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
}

/// A connection to a foss-rdp server.
pub struct Client {
    conn: FramedConnection,
    next_seq: u64,
    /// Name announced by the server in the handshake.
    pub server_name: String,
    pub audio_format: Option<String>,
    clipboard_supported: bool,
    /// Private to this viewer; never include in diagnostics or persist to disk.
    pub(crate) resume_token: Option<String>,
}

impl Client {
    /// Connect and complete the versioned handshake.
    pub async fn connect(addr: &str, client_name: &str) -> Result<Self, ClientError> {
        Self::connect_with_auth(addr, client_name, None).await
    }

    /// Connect, presenting `token` when the server demands authentication.
    ///
    /// A server that sets `auth_required` accepts no command before `Auth`
    /// succeeds, so a missing token is reported before anything is requested.
    pub async fn connect_with_auth(
        addr: &str,
        client_name: &str,
        token: Option<&str>,
    ) -> Result<Self, ClientError> {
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
                auth_required,
                audio,
                resumption,
                clipboard,
            }) => {
                if version != PROTOCOL_VERSION {
                    return Err(ClientError::VersionMismatch(version));
                }
                if auth_required {
                    let token = token.ok_or(ClientError::AuthRequired)?;
                    conn.send(&ClientMessage::Auth {
                        token: token.to_string(),
                    })
                    .await?;
                    match conn.recv_message::<ServerMessage>().await? {
                        Some(ServerMessage::AuthOk { .. }) => {}
                        Some(ServerMessage::AuthDenied { reason }) => {
                            return Err(ClientError::AuthDenied(reason))
                        }
                        Some(ServerMessage::Error { message }) => {
                            return Err(ClientError::Server(message))
                        }
                        Some(other) => return Err(ClientError::Unexpected(other)),
                        None => return Err(ClientError::Closed),
                    }
                }
                Ok(Self {
                    conn,
                    next_seq: 0,
                    server_name,
                    audio_format: audio,
                    clipboard_supported: clipboard.as_deref()
                        == Some(foss_rdp_protocol::clipboard::CAPABILITY),
                    resume_token: resumption,
                })
            }
            Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
            Some(other) => Err(ClientError::Unexpected(other)),
            None => Err(ClientError::Closed),
        }
    }

    /// Whether this peer advertised the exact text clipboard capability.
    /// This does not imply either endpoint has opted in.
    pub fn clipboard_supported(&self) -> bool {
        self.clipboard_supported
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

    /// Request a video stream for `display`; returns the stream parameters
    /// on success. Errors with [`ClientError::Server`] if the server cannot
    /// start the stream.
    pub async fn request_stream(&mut self, display: u32) -> Result<StreamInfo, ClientError> {
        self.conn
            .send(&if self.resume_token.is_some() {
                ClientMessage::StartResumableStream { display }
            } else {
                ClientMessage::StartStream { display }
            })
            .await?;
        match self.conn.recv_message::<ServerMessage>().await? {
            Some(ServerMessage::StreamStarted {
                session_id,
                width,
                height,
                fps,
                codec,
            }) => {
                if self.resume_token.is_some() {
                    self.conn.send(&ClientMessage::ConfirmResumption).await?;
                }
                Ok(StreamInfo {
                    session_id,
                    width,
                    height,
                    fps,
                    codec,
                })
            }
            Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
            Some(other) => Err(ClientError::Unexpected(other)),
            None => Err(ClientError::Closed),
        }
    }

    /// Attempt bounded resumption. Rejection explicitly falls back to fresh
    /// authorization; transient transport errors preserve the old token.
    pub(crate) async fn resume_stream(
        &mut self,
        token: &str,
        display: u32,
    ) -> Result<StreamInfo, ClientError> {
        self.conn
            .send(&ClientMessage::ResumeStream {
                token: token.to_owned(),
                display,
            })
            .await?;
        match self.conn.recv_message::<ServerMessage>().await? {
            Some(ServerMessage::StreamStarted {
                session_id,
                width,
                height,
                fps,
                codec,
            }) => {
                if self.resume_token.is_some() {
                    self.conn.send(&ClientMessage::ConfirmResumption).await?;
                }
                Ok(StreamInfo {
                    session_id,
                    width,
                    height,
                    fps,
                    codec,
                })
            }
            Some(ServerMessage::ResumeRejected) => self.request_stream(display).await,
            Some(ServerMessage::Error { message }) => Err(ClientError::Server(message)),
            Some(other) => Err(ClientError::Unexpected(other)),
            None => Err(ClientError::Closed),
        }
    }

    pub(crate) async fn revoke_resume(&mut self, token: String) -> Result<(), ClientError> {
        self.conn
            .send(&ClientMessage::RevokeResume { token })
            .await?;
        Ok(())
    }

    /// Gracefully say goodbye to the server.
    pub async fn bye(&mut self) -> Result<(), ClientError> {
        self.conn.send(&ClientMessage::Bye).await?;
        Ok(())
    }

    /// Split the connection into independent halves so one task can receive
    /// video frames while another sends input events.
    pub fn split(self) -> (FramedReader, FramedWriter) {
        self.conn.split()
    }
}

/// Shared interactive session engine for native and Flutter viewers.
pub mod live;

#[cfg(all(
    feature = "desktop-clipboard",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub mod viewer_clipboard;
