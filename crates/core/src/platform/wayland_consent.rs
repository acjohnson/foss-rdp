//! Local approval for a single remote-control connection.
//!
//! This is separate from ScreenCast consent. A screen-sharing approval must
//! never be treated as consent to inject input. The experimental wlroots
//! input path asks for this approval for each live connection.

use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// Result of a single, non-persistent local control request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlApproval {
    Approved,
    Denied,
    Cancelled,
    TimedOut,
}

// The listener has no authentication; avoid allowing many connections to
// flood the local user with simultaneous dialogs. Other connections fail
// view-only while one question is pending.
static PROMPT_ACTIVE: AtomicBool = AtomicBool::new(false);

struct PromptGuard;

impl PromptGuard {
    fn acquire() -> Result<Self, String> {
        PROMPT_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| "another local control approval is already pending".to_string())
    }
}

impl Drop for PromptGuard {
    fn drop(&mut self) {
        PROMPT_ACTIVE.store(false, Ordering::Release);
    }
}

/// Ask the local desktop user to approve control for one remote connection.
///
/// The dialog is launched without a shell. `peer` is informational only: the
/// server does not authenticate clients or encrypt traffic. The caller must
/// set `cancelled` on disconnect, recheck cancellation before injecting, and
/// ensure that the approval applies only to the same live stream/connection.
/// Missing or failed dialog helpers are errors, not consent.
pub fn request_control(
    peer: SocketAddr,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<ControlApproval, String> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(ControlApproval::Cancelled);
    }
    let _prompt = PromptGuard::acquire()?;
    if cancelled.load(Ordering::Acquire) {
        return Ok(ControlApproval::Cancelled);
    }
    let text = format!(
        "Allow remote keyboard and mouse control?\n\nConnection: {peer}\n\n\
         This connection is not authenticated or encrypted. Its address is not proof of identity. \
         Allow only on a trusted network or through a secure tunnel."
    );
    let child = Command::new("zenity")
        .args([
            "--question",
            "--title=foss-rdp: Allow remote control?",
            "--no-markup",
            "--default-cancel",
            "--ok-label=Allow control",
            "--cancel-label=Keep view-only",
            "--text",
            &text,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot show local control approval dialog: {error}"))?;
    wait_for_approval(child, cancelled, timeout)
}

fn stop_child(child: &mut Child) {
    // The child may have exited while cancellation raced with try_wait.
    let _ = child.kill();
    let _ = child.wait();
}

fn wait_for_approval(
    mut child: Child,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<ControlApproval, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled.load(Ordering::Acquire) {
            stop_child(&mut child);
            return Ok(ControlApproval::Cancelled);
        }
        // Treat a response observed at or after the deadline as a timeout,
        // even if the child has already exited successfully.
        if Instant::now() >= deadline {
            stop_child(&mut child);
            return Ok(ControlApproval::TimedOut);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // Disconnect can race with the response. The caller must
                // also recheck cancellation before using an approval.
                return if cancelled.load(Ordering::Acquire) {
                    Ok(ControlApproval::Cancelled)
                } else if Instant::now() >= deadline {
                    Ok(ControlApproval::TimedOut)
                } else if status.success() {
                    Ok(ControlApproval::Approved)
                } else {
                    Ok(ControlApproval::Denied)
                };
            }
            Ok(None) => {}
            Err(error) => {
                stop_child(&mut child);
                return Err(format!("local approval dialog failed: {error}"));
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            stop_child(&mut child);
            return Ok(ControlApproval::TimedOut);
        }
        thread::sleep(remaining.min(Duration::from_millis(20)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn child(exit_code: u8) -> Child {
        // No shell: /bin/true and /bin/false stand in for approval responses.
        Command::new(if exit_code == 0 {
            "/bin/true"
        } else {
            "/bin/false"
        })
        .spawn()
        .unwrap()
    }

    #[test]
    fn only_one_control_prompt_can_be_active_at_a_time() {
        let first = PromptGuard::acquire().expect("first prompt");
        assert!(PromptGuard::acquire().is_err());
        drop(first);
        assert!(PromptGuard::acquire().is_ok());
    }

    #[test]
    fn cancelled_connection_never_launches_a_dialog() {
        let peer = "127.0.0.1:1234".parse().unwrap();
        assert_eq!(
            request_control(peer, &AtomicBool::new(true), Duration::from_secs(1)).unwrap(),
            ControlApproval::Cancelled
        );
    }

    #[test]
    fn exit_status_grants_only_explicit_success() {
        let cancelled = AtomicBool::new(false);
        assert_eq!(
            wait_for_approval(child(0), &cancelled, Duration::from_secs(2)).unwrap(),
            ControlApproval::Approved
        );
        assert_eq!(
            wait_for_approval(child(1), &cancelled, Duration::from_secs(2)).unwrap(),
            ControlApproval::Denied
        );
    }

    #[test]
    fn timeout_closes_dialog_and_denies_control() {
        let process = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        let start = Instant::now();
        let result =
            wait_for_approval(process, &AtomicBool::new(false), Duration::from_millis(50)).unwrap();
        assert_eq!(result, ControlApproval::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn disconnect_closes_dialog_and_denies_control() {
        let process = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let setter = Arc::clone(&cancelled);
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            setter.store(true, Ordering::Release);
        });
        let start = Instant::now();
        let result = wait_for_approval(process, &cancelled, Duration::from_secs(5)).unwrap();
        thread.join().unwrap();
        assert_eq!(result, ControlApproval::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn expired_deadline_cannot_approve_even_a_successful_response() {
        assert_eq!(
            wait_for_approval(child(0), &AtomicBool::new(false), Duration::ZERO).unwrap(),
            ControlApproval::TimedOut
        );
    }

    #[test]
    fn cancellation_wins_over_a_successful_response() {
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            wait_for_approval(child(0), &cancelled, Duration::from_secs(2)).unwrap(),
            ControlApproval::Cancelled
        );
    }
}
