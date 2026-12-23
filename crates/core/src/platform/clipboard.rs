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
    /// Open the X11 selection on an explicit display instead of inheriting it.
    #[cfg(target_os = "linux")]
    pub fn for_x11_display(display: &str) -> Option<Self> {
        super::clipboard_x11::X11Clipboard::for_display(Some(display.to_owned()))
            .map(|clipboard| Self(Backend::X11(clipboard)))
    }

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
    pub fn read_png(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        match &self.0 {
            Backend::Wayland(clipboard) => clipboard
                .read_png()
                .map_err(|()| std::io::Error::other("could not read Wayland clipboard PNG")),
            Backend::X11(clipboard) => clipboard
                .read_png()
                .map_err(|()| std::io::Error::other("could not read X11 clipboard PNG")),
            Backend::Gnome(clipboard) => clipboard
                .read_png()
                .map_err(|()| std::io::Error::other("could not read GNOME clipboard PNG")),
        }
    }

    pub fn write_png(&mut self, data: &[u8]) -> std::io::Result<()> {
        match &self.0 {
            Backend::Wayland(clipboard) => clipboard
                .write_png(data)
                .map_err(|()| std::io::Error::other("could not write Wayland clipboard PNG")),
            Backend::X11(clipboard) => clipboard
                .write_png(data)
                .map_err(|()| std::io::Error::other("could not write X11 clipboard PNG")),
            Backend::Gnome(clipboard) => clipboard
                .write_png(data)
                .map_err(|()| std::io::Error::other("could not write GNOME clipboard PNG")),
        }
    }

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

    fn supports_png(&self) -> bool {
        #[cfg(target_os = "linux")]
        return match &self.0 {
            Backend::X11(_) | Backend::Wayland(_) => true,
            Backend::Gnome(clipboard) => clipboard.supports_png(),
        };
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        return true;
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        false
    }

    fn read_png(&mut self) -> Result<Option<Vec<u8>>, ()> {
        #[cfg(target_os = "macos")]
        return macos::read_png();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        return Self::read_png(self).map_err(|_| ());
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        Ok(None)
    }

    fn write_png(&mut self, bytes: &[u8]) -> Result<bool, ()> {
        #[cfg(target_os = "macos")]
        return macos::write_png(bytes).map(|()| true);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        return Self::write_png(self, bytes).map(|()| true).map_err(|_| ());
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            let _ = bytes;
            Ok(false)
        }
    }

    fn read_item(&mut self) -> Result<Option<TextItem>, ()> {
        #[cfg(target_os = "linux")]
        if let Backend::Wayland(clipboard) = &self.0 {
            return clipboard.read_item();
        }
        #[cfg(target_os = "linux")]
        if let Backend::Gnome(clipboard) = &self.0 {
            return clipboard.read_item();
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Ok(Some((text, html))) = self.read_html() {
            return Ok(Some(TextItem {
                text,
                html: ClipboardText::try_from(html).ok(),
            }));
        }
        #[cfg(target_os = "macos")]
        return macos::read_item();
        #[cfg(not(target_os = "macos"))]
        self.read_text().map(|text| text.map(Into::into))
    }

    fn write_item(&mut self, item: &TextItem) -> Result<(), ()> {
        #[cfg(target_os = "linux")]
        if let Backend::Wayland(clipboard) = &self.0 {
            return clipboard.write_item(item);
        }
        #[cfg(target_os = "linux")]
        if let Backend::Gnome(clipboard) = &self.0 {
            return clipboard.write_item(item);
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Some(html) = &item.html {
            if self
                .write_html(&item.text, &String::from(html.clone()))
                .is_ok()
            {
                return Ok(());
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(html) = &item.html {
            if macos::write_html(&item.text, html).is_ok() {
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
    use super::{ClipboardText, TextItem, MAX_TEXT_BYTES};
    use foss_rdp_protocol::clipboard_html::sanitize_fragment;
    use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, MAX_PNG_BYTES};

    unsafe extern "C" {
        fn frdp_macos_clipboard_read(out: *mut u8, capacity: usize) -> isize;
        fn frdp_macos_clipboard_write(bytes: *const u8, length: usize) -> bool;
        fn frdp_macos_clipboard_change_count() -> isize;
        fn frdp_macos_clipboard_read_rich(image: bool, out: *mut u8, capacity: usize) -> isize;
        fn frdp_macos_clipboard_write_rich(
            image: bool,
            bytes: *const u8,
            length: usize,
            fallback: *const u8,
            fallback_length: usize,
        ) -> bool;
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

    fn read_rich(image: bool, limit: usize) -> Result<Option<Vec<u8>>, ()> {
        let mut bytes = vec![0; limit];
        // SAFETY: the caller-owned buffer is writable up to limit bytes.
        let n = unsafe { frdp_macos_clipboard_read_rich(image, bytes.as_mut_ptr(), limit) };
        let Ok(n) = usize::try_from(n) else {
            return Ok(None);
        };
        if n > limit {
            return Err(());
        }
        bytes.truncate(n);
        Ok(Some(bytes))
    }

    pub(super) fn read_item() -> Result<Option<TextItem>, ()> {
        // SAFETY: the change count accessor takes no arguments.
        let before = unsafe { frdp_macos_clipboard_change_count() };
        let Some(text) = read()? else {
            return Ok(None);
        };
        let html = read_rich(false, MAX_TEXT_BYTES)?
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|html| sanitize_fragment(&html).ok())
            .and_then(|html| ClipboardText::try_from(html).ok());
        // Drop samples collected across a pasteboard ownership change.
        let after = unsafe { frdp_macos_clipboard_change_count() };
        Ok((before == after).then_some(TextItem { text, html }))
    }

    pub(super) fn read_png() -> Result<Option<Vec<u8>>, ()> {
        let bytes = read_rich(true, MAX_PNG_BYTES)?;
        if let Some(data) = &bytes {
            decode_clipboard_png(data).map_err(|_| ())?;
        }
        Ok(bytes)
    }

    pub(super) fn write_png(data: &[u8]) -> Result<(), ()> {
        decode_clipboard_png(data).map_err(|_| ())?;
        write_rich(true, data, &[])
    }

    pub(super) fn write_html(text: &ClipboardText, html: &ClipboardText) -> Result<(), ()> {
        let fragment = sanitize_fragment(&String::from(html.clone())).map_err(|_| ())?;
        write_rich(
            false,
            fragment.as_bytes(),
            String::from(text.clone()).as_bytes(),
        )
    }

    fn write_rich(image: bool, data: &[u8], fallback: &[u8]) -> Result<(), ()> {
        // SAFETY: both slices remain valid for the call. ObjC copies their bytes.
        unsafe {
            frdp_macos_clipboard_write_rich(
                image,
                data.as_ptr(),
                data.len(),
                fallback.as_ptr(),
                fallback.len(),
            )
        }
        .then_some(())
        .ok_or(())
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
        let rich = TextItem {
            text: ClipboardText::try_from("formatted 📝".to_owned()).unwrap(),
            html: Some(ClipboardText::try_from("<b>formatted 📝</b>".to_owned()).unwrap()),
        };
        first.write_item(&rich).expect("publish GNOME HTML");
        assert_eq!(second.read_text(), Ok(Some(rich.text.clone())));
        assert_eq!(second.read_item(), Ok(Some(rich)));
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };
        assert!(first.supports_png());
        let pixels = vec![10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 0];
        let png = encode_clipboard_png(&RgbaImage {
            width: 3,
            height: 1,
            rgba: pixels.clone(),
        })
        .unwrap();
        first
            .write_png(&png)
            .expect("publish PNG through GNOME Shell");
        let bytes = second.read_png().unwrap().unwrap();
        let decoded = decode_clipboard_png(&bytes).unwrap();
        assert_eq!((decoded.width, decoded.height), (3, 1));
        assert_eq!(decoded.rgba, pixels);
        assert_eq!(second.read_text(), Ok(None));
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
        use foss_rdp_protocol::clipboard_png::{
            decode_clipboard_png, encode_clipboard_png, RgbaImage,
        };
        let mut value = 0x1234_5678u32;
        let mut pixels = Vec::with_capacity(128 * 128 * 4);
        for _ in 0..128 * 128 {
            value ^= value << 13;
            value ^= value >> 17;
            value ^= value << 5;
            pixels.extend(value.to_le_bytes());
        }
        pixels[..12].copy_from_slice(&[10, 20, 30, 255, 50, 60, 70, 128, 80, 90, 100, 0]);
        let image = RgbaImage {
            width: 128,
            height: 128,
            rgba: pixels,
        };
        let png = encode_clipboard_png(&image).unwrap();
        assert!(png.len() > 32 * 1024);
        second.write_png(&png).expect("claim X11 PNG selection");
        assert_eq!(first.read(), Ok(None));
        let bytes = first.read_png().unwrap().unwrap();
        let result = decode_clipboard_png(&bytes).unwrap();
        assert_eq!((result.width, result.height), (image.width, image.height));
        assert_eq!(result.rgba, image.rgba);
    }
}
