//! Restore-token storage for portal permissions.
//!
//! `org.freedesktop.portal.ScreenCast` and `RemoteDesktop` only stop asking the
//! user when a client asks for a persistent permission *and* replays the
//! `restore_token` the portal issued last time. Without a stored token every
//! reconnect is a fresh authorization, which makes an unattended server
//! unusable.
//!
//! Tokens live under `$XDG_STATE_HOME/foss-rdp/` (falling back to
//! `~/.local/state/foss-rdp/`) as `portal-<kind>.token`, mode 0600. They are
//! bearer capabilities for one portal session: never log them, and deleting the
//! file revokes the persisted grant from our side.

use std::path::PathBuf;

/// Longest token we will read back. The portal issues short opaque strings;
/// this bounds a corrupted or hostile file.
const MAX_TOKEN_BYTES: usize = 4096;

/// Which persisted permission a token belongs to. Separate files because the
/// two portals issue separate tokens and a token from one is meaningless to
/// the other.
#[derive(Clone, Copy, Debug)]
pub enum PortalKind {
    ScreenCast,
    RemoteDesktop,
}

impl PortalKind {
    fn file_name(self) -> &'static str {
        match self {
            Self::ScreenCast => "portal-screencast.token",
            Self::RemoteDesktop => "portal-remote-desktop.token",
        }
    }
}

pub fn state_dir() -> Option<PathBuf> {
    if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(state).join("foss-rdp"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("foss-rdp")
        })
}

pub fn token_path(kind: PortalKind) -> Option<PathBuf> {
    state_dir().map(|dir| dir.join(kind.file_name()))
}

/// The stored token, if any. A token that cannot be read or is implausible is
/// treated as absent: the next `start()` simply prompts again.
pub fn load(kind: PortalKind) -> Option<String> {
    let path = token_path(kind)?;
    let raw = std::fs::read_to_string(&path).ok()?;
    let token = raw.trim();
    if token.is_empty() || token.len() > MAX_TOKEN_BYTES {
        return None;
    }
    Some(token.to_owned())
}

/// Persist a token the portal just issued, replacing any earlier one.
pub fn store(kind: PortalKind, token: &str) -> std::io::Result<()> {
    let Some(path) = token_path(kind) else {
        return Ok(());
    };
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    let mut file = options.open(&path)?;
    file.write_all(token.as_bytes())?;
    file.write_all(b"\n")
}

/// Forget a stored token — used when the portal rejects it, so a stale grant
/// cannot wedge every later connection.
pub fn clear(kind: PortalKind) {
    if let Some(path) = token_path(kind) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, deliberately: every case mutates `XDG_STATE_HOME`, and the
    /// harness runs tests in parallel threads.
    #[test]
    fn tokens_round_trip_stay_separate_and_can_be_forgotten() {
        let dir = std::env::temp_dir().join(format!(
            "foss-rdp-portal-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let previous = std::env::var_os("XDG_STATE_HOME");
        std::env::set_var("XDG_STATE_HOME", &dir);

        // Absent until written.
        assert_eq!(load(PortalKind::ScreenCast), None);

        store(PortalKind::ScreenCast, "token-abc").unwrap();
        assert_eq!(load(PortalKind::ScreenCast).as_deref(), Some("token-abc"));
        let path = token_path(PortalKind::ScreenCast).unwrap();
        assert!(
            path.ends_with("foss-rdp/portal-screencast.token"),
            "{path:?}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        }

        // The two portals issue separate tokens; they must not share a file.
        store(PortalKind::RemoteDesktop, "input").unwrap();
        assert_eq!(load(PortalKind::ScreenCast).as_deref(), Some("token-abc"));
        assert_eq!(load(PortalKind::RemoteDesktop).as_deref(), Some("input"));

        clear(PortalKind::RemoteDesktop);
        assert_eq!(load(PortalKind::RemoteDesktop), None);
        assert_eq!(load(PortalKind::ScreenCast).as_deref(), Some("token-abc"));

        match previous {
            Some(value) => std::env::set_var("XDG_STATE_HOME", value),
            None => std::env::remove_var("XDG_STATE_HOME"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
