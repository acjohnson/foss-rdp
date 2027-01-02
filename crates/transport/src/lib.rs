//! Framed asynchronous transport for foss-rdp.
//!
//! v0 transport: TCP with length-prefixed frames (see
//! [`foss_rdp_protocol::framing`]). Planned: TLS 1.3 (rustls) and a QUIC
//! transport for lower latency — both slot in behind [`FramedConnection`]
//! without touching the protocol crate.
//!
//! A connection can be [`FramedConnection::split`] into independent reader
//! and writer halves so one task receives session messages while another
//! task streams video frames over the same socket.

use std::io;

use foss_rdp_protocol::{decode_message, frame_message, FrameDecoder, FramingError};
use serde::de::DeserializeOwned;
use serde::Serialize;
use thiserror::Error;
use tokio::io::{split, AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;

/// Transport-level failures.
#[derive(Debug, Error)]
pub enum TransportError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("framing error: {0}")]
    Framing(#[from] FramingError),
    #[error("connection closed while a frame was incomplete ({0} bytes buffered)")]
    Truncated(usize),
}

/// The receive half of a split connection.
pub struct FramedReader {
    stream: ReadHalf<TcpStream>,
    decoder: FrameDecoder,
    // Keep the scratch allocation out of nested reconnect/handshake futures.
    // A stack-resident 64 KiB array multiplies through async state machines
    // and can overflow the default native thread stack in debug builds.
    read_buffer: Box<[u8]>,
}

/// The send half of a split connection.
pub struct FramedWriter {
    stream: WriteHalf<TcpStream>,
}

impl FramedReader {
    /// Receive the next complete message.
    ///
    /// Returns `Ok(None)` on an orderly shutdown (peer closed the
    /// connection between frames). Errors if the connection dies mid-frame.
    pub async fn recv_message<T: DeserializeOwned>(&mut self) -> Result<Option<T>, TransportError> {
        loop {
            if let Some(payload) = self.decoder.next_frame()? {
                return Ok(Some(decode_message(&payload)?));
            }
            let n = self.stream.read(&mut self.read_buffer).await?;
            if n == 0 {
                // EOF: clean only if no partial frame was in flight.
                let pending = self.decoder.pending_bytes();
                if pending > 0 {
                    return Err(TransportError::Truncated(pending));
                }
                return Ok(None);
            }
            self.decoder.push(&self.read_buffer[..n]);
        }
    }
}

impl FramedWriter {
    /// Encode and send one message as a single frame.
    pub async fn send<T: Serialize>(&mut self, msg: &T) -> Result<(), TransportError> {
        let frame = frame_message(msg)?;
        self.stream.write_all(&frame).await?;
        Ok(())
    }

    /// Flush and shut down the sending half, which is what tells the peer the
    /// connection is over.
    ///
    /// The halves returned by [`FramedConnection::split`] share one socket, so
    /// dropping the writer alone signals nothing: the peer would wait for EOF
    /// until the reader half dropped too, well after the last message.
    pub async fn shutdown(&mut self) -> Result<(), TransportError> {
        self.stream.shutdown().await.map_err(TransportError::from)
    }
}

/// A message-framed connection to a peer.
///
/// Owns the socket and the incremental frame decoder. `send`/`recv` are
/// generic over the protocol message types so the server reads
/// [`foss_rdp_protocol::ClientMessage`]s and the client reads
/// [`foss_rdp_protocol::ServerMessage`]s from the same type.
pub struct FramedConnection {
    reader: FramedReader,
    writer: FramedWriter,
}

impl FramedConnection {
    /// Wrap an already-accepted socket (server side).
    pub fn from_stream(stream: TcpStream) -> Self {
        let (rx, wx) = split(stream);
        Self {
            reader: FramedReader {
                stream: rx,
                decoder: FrameDecoder::new(),
                read_buffer: vec![0u8; 64 * 1024].into_boxed_slice(),
            },
            writer: FramedWriter { stream: wx },
        }
    }

    /// Connect to `addr` (`"host:port"`, client side).
    pub async fn connect(addr: &str) -> Result<Self, TransportError> {
        let stream = TcpStream::connect(addr).await?;
        Ok(Self::from_stream(stream))
    }

    /// Encode and send one message as a single frame.
    pub async fn send<T: Serialize>(&mut self, msg: &T) -> Result<(), TransportError> {
        self.writer.send(msg).await
    }

    /// Receive the next complete message (see [`FramedReader::recv_message`]).
    pub async fn recv_message<T: DeserializeOwned>(&mut self) -> Result<Option<T>, TransportError> {
        self.reader.recv_message().await
    }

    /// Split into independent halves — e.g. a session loop reading while a
    /// streaming task writes.
    pub fn split(self) -> (FramedReader, FramedWriter) {
        (self.reader, self.writer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foss_rdp_protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn png_clipboard_chunks_round_trip_over_tcp_with_exact_pixels() {
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };
        use foss_rdp_protocol::clipboard_transfer::{outgoing, Format, Receiver, Transfer};

        async fn receive(conn: &mut FramedConnection) -> Vec<u8> {
            let mut receiver = Receiver::default();
            let mut chunks = 0;
            loop {
                let message: Transfer = conn.recv_message().await.unwrap().unwrap();
                if matches!(&message, Transfer::Chunk { .. }) {
                    chunks += 1;
                }
                if let Some(item) = receiver.receive(message).unwrap() {
                    assert!(chunks > 1);
                    let mut parts = item.into_parts();
                    let (format, bytes) = parts.next().unwrap();
                    assert_eq!(format, Format::Png);
                    assert!(parts.next().is_none());
                    return bytes;
                }
            }
        }

        async fn send(conn: &mut FramedConnection, bytes: &[u8]) {
            for message in outgoing(1, &[(Format::Png, bytes)]).unwrap() {
                conn.send(&message).await.unwrap();
            }
        }

        let mut number = 0x1234_5678u32;
        let mut rgba = Vec::with_capacity(128 * 128 * 4);
        for _ in 0..128 * 128 {
            // Deterministic high entropy forces more than one wire chunk.
            number ^= number << 13;
            number ^= number >> 17;
            number ^= number << 5;
            rgba.extend(number.to_le_bytes());
        }
        rgba[..12].copy_from_slice(&[255, 0, 0, 255, 10, 20, 30, 128, 91, 20, 73, 0]);
        let original = RgbaImage {
            width: 128,
            height: 128,
            rgba,
        };
        let encoded = encode_clipboard_png(&original).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut conn = FramedConnection::from_stream(stream);
            let decoded = decode_clipboard_png(&receive(&mut conn).await).unwrap();
            assert_eq!((decoded.width, decoded.height), (128, 128));
            assert_eq!(decoded.rgba, original.rgba);
            send(&mut conn, &encode_clipboard_png(&decoded).unwrap()).await;
        };
        let client = async {
            let mut conn = FramedConnection::connect(&addr.to_string()).await.unwrap();
            send(&mut conn, &encoded).await;
            let decoded = decode_clipboard_png(&receive(&mut conn).await).unwrap();
            assert_eq!((decoded.width, decoded.height), (128, 128));
            assert_eq!(decoded.rgba, original.rgba);
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(server, client);
        })
        .await
        .expect("clipboard PNG transfer stalled");
    }

    #[tokio::test]
    async fn handshake_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut conn = FramedConnection::from_stream(stream);
            let hello: ClientMessage = conn.recv_message().await.unwrap().unwrap();
            assert!(matches!(hello, ClientMessage::Hello { version: 1, .. }));
            conn.send(&ServerMessage::Hello {
                version: PROTOCOL_VERSION,
                server_name: "test-server".into(),
                auth_required: false,
                audio: None,
                resumption: None,
                clipboard: None,
            })
            .await
            .unwrap();
            let ping: ClientMessage = conn.recv_message().await.unwrap().unwrap();
            match ping {
                ClientMessage::Ping { seq } => {
                    conn.send(&ServerMessage::Pong { seq }).await.unwrap()
                }
                other => panic!("unexpected message: {other:?}"),
            }
        });

        let mut client = FramedConnection::connect(&addr.to_string()).await.unwrap();
        client
            .send(&ClientMessage::Hello {
                version: PROTOCOL_VERSION,
                client_name: "test-client".into(),
            })
            .await
            .unwrap();
        let reply: ServerMessage = client.recv_message().await.unwrap().unwrap();
        assert!(matches!(reply, ServerMessage::Hello { version: 1, .. }));

        client.send(&ClientMessage::Ping { seq: 7 }).await.unwrap();
        let pong: ServerMessage = client.recv_message().await.unwrap().unwrap();
        assert!(matches!(pong, ServerMessage::Pong { seq: 7 }));

        server.await.unwrap();
    }

    /// Reader and writer halves operate concurrently over one socket.
    #[tokio::test]
    async fn split_halves_work_concurrently() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (mut reader, mut writer) = FramedConnection::from_stream(stream).split();
            // Read two messages while sending one back.
            for expected in 1..=2u64 {
                let msg: ClientMessage = reader.recv_message().await.unwrap().unwrap();
                assert!(matches!(msg, ClientMessage::Ping { seq } if seq == expected));
            }
            writer
                .send(&ServerMessage::Hello {
                    version: PROTOCOL_VERSION,
                    server_name: "split-server".into(),
                    auth_required: false,
                    audio: None,
                    resumption: None,
                    clipboard: None,
                })
                .await
                .unwrap();
        });

        let (mut reader, mut writer) = FramedConnection::connect(&addr.to_string())
            .await
            .unwrap()
            .split();

        writer.send(&ClientMessage::Ping { seq: 1 }).await.unwrap();
        writer.send(&ClientMessage::Ping { seq: 2 }).await.unwrap();
        let reply: ServerMessage = reader.recv_message().await.unwrap().unwrap();
        assert!(matches!(reply, ServerMessage::Hello { .. }));

        server.await.unwrap();
    }

    /// The write half can announce the end of the connection on its own, which
    /// is why the server shuts it down instead of dropping it.
    #[tokio::test]
    async fn writer_shutdown_ends_the_connection_while_the_reader_half_lives() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = tokio::sync::oneshot::channel();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = FramedConnection::from_stream(stream).split();
            writer.send(&ServerMessage::Pong { seq: 1 }).await.unwrap();
            writer.shutdown().await.unwrap();
            // Keep the reader half open until the peer has seen the end, so the
            // shutdown is what ended the connection and not the last half
            // dropping.
            let _ = seen_rx.await;
            drop(reader);
        });

        tokio::time::timeout(std::time::Duration::from_secs(5), async move {
            let mut client = FramedConnection::connect(&addr.to_string()).await.unwrap();
            let reply: ServerMessage = client.recv_message().await.unwrap().unwrap();
            assert!(matches!(reply, ServerMessage::Pong { seq: 1 }));
            let end: Option<ServerMessage> = client.recv_message().await.unwrap();
            assert!(end.is_none(), "the peer saw no end after the shutdown");
            seen_tx.send(()).unwrap();
            server.await.unwrap();
        })
        .await
        .expect("a shut-down write half left the connection open");
    }

    #[tokio::test]
    async fn eof_returns_none() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            drop(stream); // close immediately
        });

        let mut conn = FramedConnection::connect(&addr.to_string()).await.unwrap();
        let msg: Option<ServerMessage> = conn.recv_message().await.unwrap();
        assert!(msg.is_none());
        server.await.unwrap();
    }
}

#[cfg(test)]
mod future_size_tests {
    use super::*;
    #[tokio::test]
    async fn receive_future_does_not_embed_the_socket_scratch_buffer() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let mut connection = FramedConnection::from_stream(socket);
        let receive = connection.recv_message::<foss_rdp_protocol::ServerMessage>();
        assert!(std::mem::size_of_val(&receive) < 4096);
    }
}
