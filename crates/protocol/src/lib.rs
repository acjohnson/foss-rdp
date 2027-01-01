//! Wire protocol for foss-rdp.
//!
//! This crate is pure data: message types, serialization, and framing.
//! It performs no I/O and contains no platform code, so both the server and
//! every client depend on exactly the same definitions.
//!
//! # Framing
//!
//! Frames are a 4-byte big-endian length prefix followed by a payload.
//! Payload encoding is currently JSON for debuggability; a compact binary
//! encoding is planned before v1.0 (see `ARCHITECTURE.md` — the framing
//! layer makes that a localized change).

pub mod audio;
pub mod auth;
pub mod clipboard;
pub mod clipboard_html;
pub mod clipboard_png;
pub mod clipboard_transfer;
pub mod framing;
pub mod messages;

/// Protocol version carried in the `Hello` handshake.
pub const PROTOCOL_VERSION: u16 = 1;

pub use framing::{decode_message, frame_message, FrameDecoder, FramingError, MAX_FRAME_SIZE};
pub use messages::{ClientMessage, InputEvent, ServerMessage};
