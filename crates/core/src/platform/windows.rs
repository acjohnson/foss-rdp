//! Windows server backends: DXGI Desktop Duplication and SendInput.
//!
//! Frames are copied from the duplication surface into a CPU-readable staging
//! texture and normalized to tightly packed BGRA8. The duplication cursor is
//! not composited in this first implementation; cursor metadata remains a
//! follow-up optimization.

use std::mem::size_of;
use std::ptr;

use windows::core::{Interface, HRESULT};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, DXGI_OUTDUPL_FRAME_INFO,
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

struct DxgiCapture {
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    width: u32,
    height: u32,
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
            .map_err(failed)?;
        }
        let device = device.ok_or(CaptureError::Failed(
            "D3D11 device creation returned null".into(),
        ))?;
        let context = context.ok_or(CaptureError::Failed(
            "D3D11 context creation returned null".into(),
        ))?;
        let dxgi_device: IDXGIDevice = device.cast().map_err(failed)?;
        let adapter = unsafe { dxgi_device.GetAdapter() }.map_err(failed)?;
        let output = unsafe { adapter.EnumOutputs(output_index) }.map_err(failed)?;
        let output1: IDXGIOutput1 = output.cast().map_err(failed)?;
        let duplication = unsafe { output1.DuplicateOutput(&device) }.map_err(failed)?;
        let desc = unsafe { output.GetDesc() }.map_err(failed)?;
        let RECT {
            left,
            top,
            right,
            bottom,
        } = desc.DesktopCoordinates;
        let width = right.saturating_sub(left) as u32;
        let height = bottom.saturating_sub(top) as u32;
        if width == 0 || height == 0 {
            return Err(CaptureError::Failed(
                "DXGI output has zero dimensions".into(),
            ));
        }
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
            .map_err(failed)?;
        let staging = staging.ok_or(CaptureError::Failed(
            "D3D11 staging texture creation returned null".into(),
        ))?;
        Ok(Self {
            _device: device,
            context,
            duplication,
            staging,
            width,
            height,
        })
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
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        unsafe {
            self.duplication
                .AcquireNextFrame(1000, &mut info, &mut resource)
        }
        .map_err(|error| {
            if error.code() == HRESULT(0x887A0027u32 as i32) {
                CaptureError::Failed("timed out waiting for a DXGI desktop frame".into())
            } else {
                CaptureError::Failed(error.to_string())
            }
        })?;
        let result = (|| {
            let resource = resource.ok_or(CaptureError::Failed(
                "DXGI returned no frame resource".into(),
            ))?;
            let texture: ID3D11Texture2D = resource.cast().map_err(failed)?;
            unsafe { self.context.CopyResource(&self.staging, &texture) };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            }
            .map_err(failed)?;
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
        })();
        unsafe { self.duplication.ReleaseFrame() }.map_err(failed)?;
        result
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
                        ((dy * 120.0).round() as i32) as u32,
                        MOUSEEVENTF_WHEEL,
                    )?;
                }
                if dx != 0.0 {
                    send_mouse(
                        0,
                        0,
                        ((dx * 120.0).round() as i32) as u32,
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

fn failed(error: windows::core::Error) -> CaptureError {
    CaptureError::Failed(error.to_string())
}
