//! Windows server backends: DXGI Desktop Duplication and SendInput.
//!
//! Frames are copied from the duplication surface into a CPU-readable staging
//! texture and normalized to tightly packed BGRA8. The duplication cursor is
//! not composited in this first implementation; cursor metadata remains a
//! follow-up optimization.

use std::mem::size_of;
use std::ptr;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{XBUTTON1, XBUTTON2};

use crate::capture::{now_us, Capture, CaptureError, Frame, PixelFormat};
use crate::input::{InputError, InputInjector};
use foss_rdp_protocol::InputEvent;

/// Available Windows capture backends, best first.
pub const BACKENDS: &[&str] = &["dxgi"];

pub fn create_capture(
    backend: Option<&str>,
    display: u32,
) -> Result<Box<dyn Capture>, CaptureError> {
    if backend.is_some_and(|name| name != "dxgi") {
        return Err(CaptureError::Failed(format!(
            "unknown Windows capture backend: {}",
            backend.unwrap_or_default()
        )));
    }
    Ok(Box::new(DxgiCapture::open(display)?))
}

pub fn create_input_injector(backend: Option<&str>) -> Result<Box<dyn InputInjector>, InputError> {
    if backend.is_some_and(|name| name != "sendinput") {
        return Err(InputError::Failed(format!(
            "unknown Windows input backend: {}",
            backend.unwrap_or_default()
        )));
    }
    Ok(Box::new(SendInputInjector))
}

/// `AcquireNextFrame` timed out: the desktop did not change within the wait
/// window. This is the steady-state answer for an idle desktop, not a failure.
const DXGI_ERROR_WAIT_TIMEOUT_CODE: i32 = 0x887A0027u32 as i32;
/// Desktop Duplication was invalidated by a display switch, lock screen or
/// mode change; the duplication has to be recreated.
const DXGI_ERROR_ACCESS_LOST_CODE: i32 = 0x887A0026u32 as i32;
/// The desktop is in a mode the duplication cannot serve.
const DXGI_ERROR_UNSUPPORTED_CODE: i32 = 0x887A0004u32 as i32;
/// Another four processes (the per-session limit) are already duplicating.
const DXGI_ERROR_NOT_CURRENTLY_AVAILABLE_CODE: i32 = 0x887A0022u32 as i32;
/// `E_INVALIDARG`, which Desktop Duplication also returns while a mode change
/// is in flight.
const E_INVALIDARG_CODE: i32 = 0x80070057u32 as i32;

/// A `DuplicateOutput` failure that can clear on its own: a mode change in
/// progress, a fullscreen application transitioning into or out of a display
/// mode of its own, or the concurrent-duplication limit. Microsoft's guidance
/// for this class is to wait for the change and create the duplication again.
fn duplication_may_clear(code: i32) -> bool {
    matches!(
        code,
        E_INVALIDARG_CODE
            | DXGI_ERROR_UNSUPPORTED_CODE
            | DXGI_ERROR_NOT_CURRENTLY_AVAILABLE_CODE
            | DXGI_ERROR_ACCESS_LOST_CODE
    )
}

/// How long a `DuplicateOutput` failure is retried before it is reported. A
/// fullscreen application holds the desktop in a transitory mode for about a
/// second; beyond that the duplication is genuinely unavailable.
const DUPLICATE_OUTPUT_RETRY: Duration = Duration::from_millis(2000);
const DUPLICATE_OUTPUT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// What a failed `AcquireNextFrame` means for the caller.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum AcquireFailure {
    /// Nothing changed: there is no new frame to hand out.
    Unchanged,
    /// The duplication is stale and must be recreated before the next try.
    Restart,
}

/// Classify an `AcquireNextFrame` error. `None` means a real failure.
fn classify_acquire_failure(code: i32) -> Option<AcquireFailure> {
    match code {
        DXGI_ERROR_WAIT_TIMEOUT_CODE => Some(AcquireFailure::Unchanged),
        DXGI_ERROR_ACCESS_LOST_CODE => Some(AcquireFailure::Restart),
        _ => None,
    }
}

struct DxgiCapture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput,
    output1: IDXGIOutput1,
    /// `None` only while the duplicator is being replaced: `DuplicateOutput`
    /// refuses an output that this process is still duplicating.
    duplication: Option<IDXGIOutputDuplication>,
    staging: ID3D11Texture2D,
    width: u32,
    height: u32,
    /// Whether `staging` already holds a captured desktop image.
    has_frame: bool,
}

/// Create the CPU-readable staging texture for a desktop of this size.
fn create_staging_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<ID3D11Texture2D, CaptureError> {
    // Desktop Duplication surfaces use BGRA8. A staging texture is needed
    // for CPU access; the GPU copy avoids a readback on the capture path.
    let texture_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { device.CreateTexture2D(&texture_desc, None, Some(&mut staging)) }
        .map_err(|e| failed_at("CreateTexture2D", e))?;
    staging.ok_or(CaptureError::Failed("CreateTexture2D returned null".into()))
}

/// Create the staging texture sized to the output's desktop.
fn create_staging(
    device: &ID3D11Device,
    output: &IDXGIOutput,
) -> Result<(ID3D11Texture2D, u32, u32), CaptureError> {
    let desc = unsafe { output.GetDesc() }.map_err(|e| failed_at("GetDesc(output)", e))?;
    let RECT {
        left,
        top,
        right,
        bottom,
    } = desc.DesktopCoordinates;
    let width = right.saturating_sub(left) as u32;
    let height = bottom.saturating_sub(top) as u32;
    if width == 0 || height == 0 {
        return Err(CaptureError::Failed(format!(
            "DXGI output has zero dimensions: ({left},{top})-({right},{bottom})"
        )));
    }
    Ok((
        create_staging_texture(device, width, height)?,
        width,
        height,
    ))
}

/// Create the duplication, retrying while the failure looks transient.
///
/// A fullscreen application switching the desktop mode fails `DuplicateOutput`
/// for as long as the transition lasts, which is long enough to lose a session
/// that connects during it. Only an error that outlives the retry budget is
/// reported.
fn duplicate_output(
    output: &IDXGIOutput1,
    device: &ID3D11Device,
) -> Result<IDXGIOutputDuplication, CaptureError> {
    let deadline = Instant::now() + DUPLICATE_OUTPUT_RETRY;
    loop {
        match unsafe { output.DuplicateOutput(device) } {
            Ok(duplication) => return Ok(duplication),
            Err(error) if duplication_may_clear(error.code().0) => {
                if Instant::now() >= deadline {
                    return Err(failed_at("DuplicateOutput", error));
                }
                std::thread::sleep(DUPLICATE_OUTPUT_RETRY_DELAY);
            }
            Err(error) => return Err(failed_at("DuplicateOutput", error)),
        }
    }
}

impl DxgiCapture {
    fn open(output_index: u32) -> Result<Self, CaptureError> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None::<&[D3D_FEATURE_LEVEL]>,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| failed_at("D3D11CreateDevice", e))?;
        }
        let device = device.ok_or(CaptureError::Failed(
            "D3D11 device creation returned null".into(),
        ))?;
        let context = context.ok_or(CaptureError::Failed(
            "D3D11 context creation returned null".into(),
        ))?;
        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| failed_at("QueryInterface(IDXGIDevice)", e))?;
        let adapter =
            unsafe { dxgi_device.GetAdapter() }.map_err(|e| failed_at("GetAdapter", e))?;
        let output = unsafe { adapter.EnumOutputs(output_index) }
            .map_err(|e| failed_at("EnumOutputs", e))?;
        let output1: IDXGIOutput1 = output
            .cast()
            .map_err(|e| failed_at("QueryInterface(IDXGIOutput1)", e))?;
        let duplication = duplicate_output(&output1, &device)?;
        let (staging, width, height) = create_staging(&device, &output)?;
        Ok(Self {
            device,
            context,
            output,
            output1,
            duplication: Some(duplication),
            staging,
            width,
            height,
            has_frame: false,
        })
    }

    /// Recreate the duplication after the desktop invalidated it, following any
    /// display size change with a matching staging texture.
    fn restart(&mut self) -> Result<(), CaptureError> {
        // Release the invalidated duplicator first: while it is alive this
        // process still counts as duplicating the output, and DuplicateOutput
        // answers E_INVALIDARG to every attempt.
        self.duplication = None;
        let duplication = duplicate_output(&self.output1, &self.device)?;
        let (staging, width, height) = create_staging(&self.device, &self.output)?;
        tracing::info!(
            width,
            height,
            "desktop duplication restarted after the desktop invalidated it"
        );
        self.duplication = Some(duplication);
        self.staging = staging;
        self.width = width;
        self.height = height;
        self.has_frame = false;
        Ok(())
    }

    /// Read the staging texture into a tightly packed BGRA8 frame.
    fn read_staging(&mut self) -> Result<Frame, CaptureError> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|e| failed_at("Map(staging)", e))?;
        let row_bytes = self.width as usize * 4;
        let mut data = vec![0; row_bytes * self.height as usize];
        let src = mapped.pData.cast::<u8>();
        if src.is_null() {
            unsafe { self.context.Unmap(&self.staging, 0) };
            return Err(CaptureError::Failed("DXGI mapped a null frame".into()));
        }
        for row in 0..self.height as usize {
            unsafe {
                ptr::copy_nonoverlapping(
                    src.add(row * mapped.RowPitch as usize),
                    data.as_mut_ptr().add(row * row_bytes),
                    row_bytes,
                );
            }
        }
        unsafe { self.context.Unmap(&self.staging, 0) };
        Ok(Frame {
            width: self.width,
            height: self.height,
            format: PixelFormat::Bgra8,
            stride: row_bytes,
            data,
            timestamp_us: now_us(),
        })
    }

    /// Acquire the next frame if the desktop changes within `timeout_ms`;
    /// `None` means it did not change.
    fn acquire(&mut self, timeout_ms: u32) -> Result<Option<Frame>, CaptureError> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        let acquired = match self.duplication.as_ref() {
            Some(duplication) => unsafe {
                duplication.AcquireNextFrame(timeout_ms, &mut info, &mut resource)
            },
            None => {
                return Err(CaptureError::Failed(
                    "desktop duplication is being replaced".into(),
                ));
            }
        };
        if let Err(error) = acquired {
            return match classify_acquire_failure(error.code().0) {
                Some(AcquireFailure::Unchanged) => Ok(None),
                Some(AcquireFailure::Restart) => {
                    self.restart()?;
                    Ok(None)
                }
                None => Err(failed_at("AcquireNextFrame", error)),
            };
        }
        let result = (|| {
            let resource = resource.ok_or(CaptureError::Failed(
                "AcquireNextFrame returned no frame resource".into(),
            ))?;
            let texture: ID3D11Texture2D = resource
                .cast()
                .map_err(|e| failed_at("QueryInterface(ID3D11Texture2D)", e))?;
            // A fullscreen application changing the display mode resizes the
            // desktop under us. CopyResource silently drops a copy between
            // mismatched sizes, so follow the surface instead of handing back
            // stale geometry.
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            if (desc.Width, desc.Height) != (self.width, self.height) {
                self.staging = create_staging_texture(&self.device, desc.Width, desc.Height)?;
                self.width = desc.Width;
                self.height = desc.Height;
                self.has_frame = false;
            }
            unsafe { self.context.CopyResource(&self.staging, &texture) };
            self.read_staging()
        })();
        if let Some(duplication) = self.duplication.as_ref() {
            unsafe { duplication.ReleaseFrame() }.map_err(|e| failed_at("ReleaseFrame", e))?;
        }
        let frame = result?;
        self.has_frame = true;
        Ok(Some(frame))
    }
}

impl Capture for DxgiCapture {
    fn backend_name(&self) -> &'static str {
        "dxgi-desktop-duplication"
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn capture(&mut self) -> Result<Frame, CaptureError> {
        // Blocking is allowed here, so wait for the next change instead of
        // reporting an idle desktop as a failure.
        loop {
            if let Some(frame) = self.acquire(1000)? {
                return Ok(frame);
            }
        }
    }

    fn capture_if_changed(&mut self, force: bool) -> Result<Option<Frame>, CaptureError> {
        // Non-blocking poll: the stream loop paces itself, so a one-second
        // wait per tick would stall it. A changed desktop is picked up on the
        // next tick.
        if let Some(frame) = self.acquire(0)? {
            return Ok(Some(frame));
        }
        if !force {
            return Ok(None);
        }
        // A forced refresh (first frame or periodic keyframe) must produce
        // pixels even when the desktop is idle: the staging texture already
        // holds the last image. Before any successful capture there is nothing
        // to replay, so wait for the first frame as the old blocking path did.
        if self.has_frame {
            return self.read_staging().map(Some);
        }
        self.capture().map(Some)
    }
}

struct SendInputInjector;

impl InputInjector for SendInputInjector {
    fn backend_name(&self) -> &'static str {
        "sendinput"
    }

    fn inject(&mut self, event: &InputEvent) -> Result<(), InputError> {
        match *event {
            InputEvent::PointerMove { x, y } => send_mouse(
                (x.clamp(0.0, 1.0) * 65535.0).round() as i32,
                (y.clamp(0.0, 1.0) * 65535.0).round() as i32,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
            ),
            InputEvent::PointerButton { button, pressed } => {
                let (flags, data) = match (button, pressed) {
                    (1, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                    (1, false) => (MOUSEEVENTF_LEFTUP, 0),
                    (2, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                    (2, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                    (3, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                    (3, false) => (MOUSEEVENTF_RIGHTUP, 0),
                    (4, true) => (MOUSEEVENTF_XDOWN, XBUTTON1 as u32),
                    (4, false) => (MOUSEEVENTF_XUP, XBUTTON1 as u32),
                    (5, true) => (MOUSEEVENTF_XDOWN, XBUTTON2 as u32),
                    (5, false) => (MOUSEEVENTF_XUP, XBUTTON2 as u32),
                    _ => {
                        return Err(InputError::Failed(format!(
                            "unsupported mouse button {button}"
                        )))
                    }
                };
                send_mouse(0, 0, data, flags)
            }
            InputEvent::Key {
                keysym, pressed, ..
            } => {
                let vk = virtual_key(keysym)
                    .ok_or_else(|| InputError::Failed(format!("unsupported keysym {keysym:#x}")))?;
                let input = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            wScan: 0,
                            dwFlags: if pressed {
                                KEYBD_EVENT_FLAGS(0)
                            } else {
                                KEYEVENTF_KEYUP
                            },
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                send(&input)
            }
            InputEvent::Wheel { dx, dy } => {
                if dy != 0.0 {
                    send_mouse(
                        0,
                        0,
                        ((-dy * 12.0).round() as i32) as u32,
                        MOUSEEVENTF_WHEEL,
                    )?;
                }
                if dx != 0.0 {
                    send_mouse(
                        0,
                        0,
                        ((dx * 12.0).round() as i32) as u32,
                        MOUSEEVENTF_HWHEEL,
                    )?;
                }
                Ok(())
            }
        }
    }
}

fn send_mouse(
    dx: i32,
    dy: i32,
    data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) -> Result<(), InputError> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send(&input)
}

fn send(input: &INPUT) -> Result<(), InputError> {
    let sent = unsafe { SendInput(&[*input], size_of::<INPUT>() as i32) };
    if sent == 1 {
        Ok(())
    } else {
        Err(InputError::Failed(
            "SendInput did not inject the event".into(),
        ))
    }
}

fn virtual_key(keysym: u32) -> Option<u16> {
    match keysym {
        0x20..=0x7e => Some((keysym as u8).to_ascii_uppercase() as u16),
        0xff08 => Some(0x08),                                       // BackSpace
        0xff09 => Some(0x09),                                       // Tab
        0xff0d => Some(0x0d),                                       // Return
        0xff1b => Some(0x1b),                                       // Escape
        0xffff => Some(0x2e),                                       // Delete
        0xff50 => Some(0x24),                                       // Home
        0xff51 => Some(0x25),                                       // Left
        0xff52 => Some(0x26),                                       // Up
        0xff53 => Some(0x27),                                       // Right
        0xff54 => Some(0x28),                                       // Down
        0xff55 => Some(0x21),                                       // Page Up
        0xff56 => Some(0x22),                                       // Page Down
        0xff57 => Some(0x23),                                       // End
        0xffe1 => Some(0xa0),                                       // Shift_L
        0xffe2 => Some(0xa1),                                       // Shift_R
        0xffe3 => Some(0xa2),                                       // Control_L
        0xffe4 => Some(0xa3),                                       // Control_R
        0xffe9 => Some(0xa4),                                       // Alt_L
        0xffea => Some(0xa5),                                       // Alt_R
        0xffbe..=0xffc9 => Some((0x70 + (keysym - 0xffbe)) as u16), // F1..F12
        _ => None,
    }
}

/// Name the call that failed: one HRESULT can come from several places, and
/// "The parameter is incorrect" alone does not say which.
fn failed_at(what: &str, error: windows::core::Error) -> CaptureError {
    CaptureError::Failed(format!("{what}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_duplication_codes_match_dxgi() {
        // Transposing these cost a session: 0x887A0022 is the concurrent-
        // duplicator limit, 0x887A0026 is an invalidated duplication.
        assert_eq!(DXGI_ERROR_ACCESS_LOST_CODE, 0x887A0026u32 as i32);
        assert_eq!(
            DXGI_ERROR_NOT_CURRENTLY_AVAILABLE_CODE,
            0x887A0022u32 as i32
        );
        assert_eq!(DXGI_ERROR_WAIT_TIMEOUT_CODE, 0x887A0027u32 as i32);
    }

    #[test]
    fn an_idle_desktop_is_not_a_capture_failure() {
        assert_eq!(
            classify_acquire_failure(DXGI_ERROR_WAIT_TIMEOUT_CODE),
            Some(AcquireFailure::Unchanged)
        );
    }

    #[test]
    fn a_lost_duplication_restarts_instead_of_ending_the_stream() {
        assert_eq!(
            classify_acquire_failure(DXGI_ERROR_ACCESS_LOST_CODE),
            Some(AcquireFailure::Restart)
        );
    }

    #[test]
    fn the_concurrent_duplicator_limit_is_not_a_restart() {
        // Restarting cannot free a slot held by another process.
        assert_eq!(
            classify_acquire_failure(DXGI_ERROR_NOT_CURRENTLY_AVAILABLE_CODE),
            None
        );
    }

    #[test]
    fn other_acquire_errors_still_fail() {
        // DXGI_ERROR_INVALID_CALL and a bogus code: neither is recoverable.
        assert_eq!(classify_acquire_failure(0x887A0001u32 as i32), None);
        assert_eq!(classify_acquire_failure(0), None);
    }

    #[test]
    fn a_mode_change_is_retried_but_a_denied_desktop_is_not() {
        // A fullscreen application switching the display mode: retry.
        assert!(duplication_may_clear(E_INVALIDARG_CODE));
        assert!(duplication_may_clear(DXGI_ERROR_UNSUPPORTED_CODE));
        assert!(duplication_may_clear(DXGI_ERROR_ACCESS_LOST_CODE));
        assert!(duplication_may_clear(
            DXGI_ERROR_NOT_CURRENTLY_AVAILABLE_CODE
        ));
        // E_ACCESSDENIED (secure desktop) and a bad call will not clear.
        assert!(!duplication_may_clear(0x80070005u32 as i32));
        assert!(!duplication_may_clear(0x887A0001u32 as i32));
        assert!(!duplication_may_clear(0));
    }
}
