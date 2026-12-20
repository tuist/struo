use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::{self, Write as _};

use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use base64::Engine;

use super::resolve::SecretValue;

const REDACTED: &str = "***";

/// Hides resolved secrets in text and finds them in content about to be
/// published.
///
/// Each value is matched raw, hex-encoded in either case, percent-encoded,
/// and base64-encoded in both alphabets at any byte alignment, so a value
/// inside a larger encoded string, such as `user:token` in a basic
/// authorization header, is still found.
#[derive(Default)]
pub struct Redactor {
    /// Patterns, longest first, with the name of the secret each came from.
    needles: Vec<(String, String)>,
}

/// Names only: the patterns are the secret values and their encodings.
impl fmt::Debug for Redactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: BTreeSet<&str> = self.needles.iter().map(|(_, name)| name.as_str()).collect();
        f.debug_struct("Redactor").field("secrets", &names).finish()
    }
}

impl Redactor {
    /// Adds every encoding of `value` under the secret's `name`.
    pub fn add(&mut self, name: &str, value: &SecretValue) {
        let bytes = value.expose().as_bytes();
        let mut patterns = vec![
            value.expose().to_owned(),
            hex::encode(bytes),
            hex::encode_upper(bytes),
            percent_encode(bytes, true),
            percent_encode(bytes, false),
        ];
        for engine in [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD] {
            for offset in 0..3 {
                patterns.push(aligned_base64(engine, bytes, offset));
            }
        }
        for pattern in patterns {
            if !pattern.is_empty() && !self.needles.iter().any(|(needle, _)| *needle == pattern) {
                self.needles.push((pattern, name.to_owned()));
            }
        }
        self.needles
            .sort_by_key(|(needle, _)| std::cmp::Reverse(needle.len()));
    }

    /// `text` with every known secret, in any of its encodings, replaced by
    /// `***`.
    #[must_use]
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut text = Cow::Borrowed(text);
        for (needle, _) in &self.needles {
            if text.contains(needle.as_str()) {
                text = Cow::Owned(text.replace(needle.as_str(), REDACTED));
            }
        }
        text
    }

    /// The name of a secret whose value, in any encoding, appears in
    /// `content`.
    #[must_use]
    pub fn find(&self, content: &[u8]) -> Option<&str> {
        self.needles.iter().find_map(|(needle, name)| {
            content
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
                .then_some(name.as_str())
        })
    }
}

/// The base64 characters that depend only on `bytes` when they start
/// `offset` bytes into a larger encoded buffer. Each character covers six
/// bits; the ones that straddle the unknown bytes before or after are left
/// out.
fn aligned_base64(engine: &impl Engine, bytes: &[u8], offset: usize) -> String {
    let mut buffer = vec![0u8; offset];
    buffer.extend_from_slice(bytes);
    let encoded = engine.encode(&buffer);
    let start = (8 * offset).div_ceil(6);
    let end = 8 * (offset + bytes.len()) / 6;
    encoded.get(start..end).unwrap_or_default().to_owned()
}

fn percent_encode(bytes: &[u8], upper: bool) -> String {
    let mut encoded = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else if upper {
            let _ = write!(encoded, "%{byte:02X}");
        } else {
            let _ = write!(encoded, "%{byte:02x}");
        }
    }
    encoded
}
