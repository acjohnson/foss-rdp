//! Native Win32 text clipboard. No shell, .NET runtime, or external helpers.
use foss_rdp_protocol::clipboard::{ClipboardText, MAX_TEXT_BYTES};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

type Handle = *mut c_void;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const HWND_MESSAGE: Handle = -3isize as Handle;
const STATIC_CLASS: &[u16] = &[83, 84, 65, 84, 73, 67, 0];

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *const c_void,
    ) -> Handle;
    fn DestroyWindow(window: Handle) -> i32;
    fn OpenClipboard(owner: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(format: u32) -> Handle;
    fn SetClipboardData(format: u32, data: Handle) -> Handle;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, size: usize) -> Handle;
    fn GlobalFree(memory: Handle) -> Handle;
    fn GlobalLock(memory: Handle) -> *mut c_void;
    fn GlobalUnlock(memory: Handle) -> i32;
    fn GlobalSize(memory: Handle) -> usize;
}

struct OwnerWindow(Handle);
impl OwnerWindow {
    fn create() -> Result<Self, ()> {
        // SAFETY: STATIC is a predefined class; the string is NUL-terminated.
        // The message-only window is owned and destroyed on this same thread.
        let window = unsafe {
            CreateWindowExW(
                0,
                STATIC_CLASS.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if window.is_null() {
            Err(())
        } else {
            Ok(Self(window))
        }
    }
}
impl Drop for OwnerWindow {
    fn drop(&mut self) {
        // SAFETY: this is our window on the creating thread.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Open;
impl Open {
    fn clipboard(owner: Option<&OwnerWindow>) -> Result<Self, ()> {
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            // SAFETY: owner is a live same-thread HWND, or null for read-only access.
            if unsafe { OpenClipboard(owner.map_or(null_mut(), |window| window.0)) } != 0 {
                return Ok(Self);
            }
            // Another desktop app can hold the clipboard briefly during a copy.
            if Instant::now() >= deadline {
                return Err(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: a successful OpenClipboard on this thread created this guard.
        unsafe { CloseClipboard() };
    }
}

struct OwnedMemory(Handle);
impl Drop for OwnedMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: on failure the allocation still belongs to us and is unlocked.
            unsafe { GlobalFree(self.0) };
        }
    }
}

pub(super) fn available() -> bool {
    // Probe desktop window access, not the clipboard value (or contention).
    OwnerWindow::create().is_ok()
}

pub(super) fn read() -> Result<Option<ClipboardText>, ()> {
    let _open = Open::clipboard(None)?;
    // SAFETY: this thread holds the clipboard. The system retains ownership
    // of the returned HGLOBAL; never free it or read past GlobalSize.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return Ok(None);
        }
        let memory = GetClipboardData(CF_UNICODETEXT);
        if memory.is_null() {
            return Err(());
        }
        let units = (GlobalSize(memory) / size_of::<u16>()).min(MAX_TEXT_BYTES + 1);
        if units == 0 {
            return Ok(None);
        }
        let ptr = GlobalLock(memory).cast::<u16>();
        if ptr.is_null() {
            return Err(());
        }
        let data = std::slice::from_raw_parts(ptr, units);
        let text = data
            .iter()
            .position(|&unit| unit == 0)
            .and_then(|end| String::from_utf16(&data[..end]).ok())
            .and_then(|text| ClipboardText::try_from(text).ok());
        GlobalUnlock(memory);
        Ok(text)
    }
}

pub(super) fn write(text: &ClipboardText) -> Result<(), ()> {
    let utf16: Vec<u16> = String::from(text.clone())
        .encode_utf16()
        .chain([0])
        .collect();
    let owner = OwnerWindow::create()?;
    // SAFETY: allocate enough movable global storage for the terminated UTF-16
    // string. Windows assumes ownership only if SetClipboardData succeeds.
    unsafe {
        let mut memory = OwnedMemory(GlobalAlloc(GMEM_MOVEABLE, utf16.len() * size_of::<u16>()));
        if memory.0.is_null() {
            return Err(());
        }
        let ptr = GlobalLock(memory.0).cast::<u16>();
        if ptr.is_null() {
            return Err(());
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
        GlobalUnlock(memory.0);
        // Passing a real owner is required: EmptyClipboard after an open with
        // no HWND leaves no owner and SetClipboardData can then fail.
        let _open = Open::clipboard(Some(&owner))?;
        if EmptyClipboard() == 0 || SetClipboardData(CF_UNICODETEXT, memory.0).is_null() {
            return Err(());
        }
        memory.0 = null_mut();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "writes to the clipboard; run only in an isolated Windows desktop"]
    fn win32_clipboard_round_trip() {
        assert!(available());
        for value in ["héllo 📝\r\n\r\n", "", &"é".repeat(MAX_TEXT_BYTES / 2)] {
            let text = ClipboardText::try_from(value.to_owned()).unwrap();
            write(&text).expect("write Win32 clipboard");
            assert_eq!(read(), Ok(Some(text)));
        }
    }
}
