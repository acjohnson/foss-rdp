//! Read-only Wayland registry probe for a future virtual-input backend.
//!
//! Advertising the protocols does not authorize their use. This probe only
//! collects global names; it creates no devices and sends no input.

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

use crate::capture::WaylandMonitor;
use wayland_client::{Connection, Dispatch, QueueHandle};

#[derive(Default)]
struct Registry {
    globals: HashMap<u32, (String, u32)>,
    ready: bool,
    logical_position: Option<(i32, i32)>,
    logical_size: Option<(i32, i32)>,
}

impl Dispatch<WlCallback, ()> for Registry {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            state.ready = true;
        }
    }
}

impl Dispatch<WlRegistry, ()> for Registry {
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
                state.globals.insert(name, (interface, version));
            }
            wl_registry::Event::GlobalRemove { name } => {
                state.globals.remove(&name);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for Registry {
    fn event(
        _: &mut Self,
        _: &WlOutput,
        _: wayland_client::protocol::wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for Registry {
    fn event(
        _: &mut Self,
        _: &ZxdgOutputManagerV1,
        _: wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgOutputV1, ()> for Registry {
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
                state.logical_position = Some((x, y))
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                state.logical_size = Some((width, height))
            }
            _ => {}
        }
    }
}

pub(super) fn same_logical_monitor(
    monitor: &WaylandMonitor,
    position: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
) -> bool {
    match (monitor.position, monitor.size, position, size) {
        (Some(expected_position), Some((w, h)), Some(actual_position), Some(actual_size))
            if w > 0 && h > 0 =>
        {
            expected_position == actual_position && (w, h) == actual_size
        }
        _ => false,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ProbeResult {
    /// Both virtual-input managers and an unambiguous seat/output were
    /// advertised. This does not prove input will work or grant permission.
    Candidate,
    MissingProtocols,
    AmbiguousLayout,
}

impl Registry {
    fn result(&self) -> ProbeResult {
        let has = |interface: &str, minimum: u32| {
            self.globals
                .values()
                .any(|(name, version)| name == interface && *version >= minimum)
        };
        if !has("zwp_virtual_keyboard_manager_v1", 1) || !has("zwlr_virtual_pointer_manager_v1", 2)
        {
            return ProbeResult::MissingProtocols;
        }
        let count = |interface: &str| {
            self.globals
                .values()
                .filter(|(name, _)| name == interface)
                .count()
        };
        // Until selected capture outputs are reliably matched, fail closed.
        if count("wl_seat") != 1 || count("wl_output") != 1 {
            return ProbeResult::AmbiguousLayout;
        }
        ProbeResult::Candidate
    }
}

pub(super) fn connect() -> Result<UnixStream, String> {
    // connect_to_env takes ownership of WAYLAND_SOCKET, which is process-wide
    // and may already be in use by other components. Never consume that fd.
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return Err("WAYLAND_SOCKET cannot safely be probed in this process".into());
    }
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("WAYLAND_DISPLAY is not set")?;
    let path = PathBuf::from(display);
    let path = if path.is_absolute() {
        path
    } else {
        let runtime =
            PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?);
        if !runtime.is_absolute() {
            return Err("XDG_RUNTIME_DIR must be absolute".into());
        }
        runtime.join(path)
    };
    UnixStream::connect(path).map_err(|e| e.to_string())
}

pub(super) fn probe() -> Result<ProbeResult, String> {
    probe_stream(connect()?, Duration::from_secs(3))
}

pub(super) fn probe_monitor(monitor: Option<&WaylandMonitor>) -> Result<ProbeResult, String> {
    let result = inspect_stream(connect()?, monitor, Duration::from_secs(3))?;
    if monitor.is_none() && result == ProbeResult::Candidate {
        Ok(ProbeResult::AmbiguousLayout)
    } else {
        Ok(result)
    }
}

fn probe_stream(stream: UnixStream, timeout: Duration) -> Result<ProbeResult, String> {
    inspect_stream(stream, None, timeout)
}

fn inspect_stream(
    stream: UnixStream,
    monitor: Option<&WaylandMonitor>,
    timeout: Duration,
) -> Result<ProbeResult, String> {
    let connection = Connection::from_socket(stream).map_err(|e| e.to_string())?;
    let mut queue = connection.new_event_queue();
    let registry = connection.display().get_registry(&queue.handle(), ());
    let mut state = Registry::default();
    let deadline = Instant::now() + timeout;
    synchronize(&connection, &mut queue, &mut state, deadline)?;
    if state.result() != ProbeResult::Candidate {
        return Ok(state.result());
    }
    let Some(monitor) = monitor else {
        return Ok(ProbeResult::Candidate);
    };
    let output = state
        .globals
        .iter()
        .find(|(_, (name, _))| name == "wl_output");
    let manager = state
        .globals
        .iter()
        .find(|(_, (name, _))| name == "zxdg_output_manager_v1");
    let (Some((&output_id, (_, output_version))), Some((&manager_id, (_, manager_version)))) =
        (output, manager)
    else {
        return Ok(ProbeResult::AmbiguousLayout);
    };
    let output =
        registry.bind::<WlOutput, _, _>(output_id, (*output_version).min(3), &queue.handle(), ());
    let manager = registry.bind::<ZxdgOutputManagerV1, _, _>(
        manager_id,
        (*manager_version).min(3),
        &queue.handle(),
        (),
    );
    let _logical = manager.get_xdg_output(&output, &queue.handle(), ());
    synchronize(&connection, &mut queue, &mut state, deadline)?;
    if state.result() == ProbeResult::Candidate
        && same_logical_monitor(monitor, state.logical_position, state.logical_size)
    {
        Ok(ProbeResult::Candidate)
    } else {
        Ok(ProbeResult::AmbiguousLayout)
    }
}

fn synchronize(
    connection: &Connection,
    queue: &mut wayland_client::EventQueue<Registry>,
    state: &mut Registry,
    deadline: Instant,
) -> Result<(), String> {
    state.ready = false;
    let _sync = connection.display().sync(&queue.handle(), ());
    connection.flush().map_err(|e| e.to_string())?;
    while !state.ready {
        queue.dispatch_pending(state).map_err(|e| e.to_string())?;
        if state.ready {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Wayland registry probe timed out".into());
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut pollfd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: pollfd points to one valid local pollfd for this call.
        let result = unsafe { libc::poll(&mut pollfd, 1, timeout_ms.max(1)) };
        if result < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.to_string());
        }
        if result == 0 {
            return Err("Wayland registry probe timed out".into());
        }
        guard.read().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(globals: &[(&str, u32)]) -> Registry {
        Registry {
            globals: globals
                .iter()
                .enumerate()
                .map(|(i, (name, version))| (i as u32, (name.to_string(), *version)))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    #[ignore = "requires an isolated headless wlroots compositor"]
    fn probe_detects_headless_wlroots() {
        if std::env::var_os("FOSS_RDP_RUN_WAYLAND_INPUT_PROBE_TESTS").is_none() {
            eprintln!("skipping: isolated Wayland probe test is not enabled");
            return;
        }
        assert_eq!(
            probe().expect("probe Wayland registry"),
            ProbeResult::Candidate
        );
    }

    #[test]
    fn monitor_matching_requires_complete_positive_logical_geometry() {
        let monitor = WaylandMonitor {
            position: Some((0, 0)),
            size: Some((1280, 720)),
            mapping_id: None,
        };
        assert!(same_logical_monitor(
            &monitor,
            Some((0, 0)),
            Some((1280, 720))
        ));
        assert!(!same_logical_monitor(
            &monitor,
            Some((1, 0)),
            Some((1280, 720))
        ));
        assert!(!same_logical_monitor(
            &monitor,
            Some((0, 0)),
            Some((720, 1280))
        ));
        assert!(!same_logical_monitor(&monitor, None, Some((1280, 720))));
        let mut unknown = monitor.clone();
        unknown.size = None;
        assert!(!same_logical_monitor(
            &unknown,
            Some((0, 0)),
            Some((1280, 720))
        ));
        unknown.size = Some((0, 720));
        assert!(!same_logical_monitor(
            &unknown,
            Some((0, 0)),
            Some((0, 720))
        ));
    }

    #[test]
    fn unresponsive_compositor_probe_times_out() {
        let (client, _server) = UnixStream::pair().unwrap();
        let start = Instant::now();
        let error = probe_stream(client, Duration::from_millis(50)).unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn requires_both_protocols_and_a_single_seat_and_output() {
        let complete = [
            ("zwp_virtual_keyboard_manager_v1", 1),
            ("zwlr_virtual_pointer_manager_v1", 2),
            ("wl_seat", 1),
            ("wl_output", 1),
        ];
        assert_eq!(registry(&complete).result(), ProbeResult::Candidate);
        assert_eq!(
            registry(&complete[1..]).result(),
            ProbeResult::MissingProtocols
        );
        let mut old_pointer = complete;
        old_pointer[1].1 = 1;
        assert_eq!(
            registry(&old_pointer).result(),
            ProbeResult::MissingProtocols
        );
        assert_eq!(
            registry(&complete[..3]).result(),
            ProbeResult::AmbiguousLayout
        );
        let mut two_outputs = complete.to_vec();
        two_outputs.push(("wl_output", 1));
        assert_eq!(
            registry(&two_outputs).result(),
            ProbeResult::AmbiguousLayout
        );
        let mut two_seats = complete.to_vec();
        two_seats.push(("wl_seat", 1));
        assert_eq!(registry(&two_seats).result(), ProbeResult::AmbiguousLayout);
    }
}
