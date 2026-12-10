//! Reader for old-style ASCII (`OpenStep`) property lists, with the syntax
//! Core Foundation accepts. Every scalar is a string, as in the format
//! itself, so `"0"` and `0` read the same.

use anyhow::{bail, Result};
use base64::Engine as _;
use serde_json::{Map, Value as JsonValue};

use super::MAX_PLIST_DEPTH;

pub(super) fn openstep_to_json(source: &str) -> Result<JsonValue> {
    let mut reader = Reader {
        bytes: source.as_bytes(),
        position: 0,
    };
    reader.skip_trivia()?;
    if reader.peek().is_none() {
        bail!("property list is empty");
    }
    let value = reader.value(0)?;
    reader.skip_trivia()?;
    if reader.peek().is_some() {
        return Err(reader.error("unexpected content after the top-level value"));
    }
    Ok(value)
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

fn is_unquoted(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'/' | b':' | b'.' | b'-')
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn error(&self, message: &str) -> anyhow::Error {
        let consumed = &self.bytes[..self.position.min(self.bytes.len())];
        let line = consumed.split(|&byte| byte == b'\n').count();
        anyhow::anyhow!("decoding OpenStep property list: line {line}: {message}")
    }

    fn skip_trivia(&mut self) -> Result<()> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) => self.position += 1,
                Some(b'/') if self.bytes.get(self.position + 1) == Some(&b'/') => {
                    while !matches!(self.peek(), None | Some(b'\n' | b'\r')) {
                        self.position += 1;
                    }
                }
                Some(b'/') if self.bytes.get(self.position + 1) == Some(&b'*') => {
                    let start = self.position;
                    self.position += 2;
                    loop {
                        match self.peek() {
                            None => {
                                self.position = start;
                                return Err(self.error("unterminated comment"));
                            }
                            Some(b'*') if self.bytes.get(self.position + 1) == Some(&b'/') => {
                                self.position += 2;
                                break;
                            }
                            Some(_) => self.position += 1,
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn expect(&mut self, byte: u8, message: &str) -> Result<()> {
        self.skip_trivia()?;
        if self.peek() == Some(byte) {
            self.position += 1;
            Ok(())
        } else {
            Err(self.error(message))
        }
    }

    fn value(&mut self, depth: usize) -> Result<JsonValue> {
        if depth >= MAX_PLIST_DEPTH {
            bail!("property list is nested more than {MAX_PLIST_DEPTH} levels deep");
        }
        self.skip_trivia()?;
        match self.peek() {
            Some(b'{') => {
                self.position += 1;
                self.dictionary(depth)
            }
            Some(b'(') => {
                self.position += 1;
                self.array(depth)
            }
            Some(b'<') => {
                self.position += 1;
                self.data()
            }
            Some(_) => self.string().map(JsonValue::String),
            None => Err(self.error("expected a value")),
        }
    }

    fn dictionary(&mut self, depth: usize) -> Result<JsonValue> {
        let mut entries = Map::new();
        loop {
            self.skip_trivia()?;
            if self.peek() == Some(b'}') {
                self.position += 1;
                return Ok(JsonValue::Object(entries));
            }
            if self.peek().is_none() {
                return Err(self.error("unterminated dictionary; expected `}`"));
            }
            let key = self.string()?;
            self.skip_trivia()?;
            // `key;` is shorthand for `key = key;`.
            let value = if self.peek() == Some(b';') {
                JsonValue::String(key.clone())
            } else {
                self.expect(b'=', "expected `=` after a dictionary key")?;
                self.value(depth + 1)?
            };
            self.expect(b';', "expected `;` after a dictionary value")?;
            entries.insert(key, value);
        }
    }

    fn array(&mut self, depth: usize) -> Result<JsonValue> {
        let mut items = Vec::new();
        loop {
            self.skip_trivia()?;
            if self.peek() == Some(b')') {
                self.position += 1;
                return Ok(JsonValue::Array(items));
            }
            items.push(self.value(depth + 1)?);
            self.skip_trivia()?;
            match self.peek() {
                Some(b',') => self.position += 1,
                Some(b')') => {}
                _ => return Err(self.error("expected `,` or `)` after an array element")),
            }
        }
    }

    fn data(&mut self) -> Result<JsonValue> {
        let mut bytes = Vec::new();
        let mut high: Option<u8> = None;
        loop {
            self.skip_trivia()?;
            let Some(byte) = self.peek() else {
                return Err(self.error("unterminated data; expected `>`"));
            };
            self.position += 1;
            if byte == b'>' {
                if high.is_some() {
                    return Err(self.error("data has an odd number of hexadecimal digits"));
                }
                return Ok(JsonValue::String(
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                ));
            }
            let Some(nibble) = char::from(byte).to_digit(16) else {
                return Err(self.error("data may contain only hexadecimal digits"));
            };
            let nibble = u8::try_from(nibble).unwrap_or_default();
            match high.take() {
                Some(value) => bytes.push(value << 4 | nibble),
                None => high = Some(nibble),
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        match self.peek() {
            Some(quote @ (b'"' | b'\'')) => {
                self.position += 1;
                self.quoted(quote)
            }
            Some(byte) if is_unquoted(byte) => {
                let start = self.position;
                while self.peek().is_some_and(is_unquoted) {
                    self.position += 1;
                }
                Ok(String::from_utf8_lossy(&self.bytes[start..self.position]).into_owned())
            }
            _ => Err(self.error("expected a string")),
        }
    }

    fn quoted(&mut self, quote: u8) -> Result<String> {
        let start = self.position;
        let mut out = Vec::new();
        let mut units: Vec<u16> = Vec::new();
        loop {
            let Some(byte) = self.peek() else {
                self.position = start;
                return Err(self.error("unterminated quoted string"));
            };
            self.position += 1;
            if byte != b'\\' {
                self.flush_units(&mut units, &mut out)?;
                if byte == quote {
                    return String::from_utf8(out)
                        .map_err(|_| self.error("quoted string is not valid UTF-8"));
                }
                out.push(byte);
                continue;
            }
            let Some(escaped) = self.peek() else {
                return Err(self.error("unterminated escape"));
            };
            self.position += 1;
            if escaped == b'U' {
                let mut unit = 0u16;
                for _ in 0..4 {
                    let Some(digit) = self.peek().and_then(|byte| char::from(byte).to_digit(16))
                    else {
                        break;
                    };
                    unit = unit << 4 | u16::try_from(digit).unwrap_or_default();
                    self.position += 1;
                }
                units.push(unit);
                continue;
            }
            self.flush_units(&mut units, &mut out)?;
            let character = match escaped {
                b'a' => '\u{7}',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'v' => '\u{b}',
                b'0'..=b'7' => {
                    let mut value = u32::from(escaped - b'0');
                    for _ in 0..2 {
                        match self.peek() {
                            Some(digit @ b'0'..=b'7') => {
                                value = value * 8 + u32::from(digit - b'0');
                                self.position += 1;
                            }
                            _ => break,
                        }
                    }
                    if value >= 0x80 {
                        return Err(self.error(
                            "octal escapes above 177 name NeXTSTEP characters, which are not supported; write the character as UTF-8 or with \\U",
                        ));
                    }
                    char::from_u32(value).unwrap_or_default()
                }
                other => char::from(other),
            };
            let mut buffer = [0; 4];
            out.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
        }
    }

    fn flush_units(&self, units: &mut Vec<u16>, out: &mut Vec<u8>) -> Result<()> {
        if units.is_empty() {
            return Ok(());
        }
        let text = String::from_utf16(units)
            .map_err(|_| self.error("\\U escapes form an unpaired UTF-16 surrogate"))?;
        out.extend_from_slice(text.as_bytes());
        units.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_every_value_as_written_and_scalars_as_strings() {
        let source = r#"// !$*UTF8*$!
{
	archiveVersion = 1;
	/* Begin PBXBuildFile section */
	objects = {
		0A1B /* main.swift in Sources */ = {isa = PBXBuildFile; fileRef = 0A1C; };
	};
	settings = {OTHER_LDFLAGS = ("-framework", UIKit, ); "PRODUCT_NAME" = "$(TARGET_NAME)"; EMPTY = ""; };
	escapes = "tab\there \"q\" \101 \U00e9\Ud83d\Ude00 \q 'single'";
	single = 'it''s';
	raw = "café";
	data = <0fbd 7E>;
	short;
	nested = ((), {});
}
"#
        .replace("'it''s'", r"'it\'s'");
        assert_eq!(
            openstep_to_json(&source).unwrap(),
            json!({
                "archiveVersion": "1",
                "objects": {"0A1B": {"isa": "PBXBuildFile", "fileRef": "0A1C"}},
                "settings": {"OTHER_LDFLAGS": ["-framework", "UIKit"], "PRODUCT_NAME": "$(TARGET_NAME)", "EMPTY": ""},
                "escapes": "tab\there \"q\" A é😀 q 'single'",
                "single": "it's",
                "raw": "café",
                "data": "D71+",
                "short": "short",
                "nested": [[], {}],
            })
        );
    }

    #[test]
    fn rejects_malformed_documents_with_their_line() {
        for (source, message) in [
            ("", "empty"),
            ("{ a = b }", "line 1: expected `;`"),
            ("{\n a = (b c); }", "line 2: expected `,` or `)`"),
            ("{ a = \"open; }", "unterminated quoted string"),
            ("{ a = <0f1>; }", "odd number"),
            ("{ a = b; } trailing", "unexpected content"),
            ("{ a = \"\\200\"; }", "NeXTSTEP"),
            ("{ a = \"\\Ud83d\"; }", "unpaired"),
            ("/* open", "unterminated comment"),
            ("{ a = + ; }", "expected a string"),
        ] {
            let error = openstep_to_json(source).unwrap_err().to_string();
            assert!(error.contains(message), "{source:?}: {error}");
        }
    }

    #[test]
    fn bounds_nesting_depth() {
        let deep = "(".repeat(MAX_PLIST_DEPTH + 1) + &")".repeat(MAX_PLIST_DEPTH + 1);
        assert!(openstep_to_json(&deep)
            .unwrap_err()
            .to_string()
            .contains("levels deep"));
    }
}
