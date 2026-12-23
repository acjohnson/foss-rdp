//! Clipboard fallback for GNOME's focused Wayland viewer window.
use foss_rdp_client::live::LiveSession;
use foss_rdp_protocol::clipboard::{ClipboardText, TextItem};
use foss_rdp_protocol::clipboard_html::sanitize_fragment;
use foss_rdp_protocol::clipboard_png::decode_clipboard_png;
use minifb::Window;

const TEXT: &str = "text/plain;charset=utf-8";
const HTML: &str = "text/html";
const PNG: &str = "image/png";

pub struct FocusedClipboard {
    wanted: bool,
    enabled: bool,
    generation: u64,
}

impl FocusedClipboard {
    pub fn for_window(window: &Window) -> Option<Self> {
        let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| {
            desktop
                .split(':')
                .any(|name| name.eq_ignore_ascii_case("gnome"))
        });
        (gnome && window.focused_clipboard_supported()).then_some(Self {
            wanted: true,
            enabled: false,
            generation: 0,
        })
    }

    pub fn toggle(&mut self, session: &LiveSession) {
        if !session.clipboard_supported() {
            return;
        }
        self.wanted = !self.wanted;
        if !self.wanted {
            self.enabled = false;
            let _ = session.set_clipboard(false);
        }
        println!(
            "Clipboard sharing {}",
            if self.wanted { "enabled" } else { "disabled" }
        );
    }

    pub fn tick(
        &mut self,
        window: &mut Window,
        session: &LiveSession,
        generation: u64,
        connected: bool,
    ) {
        if self.generation != generation || !connected {
            self.enabled = false;
            self.generation = generation;
        }
        if connected && self.wanted && !self.enabled {
            self.enabled = session.set_clipboard_formats(true, true);
        }
        if !self.enabled || !session.clipboard_active() || !window.focused_clipboard_ready() {
            return;
        }
        if session.apply_clipboard_png(|png| {
            window.write_focused_clipboard(vec![(PNG.to_owned(), png.to_vec())])
        }) {
            return;
        }
        if let Some((epoch, id, item)) = session.take_clipboard_item() {
            let mut data = vec![(
                TEXT.to_owned(),
                String::from(item.text.clone()).into_bytes(),
            )];
            if let Some(html) = &item.html {
                if let Ok(html) = sanitize_fragment(&String::from(html.clone())) {
                    data.push((HTML.to_owned(), html.into_bytes()));
                }
            }
            let written = window.write_focused_clipboard(data);
            session.finish_clipboard(epoch, id, written);
            return;
        }
        if let Some(offer) = window.read_focused_clipboard() {
            let (mut text, mut html, mut png) = (None, None, None);
            for (mime, bytes) in offer {
                match mime.as_str() {
                    TEXT => {
                        text = String::from_utf8(bytes)
                            .ok()
                            .and_then(|value| ClipboardText::try_from(value).ok())
                    }
                    HTML => {
                        html = String::from_utf8(bytes)
                            .ok()
                            .and_then(|value| sanitize_fragment(&value).ok())
                            .and_then(|value| ClipboardText::try_from(value).ok())
                    }
                    PNG if decode_clipboard_png(&bytes).is_ok() => png = Some(bytes),
                    _ => {}
                }
            }
            session.observe_clipboard_png(png);
            if let Some(text) = text {
                session.observe_clipboard_item(TextItem { text, html });
            }
        }
    }
}
