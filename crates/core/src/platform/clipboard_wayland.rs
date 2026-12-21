//! Clipboard access through compositor-advertised data-control only. No
//! focus stealing, input injection, or fallback to the XWayland selection.
use foss_rdp_protocol::clipboard::{ClipboardText, MAX_TEXT_BYTES};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};

const TICK: Duration = Duration::from_millis(5);
const TIMEOUT: Duration = Duration::from_millis(500);
const MIME_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

type Reply<T> = mpsc::SyncSender<Result<T, ()>>;
enum Command {
    Read(Reply<Option<ClipboardText>>),
    Write(ClipboardText, Reply<()>),
}

#[derive(Clone)]
pub(super) struct WaylandClipboard(mpsc::SyncSender<Command>);
impl WaylandClipboard {
    pub(super) fn new() -> Option<Self> {
        let (ready, result) = mpsc::sync_channel(1);
        let (sender, commands) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("foss-rdp-wayland-clipboard".into())
            .spawn(move || {
                let _ = ext::run(&ready, &commands).or_else(|_| wlr::run(&ready, &commands));
            })
            .ok()?;
        result.recv_timeout(TIMEOUT + TIMEOUT).ok()?.ok()?;
        Some(Self(sender))
    }

    pub(super) fn read(&self) -> Result<Option<ClipboardText>, ()> {
        let (reply, response) = mpsc::sync_channel(1);
        self.0.try_send(Command::Read(reply)).map_err(|_| ())?;
        response.recv_timeout(TIMEOUT + TIMEOUT).map_err(|_| ())?
    }

    pub(super) fn write(&self, text: &ClipboardText) -> Result<(), ()> {
        let (reply, response) = mpsc::sync_channel(1);
        self.0
            .try_send(Command::Write(text.clone(), reply))
            .map_err(|_| ())?;
        response.recv_timeout(TIMEOUT + TIMEOUT).map_err(|_| ())?
    }
}

struct Transfer {
    file: File,
    data: Arc<[u8]>,
    sent: usize,
    deadline: Instant,
}
impl Transfer {
    fn new(fd: OwnedFd, data: Arc<[u8]>) -> Option<Self> {
        // SAFETY: an owned descriptor from the compositor is open here.
        let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        if flags < 0
            || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
        {
            return None;
        }
        Some(Self {
            file: File::from(fd),
            data,
            sent: 0,
            deadline: Instant::now() + TIMEOUT,
        })
    }

    fn advance(&mut self) -> bool {
        if self.sent == self.data.len() || Instant::now() >= self.deadline {
            return false;
        }
        match self.file.write(&self.data[self.sent..]) {
            Ok(n) => {
                self.sent += n;
                self.sent < self.data.len()
            }
            Err(error) => matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
        }
    }
}

fn pump<S>(queue: &mut EventQueue<S>, state: &mut S) -> Result<(), ()> {
    queue.dispatch_pending(state).map_err(|_| ())?;
    queue.flush().map_err(|_| ())?;
    if let Some(guard) = queue.prepare_read() {
        let mut fd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd is a valid initialized pollfd while the guard is held.
        let ready = unsafe { libc::poll(&mut fd, 1, 0) };
        if ready > 0 {
            guard.read().map_err(|_| ())?;
        } else if ready < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            return Err(());
        }
    }
    queue.dispatch_pending(state).map_err(|_| ())?;
    Ok(())
}

// ext-data-control and wlr-data-control have equivalent clipboard requests,
// but distinct interfaces. Keep permission checks and transfer bounds shared.
macro_rules! backend {
    ($module:ident, $xml:literal, $manager:ident:$Manager:ident, $device:ident:$Device:ident,
     $source:ident:$Source:ident, $offer:ident:$Offer:ident) => {
        mod $module {
            use super::*;
            #[allow(clippy::all, unused_imports, unused_unsafe, non_upper_case_globals)]
            mod wire {
                use wayland_client;
                use wayland_client::protocol::*;
                pub mod __interfaces {
                    use wayland_client::protocol::__interfaces::*;
                    wayland_scanner::generate_interfaces!($xml);
                }
                use self::__interfaces::*;
                wayland_scanner::generate_client_code!($xml);
            }
            use wire::{$device, $manager::$Manager, $offer, $source};
            use $device::$Device;
            use $offer::$Offer;
            use $source::$Source;

            #[derive(Default)]
            struct State {
                current: Option<$Offer>,
                offers: std::collections::HashMap<wayland_client::backend::ObjectId, Vec<String>>,
                own: Option<($Source, ClipboardText)>,
                transfers: Vec<Transfer>,
                finished: bool,
                globals: Vec<(u32, String)>,
                bound: Option<(u32, u32)>,
            }

            impl Dispatch<wl_registry::WlRegistry, ()> for State {
                fn event(state: &mut Self, _: &wl_registry::WlRegistry, event: wl_registry::Event,
                    _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        wl_registry::Event::Global { name, interface, .. } => state.globals.push((name, interface)),
                        wl_registry::Event::GlobalRemove { name } => {
                            state.globals.retain(|(id, _)| *id != name);
                            if state.bound.is_some_and(|(seat, manager)| name == seat || name == manager) {
                                state.finished = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            wayland_client::delegate_noop!(State: ignore wl_seat::WlSeat);
            wayland_client::delegate_noop!(State: ignore $Manager);

            impl Dispatch<$Device, ()> for State {
                wayland_client::event_created_child!(State, $Device, [
                    $device::EVT_DATA_OFFER_OPCODE => ($Offer, ())
                ]);
                fn event(state: &mut Self, _: &$Device, event: $device::Event,
                    _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        $device::Event::Selection { id } => {
                            if let Some(previous) = state.current.take() {
                                state.offers.remove(&previous.id());
                                previous.destroy();
                            }
                            state.current = id;
                        }
                        $device::Event::PrimarySelection { id: Some(offer) } => {
                            state.offers.remove(&offer.id());
                            offer.destroy();
                        }
                        $device::Event::Finished => state.finished = true,
                        _ => {}
                    }
                }
            }

            impl Dispatch<$Offer, ()> for State {
                fn event(state: &mut Self, offer: &$Offer, event: $offer::Event,
                    _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    if let $offer::Event::Offer { mime_type } = event {
                        if MIME_TYPES.contains(&mime_type.as_str()) {
                            let types = state.offers.entry(offer.id()).or_default();
                            if !types.contains(&mime_type) { types.push(mime_type); }
                        }
                    }
                }
            }

            impl Dispatch<$Source, Arc<[u8]>> for State {
                fn event(state: &mut Self, source: &$Source, event: $source::Event,
                    data: &Arc<[u8]>, _: &Connection, _: &QueueHandle<Self>) {
                    match event {
                        $source::Event::Send { mime_type, fd } => {
                            if state.transfers.len() < 8 && MIME_TYPES.contains(&mime_type.as_str()) {
                                if let Some(transfer) = Transfer::new(fd, Arc::clone(data)) {
                                    state.transfers.push(transfer);
                                }
                            }
                        }
                        $source::Event::Cancelled => {
                            if state.own.as_ref().is_some_and(|(current, _)| current == source) {
                                state.own = None;
                            }
                            source.destroy();
                        }
                        _ => {}
                    }
                }
            }

            pub(super) fn run(ready: &Reply<()>, commands: &mpsc::Receiver<Command>) -> Result<(), ()> {
                let connection = Connection::connect_to_env().map_err(|_| ())?;
                let mut queue = connection.new_event_queue();
                let qh = queue.handle();
                let registry = connection.display().get_registry(&qh, ());
                let mut state = State::default();
                queue.roundtrip(&mut state).map_err(|_| ())?;
                let global = |interface: &str| state.globals.iter()
                    .find_map(|(id, name)| (name == interface).then_some(*id)).ok_or(());
                let seat_id = global(wl_seat::WlSeat::interface().name)?;
                let manager_id = global($Manager::interface().name)?;
                let manager: $Manager = registry.bind(manager_id, 1, &qh, ());
                let seat: wl_seat::WlSeat = registry.bind(seat_id, 1, &qh, ());
                state.bound = Some((seat_id, manager_id));
                let device = manager.get_data_device(&seat, &qh, ());
                queue.roundtrip(&mut state).map_err(|_| ())?;
                if state.finished { return Err(()); }
                ready.send(Ok(())).map_err(|_| ())?;
                loop {
                    // Once advertised, loss of the device disables it rather than
                    // silently switching to another compositor or clipboard protocol.
                    if pump(&mut queue, &mut state).is_err() || state.finished { break; }
                    state.transfers.retain_mut(Transfer::advance);
                    match commands.recv_timeout(TICK) {
                        Ok(Command::Read(reply)) => { let _ = reply.send(read(&mut queue, &mut state)); }
                        Ok(Command::Write(text, reply)) => {
                            let bytes: Arc<[u8]> = String::from(text.clone()).into_bytes().into();
                            let source = manager.create_data_source(&qh, bytes);
                            for mime in MIME_TYPES { source.offer(mime.into()); }
                            device.set_selection(Some(&source));
                            state.own = Some((source, text));
                            let result = queue.roundtrip(&mut state).map_err(|_| ()).and_then(|_| {
                                if state.finished || state.own.is_none() { Err(()) } else { Ok(()) }
                            });
                            let _ = reply.send(result);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                Ok(())
            }

            fn read(queue: &mut EventQueue<State>, state: &mut State) -> Result<Option<ClipboardText>, ()> {
                if let Some((_, text)) = &state.own { return Ok(Some(text.clone())); }
                let Some(offer) = &state.current else { return Ok(None); };
                let Some(mime) = state.offers.get(&offer.id()).and_then(|types|
                    MIME_TYPES.iter().find(|mime| types.iter().any(|value| value == **mime)))
                else { return Ok(None); };
                let (mut pipe, peer) = UnixStream::pair().map_err(|_| ())?;
                pipe.set_nonblocking(true).map_err(|_| ())?;
                offer.receive((*mime).into(), peer.as_fd());
                drop(peer);
                let mut bytes = Vec::new();
                let mut scratch = [0; 4096];
                let deadline = Instant::now() + TIMEOUT;
                loop {
                    if Instant::now() >= deadline || state.finished { return Err(()); }
                    pump(queue, state)?;
                    state.transfers.retain_mut(Transfer::advance);
                    match pipe.read(&mut scratch) {
                        Ok(0) => break,
                        Ok(n) if bytes.len() + n <= MAX_TEXT_BYTES => bytes.extend_from_slice(&scratch[..n]),
                        Ok(_) => return Ok(None),
                        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => std::thread::sleep(TICK),
                        Err(_) => return Err(()),
                    }
                }
                Ok(String::from_utf8(bytes).ok().and_then(|text| ClipboardText::try_from(text).ok()))
            }
        }
    };
}

backend!(ext, "./protocols/ext-data-control-v1.xml",
    ext_data_control_manager_v1:ExtDataControlManagerV1,
    ext_data_control_device_v1:ExtDataControlDeviceV1,
    ext_data_control_source_v1:ExtDataControlSourceV1,
    ext_data_control_offer_v1:ExtDataControlOfferV1);
backend!(wlr, "./protocols/wlr-data-control-unstable-v1.xml",
    zwlr_data_control_manager_v1:ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1:ZwlrDataControlDeviceV1,
    zwlr_data_control_source_v1:ZwlrDataControlSourceV1,
    zwlr_data_control_offer_v1:ZwlrDataControlOfferV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an isolated compositor with a data-control global"]
    fn native_wayland_clipboard_round_trip() {
        if std::env::var_os("FOSS_RDP_TEST_WAYLAND_CLIPBOARD").is_none() {
            return;
        }
        let first = WaylandClipboard::new().expect("first data-control client");
        let second = WaylandClipboard::new().expect("second data-control client");
        let wait_for = |client: &WaylandClipboard, expected: ClipboardText| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if client.read() == Ok(Some(expected.clone())) {
                    return;
                }
                std::thread::sleep(TICK);
            }
            panic!("Wayland clipboard did not reach the expected value");
        };
        let unicode = ClipboardText::try_from("héllo Wayland 📝\n\n".to_owned()).unwrap();
        first.write(&unicode).expect("claim Wayland clipboard");
        wait_for(&second, unicode);
        let large = ClipboardText::try_from("é".repeat(MAX_TEXT_BYTES / 2)).unwrap();
        second.write(&large).expect("replace Wayland clipboard");
        wait_for(&first, large);
    }
}
