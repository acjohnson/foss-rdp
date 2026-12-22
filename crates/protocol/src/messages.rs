//! Protocol message definitions.
//!
//! Two top-level message families: [`ClientMessage`] (client → server) and
//! [`ServerMessage`] (server → client). Both are internally tagged with a
//! `type` field so the JSON payloads are self-describing during development.
//!
//! All variants are `#[non_exhaustive]`-in-spirit: new features add variants
//! and bump `PROTOCOL_VERSION` or a negotiated capability, never silently
//! change existing fields.

use serde::{Deserialize, Serialize};

/// Messages sent from client to server.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// First message on every connection; declares the protocol version.
    Hello {
        version: u16,
        client_name: String,
    },
    /// Response to a server auth challenge (pairing/token; planned).
    Auth {
        token: String,
    },
    /// Request a video stream for the given display index.
    StartStream {
        display: u32,
    },
    /// Opt into bounded trusted-network resumption, only when Hello offers a
    /// resumption token. Older clients continue using StartStream unchanged.
    StartResumableStream {
        display: u32,
    },
    /// Confirm receipt of StreamStarted before a stream may be retained.
    ConfirmResumption,
    /// Consume a detached session's single-use token for the same display.
    ResumeStream {
        token: String,
        display: u32,
    },
    /// Invalidate an outstanding lease on intentional viewer shutdown.
    RevokeResume {
        token: String,
    },
    /// Stop the current stream; connection remains open.
    StopStream,
    /// Only send after Hello advertises the exact optional format.
    StartAudio {
        format: String,
    },
    StopAudio,
    /// Only send after the server advertises clipboard-text-v1.
    ClipboardConsent {
        enabled: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        png: bool,
    },
    ClipboardImage {
        transfer: crate::clipboard_transfer::Transfer,
    },
    /// Only send after both endpoints opt in on the current stream.
    ClipboardUpdate {
        text: crate::clipboard::ClipboardText,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html: Option<crate::clipboard::ClipboardText>,
    },
    /// Input event (pointer, keyboard, wheel).
    Input {
        event: InputEvent,
    },
    /// Liveness/RTT probe; server echoes [`ServerMessage::Pong`].
    Ping {
        seq: u64,
    },
    /// Graceful shutdown of the connection.
    Bye,
}

/// Messages sent from server to client.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Handshake reply; declares the server's protocol version.
    Hello {
        version: u16,
        server_name: String,
        /// Whether the server demands a pairing/token before streaming.
        auth_required: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<String>,
        /// Unpredictable single-use capability; never log it. This does not
        /// authenticate/encrypt the transport. Advertised only by supporting servers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resumption: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clipboard: Option<String>,
    },
    /// Authentication accepted; carries the session id.
    AuthOk {
        session_id: String,
    },
    /// Authentication rejected.
    AuthDenied {
        reason: String,
    },
    /// Resume unavailable/expired/revoked: a new stream needs fresh consent.
    ResumeRejected,
    /// Stream parameters once encoding has started.
    StreamStarted {
        session_id: String,
        width: u32,
        height: u32,
        fps: u32,
        /// Codec identifier, e.g. `"h264"`.
        codec: String,
    },
    /// A single encoded video frame.
    ///
    /// NOTE: `data` serializes as a JSON byte array in the current encoding;
    /// the planned binary payload encoding removes that overhead.
    VideoFrame {
        /// Presentation timestamp in microseconds, monotonic per stream.
        pts_us: u64,
        key_frame: bool,
        data: Vec<u8>,
    },
    AudioStarted {
        format: String,
    },
    AudioPacket {
        packet: crate::audio::AudioPacket,
    },
    AudioStopped,
    /// Sent only to a client that has sent ClipboardConsent.
    ClipboardConsent {
        enabled: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        png: bool,
    },
    ClipboardImage {
        transfer: crate::clipboard_transfer::Transfer,
    },
    ClipboardUpdate {
        text: crate::clipboard::ClipboardText,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html: Option<crate::clipboard::ClipboardText>,
    },
    /// Audio-only failure: video/input can continue.
    AudioError {
        message: String,
    },
    /// Stream ended (response to `StopStream` or server-side shutdown).
    StreamStopped,
    /// Echo of [`ClientMessage::Ping`].
    Pong {
        seq: u64,
    },
    /// Recoverable error description; connection may continue.
    Error {
        message: String,
    },
    /// Graceful shutdown acknowledgement.
    Bye,
}

// Never expose bearer capabilities through Unexpected-message errors or
// ordinary Debug logging. Wire serialization remains unchanged.
fn redacted_debug(value: &impl Serialize, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let mut value = serde_json::to_value(value).map_err(|_| std::fmt::Error)?;
    if let Some(object) = value.as_object_mut() {
        for key in ["token", "resumption", "text", "html", "transfer"] {
            if object.contains_key(key) {
                object.insert(key.into(), "[redacted]".into());
            }
        }
        if object.contains_key("data") {
            object.insert("data".into(), "[payload]".into());
        }
    }
    write!(f, "{value}")
}
impl std::fmt::Debug for ClientMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        redacted_debug(self, f)
    }
}
impl std::fmt::Debug for ServerMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        redacted_debug(self, f)
    }
}

/// Input events, resolution-independent.
///
/// Pointer coordinates are normalized to `0.0..=1.0` relative to the
/// streamed display, so a client with a different window size or pixel
/// density maps onto the server's screen without negotiation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    /// Mouse button using the conventional X11 numbering for the first three
    /// buttons: 1 = left, 2 = middle, 3 = right. Wheel events are separate.
    PointerButton {
        button: u8,
        pressed: bool,
    },
    /// Keyboard key.
    ///
    /// `keysym` is an X11 keysym — a layout-independent key identity
    /// (e.g. `0x61` = "a", `0xff0d` = Return). The server maps it to a
    /// physical key using *its own* keyboard layout, so the remote machine
    /// types according to the layout configured there. `modifiers` is a
    /// bitfield (bit0 = shift, bit1 = ctrl, bit2 = alt, bit3 = meta) — see
    /// `crates/core::input::modifiers`.
    Key {
        keysym: u32,
        pressed: bool,
        modifiers: u8,
    },
    /// Scroll in surface-coordinate units; positive means right/down. A
    /// conventional wheel detent is approximately 10 units.
    Wheel {
        dx: f32,
        dy: f32,
    },
}

#[cfg(test)]
mod resumption_tests {
    use super::*;
    #[test]
    fn legacy_clipboard_messages_decode_plain_fallback_and_ignore_png_offer() {
        #[derive(Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Legacy {
            ClipboardConsent {
                enabled: bool,
            },
            ClipboardUpdate {
                text: crate::clipboard::ClipboardText,
            },
        }

        let plain = crate::clipboard::ClipboardText::try_from("fallback".to_owned()).unwrap();
        let html = crate::clipboard::ClipboardText::try_from("<b>fallback</b>".to_owned()).unwrap();
        let wire = serde_json::to_vec(&ServerMessage::ClipboardUpdate {
            text: plain.clone(),
            html: Some(html),
        })
        .unwrap();
        assert!(matches!(
            serde_json::from_slice::<Legacy>(&wire).unwrap(),
            Legacy::ClipboardUpdate { text } if text == plain
        ));
        let wire = serde_json::to_vec(&ClientMessage::ClipboardConsent {
            enabled: true,
            png: true,
        })
        .unwrap();
        assert!(matches!(
            serde_json::from_slice::<Legacy>(&wire).unwrap(),
            Legacy::ClipboardConsent { enabled: true }
        ));
        assert!(matches!(
            serde_json::from_str::<ServerMessage>(r#"{"type":"clipboard_consent","enabled":true}"#)
                .unwrap(),
            ServerMessage::ClipboardConsent {
                enabled: true,
                png: false
            }
        ));
    }

    #[test]
    fn clipboard_updates_round_trip_without_leaking_in_debug() {
        let secret = "private clipboard 📝";
        let text = crate::clipboard::ClipboardText::try_from(secret.to_owned()).unwrap();
        let update = ClientMessage::ClipboardUpdate {
            text: text.clone(),
            html: None,
        };
        let wire = serde_json::to_string(&update).unwrap();
        assert!(matches!(
            serde_json::from_str::<ClientMessage>(&wire).unwrap(),
            ClientMessage::ClipboardUpdate { text: received, .. } if received == text
        ));
        assert!(!format!("{update:?}").contains(secret));
        let reply = ServerMessage::ClipboardUpdate { text, html: None };
        assert!(!format!("{reply:?}").contains(secret));
    }

    #[test]
    fn capabilities_serialize_but_are_redacted_from_debug() {
        let secret = "never-log-this-secret";
        let resume = ClientMessage::ResumeStream {
            token: secret.into(),
            display: 0,
        };
        assert!(!format!("{resume:?}").contains(secret));
        assert!(serde_json::to_string(&resume).unwrap().contains(secret));
        let hello = ServerMessage::Hello {
            version: 1,
            server_name: "test".into(),
            auth_required: false,
            audio: None,
            resumption: Some(secret.into()),
            clipboard: None,
        };
        assert!(!format!("{hello:?}").contains(secret));
        assert!(serde_json::to_string(&hello).unwrap().contains(secret));
        let old = r#"{"type":"hello","version":1,"server_name":"old","auth_required":false}"#;
        assert!(matches!(
            serde_json::from_str::<ServerMessage>(old).unwrap(),
            ServerMessage::Hello {
                resumption: None,
                clipboard: None,
                ..
            }
        ));
    }
}
