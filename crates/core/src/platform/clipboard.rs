//! Text-only desktop clipboard adapters. Clipboard contents are passed only
//! over private child pipes, never as arguments or diagnostic text.

use foss_rdp_protocol::clipboard::{ClipboardBackend, ClipboardText, MAX_TEXT_BYTES};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct SystemClipboard {
    read: PathBuf,
    read_args: &'static [&'static str],
    write: PathBuf,
    write_args: &'static [&'static str],
}

impl SystemClipboard {
    /// Resolve the native desktop helpers without reading clipboard contents.
    pub fn detect() -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                return Self::from_helpers(
                    "wl-paste",
                    &["--no-newline", "--type", "text/plain;charset=utf-8"],
                    "wl-copy",
                    &["--type", "text/plain;charset=utf-8"],
                );
            }
            if std::env::var_os("DISPLAY").is_some() {
                return Self::from_helpers(
                    "xclip",
                    &["-selection", "clipboard", "-out", "-target", "UTF8_STRING"],
                    "xclip",
                    &["-selection", "clipboard", "-in", "-target", "UTF8_STRING"],
                );
            }
        }
        #[cfg(target_os = "macos")]
        return Self::from_helpers("pbpaste", &["-Prefer", "txt"], "pbcopy", &[]);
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
        Some(Self {
            read: find(read)?,
            read_args,
            write: find(write)?,
            write_args,
        })
    }
}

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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an isolated X11 clipboard and xclip; runs under workspace CI Xvfb"]
    fn x11_clipboard_preserves_utf8_and_newlines() {
        let mut clipboard = SystemClipboard::detect().expect("isolated X11 clipboard backend");
        let text = ClipboardText::try_from("héllo 📝\n\n".to_owned()).unwrap();
        clipboard.write_text(&text).expect("write X11 clipboard");
        assert_eq!(clipboard.read_text(), Ok(Some(text)));
    }
}
