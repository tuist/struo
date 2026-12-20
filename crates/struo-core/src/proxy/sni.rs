//! Reads the server name from a TLS `ClientHello`, so a tunnel opened to an
//! allowed host can't carry TLS to a different one through a shared front.

/// The largest TLS record a `ClientHello` may arrive in.
pub(super) const MAX_RECORD: usize = 5 + 16 * 1024;

/// The total length of the TLS record that starts `bytes`, once its header
/// has arrived.
pub(super) fn record_len(bytes: &[u8]) -> Result<Option<usize>, String> {
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes[0] != 0x16 {
        return Err("the tunnel did not start with a TLS handshake".into());
    }
    if bytes.len() < 5 {
        return Ok(None);
    }
    let len = 5 + usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
    if len > MAX_RECORD {
        return Err("the TLS record is too large".into());
    }
    Ok(Some(len))
}

/// The lowercase server name in the `ClientHello` that fills `record`, or
/// `None` when it names none.
pub(super) fn server_name(record: &[u8]) -> Result<Option<String>, String> {
    let malformed = || "the TLS ClientHello is malformed or split across records".to_string();
    let mut reader = Reader(record.get(5..).ok_or_else(malformed)?);
    if reader.u8().ok_or_else(malformed)? != 0x01 {
        return Err("the first TLS handshake message is not a ClientHello".into());
    }
    let len = reader.u24().ok_or_else(malformed)?;
    let mut hello = Reader(reader.take(len).ok_or_else(malformed)?);
    hello.take(2 + 32).ok_or_else(malformed)?;
    let session = usize::from(hello.u8().ok_or_else(malformed)?);
    hello.take(session).ok_or_else(malformed)?;
    let suites = usize::from(hello.u16().ok_or_else(malformed)?);
    hello.take(suites).ok_or_else(malformed)?;
    let compression = usize::from(hello.u8().ok_or_else(malformed)?);
    hello.take(compression).ok_or_else(malformed)?;
    if hello.0.is_empty() {
        return Ok(None);
    }
    let extensions_len = usize::from(hello.u16().ok_or_else(malformed)?);
    let mut extensions = Reader(hello.take(extensions_len).ok_or_else(malformed)?);
    let mut seen = Vec::new();
    let mut server_name = None;
    while !extensions.0.is_empty() {
        let kind = extensions.u16().ok_or_else(malformed)?;
        let len = usize::from(extensions.u16().ok_or_else(malformed)?);
        let data = extensions.take(len).ok_or_else(malformed)?;
        if seen.contains(&kind) {
            return Err(format!("the TLS ClientHello repeats extension {kind:#06x}"));
        }
        seen.push(kind);
        if ENCRYPTED_CLIENT_HELLO.contains(&kind) {
            return Err(
                "the TLS ClientHello offers Encrypted Client Hello, which hides the server it names; turn ECH off for tunnelled tools".into(),
            );
        }
        if kind != 0 {
            continue;
        }
        let mut list = Reader(data);
        let list_len = usize::from(list.u16().ok_or_else(malformed)?);
        let mut names = Reader(list.take(list_len).ok_or_else(malformed)?);
        let name_type = names.u8().ok_or_else(malformed)?;
        let name_len = usize::from(names.u16().ok_or_else(malformed)?);
        let name = names.take(name_len).ok_or_else(malformed)?;
        if name_type != 0 || !names.0.is_empty() || !list.0.is_empty() {
            return Err("the TLS ClientHello must name exactly one host".into());
        }
        let name = std::str::from_utf8(name).map_err(|_| malformed())?;
        server_name = Some(name.to_ascii_lowercase());
    }
    Ok(server_name)
}

/// The Encrypted Client Hello extension, and the draft code point some
/// clients still send. With ECH, the outer server name can name an allowed
/// front while the encrypted inner one names any site behind it.
const ENCRYPTED_CLIENT_HELLO: [u16; 2] = [0xfe0d, 0xffce];

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        if self.0.len() < len {
            return None;
        }
        let (head, rest) = self.0.split_at(len);
        self.0 = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u24(&mut self) -> Option<usize> {
        self.take(3).map(|bytes| {
            usize::from(bytes[0]) << 16 | usize::from(bytes[1]) << 8 | usize::from(bytes[2])
        })
    }
}
