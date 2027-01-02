//! C ABI surface for foss-rdp.
//!
//! Builds as `libfoss_rdp_ffi.{so,dylib,dll}` for consumption by the
//! Flutter clients through `dart:ffi` (and by any other FFI consumer).
//!
//! Conventions:
//! - functions return `0` on success and a negative code on failure;
//! - out-parameters pointing at strings are UTF-8 C strings owned by the
//!   caller, freed with [`frdp_string_free`];
//! - session handles own the async connection, decoder, and bounded frame queue;
//! - callers free returned strings and frames with the matching library functions;
//! - the auth token is process-wide state set once before connecting, never
//!   returned to the caller.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::{Arc, Mutex, OnceLock};

use foss_rdp_client::Client;
use foss_rdp_protocol::auth::AuthToken;

mod session;
pub use session::{FrdpFrame, FrdpSession, FrdpStreamInfo};

/// Write an owned, caller-freed error string when the output pointer is set.
///
/// # Safety
/// `err_out` must be null or a valid writable pointer-to-pointer.
pub(crate) unsafe fn write_error(err_out: *mut *mut c_char, message: &str) {
    if !err_out.is_null() {
        let owned = CString::new(message.replace('\0', "?")).unwrap_or_default();
        // SAFETY: guaranteed by the caller's contract.
        unsafe { *err_out = owned.into_raw() };
    }
}

/// Returns the library version as a static UTF-8 C string.
#[no_mangle]
pub extern "C" fn frdp_version() -> *const c_char {
    static VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");
    VERSION.as_ptr() as *const c_char
}

/// Token presented on every connection this library opens.
///
/// The Flutter clients own the token's storage and lifetime; this is only the
/// bridge into the connection code. It is deliberately kept out of reach of the
/// rest of the ABI: no call returns it, and it never reaches a log or a file.
static AUTH_TOKEN: OnceLock<Mutex<Option<Arc<AuthToken>>>> = OnceLock::new();

fn token_slot() -> &'static Mutex<Option<Arc<AuthToken>>> {
    AUTH_TOKEN.get_or_init(|| Mutex::new(None))
}

/// The token to present, if the host application configured one.
pub(crate) fn auth_token() -> Option<Arc<AuthToken>> {
    token_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Set the token presented on subsequent connections, replacing any previous
/// one. Must be called before `frdp_ping` or `frdp_session_connect`; a stream
/// keeps the token it was opened with.
///
/// Returns `0` on success, `-1` if `token` is null, not UTF-8, empty, or
/// longer than the protocol limit; `err_out` then receives the reason.
///
/// # Safety
/// `token` must be a valid pointer to a NUL-terminated UTF-8 C string that
/// outlives the call. `err_out` must be null or a valid writable
/// pointer-to-pointer; a written message is freed with [`frdp_string_free`].
#[no_mangle]
pub unsafe extern "C" fn frdp_set_auth_token(
    token: *const c_char,
    err_out: *mut *mut c_char,
) -> i32 {
    if !err_out.is_null() {
        // SAFETY: guaranteed writable by the caller as documented above.
        unsafe { *err_out = std::ptr::null_mut() };
    }
    if token.is_null() {
        // SAFETY: caller passed a writable out-pointer (or null, checked above).
        unsafe { write_error(err_out, "token pointer is null") };
        return -1;
    }
    // SAFETY: `token` was checked non-null; callers guarantee a C string.
    let parsed = match unsafe { CStr::from_ptr(token) }.to_str() {
        Ok(text) => AuthToken::from_text(text),
        Err(_) => Err("token is not valid UTF-8".to_string()),
    };
    match parsed {
        Ok(token) => {
            *token_slot()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::new(token));
            0
        }
        Err(message) => {
            // SAFETY: caller passed a writable out-pointer (or null).
            unsafe { write_error(err_out, &message) };
            -1
        }
    }
}

/// Forget the configured token, so later connections present none. An open
/// stream is unaffected.
#[no_mangle]
pub extern "C" fn frdp_clear_auth_token() {
    *token_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Blocking smoke test: connect, handshake, one ping round-trip, goodbye.
///
/// * `host` — server hostname or IP (UTF-8)
/// * `port` — server port (e.g. 4891)
/// * `err_out` — if non-null, receives an allocated error message on
///   failure (free with [`frdp_string_free`]); set to null on success
///
/// Returns `0` on success, `-1` on failure.
///
/// # Safety
///
/// * `host` must be null (rejected with an error) or a valid pointer to a
///   NUL-terminated UTF-8 C string that outlives the call.
/// * `err_out` must be null or a valid, writable pointer; when a message is
///   written, the caller owns it and must release it with
///   [`frdp_string_free`].
#[no_mangle]
pub unsafe extern "C" fn frdp_ping(
    host: *const c_char,
    port: u16,
    err_out: *mut *mut c_char,
) -> i32 {
    fn fail(err_out: *mut *mut c_char, msg: &str) -> i32 {
        if !err_out.is_null() {
            let owned = CString::new(msg.replace('\0', "?")).unwrap_or_default();
            // SAFETY: caller passed a valid out-pointer (or null, checked above).
            unsafe { *err_out = owned.into_raw() };
        }
        -1
    }

    if host.is_null() {
        return fail(err_out, "host pointer is null");
    }
    // SAFETY: `host` was checked non-null; callers guarantee a C string.
    let host = match unsafe { CStr::from_ptr(host) }.to_str() {
        Ok(s) => s,
        Err(_) => return fail(err_out, "host is not valid UTF-8"),
    };
    let addr = format!("{host}:{port}");
    let auth_token = auth_token();

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return fail(err_out, &format!("failed to build runtime: {e}")),
    };

    let result = runtime.block_on(async {
        let mut client = Client::connect_with_auth(
            &addr,
            "foss-rdp-ffi",
            auth_token.as_deref().map(|token| token.expose()),
        )
        .await?;
        client.ping().await?;
        client.bye().await?;
        Ok::<(), foss_rdp_client::ClientError>(())
    });

    match result {
        Ok(()) => 0,
        Err(e) => fail(err_out, &e.to_string()),
    }
}

/// Frees a string previously returned through an out-parameter.
///
/// # Safety
///
/// * `s` must be null or a pointer previously written to an out-parameter
///   of this library (e.g. by [`frdp_ping`]).
/// * The same pointer must not be freed twice, and the pointer must not be
///   used after this call.
#[no_mangle]
pub unsafe extern "C" fn frdp_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: `s` came from `CString::into_raw` (see conventions above).
        unsafe {
            drop(CString::from_raw(s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_valid_c_string() {
        let v = unsafe { CStr::from_ptr(frdp_version()) };
        let v = v.to_str().unwrap();
        assert!(!v.is_empty());
        assert!(v.starts_with(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn ping_rejects_null_host() {
        let mut err: *mut c_char = std::ptr::null_mut();
        let rc = unsafe { frdp_ping(std::ptr::null(), 4891, &mut err) };
        assert_eq!(rc, -1);
        assert!(!err.is_null());
        let msg = unsafe { CStr::from_ptr(err) }.to_str().unwrap().to_string();
        unsafe { frdp_string_free(err) };
        assert!(msg.contains("null"));
    }

    #[test]
    fn ping_fails_cleanly_when_no_server() {
        let mut err: *mut c_char = std::ptr::null_mut();
        let host = CString::new("127.0.0.1").unwrap();
        // Port 1 on loopback: connection refused, no server expected.
        let rc = unsafe { frdp_ping(host.as_ptr(), 1, &mut err) };
        assert_eq!(rc, -1);
        assert!(!err.is_null());
        unsafe { frdp_string_free(err) };
    }

    /// One test, not three: the token is process-wide, so separate tests would
    /// race each other through the same slot.
    #[test]
    fn the_process_wide_token_is_set_cleared_and_validated() {
        // Trailing whitespace is trimmed, as it is for a token file on either end.
        let token = CString::new("shared-secret\n").unwrap();
        let rc = unsafe { frdp_set_auth_token(token.as_ptr(), std::ptr::null_mut()) };
        assert_eq!(rc, 0);
        assert_eq!(auth_token().unwrap().expose(), "shared-secret");

        let mut err: *mut c_char = std::ptr::null_mut();
        let empty = CString::new("   ").unwrap();
        let rc = unsafe { frdp_set_auth_token(empty.as_ptr(), &mut err) };
        assert_eq!(rc, -1);
        let message = unsafe { CStr::from_ptr(err) }.to_str().unwrap().to_string();
        unsafe { frdp_string_free(err) };
        assert!(message.contains("empty"), "{message}");
        // A rejected set leaves the previous token in place.
        assert_eq!(auth_token().unwrap().expose(), "shared-secret");

        let mut err: *mut c_char = std::ptr::null_mut();
        let rc = unsafe { frdp_set_auth_token(std::ptr::null(), &mut err) };
        assert_eq!(rc, -1);
        assert!(!err.is_null());
        unsafe { frdp_string_free(err) };

        frdp_clear_auth_token();
        assert!(auth_token().is_none());
    }
}
