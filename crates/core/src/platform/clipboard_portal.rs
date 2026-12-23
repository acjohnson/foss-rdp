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

use ashpd::desktop::clipboard::SetSelectionOptions;
use ashpd::zvariant::serialized::Context;
use ashpd::zvariant::{to_bytes, LE};
use foss_rdp_protocol::clipboard::ClipboardBackend;
use futures_util::StreamExt;
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

type Offer = Vec<(&'static str, Vec<u8>)>;

#[derive(Default)]
struct State {
    generation: u64,
    active: bool,
    text: Option<TextItem>,
    png: Option<Vec<u8>>,
}

pub(super) struct PortalClipboard {
    state: Arc<Mutex<State>>,
    commands: mpsc::Sender<(u64, Offer)>,
    worker: AbortHandle,
}

impl PortalClipboard {
    pub(super) async fn start(
        runtime: &Runtime,
        clipboard: Clipboard,
        session: Arc<Session<RemoteDesktop>>,
    ) -> Result<Self, ()> {
        let context = Context::new_dbus(LE, 0);
        let path = to_bytes(context, session.as_ref()).map_err(|_| ())?;
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        let (commands, mut incoming) = mpsc::channel::<(u64, Offer)>(1);
        let worker = runtime.spawn(async move {
            let Ok(owners) = clipboard.receive_selection_owner_changed::<RemoteDesktop>().await else {
                return;
            };
            let Ok(transfers) = clipboard.receive_selection_transfer::<RemoteDesktop>().await else {
                return;
            };
            futures_util::pin_mut!(owners, transfers);
            let current_session = |candidate: &Session<RemoteDesktop>| {
                to_bytes(context, candidate).is_ok_and(|candidate| candidate.bytes() == path.bytes())
            };
            let mut offer: Option<(u64, Offer)> = None;
            loop {
                tokio::select! {
                    command = incoming.recv() => {
                        let Some((generation, data)) = command else { break };
                        if !is_current(&shared, generation) {
                            continue;
                        }
                        let formats: Vec<_> = data.iter().map(|(mime, _)| *mime).collect();
                        let options = SetSelectionOptions::default().set_mime_types(&formats);
                        if matches!(tokio::time::timeout(DEADLINE, clipboard.set_selection(&session, options)).await, Ok(Ok(()))) {
                            offer = Some((generation, data));
                        }
                    }
                    owner = owners.next() => {
                        let Some((source, owner)) = owner else { break };
                        if !current_session(&source) || owner.session_is_owner() != Some(false) {
                            continue;
                        }
                        let generation = shared.lock().ok().and_then(|state| state.active.then_some(state.generation));
                        if let Some(generation) = generation {
                            let text = read_item(&clipboard, &session, owner.mime_types()).await;
                            let png = read_png(&clipboard, &session, owner.mime_types()).await;
                            if let Ok(mut state) = shared.lock() {
                                if state.active && state.generation == generation {
                                    state.text = text.ok().flatten();
                                    state.png = png.ok().flatten();
                                }
                            }
                        }
                    }
                    transfer = transfers.next() => {
                        let Some((target, mime, serial)) = transfer else { break };
                        if !current_session(&target) {
                            continue;
                        }
                        let payload = offer.as_ref().and_then(|(generation, data)| {
                            is_current(&shared, *generation)
                                .then(|| data.iter().find(|(format, _)| *format == mime))
                                .flatten().map(|(_, bytes)| bytes.as_slice())
                        });
                        if let Some(bytes) = payload {
                            let _ = write_selection(&clipboard, &session, serial, bytes).await;
                        } else {
                            let _ = tokio::time::timeout(DEADLINE, clipboard.selection_write_done(&session, serial, false)).await;
                        }
                    }
                }
            }
            if let Ok(mut state) = shared.lock() {
                *state = State::default();
            }
        });
        Ok(Self {
            state,
            commands,
            worker: worker.abort_handle(),
        })
    }

    fn offer(&self, offer: Offer) -> Result<(), ()> {
        let mut state = self.state.lock().map_err(|_| ())?;
        if !state.active {
            return Err(());
        }
        self.commands
            .try_send((state.generation, offer))
            .map_err(|_| ())?;
        state.text = None;
        state.png = None;
        Ok(())
    }
}

fn is_current(shared: &Mutex<State>, generation: u64) -> bool {
    shared
        .lock()
        .is_ok_and(|state| state.active && state.generation == generation)
}

impl Drop for PortalClipboard {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl ClipboardBackend for PortalClipboard {
    type Error = ();

    fn set_active(&mut self, active: bool) {
        if let Ok(mut state) = self.state.lock() {
            if state.active != active {
                *state = State {
                    active,
                    generation: state.generation.wrapping_add(1),
                    ..State::default()
                };
            }
        }
    }

    fn observes_changes_only(&self) -> bool {
        true
    }

    fn read_text(&mut self) -> Result<Option<ClipboardText>, ()> {
        self.read_item().map(|item| item.map(|item| item.text))
    }

    fn write_text(&mut self, text: &ClipboardText) -> Result<(), ()> {
        self.write_item(&text.clone().into())
    }

    fn read_item(&mut self) -> Result<Option<TextItem>, ()> {
        Ok(self.state.lock().map_err(|_| ())?.text.clone())
    }

    fn write_item(&mut self, item: &TextItem) -> Result<(), ()> {
        let mut offer = vec![(TEXT, String::from(item.text.clone()).into_bytes())];
        if let Some(html) = &item.html {
            if let Ok(html) = sanitize_fragment(&String::from(html.clone())) {
                offer.push((HTML, html.into_bytes()));
            }
        }
        self.offer(offer)
    }

    fn supports_png(&self) -> bool {
        true
    }

    fn read_png(&mut self) -> Result<Option<Vec<u8>>, ()> {
        Ok(self.state.lock().map_err(|_| ())?.png.clone())
    }

    fn write_png(&mut self, bytes: &[u8]) -> Result<bool, ()> {
        decode_clipboard_png(bytes).map_err(|_| ())?;
        self.offer(vec![(PNG, bytes.to_vec())]).map(|()| true)
    }
}
