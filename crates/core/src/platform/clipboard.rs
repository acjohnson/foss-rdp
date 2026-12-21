//! Text-only desktop clipboard adapters. Clipboard contents must not enter
//! process arguments or diagnostic text.

#[cfg(any(not(target_os = "linux"), test))]
use foss_rdp_protocol::clipboard::MAX_TEXT_BYTES;
use foss_rdp_protocol::clipboard::{ClipboardBackend, ClipboardText};
#[cfg(target_os = "windows")]
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct SystemClipboard(Backend);

#[derive(Clone)]
enum Backend {
    #[cfg(target_os = "linux")]
    X11(super::clipboard_x11::X11Clipboard),
    #[cfg(target_os = "linux")]
    Wayland(super::clipboard_wayland::WaylandClipboard),
    #[cfg(target_os = "macos")]
    Macos,
    #[cfg(target_os = "windows")]
    Helpers(Helpers),
}

#[cfg(target_os = "windows")]
#[derive(Clone)]
struct Helpers {
    read: PathBuf,
    read_args: &'static [&'static str],
    write: PathBuf,
    write_args: &'static [&'static str],
}

impl SystemClipboard {
    /// Detect a usable desktop clipboard backend without reading clipboard contents.
    pub fn detect() -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                return super::clipboard_wayland::WaylandClipboard::new()
                    .map(|clipboard| Self(Backend::Wayland(clipboard)));
            }
            if std::env::var_os("DISPLAY").is_some() {
                return super::clipboard_x11::X11Clipboard::new()
                    .map(|clipboard| Self(Backend::X11(clipboard)));
            }
        }
        #[cfg(target_os = "macos")]
        return Some(Self(Backend::Macos));
        #[cfg(target_os = "windows")]
        return Self::from_helpers(
            "powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-Command",
                "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Windows.Forms; if (![Windows.Forms.Clipboard]::ContainsText()) { exit 1 }; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); [Console]::Write([Windows.Forms.Clipboard]::GetText())",
            ],
            "powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-Command",
                "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Windows.Forms; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); $text=[Console]::In.ReadToEnd(); if ($text.Length -eq 0) { [Windows.Forms.Clipboard]::Clear() } else { [Windows.Forms.Clipboard]::SetText($text) }",
            ],
        );
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        None
    }

    #[cfg(target_os = "windows")]
    fn from_helpers(
        read: &str,
        read_args: &'static [&'static str],
        write: &str,
        write_args: &'static [&'static str],
    ) -> Option<Self> {
        let find = |name: &str| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(name))
                .find(|path| path.is_file())
        };
        Some(Self(Backend::Helpers(Helpers {
            read: find(read)?,
            read_args,
            write: find(write)?,
            write_args,
        })))
    }
}

#[cfg(target_os = "windows")]
fn wait_for_helper(child: &mut std::process::Child) -> Result<(), ()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() { Ok(()) } else { Err(()) };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(());
            }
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
            #[cfg(target_os = "macos")]
            Backend::Macos => macos::read(),
            #[cfg(target_os = "windows")]
            Backend::Helpers(clipboard) => clipboard.read_text(),
        }
    }

    fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            Backend::X11(clipboard) => clipboard.write(text),
            #[cfg(target_os = "linux")]
            Backend::Wayland(clipboard) => clipboard.write(text),
            #[cfg(target_os = "macos")]
            Backend::Macos => macos::write(text),
            #[cfg(target_os = "windows")]
            Backend::Helpers(clipboard) => clipboard.write_text(text),
        }
    }
}

#[cfg(target_os = "windows")]
impl ClipboardBackend for Helpers {
    type Error = ();

    fn read_text(&mut self) -> Result<Option<ClipboardText>, ()> {
        let mut child = Command::new(&self.read)
            .args(self.read_args)
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| ())?;
        let stdout = child.stdout.take().expect("piped stdout");
        let output = thread::spawn(move || {
            let mut bytes = Vec::new();
            stdout
                .take((MAX_TEXT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            Ok::<_, std::io::Error>(bytes)
        });
        wait_for_helper(&mut child)?;
        let bytes = output.join().map_err(|_| ())?.map_err(|_| ())?;
        Ok(String::from_utf8(bytes)
            .ok()
            .and_then(|text| ClipboardText::try_from(text).ok()))
    }

    fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
        let mut child = Command::new(&self.write)
            .args(self.write_args)
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| ())?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let bytes = String::from(text.clone()).into_bytes();
        let input = thread::spawn(move || stdin.write_all(&bytes));
        wait_for_helper(&mut child)?;
        input.join().map_err(|_| ())?.map_err(|_| ())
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
    #[ignore = "requires an isolated X11 clipboard; runs under workspace CI Xvfb"]
    fn x11_clipboard_preserves_utf8_and_newlines() {
        let first = super::super::clipboard_x11::X11Clipboard::new().expect("first X11 clipboard");
        let second =
            super::super::clipboard_x11::X11Clipboard::new().expect("second X11 clipboard");
        let text = ClipboardText::try_from("héllo 📝\n\n".to_owned()).unwrap();
        first.write(&text).expect("claim X11 clipboard");
        assert_eq!(second.read(), Ok(Some(text)));
        let large = ClipboardText::try_from("é".repeat(MAX_TEXT_BYTES / 2)).unwrap();
        second.write(&large).expect("replace X11 clipboard owner");
        assert_eq!(first.read(), Ok(Some(large)));
        let empty = ClipboardText::try_from(String::new()).unwrap();
        first.write(&empty).expect("write empty X11 clipboard text");
        assert_eq!(second.read(), Ok(Some(empty)));
    }
}
