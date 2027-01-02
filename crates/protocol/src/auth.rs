//! The shared-secret value both ends of a connection agree on.
//!
//! [`AuthToken`] is the value type only: parsing, a constant-time comparison,
//! and a redacted `Debug`. Reading a token from disk is the caller's job, so
//! this crate stays free of I/O. Authentication policy — when to demand the
//! token, how long to wait, what to log — lives on the server.

use std::fmt;

/// Longest token accepted from a peer. Bounds the work one failed attempt can
/// force, so an unauthenticated peer cannot amortise a cheap guess over
/// hundreds of kilobytes of input.
const MAX_TOKEN_BYTES: usize = 512;

/// A configured shared secret.
pub struct AuthToken {
    token: String,
}

impl AuthToken {
    /// Build a token from file contents. Trailing whitespace is not part of a
    /// token — it is what a shell redirect or an editor adds — so it is
    /// trimmed. An empty or oversized value is a configuration error rather
    /// than a silently disabled gate.
    pub fn from_text(raw: &str) -> Result<Self, String> {
        let token = raw.trim_end();
        if token.is_empty() {
            return Err("auth token is empty".into());
        }
        if token.len() > MAX_TOKEN_BYTES {
            return Err(format!(
                "auth token is {} bytes; the limit is {MAX_TOKEN_BYTES}",
                token.len()
            ));
        }
        Ok(Self {
            token: token.to_owned(),
        })
    }

    /// The token itself, for building the one `Auth` message that carries it.
    /// Never write this into a log, an error, or a diagnostics file.
    pub fn expose(&self) -> &str {
        &self.token
    }

    /// Constant-time comparison. Only the token length is revealed, and a
    /// length mismatch is rejected before any byte is compared.
    pub fn matches(&self, presented: &str) -> bool {
        let presented = presented.as_bytes();
        if presented.len() != self.token.len() || presented.len() > MAX_TOKEN_BYTES {
            return false;
        }
        let mut difference = 0_u8;
        for (expected, actual) in self.token.as_bytes().iter().zip(presented) {
            difference |= expected ^ actual;
        }
        difference == 0
    }
}

impl fmt::Debug for AuthToken {
    /// Never render the secret: configuration structs derive `Debug`, and a
    /// log line must not be able to leak the token.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthToken")
            .field("len", &self.token.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_whitespace_is_not_part_of_the_token() {
        let token = AuthToken::from_text("s3cret\n").unwrap();
        assert!(token.matches("s3cret"));
        assert!(!token.matches("s3cret\n"));
    }

    #[test]
    fn empty_and_oversized_tokens_are_configuration_errors() {
        assert!(AuthToken::from_text("").is_err());
        assert!(AuthToken::from_text("   \n").is_err());
        assert!(AuthToken::from_text(&"a".repeat(MAX_TOKEN_BYTES)).is_ok());
        assert!(AuthToken::from_text(&"a".repeat(MAX_TOKEN_BYTES + 1)).is_err());
    }

    #[test]
    fn comparison_rejects_every_near_miss() {
        let token = AuthToken::from_text("correct horse").unwrap();
        assert!(token.matches("correct horse"));
        assert!(!token.matches("correct hors"));
        assert!(!token.matches("correct horsee"));
        assert!(!token.matches("Correct horse"));
        assert!(!token.matches(""));
        assert!(!token.matches(&"correct horse ".repeat(64)));
    }

    #[test]
    fn debug_output_does_not_leak_the_secret() {
        let token = AuthToken::from_text("do-not-print-me").unwrap();
        let rendered = format!("{token:?}");
        assert!(!rendered.contains("do-not-print-me"), "{rendered}");
        assert!(rendered.contains("len"), "{rendered}");
    }
}
