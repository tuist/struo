use crate::normalize_manifest_target;

pub(super) fn valid_id(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Git ref components use a case-sensitive .lock suffix rule"
)]
pub(super) fn valid_ref(reference: &str) -> bool {
    reference.starts_with("refs/")
        && !reference.contains("..")
        && !reference.contains("@{")
        && !reference.ends_with('.')
        && !reference.chars().any(|ch| {
            ch.is_control() || ch == ' ' || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
        && reference
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// Whether `pattern` is a valid ref or ref pattern: a fully qualified ref in
/// which a segment may contain single `*`s matching within it, or be exactly
/// `**`, matching any number of segments, but not twice in a row.
pub(super) fn valid_ref_pattern(pattern: &str) -> bool {
    let parts = pattern.split('/').collect::<Vec<_>>();
    let doubled = parts.windows(2).any(|pair| pair == ["**", "**"])
        || parts
            .iter()
            .any(|part| *part != "**" && part.contains("**"));
    let literal = parts
        .iter()
        .map(|part| if *part == "**" { "x" } else { part })
        .collect::<Vec<_>>()
        .join("/")
        .replace('*', "x");
    !doubled && valid_ref(&literal)
}

/// Whether the valid ref `reference` matches `pattern`. `*` matches within
/// one path segment and a `**` segment matches zero or more segments.
#[must_use]
pub fn ref_matches(pattern: &str, reference: &str) -> bool {
    fn segments(pattern: &[&str], reference: &[&str]) -> bool {
        match pattern.split_first() {
            None => reference.is_empty(),
            Some((&"**", rest)) => {
                (0..=reference.len()).any(|skip| segments(rest, &reference[skip..]))
            }
            Some((part, rest)) => reference.split_first().is_some_and(|(head, tail)| {
                segment(part.as_bytes(), head.as_bytes()) && segments(rest, tail)
            }),
        }
    }
    fn segment(pattern: &[u8], text: &[u8]) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some((b'*', rest)) => (0..=text.len()).any(|skip| segment(rest, &text[skip..])),
            Some((byte, rest)) => text.first() == Some(byte) && segment(rest, &text[1..]),
        }
    }
    let pattern = pattern.split('/').collect::<Vec<_>>();
    valid_ref(reference) && segments(&pattern, &reference.split('/').collect::<Vec<_>>())
}

pub(super) fn canonical_target(target: &str) -> Result<String, String> {
    let normalized = normalize_manifest_target("", target).map_err(|error| error.to_string())?;
    if normalized != target {
        return Err(format!(
            "use the canonical workspace-relative target id `{normalized}`"
        ));
    }
    if target
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '*' | '?' | '[' | ']'))
    {
        return Err("target ids must be exact, not query expressions or patterns".to_string());
    }
    Ok(normalized)
}
