//! Direct wlroots input for an explicitly approved, single-monitor stream.
//!
//! This backend is only eligible when the RemoteDesktop portal interface is
//! definitely absent. ScreenCast consent alone is never control consent.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::CString;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use foss_rdp_protocol::InputEvent;
use wayland_client::protocol::{
    wl_callback::{self, WlCallback},
    wl_keyboard::{self, WlKeyboard},
    wl_output::{self, WlOutput},
    wl_pointer,
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

use super::wayland_consent::{request_control, ControlApproval};
use super::wayland_input_probe::{connect, same_logical_monitor};
use super::wlroots_keymap::CompiledKeymap;
use super::wlroots_protocols::virtual_keyboard::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use super::wlroots_protocols::virtual_pointer::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
use crate::capture::WaylandMonitor;
use crate::input::{InputConnection, InputError, InputInjector};

const SYNC_TIMEOUT: Duration = Duration::from_secs(3);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
const KEYMAP_LIMIT: u32 = 4 * 1024 * 1024;

fn failed(error: impl std::fmt::Display) -> InputError {
    InputError::Failed(error.to_string())
}

#[derive(Default)]
struct State {
    globals: HashMap<u32, (String, u32)>,
    sync_done: bool,
    monitoring: bool,
    invalid: bool,
    seat_keyboard: Option<WlKeyboard>,
    keyboard_available: bool,
    keymap: Option<Vec<u8>>,
    position: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
}

impl State {
    fn global(&self, interface: &str, min_version: u32) -> Result<(u32, u32), InputError> {
        let mut found = self
            .globals
            .iter()
            .filter(|(_, (name, _))| name == interface);
        let Some((&id, (_, version))) = found.next() else {
            return Err(failed(format!(
                "Wayland interface {interface} is unavailable"
            )));
        };
        if found.next().is_some() || *version < min_version {
            return Err(failed(format!(
                "Wayland interface {interface} is ambiguous or too old"
            )));
        }
        Ok((id, *version))
    }

    fn validate(&self, monitor: &WaylandMonitor) -> Result<(), InputError> {
        if self.invalid {
            return Err(failed("Wayland seat, output, or keymap changed"));
        }
        self.global("wl_seat", 1)?;
        self.global("wl_output", 1)?;
        self.global("zxdg_output_manager_v1", 1)?;
        self.global("zwp_virtual_keyboard_manager_v1", 1)?;
        self.global("zwlr_virtual_pointer_manager_v1", 2)?;
        if !self.keyboard_available || self.keymap.is_none() {
            return Err(failed(
                "Wayland seat did not provide a usable keyboard keymap",
            ));
        }
        if !same_logical_monitor(monitor, self.position, self.size) {
            return Err(failed("Wayland output does not match the captured monitor"));
        }
        Ok(())
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            state.sync_done = true;
        }
    }
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => {
                if state.monitoring && relevant_global(&interface) {
                    state.invalid = true;
                }
                state.globals.insert(name, (interface, version));
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some((interface, _)) = state.globals.remove(&name) {
                    if state.monitoring && relevant_global(&interface) {
                        state.invalid = true;
                    }
                }
            }
            _ => {}
        }
    }
}

fn relevant_global(interface: &str) -> bool {
    matches!(
        interface,
        "wl_seat"
            | "wl_output"
            | "zxdg_output_manager_v1"
            | "zwp_virtual_keyboard_manager_v1"
            | "zwlr_virtual_pointer_manager_v1"
    )
}

impl Dispatch<WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.monitoring
            && matches!(
                event,
                wl_output::Event::Geometry { .. }
                    | wl_output::Event::Mode { .. }
                    | wl_output::Event::Scale { .. }
                    | wl_output::Event::Name { .. }
            )
        {
            state.invalid = true;
        }
    }
}

impl Dispatch<ZxdgOutputV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                if state.monitoring && state.position != Some((x, y)) {
                    state.invalid = true;
                }
                state.position = Some((x, y));
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                if state.monitoring && state.size != Some((width, height)) {
                    state.invalid = true;
                }
                state.size = Some((width, height));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            let WEnum::Value(capabilities) = capabilities else {
                state.invalid = true;
                return;
            };
            let keyboard = capabilities.contains(wl_seat::Capability::Keyboard);
            if state.monitoring && state.keyboard_available && !keyboard {
                state.invalid = true;
            }
            state.keyboard_available = keyboard;
            if keyboard && state.seat_keyboard.is_none() {
                state.seat_keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Keymap { format, fd, size } = event {
            let result = (|| -> Result<Vec<u8>, ()> {
                if format != WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)
                    || size == 0
                    || size > KEYMAP_LIMIT
                {
                    return Err(());
                }
                let file = File::from(fd);
                let metadata = file.metadata().map_err(|_| ())?;
                if !metadata.is_file() || metadata.len() < u64::from(size) {
                    return Err(());
                }
                let mut data = vec![0; size as usize];
                file.read_exact_at(&mut data, 0).map_err(|_| ())?;
                Ok(data)
            })();
            match result {
                Ok(keymap) => {
                    if state.monitoring && state.keymap.as_ref() != Some(&keymap) {
                        state.invalid = true;
                    }
                    state.keymap = Some(keymap);
                }
                Err(()) => {
                    state.invalid = true;
                }
            }
        } else if let wl_keyboard::Event::Modifiers { group, .. } = event {
            // Multi-layout keymaps are not supported in the first backend.
            if group != 0 {
                state.invalid = true;
            }
        }
    }
}

wayland_client::delegate_noop!(State: ignore ZxdgOutputManagerV1);
wayland_client::delegate_noop!(State: ignore ZwpVirtualKeyboardManagerV1);
wayland_client::delegate_noop!(State: ignore ZwpVirtualKeyboardV1);
wayland_client::delegate_noop!(State: ignore ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(State: ignore ZwlrVirtualPointerV1);

/// Wait for a Wayland sync without indefinitely blocking on a compositor or
/// a stale connection. The cancellation flag is checked at least every 20ms.
fn sync(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    context: &InputConnection,
) -> Result<(), InputError> {
    state.sync_done = false;
    let _sync = connection.display().sync(&queue.handle(), ());
    connection.flush().map_err(failed)?;
    let deadline = Instant::now() + SYNC_TIMEOUT;
    while !state.sync_done {
        if context.cancelled.load(Ordering::Acquire) {
            return Err(failed("input connection cancelled"));
        }
        queue.dispatch_pending(state).map_err(failed)?;
        if state.sync_done {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(failed("Wayland input initialization timed out"));
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut pollfd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout = remaining.min(Duration::from_millis(20)).as_millis().max(1) as i32;
        // SAFETY: pollfd references one valid, initialized pollfd.
        let result = unsafe { libc::poll(&mut pollfd, 1, timeout) };
        if result < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(failed(error));
        }
        if result > 0 {
            guard.read().map_err(failed)?;
        }
    }
    if state.invalid {
        return Err(failed("Wayland seat, output, or keymap changed"));
    }
    Ok(())
}

fn keymap_file(bytes: &[u8]) -> Result<File, InputError> {
    let name = CString::new("foss-rdp-keymap").map_err(failed)?;
    // SAFETY: name is NUL-terminated; on success this returns a new owned fd.
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(failed(std::io::Error::last_os_error()));
    }
    // SAFETY: fd is freshly returned by memfd_create and has no other owner.
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(bytes).map_err(failed)?;
    file.seek(SeekFrom::Start(0)).map_err(failed)?;
    Ok(file)
}

pub(super) fn open(context: InputConnection) -> Result<Box<dyn InputInjector>, InputError> {
    open_with_approval(context, |context| {
        request_control(context.peer, &context.cancelled, CONSENT_TIMEOUT).map_err(failed)
    })
}

fn open_with_approval(
    context: InputConnection,
    approve: impl FnOnce(&InputConnection) -> Result<ControlApproval, InputError>,
) -> Result<Box<dyn InputInjector>, InputError> {
    let monitor = context
        .monitor
        .clone()
        .ok_or_else(|| failed("captured monitor identity is unavailable"))?;
    let connection = Connection::from_socket(connect().map_err(failed)?).map_err(failed)?;
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    let registry = connection.display().get_registry(&qh, ());
    let mut state = State::default();
    sync(&connection, &mut queue, &mut state, &context)?;
    let (seat_id, seat_version) = state.global("wl_seat", 1)?;
    let (output_id, output_version) = state.global("wl_output", 1)?;
    let (xdg_id, xdg_version) = state.global("zxdg_output_manager_v1", 1)?;
    let (keyboard_id, _) = state.global("zwp_virtual_keyboard_manager_v1", 1)?;
    let (pointer_id, _) = state.global("zwlr_virtual_pointer_manager_v1", 2)?;
    let seat = registry.bind::<WlSeat, _, _>(seat_id, seat_version.min(7), &qh, ());
    let output = registry.bind::<WlOutput, _, _>(output_id, output_version.min(3), &qh, ());
    let output_manager =
        registry.bind::<ZxdgOutputManagerV1, _, _>(xdg_id, xdg_version.min(3), &qh, ());
    let _logical = output_manager.get_xdg_output(&output, &qh, ());
    // The first roundtrip receives seat capabilities and asks for its keyboard;
    // the second receives the compositor's keyboard keymap.
    sync(&connection, &mut queue, &mut state, &context)?;
    sync(&connection, &mut queue, &mut state, &context)?;
    state.validate(&monitor)?;
    let keymap_bytes = state
        .keymap
        .as_ref()
        .ok_or_else(|| failed("missing keymap"))?
        .clone();
    let keymap = CompiledKeymap::compile(&keymap_bytes).map_err(failed)?;
    state.monitoring = true;

    match approve(&context)? {
        ControlApproval::Approved => {}
        ControlApproval::Denied => {
            return Err(InputError::PermissionDenied(
                "local control approval denied".into(),
            ));
        }
        ControlApproval::Cancelled => return Err(failed("input connection cancelled")),
        ControlApproval::TimedOut => {
            return Err(InputError::PermissionDenied(
                "local control approval timed out".into(),
            ));
        }
    }
    // Recheck pending changes and cancellation before creating virtual devices.
    sync(&connection, &mut queue, &mut state, &context)?;
    state.validate(&monitor)?;
    if context.cancelled.load(Ordering::Acquire) {
        return Err(failed("input connection cancelled"));
    }
    let keyboard_manager =
        registry.bind::<ZwpVirtualKeyboardManagerV1, _, _>(keyboard_id, 1, &qh, ());
    let pointer_manager =
        registry.bind::<ZwlrVirtualPointerManagerV1, _, _>(pointer_id, 2, &qh, ());
    let keyboard = keyboard_manager.create_virtual_keyboard(&seat, &qh, ());
    let pointer =
        pointer_manager.create_virtual_pointer_with_output(Some(&seat), Some(&output), &qh, ());
    let keymap_file = keymap_file(&keymap_bytes)?;
    keyboard.keymap(1, keymap_file.as_fd(), keymap_bytes.len() as u32);
    sync(&connection, &mut queue, &mut state, &context)?;
    state.validate(&monitor)?;
    if context.cancelled.load(Ordering::Acquire) {
        return Err(failed("input connection cancelled"));
    }
    tracing::info!("local user approved wlroots remote control for one connection");
    Ok(Box::new(WlrootsInput {
        connection,
        queue,
        state,
        monitor,
        context,
        keyboard,
        pointer,
        _keymap_file: keymap_file,
        keymap,
        held_keys: BTreeMap::new(),
        held_buttons: BTreeSet::new(),
        locked: 0,
        start: Instant::now(),
    }))
}

struct WlrootsInput {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    monitor: WaylandMonitor,
    context: InputConnection,
    keyboard: ZwpVirtualKeyboardV1,
    pointer: ZwlrVirtualPointerV1,
    _keymap_file: File,
    keymap: CompiledKeymap,
    held_keys: BTreeMap<u32, u32>,
    held_buttons: BTreeSet<u32>,
    locked: u32,
    start: Instant,
}

impl WlrootsInput {
    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    fn check(&mut self) -> Result<(), InputError> {
        if self.context.cancelled.load(Ordering::Acquire) {
            return Err(failed("input connection cancelled"));
        }
        // Drain any ready compositor events without blocking the input worker.
        // An excessive event flood fails closed rather than starving teardown.
        for _ in 0..64 {
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(failed)?;
            self.state.validate(&self.monitor)?;
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let mut pollfd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pollfd references one valid, initialized pollfd.
            let result = unsafe { libc::poll(&mut pollfd, 1, 0) };
            if result < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(failed(error));
            }
            if result == 0 {
                return Ok(());
            }
            guard.read().map_err(failed)?;
        }
        Err(failed("Wayland input event queue did not become idle"))
    }
}

// A client can report a different logical keysym on key-up if modifiers
// changed while the physical key was held. Release by the original evdev
// code in that case, rather than leaving the remote key stuck.
fn take_held_key(
    held: &mut BTreeMap<u32, u32>,
    keymap: &CompiledKeymap,
    keysym: u32,
) -> Option<u32> {
    if let Some(code) = held.remove(&keysym) {
        return Some(code);
    }
    let code = keymap.keycode(keysym)?;
    let original = held
        .iter()
        .find_map(|(&symbol, &held_code)| (held_code == code).then_some(symbol))?;
    held.remove(&original)
}

impl InputInjector for WlrootsInput {
    fn release_all(&mut self) -> Result<(), InputError> {
        let time = self.time();
        for code in self.held_keys.values() {
            self.keyboard.key(time, *code, 0);
        }
        // Keep lock state, but release all depressed modifiers.
        self.keyboard.modifiers(0, 0, self.locked, 0);
        for code in &self.held_buttons {
            self.pointer
                .button(time, *code, wl_pointer::ButtonState::Released);
        }
        self.pointer.frame();
        self.connection.flush().map_err(failed)?;
        self.held_keys.clear();
        self.held_buttons.clear();
        self.check()
    }

    fn backend_name(&self) -> &'static str {
        "wayland-wlroots-virtual-input"
    }
    fn poll(&mut self) -> Result<(), InputError> {
        self.check()
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError> {
        self.check()?;
        let time = self.time();
        match *event {
            InputEvent::PointerMove { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return Err(failed("invalid pointer position"));
                }
                const EXTENT: u32 = 65535;
                self.pointer.motion_absolute(
                    time,
                    (x.clamp(0.0, 1.0) * EXTENT as f32).round() as u32,
                    (y.clamp(0.0, 1.0) * EXTENT as f32).round() as u32,
                    EXTENT,
                    EXTENT,
                );
                self.pointer.frame();
            }
            InputEvent::PointerButton { button, pressed } => {
                let code = match button {
                    1 => 0x110,
                    2 => 0x112,
                    3 => 0x111,
                    8 => 0x116,
                    9 => 0x115,
                    _ => return Ok(()),
                };
                tracing::debug!(button, evdev_code = code, pressed, "wlroots pointer button");
                let changed = if pressed {
                    self.held_buttons.insert(code)
                } else {
                    self.held_buttons.remove(&code)
                };
                if changed {
                    self.pointer.button(
                        time,
                        code,
                        if pressed {
                            wl_pointer::ButtonState::Pressed
                        } else {
                            wl_pointer::ButtonState::Released
                        },
                    );
                    self.pointer.frame();
                }
            }
            InputEvent::Key {
                keysym,
                pressed,
                modifiers,
            } => {
                let keycode = if pressed {
                    if self.held_keys.contains_key(&keysym) {
                        return Ok(());
                    }
                    let Some(code) = self.keymap.keycode(keysym) else {
                        tracing::debug!("unsupported keysym {keysym:#x}");
                        return Ok(());
                    };
                    if self.held_keys.values().any(|held| *held == code) {
                        return Ok(());
                    }
                    self.held_keys.insert(keysym, code);
                    self.locked ^= self.keymap.lock_mask(keysym);
                    Some(code)
                } else {
                    take_held_key(&mut self.held_keys, &self.keymap, keysym)
                };
                if (0xff51..=0xff54).contains(&keysym) {
                    tracing::debug!(keysym, keycode, pressed, "wlroots arrow key");
                }
                self.keyboard.modifiers(
                    self.keymap.depressed_modifiers(modifiers),
                    0,
                    self.locked,
                    0,
                );
                if let Some(code) = keycode {
                    self.keyboard.key(time, code, u32::from(pressed));
                }
            }
            InputEvent::Wheel { dx, dy } => {
                if !dx.is_finite() || !dy.is_finite() {
                    return Err(failed("invalid scroll delta"));
                }
                tracing::debug!(dx, dy, "wlroots scroll");
                // The wire event carries continuous deltas, not wheel-detent
                // metadata. Advertising them as wheel events with no discrete
                // steps can cause compositor clients to discard the scroll.
                if dx != 0.0 || dy != 0.0 {
                    self.pointer.axis_source(wl_pointer::AxisSource::Continuous);
                }
                if dx != 0.0 {
                    self.pointer.axis(
                        time,
                        wl_pointer::Axis::HorizontalScroll,
                        f64::from(dx.clamp(-1000.0, 1000.0)),
                    );
                }
                if dy != 0.0 {
                    self.pointer.axis(
                        time,
                        wl_pointer::Axis::VerticalScroll,
                        f64::from(dy.clamp(-1000.0, 1000.0)),
                    );
                }
                self.pointer.frame();
            }
        }
        self.connection.flush().map_err(failed)
    }
}

impl Drop for WlrootsInput {
    fn drop(&mut self) {
        let time = self.time();
        for code in self.held_keys.values() {
            self.keyboard.key(time, *code, 0);
        }
        self.keyboard.modifiers(0, 0, 0, 0);
        for code in &self.held_buttons {
            self.pointer
                .button(time, *code, wl_pointer::ButtonState::Released);
        }
        if !self.held_buttons.is_empty() {
            self.pointer.frame();
        }
        self.keyboard.destroy();
        self.pointer.destroy();
        let _ = self.connection.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicBool, Arc};

    fn context() -> InputConnection {
        InputConnection {
            peer: "127.0.0.1:1234".parse().unwrap(),
            cancelled: Arc::new(AtomicBool::new(false)),
            monitor: Some(WaylandMonitor {
                position: Some((0, 0)),
                size: Some((1280, 720)),
                mapping_id: None,
            }),
            pixel_size: None,
            portal_clipboard: false,
        }
    }

    // A headless compositor has no physical keyboard. Advertise a virtual
    // keyboard with an ordinary US keymap so the injector can obtain the
    // seat's keymap exactly as it would on a physical desktop. This is used
    // solely by the isolated CI test, not by production input selection.
    struct TestKeyboard {
        connection: Connection,
        keyboard: ZwpVirtualKeyboardV1,
        _queue: EventQueue<State>,
        _file: File,
    }

    impl TestKeyboard {
        fn activate(&self) {
            // Sway can select a different seat keyboard after a virtual device
            // is destroyed. Reactivate this test fixture before reopening.
            self.keyboard.key(1, 30, 1);
            self.keyboard.key(2, 30, 0);
            self.connection.flush().unwrap();
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    impl Drop for TestKeyboard {
        fn drop(&mut self) {
            self.keyboard.destroy();
            let _ = self.connection.flush();
        }
    }

    fn test_keyboard() -> TestKeyboard {
        let context = context();
        let connection = Connection::from_socket(connect().unwrap()).unwrap();
        let mut queue = connection.new_event_queue();
        let qh = queue.handle();
        let registry = connection.display().get_registry(&qh, ());
        let mut state = State::default();
        sync(&connection, &mut queue, &mut state, &context).unwrap();
        let (seat_id, seat_version) = state.global("wl_seat", 1).unwrap();
        let (manager_id, _) = state.global("zwp_virtual_keyboard_manager_v1", 1).unwrap();
        let seat = registry.bind::<WlSeat, _, _>(seat_id, seat_version.min(7), &qh, ());
        let manager = registry.bind::<ZwpVirtualKeyboardManagerV1, _, _>(manager_id, 1, &qh, ());
        let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
        let bytes = super::super::wlroots_keymap::tests::us_keymap();
        let file = keymap_file(&bytes).unwrap();
        keyboard.keymap(1, file.as_fd(), bytes.len() as u32);
        sync(&connection, &mut queue, &mut state, &context).unwrap();
        TestKeyboard {
            connection,
            keyboard,
            _queue: queue,
            _file: file,
        }
    }

    #[test]
    fn release_matches_original_physical_key_after_modifiers_change() {
        let keymap =
            CompiledKeymap::compile(&super::super::wlroots_keymap::tests::us_keymap()).unwrap();
        let mut held = BTreeMap::from([(0x41, 30)]); // Shift+A was pressed
        assert_eq!(take_held_key(&mut held, &keymap, 0x61), Some(30)); // release is now a
        assert!(held.is_empty());
        assert_eq!(take_held_key(&mut held, &keymap, 0x61), None);
    }

    #[test]
    #[ignore = "requires an isolated headless wlroots compositor and focused Wayland event viewer"]
    fn wlroots_injects_events_in_headless_sway() {
        if std::env::var_os("FOSS_RDP_RUN_WLROOTS_INPUT_TESTS").is_none() {
            eprintln!("skipping: isolated wlroots input test is not enabled");
            return;
        }
        let physical_keyboard = test_keyboard();
        // A mismatched capture must not even offer local control approval.
        let mut wrong_monitor = context();
        wrong_monitor.monitor.as_mut().unwrap().size = Some((999, 720));
        let mut prompted = false;
        assert!(open_with_approval(wrong_monitor, |_| {
            prompted = true;
            Ok(ControlApproval::Approved)
        })
        .is_err());
        assert!(!prompted);
        // Refusal and a disconnect racing with approval are both fail-closed.
        assert!(matches!(
            open_with_approval(context(), |_| Ok(ControlApproval::Denied)),
            Err(InputError::PermissionDenied(_))
        ));
        assert!(open_with_approval(context(), |context| {
            context.cancelled.store(true, Ordering::Release);
            Ok(ControlApproval::Approved)
        })
        .is_err());
        // The headless harness supplies a fake zenity executable in its
        // private PATH. This exercises the production approval subprocess and
        // argument construction without bypassing it in production code.
        let mut input = open(context()).expect("open local-approved virtual input");
        // Allow the compositor and event viewer to receive seat capabilities.
        std::thread::sleep(Duration::from_millis(200));
        for event in [
            InputEvent::PointerMove { x: 0.25, y: 0.25 },
            InputEvent::PointerMove { x: 0.5, y: 0.5 },
            InputEvent::PointerButton {
                button: 1,
                pressed: true,
            },
            InputEvent::PointerButton {
                button: 1,
                pressed: false,
            },
            InputEvent::PointerButton {
                button: 2,
                pressed: true,
            },
            InputEvent::PointerButton {
                button: 2,
                pressed: false,
            },
            InputEvent::Wheel { dx: 0.0, dy: 30.0 },
            InputEvent::Key {
                keysym: 0xff51,
                pressed: true,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff51,
                pressed: false,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff52,
                pressed: true,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff52,
                pressed: false,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff53,
                pressed: true,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff53,
                pressed: false,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff54,
                pressed: true,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xff54,
                pressed: false,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0x61,
                pressed: true,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0x61,
                pressed: false,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0xffe1,
                pressed: true,
                modifiers: crate::input::modifiers::SHIFT,
            },
            InputEvent::Key {
                keysym: 0x41,
                pressed: true,
                modifiers: crate::input::modifiers::SHIFT,
            },
            InputEvent::Key {
                keysym: 0xffe1,
                pressed: false,
                modifiers: 0,
            },
            InputEvent::Key {
                keysym: 0x61,
                pressed: false,
                modifiers: 0,
            },
            // Leave one key and button pressed: Drop must release them.
            InputEvent::Key {
                keysym: 0x62,
                pressed: true,
                modifiers: 0,
            },
            InputEvent::PointerButton {
                button: 3,
                pressed: true,
            },
        ] {
            input.inject(&event).expect("inject test event");
        }
        std::thread::sleep(Duration::from_millis(150));
        drop(input);
        std::thread::sleep(Duration::from_millis(250));
        // The shell harness asserts that wev actually observed the events,
        // including release of the held key and button during Drop.

        // The isolated labwc harness also exercises the event sequence above;
        // the output-change assertions below require Sway's IPC commands.
        if std::env::var_os("FOSS_RDP_TEST_LABWC").is_some() {
            return;
        }

        // An output change during approval must invalidate the candidate
        // before any virtual devices are opened. This compositor is isolated
        // and is discarded by the test harness afterward.
        let changed = open_with_approval(context(), |_| {
            sway_command("output * pos 100 0");
            Ok(ControlApproval::Approved)
        });
        assert!(changed.is_err(), "a changed output cannot reuse approval");
        sway_command("output * pos 0 0");
        std::thread::sleep(Duration::from_millis(150));

        // Also stop an already-approved injector as soon as an output changes,
        // even if the client has stopped sending input events.
        physical_keyboard.activate();
        let mut watched = open_with_approval(context(), |_| Ok(ControlApproval::Approved))
            .expect("reopen virtual input");
        sway_command("output * pos 100 0");
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if watched.poll().is_err() {
                break;
            }
            assert!(Instant::now() < deadline, "output change was not detected");
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(watched);
        sway_command("output * pos 0 0");
    }

    fn sway_command(command: &str) {
        let output = std::process::Command::new("swaymsg")
            .args(["-r", command])
            .output()
            .expect("run swaymsg");
        assert!(output.status.success(), "swaymsg failed: {output:?}");
        let reply = String::from_utf8_lossy(&output.stdout);
        assert!(
            reply.contains("\"success\":true") || reply.contains("\"success\": true"),
            "swaymsg rejected command: {reply}"
        );
    }
}
