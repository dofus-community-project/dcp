//! Schema-less protobuf reading: just enough to find a message's type name and body.

/// Prefix of the type address carried by every game message.
pub const TYPE_PREFIX: &[u8] = b"type.ankama.com/";

/// One protobuf field read without a schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed(&'a [u8]),
}

/// Reads a varint at `at`; returns the value and the position after it.
pub fn varint(data: &[u8], mut at: usize) -> Option<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0u32;
    while at < data.len() {
        let byte = data[at];
        value |= u64::from(byte & 0x7f) << shift;
        at += 1;
        if byte & 0x80 == 0 {
            return Some((value, at));
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
    None
}

/// Fields of a message as (number, value), or `None` when the bytes are not protobuf.
pub fn fields(data: &[u8]) -> Option<Vec<(u64, Value<'_>)>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (key, next) = varint(data, at)?;
        let (number, kind) = (key >> 3, key & 7);
        if number == 0 {
            return None;
        }
        at = next;
        match kind {
            0 => {
                let (value, next) = varint(data, at)?;
                out.push((number, Value::Varint(value)));
                at = next;
            }
            2 => {
                let (size, start) = varint(data, at)?;
                let end = start.checked_add(usize::try_from(size).ok()?)?;
                out.push((number, Value::Bytes(data.get(start..end)?)));
                at = end;
            }
            1 | 5 => {
                let width = if kind == 1 { 8 } else { 4 };
                out.push((number, Value::Fixed(data.get(at..at + width)?)));
                at += width;
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Finds the typed payload nested in a frame's envelope: (type name, body).
pub fn typed_payload(frame: &[u8]) -> Option<(String, &[u8])> {
    find_typed(frame, 0)
}

fn find_typed(data: &[u8], depth: u8) -> Option<(String, &[u8])> {
    let parsed = fields(data)?;
    let address = parsed.iter().find_map(|(number, value)| match value {
        Value::Bytes(bytes) if *number == 1 && bytes.starts_with(TYPE_PREFIX) => Some(*bytes),
        _ => None,
    });
    if let Some(address) = address {
        let body = parsed
            .iter()
            .find_map(|(number, value)| match value {
                Value::Bytes(bytes) if *number == 2 => Some(*bytes),
                _ => None,
            })
            .unwrap_or(&[]);
        let name = String::from_utf8_lossy(&address[TYPE_PREFIX.len()..]).into_owned();
        return Some((name, body));
    }
    if depth < 3 {
        for (_, value) in &parsed {
            if let Value::Bytes(bytes) = value {
                if !bytes.is_empty() {
                    if let Some(found) = find_typed(bytes, depth + 1) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length_delimited(number: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![number << 3 | 2, body.len() as u8];
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn reads_multi_byte_varints() {
        assert_eq!(varint(&[0x96, 0x01], 0), Some((150, 2)));
        assert_eq!(varint(&[0x96], 0), None);
    }

    #[test]
    fn finds_the_typed_payload_inside_the_envelope() {
        let mut any = length_delimited(1, b"type.ankama.com/abc");
        any.extend(length_delimited(2, &[8, 42]));
        let envelope = length_delimited(3, &length_delimited(1, &any));
        let (name, body) = typed_payload(&envelope).expect("typed payload");
        assert_eq!(name, "abc");
        assert_eq!(body, &[8, 42]);
    }

    #[test]
    fn rejects_bytes_that_are_not_protobuf() {
        assert_eq!(fields(&[0x00, 0x01]), None);
        assert_eq!(fields(&[0x0a, 0x05, 0x01]), None);
    }
}
