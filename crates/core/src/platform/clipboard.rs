//! Text-only desktop clipboard adapters. Clipboard contents must not enter
//! process arguments or diagnostic text.

#[cfg(any(target_os = "macos", all(target_os = "linux", test)))]
use foss_rdp_protocol::clipboard::MAX_TEXT_BYTES;
use foss_rdp_protocol::clipboard::{ClipboardBackend, ClipboardText, TextItem};
#[derive(Clone)]
pub struct SystemClipboard(Backend);

#[derive(Clone)]
enum Backend {
    #[cfg(target_os = "linux")]
    X11(super::clipboard_x11::X11Clipboard),
    #[cfg(target_os = "linux")]
    Wayland(super::clipboard_wayland::WaylandClipboard),
    #[cfg(target_os = "linux")]
    Gnome(super::clipboard_gnome::GnomeClipboard),
    #[cfg(target_os = "macos")]
    Macos,
    #[cfg(target_os = "windows")]
    Windows,
}

impl SystemClipboard {
    /// Detect a usable desktop clipboard backend without reading clipboard contents.
    pub fn detect() -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                return super::clipboard_wayland::WaylandClipboard::new()
                    .map(|clipboard| Self(Backend::Wayland(clipboard)))
                    .or_else(|| {
                        super::clipboard_gnome::GnomeClipboard::detect()
                            .map(|clipboard| Self(Backend::Gnome(clipboard)))
                    });
            }
            if std::env::var_os("DISPLAY").is_some() {
                return super::clipboard_x11::X11Clipboard::new()
                    .map(|clipboard| Self(Backend::X11(clipboard)));
            }
        }
        #[cfg(target_os = "macos")]
        return Some(Self(Backend::Macos));
        #[cfg(target_os = "windows")]
        return super::clipboard_windows::available().then_some(Self(Backend::Windows));
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        None
    }
}

#[cfg(target_os = "windows")]
impl SystemClipboard {
    /// Read formatted text and its Unicode fallback from the same clipboard owner.
    pub fn read_html(&mut self) -> std::io::Result<Option<(ClipboardText, String)>> {
        super::clipboard_windows::read_html()
            .map_err(|()| std::io::Error::other("could not read Windows clipboard HTML"))
    }

    /// Publish sanitized HTML and Unicode fallback in one clipboard update.
    pub fn write_html(&mut self, text: &ClipboardText, html: &str) -> std::io::Result<()> {
        super::clipboard_windows::write_html(text, html)
            .map_err(|()| std::io::Error::other("could not write Windows clipboard HTML"))
    }

    pub fn read_png(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        super::clipboard_windows::read_png()
            .map_err(|()| std::io::Error::other("could not read Windows clipboard PNG"))
    }

    pub fn write_png(&mut self, data: &[u8]) -> std::io::Result<()> {
        super::clipboard_windows::write_png(data)
            .map_err(|()| std::io::Error::other("could not write Windows clipboard PNG"))
    }
}

#[cfg(target_os = "linux")]
impl SystemClipboard {
    /// Read HTML when the active backend supports a rich selection.
    pub fn read_html(&mut self) -> std::io::Result<Option<(ClipboardText, String)>> {
        match &self.0 {
            Backend::X11(clipboard) => clipboard
                .read_html()
                .map_err(|()| std::io::Error::other("could not read X11 clipboard HTML")),
            _ => Ok(None),
        }
    }

    /// Publish HTML and its plain-text fallback to the X11 selection.
    pub fn write_html(&mut self, text: &ClipboardText, html: &str) -> std::io::Result<()> {
        match &self.0 {
            Backend::X11(clipboard) => clipboard
                .write_html(text, html)
                .map_err(|()| std::io::Error::other("could not write X11 clipboard HTML")),
            _ => Err(std::io::ErrorKind::Unsupported.into()),
        }
    }
}

impl ClipboardBackend for SystemClipboard {
    type Error = ();

    fn read_text(&mut self) -> Result<Option<ClipboardText>, ()> {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            Backend::X11(clipboard) => clipboard.read(),
            #[cfg(target_os = "linux")]
            Backend::Wayland(clipboard) => clipboard.read(),
            #[cfg(target_os = "linux")]
            Backend::Gnome(clipboard) => clipboard.read(),
            #[cfg(target_os = "macos")]
            Backend::Macos => macos::read(),
            #[cfg(target_os = "windows")]
            Backend::Windows => super::clipboard_windows::read(),
        }
    }

    fn read_item(&mut self) -> Result<Option<TextItem>, ()> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Ok(Some((text, html))) = self.read_html() {
            return Ok(Some(TextItem {
                text,
                html: ClipboardText::try_from(html).ok(),
            }));
        }
        self.read_text().map(|text| text.map(Into::into))
    }

    fn write_item(&mut self, item: &TextItem) -> Result<(), ()> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Some(html) = &item.html {
            if self
                .write_html(&item.text, &String::from(html.clone()))
                .is_ok()
            {
                return Ok(());
            }
        }
        self.write_text(&item.text)
    }

    fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            Backend::X11(clipboard) => clipboard.write(text),
            #[cfg(target_os = "linux")]
            Backend::Wayland(clipboard) => clipboard.write(text),
            #[cfg(target_os = "linux")]
            Backend::Gnome(clipboard) => clipboard.write(text),
            #[cfg(target_os = "macos")]
            Backend::Macos => macos::write(text),
            #[cfg(target_os = "windows")]
            Backend::Windows => super::clipboard_windows::write(text),
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{ClipboardText, MAX_TEXT_BYTES};

    unsafe extern "C" {
        fn frdp_macos_clipboard_read(out: *mut u8, capacity: usize) -> isize;
        fn frdp_macos_clipboard_write(bytes: *const u8, length: usize) -> bool;
    }

    pub(super) fn read() -> Result<Option<ClipboardText>, ()> {
        let mut bytes = vec![0; MAX_TEXT_BYTES];
        // SAFETY: the buffer is writable for the advertised capacity.
        let len = unsafe { frdp_macos_clipboard_read(bytes.as_mut_ptr(), bytes.len()) };
        let Ok(len) = usize::try_from(len) else {
            return Ok(None);
        };
        if len > bytes.len() {
            return Err(());
        }
        bytes.truncate(len);
        Ok(String::from_utf8(bytes)
            .ok()
            .and_then(|text| ClipboardText::try_from(text).ok()))
    }

    pub(super) fn write(text: &ClipboardText) -> Result<(), ()> {
        let text = String::from(text.clone());
        // SAFETY: the UTF-8 bytes are readable for the duration of this call.
        unsafe { frdp_macos_clipboard_write(text.as_ptr(), text.len()) }
            .then_some(())
            .ok_or(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an isolated GNOME Shell with the clipboard extension enabled"]
    fn native_gnome_clipboard_round_trip() {
        if std::env::var_os("FOSS_RDP_TEST_GNOME_CLIPBOARD").is_none() {
            return;
        }
        let mut first = SystemClipboard::detect().expect("GNOME Shell clipboard bridge");
        let mut second =
            SystemClipboard::detect().expect("second GNOME Shell clipboard connection");
        assert!(matches!(&first.0, Backend::Gnome(_)));
        for value in ["héllo GNOME 📝\n\n", "", &"é".repeat(MAX_TEXT_BYTES / 2)] {
            let text = ClipboardText::try_from(value.to_owned()).unwrap();
            first.write_text(&text).expect("write GNOME clipboard");
            assert_eq!(second.read_text(), Ok(Some(text)));
            std::mem::swap(&mut first, &mut second);
        }
    }

    #[test]
    #[ignore = "requires an isolated X11 clipboard; runs under workspace CI Xvfb"]
    fn x11_clipboard_preserves_utf8_and_newlines() {
        let first = super::super::clipboard_x11::X11Clipboard::new().expect("first X11 clipboard");
        let second =
            super::super::clipboard_x11::X11Clipboard::new().expect("second X11 clipboard");
        let text = ClipboardText::try_from("héllo 📝\n\n".to_owned()).unwrap();
        first.write(&text).expect("claim X11 clipboard");
        assert_eq!(second.read(), Ok(Some(text)));
        let rich = ClipboardText::try_from("formatted 📝".to_owned()).unwrap();
        let html = "<b>formatted 📝</b>";
        first
            .write_html(&rich, html)
            .expect("claim rich X11 selection");
        assert_eq!(
            second.read_html(),
            Ok(Some((rich.clone(), html.to_owned())))
        );
        assert_eq!(second.read(), Ok(Some(rich)));
        let large = ClipboardText::try_from("é".repeat(MAX_TEXT_BYTES / 2)).unwrap();
        second.write(&large).expect("replace X11 clipboard owner");
        assert_eq!(first.read(), Ok(Some(large)));
        let empty = ClipboardText::try_from(String::new()).unwrap();
        first.write(&empty).expect("write empty X11 clipboard text");
        assert_eq!(second.read(), Ok(Some(empty)));
    }
}
