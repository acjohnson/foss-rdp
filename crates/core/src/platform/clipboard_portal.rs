//! Bounded pipe I/O for Clipboard portal selections. A peer can stall either
//! end of a pipe, so never block a Tokio worker on clipboard reads or writes.
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Duration;

use ashpd::desktop::{clipboard::Clipboard, remote_desktop::RemoteDesktop, Session};
use foss_rdp_protocol::clipboard::{ClipboardText, TextItem, MAX_TEXT_BYTES};
use foss_rdp_protocol::clipboard_html::sanitize_fragment;
use foss_rdp_protocol::clipboard_png::{decode_clipboard_png, MAX_PNG_BYTES};
use tokio::io::unix::AsyncFd;

const DEADLINE: Duration = Duration::from_secs(3);

pub(super) const TEXT: &str = "text/plain;charset=utf-8";
pub(super) const HTML: &str = "text/html";
pub(super) const PNG: &str = "image/png";
const TEXT_MIMES: [&str; 3] = [TEXT, "text/plain", "UTF8_STRING"];

/// Read only representations the local owner actually advertised. Invalid
/// HTML does not suppress its plain fallback, and an image is never treated
/// as an empty text selection.
pub(super) async fn read_item(
    clipboard: &Clipboard,
    session: &Session<RemoteDesktop>,
    advertised: &[String],
) -> Result<Option<TextItem>, ()> {
    let Some(mime) = TEXT_MIMES
        .into_iter()
        .find(|mime| advertised.iter().any(|offered| offered == mime))
    else {
        return Ok(None);
    };
    let plain = read_selection(clipboard, session, mime, MAX_TEXT_BYTES).await?;
    let text =
        ClipboardText::try_from(String::from_utf8(plain).map_err(|_| ())?).map_err(|_| ())?;
    let html = if advertised.iter().any(|offered| offered == HTML) {
        read_selection(clipboard, session, HTML, MAX_TEXT_BYTES)
            .await
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|html| sanitize_fragment(&html).ok())
            .and_then(|html| ClipboardText::try_from(html).ok())
    } else {
        None
    };
    Ok(Some(TextItem { text, html }))
}

pub(super) async fn read_png(
    clipboard: &Clipboard,
    session: &Session<RemoteDesktop>,
    advertised: &[String],
) -> Result<Option<Vec<u8>>, ()> {
    if !advertised.iter().any(|offered| offered == PNG) {
        return Ok(None);
    }
    let bytes = read_selection(clipboard, session, PNG, MAX_PNG_BYTES).await?;
    decode_clipboard_png(&bytes).map_err(|_| ())?;
    Ok(Some(bytes))
}

fn nonblocking(fd: OwnedFd) -> io::Result<AsyncFd<File>> {
    // SAFETY: fd owns a live descriptor for the duration of both calls.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: File owns the descriptor; its identity is stable until AsyncFd
    // deregisters it, and this wrapper never closes or replaces it in place.
    unsafe { AsyncFd::register(File::from(fd)) }.map_err(io::Error::from)
}

async fn read_pipe(fd: OwnedFd, limit: usize) -> io::Result<Vec<u8>> {
    let fd = nonblocking(fd)?;
    let mut output = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let mut ready = fd.readable().await?;
        match ready.try_io(|fd| fd.get_ref().read(&mut chunk)) {
            Ok(Ok(0)) => return Ok(output),
            Ok(Ok(n)) if n <= limit - output.len() => output.extend_from_slice(&chunk[..n]),
            Ok(Ok(_)) => return Err(io::ErrorKind::InvalidData.into()),
            Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => continue,
            Ok(Err(error)) => return Err(error),
            Err(_) => continue,
        }
    }
}

async fn write_pipe(fd: OwnedFd, mut bytes: &[u8]) -> io::Result<()> {
    let fd = nonblocking(fd)?;
    while !bytes.is_empty() {
        let mut ready = fd.writable().await?;
        match ready.try_io(|fd| fd.get_ref().write(bytes)) {
            Ok(Ok(0)) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(Ok(n)) => bytes = &bytes[n..],
            Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => continue,
            Ok(Err(error)) => return Err(error),
            Err(_) => continue,
        }
    }
    Ok(())
}

async fn read_selection(
    clipboard: &Clipboard,
    session: &Session<RemoteDesktop>,
    mime: &str,
    limit: usize,
) -> Result<Vec<u8>, ()> {
    tokio::time::timeout(DEADLINE, async {
        let fd = clipboard
            .selection_read(session, mime)
            .await
            .map_err(|_| ())?;
        read_pipe(fd.into(), limit).await.map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}

pub(super) async fn write_selection(
    clipboard: &Clipboard,
    session: &Session<RemoteDesktop>,
    serial: u32,
    bytes: &[u8],
) -> Result<(), ()> {
    let result = tokio::time::timeout(DEADLINE, async {
        let fd = clipboard
            .selection_write(session, serial)
            .await
            .map_err(|_| ())?;
        write_pipe(fd.into(), bytes).await.map_err(|_| ())
    })
    .await;
    let success = matches!(result, Ok(Ok(())));
    tokio::time::timeout(
        DEADLINE,
        clipboard.selection_write_done(session, serial, success),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    success.then_some(()).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[tokio::test]
    async fn selection_pipe_accepts_exact_limit_and_rejects_overflow() {
        for (limit, accepted) in [(3, true), (2, false)] {
            let (read, write) = UnixStream::pair().unwrap();
            write_pipe(write.into(), b"abc").await.unwrap();
            let result = read_pipe(read.into(), limit).await;
            if accepted {
                assert_eq!(result.unwrap(), b"abc");
            } else {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
            }
        }
    }

    #[tokio::test]
    async fn selection_pipe_read_can_be_cancelled_without_eof() {
        let (read, _write) = UnixStream::pair().unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), read_pipe(read.into(), 8))
                .await
                .is_err()
        );
    }
}
