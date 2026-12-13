use std::borrow::Cow;

use anyhow::{anyhow, ensure, Result};

/// Streaming visitor for canonical JSON bytes produced by [`super::DeferredArgs`].
///
/// Parses JSON tokens directly without going through `serde_json`'s
/// `arbitrary_precision` `visit_map` sentinel, so both numbers and literal
/// `"$serde_json::private::Number"` object keys round-trip faithfully.
pub trait CanonicalJsonVisitor<'a>: Sized {
    type Output;

    fn visit_null(&mut self) -> Result<Self::Output>;
    fn visit_bool(&mut self, value: bool) -> Result<Self::Output>;
    fn visit_number(&mut self, raw: &'a str) -> Result<Self::Output>;
    fn visit_str(&mut self, value: Cow<'a, str>) -> Result<Self::Output>;
    fn visit_array(&mut self, items: Vec<Self::Output>) -> Result<Self::Output>;
    fn visit_object(&mut self, entries: Vec<(Cow<'a, str>, Self::Output)>) -> Result<Self::Output>;
}

pub fn parse_canonical_json<'a, V: CanonicalJsonVisitor<'a>>(
    bytes: &'a [u8],
    visitor: &mut V,
) -> Result<V::Output> {
    let mut parser = Parser { bytes, pos: 0 };
    let value = parser.parse_value(visitor, 0)?;
    parser.skip_ws();
    ensure!(
        parser.pos == parser.bytes.len(),
        "trailing bytes in canonical JSON"
    );
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value<V: CanonicalJsonVisitor<'a>>(
        &mut self,
        visitor: &mut V,
        depth: usize,
    ) -> Result<V::Output> {
        self.skip_ws();
        let byte = self
            .peek()
            .ok_or_else(|| anyhow!("unexpected end of JSON"))?;
        match byte {
            b'n' => {
                self.consume_literal(b"null")?;
                visitor.visit_null()
            }
            b't' => {
                self.consume_literal(b"true")?;
                visitor.visit_bool(true)
            }
            b'f' => {
                self.consume_literal(b"false")?;
                visitor.visit_bool(false)
            }
            b'"' => {
                let text = self.parse_string()?;
                visitor.visit_str(text)
            }
            b'[' => {
                ensure!(
                    depth < super::MAX_ARGS_DEPTH,
                    "canonical JSON exceeds maximum nesting depth of {}",
                    super::MAX_ARGS_DEPTH
                );
                self.pos += 1;
                self.skip_ws();
                let mut items = Vec::new();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return visitor.visit_array(items);
                }
                loop {
                    items.push(self.parse_value(visitor, depth + 1)?);
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return visitor.visit_array(items);
                        }
                        _ => anyhow::bail!("expected `,` or `]` in JSON array"),
                    }
                }
            }
            b'{' => {
                ensure!(
                    depth < super::MAX_ARGS_DEPTH,
                    "canonical JSON exceeds maximum nesting depth of {}",
                    super::MAX_ARGS_DEPTH
                );
                self.pos += 1;
                self.skip_ws();
                let mut entries = Vec::new();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return visitor.visit_object(entries);
                }
                loop {
                    self.skip_ws();
                    ensure!(
                        self.peek() == Some(b'"'),
                        "expected string key in JSON object"
                    );
                    let key = self.parse_string()?;
                    self.skip_ws();
                    ensure!(self.peek() == Some(b':'), "expected `:` in JSON object");
                    self.pos += 1;
                    let value = self.parse_value(visitor, depth + 1)?;
                    entries.push((key, value));
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return visitor.visit_object(entries);
                        }
                        _ => anyhow::bail!("expected `,` or `}}` in JSON object"),
                    }
                }
            }
            b'-' | b'0'..=b'9' => {
                let raw = self.parse_number()?;
                visitor.visit_number(raw)
            }
            _ => anyhow::bail!("unexpected JSON token byte 0x{byte:02x}"),
        }
    }

    fn consume_literal(&mut self, literal: &[u8]) -> Result<()> {
        let end = self
            .pos
            .checked_add(literal.len())
            .ok_or_else(|| anyhow!("JSON literal overflow"))?;
        ensure!(
            self.bytes.get(self.pos..end) == Some(literal),
            "invalid JSON literal"
        );
        self.pos = end;
        Ok(())
    }

    fn parse_string(&mut self) -> Result<Cow<'a, str>> {
        let open = self.pos;
        self.pos += 1;
        let start = self.pos;
        let mut has_escape = false;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'"' => {
                    let end = self.pos;
                    self.pos += 1;
                    if !has_escape {
                        return Ok(Cow::Borrowed(std::str::from_utf8(&self.bytes[start..end])?));
                    }
                    let decoded: String = serde_json::from_slice(&self.bytes[open..self.pos])?;
                    return Ok(Cow::Owned(decoded));
                }
                b'\\' => {
                    has_escape = true;
                    self.pos += 1;
                    ensure!(self.pos < self.bytes.len(), "unterminated string escape");
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        anyhow::bail!("unterminated JSON string")
    }

    fn parse_number(&mut self) -> Result<&'a str> {
        let start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])?;
        ensure!(!raw.is_empty(), "empty JSON number");
        Ok(raw)
    }
}
