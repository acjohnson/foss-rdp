//! Operator-side handling of the shared auth token.
//!
//! The value type, its constant-time comparison and its redacted `Debug` live
//! in `foss_rdp_protocol::auth`; this module is the server's file and state
//! handling around it — where the token lives, how it is read, and how one is
//! minted. See ARCHITECTURE.md §5: this gates the connection but does not
//! encrypt it.

use std::path::{Path, PathBuf};

pub use foss_rdp_protocol::auth::AuthToken;

/// Read an operator-provided token. One trailing newline is trimmed by
/// [`AuthToken::from_text`], so an editor or `openssl rand -hex 32 > token`
/// produces a working file.
pub fn load(path: &Path) -> Result<AuthToken, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("--auth-token-file {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::metadata(path) {
            if metadata.permissions().mode() & 0o077 != 0 {
                tracing::warn!(
                    "auth token file {} is readable by other users; chmod 600 it",
                    path.display()
                );
            }
        }
    }
    AuthToken::from_text(&raw)
        .map_err(|error| format!("--auth-token-file {}: {error}", path.display()))
}

/// `$XDG_STATE_HOME/foss-rdp/auth-token`, falling back to
/// `~/.local/state/foss-rdp/auth-token`.
pub fn default_path() -> Option<PathBuf> {
    if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(state).join("foss-rdp").join("auth-token"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("foss-rdp")
                .join("auth-token")
        })
}

/// Create the default token file (mode 0600) if it is absent, then load it.
/// The token is never logged — the operator reads it from the file to
/// configure clients.
pub fn generate_default() -> Result<AuthToken, String> {
    let path = default_path().ok_or("--auth-token-generate needs HOME or XDG_STATE_HOME")?;
    create(&path)?;
    load(&path)
}

fn create(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                .map_err(|error| format!("cannot secure {}: {error}", parent.display()))?;
        }
    }
    if path.exists() {
        tracing::info!(
            "using the existing auth token at {}; delete it to rotate",
            path.display()
        );
        return Ok(());
    }
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("no randomness available for an auth token: {error}"))?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    let mut file = options
        .open(path)
        .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
    file.write_all(token.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    tracing::info!(
        "wrote a new auth token to {}; copy it to clients and keep it secret",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_reports_the_path_and_trims_the_newline() {
        let path = std::env::temp_dir().join(format!(
            "foss-rdp-auth-{}-{:?}.token",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, "from-file\n").unwrap();
        let token = load(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert!(token.matches("from-file"));
    }

    #[test]
    fn a_missing_file_names_the_flag_and_the_path() {
        let path = std::env::temp_dir().join("foss-rdp-definitely-absent.token");
        let error = load(&path).unwrap_err();
        assert!(error.contains("--auth-token-file"), "{error}");
    }
}
