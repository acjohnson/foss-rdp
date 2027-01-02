//! Reading the shared auth token on the viewer side.
//!
//! The value type lives in `foss_rdp_protocol::auth`; this is only the file
//! handling so `--auth-token-file` means the same thing on both ends.

use foss_rdp_protocol::auth::AuthToken;
use std::path::Path;

pub fn load(path: &Path) -> Result<AuthToken, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("--auth-token-file {}: {error}", path.display()))?;
    AuthToken::from_text(&raw)
        .map_err(|error| format!("--auth-token-file {}: {error}", path.display()))
}
