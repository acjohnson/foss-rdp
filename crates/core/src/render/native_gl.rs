//! Finite Linux EGL reference renderer. Not a window or scanout measurement.
//! Context, uploads, completion and destruction stay on the creating thread.
use crate::{
    capture::{Frame, PixelFormat},
    codec::openh264::Yuv420Frame,
};
use std::{
    ffi::c_void,
    marker::PhantomData,
    ptr::NonNull,
    rc::Rc,
    sync::{Mutex, MutexGuard},
};
static EGL_OWNER: Mutex<()> = Mutex::new(());
unsafe extern "C" {
    fn rdp_gl_create(width: i32, height: i32) -> *mut c_void;
    fn rdp_gl_window(
        width: i32,
        height: i32,
        display: *mut c_void,
        window: std::ffi::c_ulong,
    ) -> *mut c_void;
    fn rdp_gl_wayland(
        width: i32,
        height: i32,
        display: *mut c_void,
        surface: *mut c_void,
    ) -> *mut c_void;
    fn rdp_gl_surface_size(ctx: *mut c_void, width: i32, height: i32) -> i32;
    fn rdp_gl_resize(ctx: *mut c_void, width: i32, height: i32) -> i32;
    fn rdp_gl_present(ctx: *mut c_void) -> i32;
    fn rdp_gl_draw(
        ctx: *mut c_void,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        rgba: *const u8,
    ) -> i32;
    fn rdp_gl_read(ctx: *mut c_void, out: *mut u8) -> i32;
    fn rdp_gl_finish(ctx: *mut c_void) -> i32;
    fn rdp_gl_destroy(ctx: *mut c_void) -> i32;
    fn rdp_gl_live() -> u32;
    fn rdp_gl_cpu_seconds() -> f64;
}
/// One current EGL context per owning thread; do not interleave instances.
/// Separate instances/modes are used sequentially by the finite probe.
pub struct Renderer {
    ctx: Option<NonNull<c_void>>,
    width: usize,
    height: usize,
    rgba_mode: bool,
    window: bool,
    _thread: PhantomData<Rc<()>>,
    _owner: MutexGuard<'static, ()>,
}
impl Renderer {
    pub fn new(width: usize, height: usize, rgba_mode: bool) -> Result<Self, String> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err("invalid GL dimensions".into());
        }
        let owner = EGL_OWNER
            .try_lock()
            .map_err(|_| "another reference EGL renderer is active")?;
        // SAFETY: bounded dimensions, private context, no borrowed pointers.
        let ctx = NonNull::new(unsafe { rdp_gl_create(width as i32, height as i32) })
            .ok_or("EGL initialization failed")?;
        Ok(Self {
            ctx: Some(ctx),
            width,
            height,
            rgba_mode,
            window: false,
            _thread: PhantomData,
            _owner: owner,
        })
    }
    /// Creates an X11 EGL surface on a live native window.
    ///
    /// # Safety
    /// `display` and `window` must identify a valid Xlib window, and must
    /// outlive this renderer. Call only on its UI/owning thread; close the
    /// renderer before destroying the minifb window or its X connection.
    pub unsafe fn window(
        width: usize,
        height: usize,
        rgba_mode: bool,
        display: *mut c_void,
        window: std::ffi::c_ulong,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err("invalid GL dimensions".into());
        }
        let owner = EGL_OWNER
            .try_lock()
            .map_err(|_| "another EGL renderer is active")?;
        // SAFETY: caller guarantees native handles remain live on owner thread.
        let ctx =
            NonNull::new(unsafe { rdp_gl_window(width as i32, height as i32, display, window) })
                .ok_or("X11 EGL window initialization failed")?;
        Ok(Self {
            ctx: Some(ctx),
            width,
            height,
            rgba_mode,
            window: true,
            _thread: PhantomData,
            _owner: owner,
        })
    }
    /// Own an EGL context on a borrowed Wayland display/surface.
    ///
    /// # Safety
    /// The handles must be real libwayland objects on the UI thread and outlive
    /// this renderer. The caller must acknowledge xdg-shell configures before
    /// `present`, resize the native surface after configure, and must not attach
    /// software buffers or another EGL owner while this renderer is alive.
    pub unsafe fn wayland(
        width: usize,
        height: usize,
        rgba_mode: bool,
        display: *mut c_void,
        surface: *mut c_void,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err("invalid GL dimensions".into());
        }
        let owner = EGL_OWNER
            .try_lock()
            .map_err(|_| "another EGL renderer is active")?;
        // SAFETY: native-handle validity/lifetime is required of the caller.
        let ctx =
            NonNull::new(unsafe { rdp_gl_wayland(width as i32, height as i32, display, surface) })
                .ok_or("Wayland EGL initialization failed")?;
        Ok(Self {
            ctx: Some(ctx),
            width,
            height,
            rgba_mode,
            window: true,
            _thread: PhantomData,
            _owner: owner,
        })
    }
    /// Compositor surface geometry, distinct from decoded texture geometry.
    pub fn surface_size(&self, width: usize, height: usize) -> Result<(), String> {
        if !self.window || width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err("invalid EGL surface dimensions".into());
        }
        // SAFETY: bounded size and thread-owned native window.
        if unsafe { rdp_gl_surface_size(self.ctx.unwrap().as_ptr(), width as i32, height as i32) }
            == 0
        {
            Err("native surface resize failed".into())
        } else {
            Ok(())
        }
    }
    pub fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
        if !self.window || width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err("invalid GL window resize".into());
        }
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        // SAFETY: bounded geometry; private current context on owning thread.
        if unsafe { rdp_gl_resize(self.ctx.unwrap().as_ptr(), width as i32, height as i32) } == 0 {
            return Err("GL geometry update failed".into());
        }
        self.width = width;
        self.height = height;
        Ok(())
    }
    /// Swap submission, not physical presentation. Reuses existing textures.
    pub fn present(&self) -> Result<(), String> {
        if !self.window {
            return Err("not a window surface".into());
        }
        // SAFETY: context and native window remain live on owning thread.
        if unsafe { rdp_gl_present(self.ctx.unwrap().as_ptr()) } == 0 {
            Err("EGL window swap failed".into())
        } else {
            Ok(())
        }
    }
    pub fn yuv(&mut self, frame: &Yuv420Frame) -> Result<(), String> {
        if self.rgba_mode || frame.width != self.width || frame.height != self.height {
            return Err("YUV renderer geometry/mode mismatch".into());
        }
        let chroma = self.width.div_ceil(2) * self.height.div_ceil(2);
        if frame.planes[0].len() != self.width * self.height
            || frame.planes[1].len() != chroma
            || frame.planes[2].len() != chroma
        {
            return Err("invalid YUV planes".into());
        }
        // SAFETY: lengths checked; C only reads during this call on owner thread.
        let ok = unsafe {
            rdp_gl_draw(
                self.ctx.unwrap().as_ptr(),
                frame.planes[0].as_ptr(),
                frame.planes[1].as_ptr(),
                frame.planes[2].as_ptr(),
                std::ptr::null(),
            )
        };
        if ok == 0 {
            Err("GL YUV upload/draw failed".into())
        } else {
            Ok(())
        }
    }
    pub fn rgba(&mut self, frame: &Frame) -> Result<(), String> {
        frame.sanity_check().map_err(|e| e.to_string())?;
        if !self.rgba_mode
            || frame.width as usize != self.width
            || frame.height as usize != self.height
            || frame.format != PixelFormat::Rgba8
            || frame.stride != self.width * 4
        {
            return Err("RGBA renderer geometry/mode mismatch".into());
        }
        // SAFETY: validated tightly packed RGBA borrowed only for this call.
        let ok = unsafe {
            rdp_gl_draw(
                self.ctx.unwrap().as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                frame.data.as_ptr(),
            )
        };
        if ok == 0 {
            Err("GL RGBA upload/draw failed".into())
        } else {
            Ok(())
        }
    }
    pub fn finish(&self) -> Result<(), String> {
        // SAFETY: this !Send/!Sync object owns the thread's current context.
        if unsafe { rdp_gl_finish(self.ctx.unwrap().as_ptr()) } == 0 {
            Err("GL completion failed".into())
        } else {
            Ok(())
        }
    }
    pub fn read(&self) -> Result<Vec<u8>, String> {
        if self.window {
            return Err("use external composition capture for window validation".into());
        }
        let mut out = vec![0; self.width * self.height * 4];
        // SAFETY: output allocation matches the pbuffer's fixed dimensions.
        if unsafe { rdp_gl_read(self.ctx.unwrap().as_ptr(), out.as_mut_ptr()) } == 0 {
            Err("GL readback failed".into())
        } else {
            Ok(out)
        }
    }
    pub fn close(mut self) -> Result<(), String> {
        // SAFETY: take prevents double destruction; called on creating thread.
        if unsafe { rdp_gl_destroy(self.ctx.take().unwrap().as_ptr()) } == 0 {
            Err("EGL cleanup failed".into())
        } else {
            Ok(())
        }
    }
    /// Process CPU (including driver workers), not GPU time.
    pub fn cpu_seconds() -> f64 {
        // SAFETY: reads a process clock, no pointers or context mutation.
        unsafe { rdp_gl_cpu_seconds() }
    }
    pub fn live_contexts() -> u32 {
        // SAFETY: probe queries on its only GL thread.
        unsafe { rdp_gl_live() }
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        if let Some(ctx) = self.ctx.take() {
            // SAFETY: RAII fallback; explicit close is used by validation.
            unsafe {
                rdp_gl_destroy(ctx.as_ptr());
            }
        }
    }
}
