//! Opt-in GNOME Shell integration for sessions without Wayland data-control.
use foss_rdp_protocol::clipboard::{ClipboardText, MAX_TEXT_BYTES};
use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, MAX_PNG_BYTES};
use std::io::{Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone)]
pub(super) struct GnomeClipboard {
    path: PathBuf,
    png: bool,
}

impl GnomeClipboard {
    pub(super) fn detect() -> Option<Self> {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        let display = std::env::var_os("WAYLAND_DISPLAY")?;
        let display = Path::new(&display).file_name()?.to_str()?;
        if !display.starts_with("wayland-")
            || !display
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        {
            return None;
        }
        // SAFETY: geteuid has no arguments or memory requirements.
        let uid = unsafe { libc::geteuid() };
        let permissions = runtime.symlink_metadata().ok()?;
        if !runtime.is_absolute()
            || !permissions.is_dir()
            || permissions.uid() != uid
            || permissions.mode() & 0o077 != 0
        {
            return None;
        }
        let path = runtime.join(format!("foss-rdp-clipboard-{display}.sock"));
        let socket = path.symlink_metadata().ok()?;
        if !socket.file_type().is_socket() || socket.uid() != uid {
            return None;
        }
        let mut clipboard = Self { path, png: false };
        if !clipboard.request(0, &[]).ok()??.is_empty() {
            return None;
        }
        clipboard.png = clipboard.request(3, &[]) == Ok(Some(Vec::new()));
        Some(clipboard)
    }

    fn request(&self, op: u8, text: &[u8]) -> Result<Option<Vec<u8>>, ()> {
        let mut stream = UnixStream::connect(&self.path).map_err(|_| ())?;
        let timeout = Some(Duration::from_millis(1100));
        stream.set_read_timeout(timeout).map_err(|_| ())?;
        stream.set_write_timeout(timeout).map_err(|_| ())?;
        let mut frame = Vec::with_capacity(5 + text.len());
        frame.push(op);
        frame.extend_from_slice(&(text.len() as u32).to_be_bytes());
        frame.extend_from_slice(text);
        stream.write_all(&frame).map_err(|_| ())?;
        let mut header = [0; 5];
        stream.read_exact(&mut header).map_err(|_| ())?;
        let length = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
        let limit = if op == 4 {
            MAX_PNG_BYTES
        } else {
            MAX_TEXT_BYTES
        };
        match header[0] {
            0 if length <= limit => {
                let mut data = vec![0; length];
                stream.read_exact(&mut data).map_err(|_| ())?;
                Ok(Some(data))
            }
            1 if length == 0 => Ok(None),
            _ => Err(()),
        }
    }

    pub(super) fn supports_png(&self) -> bool {
        self.png
    }

    pub(super) fn read_png(&self) -> Result<Option<Vec<u8>>, ()> {
        if !self.png {
            return Ok(None);
        }
        let bytes = self.request(4, &[])?;
        if let Some(data) = &bytes {
            decode_clipboard_png(data).map_err(|_| ())?;
        }
        Ok(bytes)
    }

    pub(super) fn write_png(&self, bytes: &[u8]) -> Result<(), ()> {
        if !self.png {
            return Err(());
        }
        decode_clipboard_png(bytes).map_err(|_| ())?;
        if self.request(5, bytes)? == Some(Vec::new()) {
            Ok(())
        } else {
            Err(())
        }
    }

    pub(super) fn read(&self) -> Result<Option<ClipboardText>, ()> {
        Ok(self.request(1, &[])?.and_then(|data| {
            String::from_utf8(data)
                .ok()
                .and_then(|text| ClipboardText::try_from(text).ok())
        }))
    }

    pub(super) fn write(&self, text: &ClipboardText) -> Result<(), ()> {
        if self.request(2, String::from(text.clone()).as_bytes())? == Some(Vec::new()) {
            Ok(())
        } else {
            Err(())
        }
    }
}
