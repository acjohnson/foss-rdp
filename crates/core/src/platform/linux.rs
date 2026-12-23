//! Linux capture/input backends — Wayland, X11, and Xlibre.
//!
//! * **X11 / Xlibre** (implemented, M1): capture via **MIT-SHM** shared
//!   memory when the server supports it (zero-copy: the X server renders
//!   straight into a process-shared segment), with automatic fallback to
//!   plain `GetImage` over the socket. Input via the XTEST extension.
//!   Xlibre is API-compatible with X11 and uses this exact code path.
//!   XDamage can skip pixel reads on unchanged desktops, with periodic forced
//!   reads and automatic full-capture fallback when unavailable.
//! * **Wayland** (M2): capture through ashpd's xdg-desktop-portal
//!   ScreenCast API and PipeWire; input through the RemoteDesktop portal.
//!   Portal consent and session lifetime remain under compositor control.
//!
//! Runtime backend selection follows the active session: WAYLAND_DISPLAY
//! selects Wayland, otherwise X11. An explicit backend always overrides it.

use std::collections::{HashMap, HashSet};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::damage::{ConnectionExt as _, ReportLevel};
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use crate::capture::{now_us, Capture, CaptureError, Frame, PixelFormat};
use crate::input::{InputConnection, InputError, InputInjector};
use foss_rdp_protocol::InputEvent;

/// Available Linux capture backends, best first.
pub const BACKENDS: &[&str] = &["wayland", "x11"];

/// Session backend selection. A supplied value always wins over environment
/// detection, allowing callers and tests to force a specific display stack.
fn selected_backend(backend: Option<&str>) -> &str {
    backend.unwrap_or_else(|| {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            "wayland"
        } else {
            "x11"
        }
    })
}

/// Probe the public Clipboard portal without opening a session or prompting.
pub async fn clipboard_portal_available() -> bool {
    super::wayland::clipboard_portal_available().await
}

/// Create a Linux capture backend for the given display/screen index.
pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    match selected_backend(backend) {
        "x11" => Ok(Box::new(X11Capture::open(Some(display as usize))?)),
        "wayland" => super::wayland::open_capture(),
        other => Err(CaptureError::Failed(format!(
            "unknown linux capture backend: {other}"
        ))),
    }
}

/// Create a Linux input injector backend.
pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    match selected_backend(backend) {
        "x11" => Ok(Box::new(X11Input::open()?)),
        "wayland" => {
            let result = super::wayland::open_input(None);
            if backend.is_none() {
                report_missing_portal_capabilities(result, super::wayland_input_probe::probe)
            } else {
                result
            }
        }
        other => Err(InputError::Failed(format!(
            "unknown linux input backend: {other}"
        ))),
    }
}

/// Create input for a live stream. Automatic Wayland selection prefers the
/// RemoteDesktop portal and can use locally approved wlroots input only when
/// that exact portal interface is definitely absent.
pub fn create_input_injector_for_connection(
    backend: Option<&str>,
    connection: InputConnection,
) -> Result<Box<dyn InputInjector>, InputError> {
    if backend.is_none() && selected_backend(backend) == "wayland" {
        let monitor = connection.monitor.clone();
        select_connection_input(
            super::wayland::open_input_with_clipboard(
                connection.pixel_size,
                connection.portal_clipboard,
            ),
            || super::wayland_input_probe::probe_monitor(monitor.as_ref()),
            || super::wlroots_input::open(connection),
        )
    } else if backend == Some("wayland") && connection.portal_clipboard {
        super::wayland::open_input_with_clipboard(connection.pixel_size, true)
    } else {
        create_input_injector(backend)
    }
}

fn select_connection_input(
    portal: Result<Box<dyn InputInjector>, InputError>,
    probe: impl FnOnce() -> Result<super::wayland_input_probe::ProbeResult, String>,
    fallback: impl FnOnce() -> Result<Box<dyn InputInjector>, InputError>,
) -> Result<Box<dyn InputInjector>, InputError> {
    use super::wayland_input_probe::ProbeResult;
    match portal {
        Err(InputError::RemoteDesktopUnavailable(message)) => match probe() {
            Ok(ProbeResult::Candidate) => {
                tracing::info!(
                    "RemoteDesktop portal unavailable; checking locally approved wlroots input"
                );
                fallback()
            }
            Ok(ProbeResult::MissingProtocols) => Err(InputError::RemoteDesktopUnavailable(
                format!("{message}; required wlroots virtual-input protocols are not available"),
            )),
            Ok(ProbeResult::AmbiguousLayout) => Err(InputError::RemoteDesktopUnavailable(format!(
                "{message}; wlroots input requires one seat and one output matching the captured monitor"
            ))),
            Err(error) => Err(InputError::RemoteDesktopUnavailable(format!(
                "{message}; could not inspect Wayland input capabilities: {error}"
            ))),
        },
        other => other,
    }
}

// The context-free factory cannot identify a live peer or captured output,
// so it can only report capabilities. Portal denial and transient failures do
// not trigger even this read-only probe.
fn report_missing_portal_capabilities(
    portal: Result<Box<dyn InputInjector>, InputError>,
    probe: impl FnOnce() -> Result<super::wayland_input_probe::ProbeResult, String>,
) -> Result<Box<dyn InputInjector>, InputError> {
    use super::wayland_input_probe::ProbeResult;
    match portal {
        Err(InputError::RemoteDesktopUnavailable(message)) => {
            let detail = match probe() {
                Ok(ProbeResult::Candidate) => {
                    "wlroots virtual input requires a live stream and per-connection local approval"
                        .to_owned()
                }
                Ok(ProbeResult::MissingProtocols) => {
                    "required wlroots virtual input protocols were not advertised".to_owned()
                }
                Ok(ProbeResult::AmbiguousLayout) => {
                    "wlroots input requires one seat and one output matching the captured monitor"
                        .to_owned()
                }
                Err(error) => format!("could not inspect Wayland input capabilities: {error}"),
            };
            Err(InputError::RemoteDesktopUnavailable(format!(
                "{message}; {detail}"
            )))
        }
        other => other,
    }
}

// ---------------------------------------------------------------------------
// X11 capture (MIT-SHM with GetImage fallback)
// ---------------------------------------------------------------------------

/// State for a MIT-SHM capture path.
///
/// A SysV shared-memory segment is created once, attached to the X server
/// (`shmseg`), and mapped into this process (`ptr`). Each capture is a
/// `ShmGetImage` round-trip in which the server writes pixels directly into
/// that segment — no multi-megabyte socket transfers.
struct ShmState {
    /// X server-side segment id.
    shmseg: u32,
    /// Local mapping (detached in `X11Capture::drop`).
    ptr: *mut u8,
    /// Mapping length in bytes (`width * height * 4`).
    len: usize,
}

// SAFETY: the mapping is process-global plain memory and `X11Capture` is
// only ever used from one thread at a time (`Capture::capture` takes
// `&mut self`); `RustConnection` is itself `Send`.
unsafe impl Send for ShmState {}

/// X11 root-window capture.
///
/// M1 captures full frames: MIT-SHM when available (fast path), plain
/// `GetImage` otherwise. Rows are 32 bpp (`width * 4` bytes); anything else
/// is rejected loudly rather than mis-parsed.
pub struct X11Capture {
    conn: RustConnection,
    root: Window,
    width: u16,
    height: u16,
    /// True when the server stores pixels most-significant-byte first; we
    /// byte-swap into little-endian BGRA on read.
    byte_swap: bool,
    /// `Some` when MIT-SHM setup succeeded.
    shm: Option<ShmState>,
    damage: Option<u32>,
}

impl X11Capture {
    /// Open the root window of `screen_index` (defaults to the connection's
    /// screen) on the display named by `$DISPLAY`.
    pub fn open(screen_index: Option<usize>) -> Result<Self, CaptureError> {
        let (conn, default_screen) =
            x11rb::connect(None).map_err(|e| CaptureError::Failed(e.to_string()))?;
        let idx = screen_index.unwrap_or(default_screen);
        let screen = conn
            .setup()
            .roots
            .get(idx)
            .ok_or_else(|| CaptureError::Failed(format!("display has no screen #{idx}")))?;
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;
        let byte_swap = conn.setup().image_byte_order == ImageOrder::MSB_FIRST;

        let shm = setup_shm(&conn, width, height);
        let damage = (|| {
            conn.damage_query_version(1, 1).ok()?.reply().ok()?;
            let id = conn.generate_id().ok()?;
            conn.damage_create(id, root, ReportLevel::NON_EMPTY)
                .ok()?
                .check()
                .ok()?;
            Some(id)
        })();
        tracing::info!(
            backend = if shm.is_some() {
                "x11-shm"
            } else {
                "x11-getimage"
            },
            width,
            height,
            native_damage = damage.is_some(),
            "X11 capture opened"
        );

        Ok(Self {
            conn,
            root,
            width,
            height,
            byte_swap,
            shm,
            damage,
        })
    }

    /// Capture via MIT-SHM. Returns `None` if SHM is unavailable or this
    /// particular call failed (caller falls back to plain `GetImage`).
    fn capture_shm(&self) -> Option<Vec<u8>> {
        let shm = self.shm.as_ref()?;
        // ImageFormat::Z_PIXMAP == 2 (the field is private; the protocol
        // value is fixed by the X protocol spec).
        const Z_PIXMAP: u8 = 2;
        let cookie = self
            .conn
            .shm_get_image(
                self.root,
                0,
                0,
                self.width,
                self.height,
                u32::MAX, // AllPlanes
                Z_PIXMAP,
                shm.shmseg,
                0,
            )
            .ok()?;
        cookie.reply().ok()?;

        // The server has written into our segment; copy it out (memcpy is
        // cheap — the expensive part, socket transit, is what SHM removes).
        // SAFETY: `ptr`/`len` describe the mapping owned by this struct,
        // sized exactly for this screen; the reply above guarantees the
        // server finished writing.
        let mut data = unsafe { std::slice::from_raw_parts(shm.ptr, shm.len) }.to_vec();
        if self.byte_swap {
            for px in data.as_chunks_mut::<4>().0 {
                px.reverse();
            }
        }
        Some(data)
    }
}

impl Capture for X11Capture {
    fn backend_name(&self) -> &'static str {
        if self.shm.is_some() {
            "x11-shm"
        } else {
            "x11"
        }
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }

    fn capture_if_changed(&mut self, force: bool) -> Result<Option<Frame>, CaptureError> {
        let Some(damage) = self.damage else {
            return self.capture().map(Some);
        };
        let mut changed = force;
        while let Some(event) = self
            .conn
            .poll_for_event()
            .map_err(|e| CaptureError::Failed(e.to_string()))?
        {
            if matches!(event, Event::DamageNotify(event) if event.damage == damage) {
                changed = true;
            }
        }
        if !changed {
            return Ok(None);
        }
        // Clear BEFORE reading: damage arriving during/after capture remains
        // signalled for the next poll. Never clear a new update after reading.
        let cleared = self
            .conn
            .damage_subtract(damage, 0u32, 0u32)
            .ok()
            .and_then(|cookie| cookie.check().ok())
            .is_some();
        if !cleared {
            tracing::warn!("XDamage unavailable; falling back to full-frame polling");
            let _ = self.conn.damage_destroy(damage);
            self.damage = None;
        }
        self.capture().map(Some)
    }

    fn capture(&mut self) -> Result<Frame, CaptureError> {
        if let Some(data) = self.capture_shm() {
            return Ok(Frame {
                width: self.width as u32,
                height: self.height as u32,
                format: PixelFormat::Bgra8,
                stride: self.width as usize * 4,
                data,
                timestamp_us: now_us(),
            });
        }

        // Fallback: plain GetImage over the socket.
        let cookie = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                0,
                0,
                self.width,
                self.height,
                u32::MAX, // AllPlanes
            )
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        let reply = cookie
            .reply()
            .map_err(|e| CaptureError::Failed(e.to_string()))?;

        let expected = self.width as usize * self.height as usize * 4;
        if reply.data.len() != expected {
            return Err(CaptureError::Failed(format!(
                "unsupported screen format: got {} bytes for {}x{}, expected {} (32 bpp required)",
                reply.data.len(),
                self.width,
                self.height,
                expected
            )));
        }

        let mut data = reply.data;
        if self.byte_swap {
            // Server is MSBFirst: bytes arrive [A,R,G,B]; normalize to
            // little-endian BGRA [B,G,R,A].
            for px in data.as_chunks_mut::<4>().0 {
                px.reverse();
            }
        }

        Ok(Frame {
            width: self.width as u32,
            height: self.height as u32,
            format: PixelFormat::Bgra8,
            stride: self.width as usize * 4,
            data,
            timestamp_us: now_us(),
        })
    }
}

impl Drop for X11Capture {
    fn drop(&mut self) {
        if let Some(damage) = self.damage.take() {
            let _ = self.conn.damage_destroy(damage);
            let _ = self.conn.flush();
        }
        if let Some(shm) = self.shm.take() {
            let _ = self.conn.shm_detach(shm.shmseg);
            let _ = self.conn.flush();
            // SAFETY: `ptr` came from `shmat` in `setup_shm` and has not
            // been detached yet; the SysV segment itself was marked
            // `IPC_RMID` at creation, so it is freed with this last detach.
            unsafe {
                libc::shmdt(shm.ptr.cast());
            }
        }
    }
}

/// Set up a MIT-SHM segment for `width x height` 32-bpp pixels.
///
/// Returns `None` (with cleanup) whenever any step fails — the caller then
/// uses the plain `GetImage` path, so SHM is a pure optimization.
fn setup_shm(conn: &RustConnection, width: u16, height: u16) -> Option<ShmState> {
    // Extension must be advertised.
    let has_ext = conn
        .extension_information(x11rb::protocol::shm::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    if !has_ext {
        return None;
    }

    let size = width as usize * height as usize * 4;
    if size == 0 {
        return None;
    }

    // Create the SysV segment (id == -1 on failure).
    // SAFETY: plain SysV IPC calls; no pointers besides nulls.
    let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
    if shmid < 0 {
        return None;
    }
    let cleanup_shmid = |id: i32| {
        // SAFETY: `id` is the segment we just created.
        unsafe {
            libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
        }
    };

    // Attach it to the X server.
    let shmseg = conn.generate_id().ok()?;
    match conn.shm_attach(shmseg, shmid as u32, false) {
        Ok(cookie) => {
            if cookie.check().is_err() {
                cleanup_shmid(shmid);
                return None;
            }
        }
        Err(_) => {
            cleanup_shmid(shmid);
            return None;
        }
    }

    // Map it into this process.
    // SAFETY: SysV attach of our own segment; SHM_FAILED is (void*)-1.
    let ptr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
    if ptr as isize == -1 {
        let _ = conn.shm_detach(shmseg);
        let _ = conn.flush();
        cleanup_shmid(shmid);
        return None;
    }

    // Mark for removal now: the segment persists while attached (ours and
    // the X server's) and disappears when the last party detaches.
    // SAFETY: `shmid` is ours; null info pointer is legal for RMID.
    unsafe {
        libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
    }

    Some(ShmState {
        shmseg,
        ptr: ptr as *mut u8,
        len: size,
    })
}

// ---------------------------------------------------------------------------
// X11 input injection (XTEST)
// ---------------------------------------------------------------------------

/// XTEST-based input injector.
///
/// Pointer coordinates arrive normalized (`0.0..=1.0`) and are mapped onto
/// the server's root window. Keysyms are resolved to physical keycodes
/// through the *server's* keyboard mapping, so typing follows the layout
/// configured on the machine being controlled. Mouse wheel is synthesized
/// as buttons 4/5 (vertical) and 6/7 (horizontal) — the core X11 convention.
pub struct X11Input {
    conn: RustConnection,
    root: Window,
    screen_width: u16,
    screen_height: u16,
    keysym_to_keycode: HashMap<u32, u8>,
    held_keys: HashSet<u8>,
    held_buttons: HashSet<u8>,
}

impl X11Input {
    pub fn open() -> Result<Self, InputError> {
        let (conn, screen_num) =
            x11rb::connect(None).map_err(|e| InputError::Failed(e.to_string()))?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| InputError::Failed("no screen on display".into()))?;
        let root = screen.root;
        let screen_width = screen.width_in_pixels;
        let screen_height = screen.height_in_pixels;

        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let count = max.saturating_sub(min) + 1;
        let mapping = conn
            .get_keyboard_mapping(min, count)
            .map_err(|e| InputError::Failed(e.to_string()))?
            .reply()
            .map_err(|e| InputError::Failed(e.to_string()))?;
        let per = mapping.keysyms_per_keycode as usize;
        let mut keysym_to_keycode = HashMap::new();
        if per > 0 {
            for (i, chunk) in mapping.keysyms.chunks(per).enumerate() {
                let keycode = min + i as u8;
                // First non-zero keysym per keycode wins (level-0/1 group).
                if let Some(&keysym) = chunk.iter().find(|&&ks| ks != 0) {
                    keysym_to_entry(&mut keysym_to_keycode, keysym, keycode);
                }
            }
        }

        Ok(Self {
            conn,
            root,
            screen_width,
            screen_height,
            keysym_to_keycode,
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
        })
    }

    /// Send one XTEST fake event and wait for the server to accept it
    /// (keeps async X errors from being mis-attributed to later requests).
    fn fake(&self, event_type: u8, detail: u8, x: i16, y: i16) -> Result<(), InputError> {
        let cookie = self
            .conn
            .xtest_fake_input(event_type, detail, x11rb::CURRENT_TIME, self.root, x, y, 0)
            .map_err(|e| InputError::Failed(e.to_string()))?;
        cookie
            .check()
            .map_err(|e| InputError::Failed(e.to_string()))
    }

    fn tap_button(&self, button: u8) -> Result<(), InputError> {
        self.fake(4, button, 0, 0)?; // ButtonPress
        self.fake(5, button, 0, 0)?; // ButtonRelease
        Ok(())
    }
}

/// Insert into the map keeping the lowest keycode for a keysym (stable
/// across refreshes; first match is the primary layout level).
fn keysym_to_entry(map: &mut HashMap<u32, u8>, keysym: u32, keycode: u8) {
    map.entry(keysym)
        .and_modify(|kc| *kc = (*kc).min(keycode))
        .or_insert(keycode);
}

impl InputInjector for X11Input {
    fn release_all(&mut self) -> Result<(), InputError> {
        // Preserve physical codes: a layout change must not strand keys. Try
        // every release even after an error; retain failures for Drop/retry.
        let mut failure = None;
        for code in self.held_keys.clone() {
            match self.fake(3, code, 0, 0) {
                Ok(()) => {
                    self.held_keys.remove(&code);
                }
                Err(error) => {
                    failure = Some(error);
                }
            }
        }
        for button in self.held_buttons.clone() {
            match self.fake(5, button, 0, 0) {
                Ok(()) => {
                    self.held_buttons.remove(&button);
                }
                Err(error) => {
                    failure = Some(error);
                }
            }
        }
        self.conn
            .flush()
            .map_err(|error| InputError::Failed(error.to_string()))?;
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn backend_name(&self) -> &'static str {
        "x11-xtest"
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError> {
        // Core X event codes used by XTEST: 2=KeyPress 3=KeyRelease
        // 4=ButtonPress 5=ButtonRelease 6=MotionNotify.
        match *event {
            InputEvent::PointerMove { x, y } => {
                let px = (x.clamp(0.0, 1.0) * self.screen_width as f32).round() as i16;
                let py = (y.clamp(0.0, 1.0) * self.screen_height as f32).round() as i16;
                self.fake(6, 0, px, py) // MotionNotify
            }
            InputEvent::PointerButton { button, pressed } => {
                if !(1..=9).contains(&button) {
                    return Err(InputError::Failed(format!("bad button {button}")));
                }
                if pressed {
                    self.held_buttons.insert(button);
                }
                self.fake(if pressed { 4 } else { 5 }, button, 0, 0)?;
                if !pressed {
                    self.held_buttons.remove(&button);
                }
                Ok(())
            }
            InputEvent::Key {
                keysym,
                pressed,
                modifiers: _,
            } => {
                let keycode = self
                    .keysym_to_keycode
                    .get(&keysym)
                    .copied()
                    .ok_or_else(|| {
                        InputError::Failed(format!("no keycode for keysym {keysym:#06x}"))
                    })?;
                if pressed {
                    self.held_keys.insert(keycode);
                }
                self.fake(if pressed { 2 } else { 3 }, keycode, 0, 0)?;
                if !pressed {
                    self.held_keys.remove(&keycode);
                }
                Ok(())
            }
            InputEvent::Wheel { dx, dy } => {
                // X11 has no native wheel: synthesize the traditional
                // buttons — 4/5 vertical, 6/7 horizontal.
                if dy > 0.0 {
                    self.tap_button(5)?;
                } else if dy < 0.0 {
                    self.tap_button(4)?;
                }
                if dx > 0.0 {
                    self.tap_button(7)?;
                } else if dx < 0.0 {
                    self.tap_button(6)?;
                }
                Ok(())
            }
        }
    }
}

impl Drop for X11Input {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires isolated Xvfb and FOSS_RDP_INPUT_RELEASE_TEST"]
    fn x11_drop_releases_held_keys_and_buttons() {
        if std::env::var_os("FOSS_RDP_INPUT_RELEASE_TEST").is_none() {
            return;
        }
        use super::*;
        let mut input = X11Input::open().unwrap();
        let code = input.keysym_to_keycode[&0x61];
        let (observer, screen) = x11rb::connect(None).unwrap();
        let root = observer.setup().roots[screen].root;
        input
            .inject(&InputEvent::Key {
                keysym: 0x61,
                pressed: true,
                modifiers: 0,
            })
            .unwrap();
        input
            .inject(&InputEvent::PointerButton {
                button: 1,
                pressed: true,
            })
            .unwrap();
        let keys = observer.query_keymap().unwrap().reply().unwrap().keys;
        assert_ne!(keys[code as usize / 8] & (1 << (code % 8)), 0);
        assert_ne!(
            u16::from(observer.query_pointer(root).unwrap().reply().unwrap().mask) & 256,
            0
        );
        // Retain the injector: releasing input must not destroy consent or
        // prevent later input. This is the transport-loss resumption seam.
        input.release_all().unwrap();
        input.release_all().unwrap(); // idempotent
        let keys = observer.query_keymap().unwrap().reply().unwrap().keys;
        assert_eq!(keys[code as usize / 8] & (1 << (code % 8)), 0);
        assert_eq!(
            u16::from(observer.query_pointer(root).unwrap().reply().unwrap().mask) & 256,
            0
        );
        // A subsequent generation can inject through the same object, and
        // final teardown still releases input if no explicit reset occurred.
        input
            .inject(&InputEvent::Key {
                keysym: 0x61,
                pressed: true,
                modifiers: 0,
            })
            .unwrap();
        input
            .inject(&InputEvent::PointerButton {
                button: 1,
                pressed: true,
            })
            .unwrap();
        let keys = observer.query_keymap().unwrap().reply().unwrap().keys;
        assert_ne!(keys[code as usize / 8] & (1 << (code % 8)), 0);
        drop(input);
        let keys = observer.query_keymap().unwrap().reply().unwrap().keys;
        assert_eq!(keys[code as usize / 8] & (1 << (code % 8)), 0);
        assert_eq!(
            u16::from(observer.query_pointer(root).unwrap().reply().unwrap().mask) & 256,
            0
        );
    }

    #[test]
    #[ignore = "requires isolated Xvfb and explicit FOSS_RDP_DAMAGE_EXPECT"]
    fn x11_damage_skips_reads_and_preserves_forced_refresh() {
        let Ok(expected) = std::env::var("FOSS_RDP_DAMAGE_EXPECT") else {
            return;
        };
        let mut capture = super::X11Capture::open(None).unwrap();
        assert_eq!(capture.damage.is_some(), expected == "1");
        assert!(capture.capture_if_changed(true).unwrap().is_some());
        if expected == "1" {
            assert!(capture.capture_if_changed(false).unwrap().is_none());
        } else {
            assert!(capture.capture_if_changed(false).unwrap().is_some());
        }
        capture
            .conn
            .change_window_attributes(
                capture.root,
                &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                    .background_pixel(0x00ff00),
            )
            .unwrap()
            .check()
            .unwrap();
        capture
            .conn
            .clear_area(false, capture.root, 0, 0, 0, 0)
            .unwrap()
            .check()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let changed = loop {
            if let Some(frame) = capture.capture_if_changed(false).unwrap() {
                break frame;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "missed XDamage update"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(&changed.data[..3], &[0, 255, 0]);
        assert!(capture.capture_if_changed(true).unwrap().is_some());
    }

    use super::*;
    use std::time::Duration;

    #[test]
    fn explicit_backend_overrides_session_detection() {
        assert_eq!(selected_backend(Some("x11")), "x11");
        assert_eq!(selected_backend(Some("wayland")), "wayland");
        assert!(matches!(
            create_capture(Some("bogus"), 0),
            Err(CaptureError::Failed(_))
        ));
        assert!(matches!(
            create_input_injector(Some("bogus")),
            Err(InputError::Failed(_))
        ));
    }

    #[test]
    fn only_missing_portal_is_probed_and_probe_never_grants_input() {
        use super::super::wayland_input_probe::ProbeResult;

        let candidate = report_missing_portal_capabilities(
            Err(InputError::RemoteDesktopUnavailable("missing".into())),
            || Ok(ProbeResult::Candidate),
        );
        assert!(matches!(
            candidate,
            Err(InputError::RemoteDesktopUnavailable(message))
                if message.contains("live stream") && message.contains("approval")
        ));
        for error in [
            InputError::PermissionDenied("denied".into()),
            InputError::Failed("timeout".into()),
        ] {
            let result = report_missing_portal_capabilities(Err(error), || {
                panic!("portal denial or failure must not cause a probe")
            });
            assert!(result.is_err());
        }
    }

    #[test]
    fn connection_fallback_requires_definite_portal_absence_and_a_matching_candidate() {
        use super::super::wayland_input_probe::ProbeResult;
        struct Portal;
        impl InputInjector for Portal {
            fn backend_name(&self) -> &'static str {
                "test-portal"
            }
            fn inject(&mut self, _: &InputEvent) -> Result<(), InputError> {
                Ok(())
            }
        }
        let portal = select_connection_input(
            Ok(Box::new(Portal)),
            || panic!("a working portal must not be probed"),
            || panic!("a working portal must remain preferred"),
        )
        .unwrap();
        assert_eq!(portal.backend_name(), "test-portal");
        for error in [
            InputError::PermissionDenied("denied".into()),
            InputError::Failed("timeout".into()),
        ] {
            assert!(select_connection_input(
                Err(error),
                || panic!("denial or failure cannot trigger probing"),
                || panic!("denial or failure cannot trigger fallback"),
            )
            .is_err());
        }
        for result in [
            Ok(ProbeResult::MissingProtocols),
            Ok(ProbeResult::AmbiguousLayout),
            Err("probe failed".to_string()),
        ] {
            assert!(select_connection_input(
                Err(InputError::RemoteDesktopUnavailable("missing".into())),
                || result,
                || panic!("an unsuitable probe cannot trigger fallback"),
            )
            .is_err());
        }
        let fallback = select_connection_input(
            Err(InputError::RemoteDesktopUnavailable("missing".into())),
            || Ok(ProbeResult::Candidate),
            || Err(InputError::PermissionDenied("local consent denied".into())),
        );
        assert!(matches!(fallback, Err(InputError::PermissionDenied(_))));
    }

    /// Requires an X display (run under `xvfb-run` in CI).
    #[test]
    #[ignore = "requires an X display"]
    fn capture_returns_sane_frames() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipping: DISPLAY not set");
            return;
        }
        let mut cap = X11Capture::open(None).expect("open capture");
        let (w, h) = cap.dimensions();
        assert!(w > 0 && h > 0, "screen {w}x{h}");
        let frame = cap.capture().expect("capture");
        frame.sanity_check().expect("geometry");
        assert_eq!((frame.width, frame.height), (w, h));
        assert_eq!(frame.format, PixelFormat::Bgra8);
        assert_eq!(frame.stride, w as usize * 4);
    }

    /// MIT-SHM is the fast path; verify it is actually engaged on servers
    /// that advertise the extension (Xvfb does). If setup legitimately
    /// failed, the test still passes but says so.
    #[test]
    #[ignore = "requires an X display"]
    fn shm_path_engages_when_available() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipping: DISPLAY not set");
            return;
        }
        let mut cap = X11Capture::open(None).expect("open capture");
        if cap
            .conn
            .extension_information(x11rb::protocol::shm::X11_EXTENSION_NAME)
            .expect("query")
            .is_some()
        {
            assert_eq!(cap.backend_name(), "x11-shm", "SHM should be engaged");
            let frame = cap.capture().expect("shm capture");
            frame.sanity_check().expect("geometry");
        } else {
            eprintln!("server lacks MIT-SHM; fallback path in use");
        }
    }

    /// Round-trip a synthetic pointer move through XTEST and read the
    /// pointer position back. Requires an X display (run under `xvfb-run`).
    #[test]
    #[ignore = "requires an X display"]
    fn injected_pointer_move_lands_at_normalized_coordinates() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipping: DISPLAY not set");
            return;
        }
        let mut input = X11Input::open().expect("open input");
        let w = input.screen_width as f32;
        let h = input.screen_height as f32;

        input
            .inject(&InputEvent::PointerMove { x: 0.25, y: 0.5 })
            .expect("inject");
        std::thread::sleep(Duration::from_millis(50));

        let reply = input
            .conn
            .query_pointer(input.root)
            .expect("query pointer")
            .reply()
            .expect("query pointer reply");
        let expect_x = (0.25 * w).round() as i16;
        let expect_y = (0.5 * h).round() as i16;
        assert!(
            (reply.root_x - expect_x).abs() <= 2 && (reply.root_y - expect_y).abs() <= 2,
            "pointer at ({}, {}), expected (~{expect_x}, ~{expect_y})",
            reply.root_x,
            reply.root_y
        );
    }

    /// Keysym → keycode resolution against the running server's layout.
    #[test]
    #[ignore = "requires an X display"]
    fn keysym_lookup_finds_common_keys() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipping: DISPLAY not set");
            return;
        }
        let input = X11Input::open().expect("open input");
        // 'a' (0x61) and Return (0xff0d) exist on every layout.
        assert!(
            input.keysym_to_keycode.contains_key(&0x61),
            "no keycode for 'a'"
        );
        assert!(
            input.keysym_to_keycode.contains_key(&0xff0d),
            "no keycode for Return"
        );
    }
}
