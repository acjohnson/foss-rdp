//! Shared wire types and consent gate for optional text clipboard sharing.

use serde::{Deserialize, Serialize};

pub const CAPABILITY: &str = "clipboard-text-v1";
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClipboardText(String);

impl TryFrom<String> for ClipboardText {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text.len() > MAX_TEXT_BYTES {
            return Err("clipboard text exceeds byte limit");
        }
        if text.contains('\0') {
            return Err("clipboard text contains NUL");
        }
        Ok(Self(text))
    }
}

impl From<ClipboardText> for String {
    fn from(text: ClipboardText) -> Self {
        text.0
    }
}

impl std::fmt::Debug for ClipboardText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClipboardText([redacted])")
    }
}

/// Text and optional HTML are a single clipboard observation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextItem {
    pub text: ClipboardText,
    pub html: Option<ClipboardText>,
}

impl From<ClipboardText> for TextItem {
    fn from(text: ClipboardText) -> Self {
        Self { text, html: None }
    }
}

/// Connection-local consent. Create a fresh gate on every connection,
/// including resumed streams; never inherit opt-in from a detached transport.
#[derive(Default)]
pub struct ClipboardConsent {
    supported: bool,
    local_enabled: bool,
    peer_enabled: bool,
}

impl ClipboardConsent {
    pub fn negotiate(&mut self, capability: Option<&str>) {
        *self = Self {
            supported: capability == Some(CAPABILITY),
            ..Self::default()
        };
    }

    pub fn set_local(&mut self, enabled: bool) {
        self.local_enabled = enabled && self.supported;
    }

    pub fn set_peer(&mut self, enabled: bool) {
        self.peer_enabled = enabled && self.supported;
    }

    pub fn can_transfer(&self) -> bool {
        self.supported && self.local_enabled && self.peer_enabled
    }
}

/// Tracks the last known local text only while sync is enabled. A fresh
/// baseline prevents enabling sync from exporting existing clipboard data.
#[derive(Default)]
pub struct ClipboardSync {
    consent: ClipboardConsent,
    baseline: Option<TextItem>,
}

impl ClipboardSync {
    pub fn negotiate(&mut self, capability: Option<&str>) {
        self.consent.negotiate(capability);
        self.baseline = None;
    }

    pub fn set_local(&mut self, enabled: bool) {
        self.consent.set_local(enabled);
        self.clear_if_disabled();
    }

    pub fn set_peer(&mut self, enabled: bool) {
        self.consent.set_peer(enabled);
        self.clear_if_disabled();
    }

    pub fn can_transfer(&self) -> bool {
        self.consent.can_transfer()
    }

    /// Feed successful platform reads, not transient clipboard errors.
    pub fn observe_local(&mut self, text: ClipboardText) -> Option<ClipboardText> {
        self.observe_item(text.into()).map(|item| item.text)
    }

    pub fn observe_item(&mut self, item: TextItem) -> Option<TextItem> {
        if !self.can_transfer() || self.baseline.as_ref() == Some(&item) {
            return None;
        }
        let dropped_html = self.baseline.as_ref().is_some_and(|previous| {
            previous.text == item.text && previous.html.is_some() && item.html.is_none()
        });
        let previous = self.baseline.replace(item.clone());
        // A text-only clipboard can apply the fallback of a rich update.
        // Do not send that very same text back to the originating peer.
        previous.filter(|_| !dropped_html).map(|_| item)
    }

    /// Call only after a successful, consent-checked platform write. That
    /// write must be serialized with local observations and consent changes.
    pub fn record_remote_write(&mut self, text: ClipboardText) {
        self.record_remote_item(text.into());
    }

    pub fn record_remote_item(&mut self, item: TextItem) {
        if self.can_transfer() {
            self.baseline = Some(item);
        }
    }

    fn clear_if_disabled(&mut self) {
        if !self.can_transfer() {
            self.baseline = None;
        }
    }
}

/// A clipboard endpoint whose platform calls run on the platform's owning
/// thread. No read or write is performed until the current stream has mutual
/// consent. Keep one endpoint per connection, never per resumable lease.
pub struct ClipboardEndpoint<B> {
    backend: B,
    sync: ClipboardSync,
}

/// Implementations must distinguish a non-text clipboard from a failed read;
/// neither should be converted to an empty-text update.
pub trait ClipboardBackend {
    type Error;

    fn set_active(&mut self, _active: bool) {}

    /// True only for a backend that reports new ownership notifications
    /// after activation rather than sampling the preexisting selection.
    fn observes_changes_only(&self) -> bool {
        false
    }

    fn read_text(&mut self) -> Result<Option<ClipboardText>, Self::Error>;
    fn write_text(&mut self, text: &ClipboardText) -> Result<(), Self::Error>;
    fn supports_png(&self) -> bool {
        false
    }

    fn read_png(&mut self) -> Result<Option<Vec<u8>>, Self::Error> {
        Ok(None)
    }

    fn write_png(&mut self, _bytes: &[u8]) -> Result<bool, Self::Error> {
        Ok(false)
    }

    fn read_item(&mut self) -> Result<Option<TextItem>, Self::Error> {
        self.read_text().map(|text| text.map(Into::into))
    }

    fn write_item(&mut self, item: &TextItem) -> Result<(), Self::Error> {
        self.write_text(&item.text)
    }
}

impl<B: ClipboardBackend> ClipboardEndpoint<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            sync: ClipboardSync::default(),
        }
    }

    /// Begin a stream, or end it with `None`. Both operations clear consent
    /// and the cached clipboard text, even on the same connection.
    pub fn reset(&mut self, capability: Option<&str>) {
        self.backend.set_active(false);
        self.sync.negotiate(capability);
    }

    pub fn set_local(&mut self, enabled: bool) {
        self.sync.set_local(enabled);
        self.backend.set_active(self.sync.can_transfer());
    }

    pub fn set_peer(&mut self, enabled: bool) {
        self.sync.set_peer(enabled);
        self.backend.set_active(self.sync.can_transfer());
    }

    pub fn poll(&mut self) -> Result<Option<ClipboardText>, B::Error> {
        self.poll_item().map(|item| item.map(|item| item.text))
    }

    pub fn supports_png(&self) -> bool {
        self.backend.supports_png()
    }

    pub fn read_png(&mut self) -> Result<Option<Vec<u8>>, B::Error> {
        if self.sync.can_transfer() {
            self.backend.read_png()
        } else {
            Ok(None)
        }
    }

    pub fn write_png(&mut self, bytes: &[u8]) -> Result<bool, B::Error> {
        if self.sync.can_transfer() {
            self.backend.write_png(bytes)
        } else {
            Ok(false)
        }
    }

    pub fn poll_item(&mut self) -> Result<Option<TextItem>, B::Error> {
        if !self.sync.can_transfer() {
            return Ok(None);
        }
        let Some(item) = self.backend.read_item()? else {
            return Ok(None);
        };
        if self.backend.observes_changes_only() && self.sync.baseline.is_none() {
            self.sync.record_remote_item(item.clone());
            return Ok(Some(item));
        }
        Ok(self.sync.observe_item(item))
    }

    pub fn receive(&mut self, text: ClipboardText) -> Result<bool, B::Error> {
        self.receive_item(text.into())
    }

    pub fn receive_item(&mut self, item: TextItem) -> Result<bool, B::Error> {
        if !self.sync.can_transfer() {
            return Ok(false);
        }
        self.backend.write_item(&item)?;
        self.sync.record_remote_item(item);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_transfer_in_both_directions_only_while_enabled() {
        struct Memory {
            text: ClipboardText,
            reads: usize,
            writes: usize,
            active: bool,
        }
        impl ClipboardBackend for Memory {
            type Error = std::convert::Infallible;

            fn set_active(&mut self, active: bool) {
                self.active = active;
            }

            fn read_text(&mut self) -> Result<Option<ClipboardText>, Self::Error> {
                assert!(self.active);
                self.reads += 1;
                Ok(Some(self.text.clone()))
            }

            fn write_text(&mut self, text: &ClipboardText) -> Result<(), Self::Error> {
                assert!(self.active);
                self.writes += 1;
                self.text = text.clone();
                Ok(())
            }
        }
        let text = |value: &str| ClipboardText::try_from(value.to_owned()).unwrap();
        let endpoint = |initial| {
            ClipboardEndpoint::new(Memory {
                text: text(initial),
                reads: 0,
                writes: 0,
                active: false,
            })
        };
        let mut client = endpoint("client secret");
        let mut server = endpoint("server secret");
        for side in [&mut client, &mut server] {
            side.reset(Some(CAPABILITY));
            side.set_local(true);
            assert_eq!(side.poll().unwrap(), None);
            assert!(!side.receive(text("unsolicited")).unwrap());
            assert_eq!((side.backend.reads, side.backend.writes), (0, 0));
            assert!(!side.backend.active);
            side.set_peer(true);
            assert!(side.backend.active);
            assert_eq!(side.poll().unwrap(), None);
        }
        client.backend.text = text("client copy");
        assert!(server.receive(client.poll().unwrap().unwrap()).unwrap());
        assert_eq!(server.backend.text, text("client copy"));
        assert_eq!(server.poll().unwrap(), None);
        server.backend.text = text("server copy");
        assert!(client.receive(server.poll().unwrap().unwrap()).unwrap());
        assert_eq!(client.backend.text, text("server copy"));
        assert_eq!(client.poll().unwrap(), None);
        server.reset(None);
        assert!(!server.backend.active);
        assert!(!server.receive(text("late update")).unwrap());
        assert_eq!(server.backend.text, text("server copy"));
    }

    #[test]
    fn sync_suppresses_initial_text_and_remote_echo_across_opt_out_and_reconnect() {
        let text = |value: &str| ClipboardText::try_from(value.to_owned()).unwrap();
        let mut sync = ClipboardSync::default();
        sync.negotiate(Some(CAPABILITY));
        sync.set_local(true);
        assert_eq!(sync.observe_local(text("before consent")), None);
        sync.set_peer(true);
        assert_eq!(sync.observe_local(text("initial")), None);
        assert_eq!(sync.observe_local(text("new")), Some(text("new")));
        assert_eq!(sync.observe_local(text("new")), None);
        sync.record_remote_write(text("remote"));
        assert_eq!(sync.observe_local(text("remote")), None);
        sync.set_peer(false);
        sync.record_remote_write(text("ignored"));
        sync.set_peer(true);
        assert_eq!(sync.observe_local(text("changed while disabled")), None);
        sync.negotiate(Some(CAPABILITY));
        assert!(!sync.can_transfer());
        sync.set_local(true);
        sync.set_peer(true);
        assert_eq!(sync.observe_local(text("reconnected")), None);
        assert_eq!(sync.observe_local(text("")), Some(text("")));
    }

    #[test]
    fn text_limits_are_bytes_and_payloads_are_redacted() {
        let text = "é".repeat(MAX_TEXT_BYTES / 2);
        let value = ClipboardText::try_from(text.clone()).unwrap();
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            format!("\"{text}\"")
        );
        assert_eq!(format!("{value:?}"), "ClipboardText([redacted])");
        assert!(ClipboardText::try_from(format!("{text}a")).is_err());
        assert!(serde_json::from_str::<ClipboardText>("\"a\\u0000b\"").is_err());
    }

    #[test]
    fn only_negotiated_mutual_consent_enables_transfers() {
        let mut gate = ClipboardConsent::default();
        gate.set_local(true);
        gate.set_peer(true);
        assert!(!gate.can_transfer());
        gate.negotiate(Some(CAPABILITY));
        gate.set_peer(true);
        assert!(!gate.can_transfer());
        gate.set_local(true);
        assert!(gate.can_transfer());
        gate.set_local(false);
        assert!(!gate.can_transfer());
        gate.set_local(true);
        gate.negotiate(Some(CAPABILITY));
        assert!(!gate.can_transfer());
    }
}
