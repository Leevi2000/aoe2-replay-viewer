//! Schema-less protobuf wire-format decoder.
//!
//! Both `AoE2DE_s.exe` and CaptureAge's `cade.node` link protobuf-lite, so
//! neither ships `FileDescriptorProto` data and the gRPC server registers no
//! reflection service. We know every `cade_api.rpc.*` message name and the
//! names of its string fields (recovered from UTF-8 verification literals in
//! the binary — see `re/cade_api_symbols.txt`), but not field numbers or types.
//!
//! The wire format itself carries field numbers and wire types, so decoding
//! observed messages without a schema recovers most of the structure. What it
//! cannot recover is intent: a length-delimited field is a nested message, a
//! string, `bytes`, or a packed repeated scalar, and the wire does not say
//! which. So this decoder deliberately does **not** guess and discard — it
//! keeps every interpretation that parses and lets the caller decide, which is
//! what makes it useful for reconstructing a `.proto` by hand.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Protobuf's maximum legal field number.
pub const MAX_FIELD_NUMBER: u32 = 536_870_911;

/// How deep to recurse when speculatively parsing nested messages.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Ran off the end of the buffer mid-value.
    Truncated,
    /// A varint ran past 10 bytes.
    VarintOverflow,
    /// Wire type 6 or 7, which do not exist.
    InvalidWireType(u8),
    /// Field number 0 is not legal.
    ZeroFieldNumber,
    /// A length prefix exceeded the remaining buffer.
    LengthOutOfRange { len: u64, remaining: usize },
    /// Group end tag with no matching start, or mismatched field number.
    UnbalancedGroup,
    /// Recursion limit hit while speculatively parsing.
    TooDeep,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => write!(f, "truncated input"),
            Self::VarintOverflow => write!(f, "varint longer than 10 bytes"),
            Self::InvalidWireType(w) => write!(f, "invalid wire type {w}"),
            Self::ZeroFieldNumber => write!(f, "field number 0 is not legal"),
            Self::LengthOutOfRange { len, remaining } => {
                write!(f, "length prefix {len} exceeds {remaining} remaining bytes")
            }
            Self::UnbalancedGroup => write!(f, "unbalanced group tags"),
            Self::TooDeep => write!(f, "nesting deeper than {MAX_DEPTH}"),
        }
    }
}

impl std::error::Error for Error {}

/// A decoded length-delimited payload, with every interpretation that parsed.
///
/// Keeping all of them is the point: `as_message` and `as_text` are frequently
/// both `Some` for short byte strings, and only a human with the recovered
/// field-name list can say which is right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LenDelim {
    pub raw: Vec<u8>,
    /// Set when the payload parses cleanly and completely as a message.
    pub as_message: Option<Message>,
    /// Set when the payload is valid UTF-8 with no control characters.
    pub as_text: Option<String>,
    /// Set when the length is a clean multiple of 4 or 8, or the payload
    /// parses as a sequence of varints — i.e. a plausible packed repeated field.
    pub as_packed: Option<Packed>,
}

impl LenDelim {
    /// True when the message and text readings *both* parsed, so the caller
    /// must choose between them.
    ///
    /// `as_packed` deliberately does not count. A byte string of the right
    /// length almost always parses as packed varints or fixed32s, so including
    /// it would flag nearly every field and make the signal worthless.
    pub fn is_ambiguous(&self) -> bool {
        self.as_message.is_some() && self.as_text.is_some()
    }

    /// The interpretation to show by default.
    ///
    /// Text wins over a nested-message reading when the bytes are fully
    /// printable, because arbitrary ASCII very often happens to parse as a
    /// message by chance, whereas real submessages rarely consist entirely of
    /// printable bytes. Packed is never preferred — it is the weakest signal.
    pub fn preferred(&self) -> Interpretation<'_> {
        match (&self.as_text, &self.as_message) {
            (Some(t), _) => Interpretation::Text(t),
            (None, Some(m)) => Interpretation::Message(m),
            (None, None) => Interpretation::Bytes(&self.raw),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Interpretation<'a> {
    Text(&'a str),
    Message(&'a Message),
    Bytes(&'a [u8]),
}

/// A plausible packed repeated scalar reading of a length-delimited payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    pub as_varints: Option<Vec<u64>>,
    pub as_fixed32: Option<Vec<u32>>,
    pub as_fixed64: Option<Vec<u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Wire type 0. Kept raw: the schema decides whether this is an
    /// int32/int64/uint*/bool/enum, or a zigzag-encoded sint*.
    Varint(u64),
    /// Wire type 5 — `fixed32`, `sfixed32` or `float`.
    Fixed32(u32),
    /// Wire type 1 — `fixed64`, `sfixed64` or `double`.
    Fixed64(u64),
    /// Wire type 2.
    LenDelim(LenDelim),
    /// Wire types 3/4. Deprecated, but the engine's protobuf is old enough
    /// that it costs nothing to handle.
    Group(Message),
}

impl Value {
    pub fn wire_type(&self) -> u8 {
        match self {
            Self::Varint(_) => 0,
            Self::Fixed64(_) => 1,
            Self::LenDelim(_) => 2,
            Self::Group(_) => 3,
            Self::Fixed32(_) => 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub number: u32,
    pub value: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub fields: Vec<Field>,
}

impl Message {
    /// Decode a complete message, requiring every byte to be consumed.
    pub fn parse(buf: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(buf);
        let msg = r.read_message(0, None)?;
        if !r.is_empty() {
            return Err(Error::Truncated);
        }
        Ok(msg)
    }

    /// Fields with the given number. Repeated fields appear more than once.
    pub fn get(&self, number: u32) -> impl Iterator<Item = &Value> {
        self.fields
            .iter()
            .filter(move |f| f.number == number)
            .map(|f| &f.value)
    }

    /// Render as an indented tree for eyeballing during reverse-engineering.
    pub fn render(&self) -> String {
        let mut out = String::new();
        self.render_into(&mut out, 0);
        out
    }

    fn render_into(&self, out: &mut String, indent: usize) {
        let pad = "  ".repeat(indent);
        for f in &self.fields {
            match &f.value {
                Value::Varint(v) => {
                    let zz = decode_zigzag64(*v);
                    let _ = writeln!(out, "{pad}{}: varint {v}  (zigzag {zz})", f.number);
                }
                Value::Fixed32(v) => {
                    let _ = writeln!(
                        out,
                        "{pad}{}: fixed32 {v}  (f32 {})",
                        f.number,
                        f32::from_bits(*v)
                    );
                }
                Value::Fixed64(v) => {
                    let _ = writeln!(
                        out,
                        "{pad}{}: fixed64 {v}  (f64 {})",
                        f.number,
                        f64::from_bits(*v)
                    );
                }
                Value::Group(m) => {
                    let _ = writeln!(out, "{pad}{}: group {{", f.number);
                    m.render_into(out, indent + 1);
                    let _ = writeln!(out, "{pad}}}");
                }
                Value::LenDelim(ld) => {
                    let amb = if ld.is_ambiguous() { "  [ambiguous]" } else { "" };
                    match ld.preferred() {
                        Interpretation::Text(t) => {
                            let _ = writeln!(
                                out,
                                "{pad}{}: string {:?}{amb}",
                                f.number, t
                            );
                            if let Some(m) = &ld.as_message {
                                let _ = writeln!(out, "{pad}  ^ also parses as message {{");
                                m.render_into(out, indent + 2);
                                let _ = writeln!(out, "{pad}  }}");
                            }
                        }
                        Interpretation::Message(m) => {
                            let _ = writeln!(
                                out,
                                "{pad}{}: message ({} bytes) {{{amb}",
                                f.number,
                                ld.raw.len()
                            );
                            m.render_into(out, indent + 1);
                            let _ = writeln!(out, "{pad}}}");
                        }
                        Interpretation::Bytes(b) => {
                            let _ = writeln!(
                                out,
                                "{pad}{}: bytes ({}) {}",
                                f.number,
                                b.len(),
                                hex_preview(b, 32)
                            );
                        }
                    }
                }
            }
        }
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        let b = *self.buf.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn varint(&mut self) -> Result<u64, Error> {
        let mut out = 0u64;
        for i in 0..10 {
            let b = self.byte()?;
            // The 10th byte may only contribute the single remaining bit.
            if i == 9 && b & 0x7f > 1 {
                return Err(Error::VarintOverflow);
            }
            out |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(Error::VarintOverflow)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    /// Read fields until the buffer ends, or until the end tag of
    /// `group_field` when parsing a group body.
    fn read_message(&mut self, depth: usize, group_field: Option<u32>) -> Result<Message, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        let mut fields = Vec::new();
        loop {
            if self.is_empty() {
                // A group body must be closed by an end tag, not by EOF.
                return if group_field.is_some() {
                    Err(Error::UnbalancedGroup)
                } else {
                    Ok(Message { fields })
                };
            }
            let tag = self.varint()?;
            let number = u32::try_from(tag >> 3).map_err(|_| Error::ZeroFieldNumber)?;
            let wire = (tag & 7) as u8;
            if number == 0 || number > MAX_FIELD_NUMBER {
                return Err(Error::ZeroFieldNumber);
            }

            match wire {
                0 => fields.push(Field { number, value: Value::Varint(self.varint()?) }),
                1 => {
                    let b = self.take(8)?;
                    let v = u64::from_le_bytes(b.try_into().expect("8 bytes"));
                    fields.push(Field { number, value: Value::Fixed64(v) });
                }
                5 => {
                    let b = self.take(4)?;
                    let v = u32::from_le_bytes(b.try_into().expect("4 bytes"));
                    fields.push(Field { number, value: Value::Fixed32(v) });
                }
                2 => {
                    let len = self.varint()?;
                    let n = usize::try_from(len).map_err(|_| Error::LengthOutOfRange {
                        len,
                        remaining: self.remaining(),
                    })?;
                    if n > self.remaining() {
                        return Err(Error::LengthOutOfRange { len, remaining: self.remaining() });
                    }
                    let payload = self.take(n)?;
                    fields.push(Field {
                        number,
                        value: Value::LenDelim(interpret_len_delim(payload, depth)),
                    });
                }
                3 => {
                    let body = self.read_message(depth + 1, Some(number))?;
                    fields.push(Field { number, value: Value::Group(body) });
                }
                4 => {
                    return if group_field == Some(number) {
                        Ok(Message { fields })
                    } else {
                        Err(Error::UnbalancedGroup)
                    };
                }
                w => return Err(Error::InvalidWireType(w)),
            }
        }
    }
}

/// Work out every way a wire-type-2 payload could legitimately be read.
fn interpret_len_delim(payload: &[u8], depth: usize) -> LenDelim {
    let as_message = if payload.is_empty() || depth >= MAX_DEPTH {
        // An empty payload is a valid empty message, but reporting that for
        // every empty string would be noise.
        None
    } else {
        let mut r = Reader::new(payload);
        match r.read_message(depth + 1, None) {
            Ok(m) if r.is_empty() && !m.fields.is_empty() => Some(m),
            _ => None,
        }
    };

    let as_text = std::str::from_utf8(payload).ok().and_then(|s| {
        let printable = !s.is_empty()
            && s.chars().all(|c| !c.is_control() || c == '\n' || c == '\t' || c == '\r');
        printable.then(|| s.to_owned())
    });

    let as_packed = plausible_packed(payload);

    LenDelim { raw: payload.to_vec(), as_message, as_text, as_packed }
}

/// A packed repeated field is only a *guess*; we report the readings that are
/// structurally possible and leave weighting to the caller.
fn plausible_packed(payload: &[u8]) -> Option<Packed> {
    if payload.is_empty() {
        return None;
    }

    let as_varints = {
        let mut r = Reader::new(payload);
        let mut vals = Vec::new();
        loop {
            if r.is_empty() {
                break Some(vals);
            }
            match r.varint() {
                Ok(v) => vals.push(v),
                Err(_) => break None,
            }
        }
    };

    let (words32, rest32) = payload.as_chunks::<4>();
    let as_fixed32 =
        rest32.is_empty().then(|| words32.iter().copied().map(u32::from_le_bytes).collect());

    let (words64, rest64) = payload.as_chunks::<8>();
    let as_fixed64 =
        rest64.is_empty().then(|| words64.iter().copied().map(u64::from_le_bytes).collect());

    let packed = Packed { as_varints, as_fixed32, as_fixed64 };
    let any = packed.as_varints.is_some() || packed.as_fixed32.is_some() || packed.as_fixed64.is_some();
    any.then_some(packed)
}

pub fn decode_zigzag64(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

fn hex_preview(b: &[u8], max: usize) -> String {
    let mut s = String::new();
    for byte in b.iter().take(max) {
        let _ = write!(s, "{byte:02x}");
    }
    if b.len() > max {
        s.push('…');
    }
    s
}

// ---------------------------------------------------------------------------
// Schema inference
// ---------------------------------------------------------------------------

/// Accumulates observations across many messages into a draft `.proto`.
///
/// One sample tells you a field exists; many samples tell you whether it is
/// repeated, whether a length-delimited field is really a string, and which
/// fields are optional. Feed it every frame you capture.
#[derive(Debug, Default)]
pub struct SchemaInference {
    /// Keyed by a path like `""`, `"3"`, `"3.1"` — the chain of field numbers
    /// from the root, which stands in for a type name until we can label it.
    paths: BTreeMap<String, BTreeMap<u32, FieldObservation>>,
    samples: usize,
}

#[derive(Debug, Default)]
struct FieldObservation {
    wire_types: BTreeSet<u8>,
    /// Highest count of this field number seen within a single message.
    max_occurrences: usize,
    /// Messages in which this field appeared at all.
    present_in: usize,
    text_readings: usize,
    message_readings: usize,
    len_delim_total: usize,
}

impl SchemaInference {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, msg: &Message) {
        self.samples += 1;
        self.walk(msg, String::new());
    }

    fn walk(&mut self, msg: &Message, path: String) {
        let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
        for f in &msg.fields {
            *counts.entry(f.number).or_default() += 1;
        }

        for f in &msg.fields {
            let entry = self
                .paths
                .entry(path.clone())
                .or_default()
                .entry(f.number)
                .or_default();
            entry.wire_types.insert(f.value.wire_type());
            entry.max_occurrences = entry.max_occurrences.max(counts[&f.number]);

            if let Value::LenDelim(ld) = &f.value {
                entry.len_delim_total += 1;
                if ld.as_text.is_some() {
                    entry.text_readings += 1;
                }
                if ld.as_message.is_some() {
                    entry.message_readings += 1;
                }
            }
        }
        // `present_in` counts messages, not occurrences, so bump it once per
        // distinct field number after the per-occurrence loop above.
        for number in counts.keys() {
            if let Some(entry) = self.paths.get_mut(&path).and_then(|m| m.get_mut(number)) {
                entry.present_in += 1;
            }
        }

        for f in &msg.fields {
            let child = if path.is_empty() {
                f.number.to_string()
            } else {
                format!("{path}.{}", f.number)
            };
            match &f.value {
                Value::Group(m) => self.walk(m, child),
                Value::LenDelim(ld) => {
                    if let Some(m) = &ld.as_message {
                        self.walk(m, child);
                    }
                }
                _ => {}
            }
        }
    }

    /// Emit a draft `.proto`, one message per observed path.
    ///
    /// The output is a starting point for hand-editing, not a finished schema:
    /// field names are placeholders to be filled in from
    /// `re/cade_api_symbols.txt`, and `repeated` is inferred from having seen a
    /// field twice in one message, so a repeated field observed only once will
    /// be reported as singular.
    pub fn to_proto_draft(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "// Draft reconstructed from {} sample(s).", self.samples);
        let _ = writeln!(out, "// Field names are placeholders — fill in from re/cade_api_symbols.txt.");
        let _ = writeln!(out, "syntax = \"proto3\";\n\npackage cade_api.rpc;\n");

        for (path, fields) in &self.paths {
            let type_name = if path.is_empty() {
                "Root".to_owned()
            } else {
                format!("M_{}", path.replace('.', "_"))
            };
            let _ = writeln!(out, "message {type_name} {{");
            if !path.is_empty() {
                let _ = writeln!(out, "  // reached via field path {path}");
            }
            for (number, obs) in fields {
                let repeated = if obs.max_occurrences > 1 { "repeated " } else { "" };
                let ty = obs.infer_type(path, *number);
                let optional = if obs.present_in < self.samples {
                    format!("  // present in {}/{} samples", obs.present_in, self.samples)
                } else {
                    String::new()
                };
                let _ = writeln!(out, "  {repeated}{ty} field_{number} = {number};{optional}");
            }
            let _ = writeln!(out, "}}\n");
        }
        out
    }
}

impl FieldObservation {
    fn infer_type(&self, path: &str, number: u32) -> String {
        if self.wire_types.len() > 1 {
            // Genuinely shouldn't happen for a single field; flag it loudly
            // rather than silently picking one.
            return format!("bytes /* CONFLICT: wire types {:?} */", self.wire_types);
        }
        match self.wire_types.iter().next().copied().unwrap_or(2) {
            0 => "uint64 /* or int64/int32/bool/enum/sint* */".to_owned(),
            1 => "fixed64 /* or double/sfixed64 */".to_owned(),
            5 => "fixed32 /* or float/sfixed32 */".to_owned(),
            3 => "group".to_owned(),
            _ => {
                let child = if path.is_empty() {
                    number.to_string()
                } else {
                    format!("{path}.{number}")
                };
                // Prefer string only when *every* observation read as text;
                // one non-text sample rules it out.
                if self.len_delim_total > 0 && self.text_readings == self.len_delim_total {
                    "string".to_owned()
                } else if self.message_readings > 0 {
                    format!("M_{}", child.replace('.', "_"))
                } else {
                    "bytes".to_owned()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a wire-format message from (field number, wire type, payload).
    fn varint(mut v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return out;
            }
            out.push(b | 0x80);
        }
    }

    fn tag(number: u32, wire: u8) -> Vec<u8> {
        varint((u64::from(number) << 3) | u64::from(wire))
    }

    fn len_field(number: u32, payload: &[u8]) -> Vec<u8> {
        let mut v = tag(number, 2);
        v.extend(varint(payload.len() as u64));
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn decodes_scalars() {
        let mut buf = tag(1, 0);
        buf.extend(varint(150));
        buf.extend(tag(2, 5));
        buf.extend(1.5f32.to_bits().to_le_bytes());
        buf.extend(tag(3, 1));
        buf.extend(2.5f64.to_bits().to_le_bytes());

        let m = Message::parse(&buf).expect("parses");
        assert_eq!(m.fields.len(), 3);
        assert_eq!(m.fields[0].value, Value::Varint(150));
        assert_eq!(m.fields[1].value, Value::Fixed32(1.5f32.to_bits()));
        assert_eq!(m.fields[2].value, Value::Fixed64(2.5f64.to_bits()));
    }

    #[test]
    fn reads_printable_payload_as_text_preferentially() {
        // This mirrors LoadGameRequest.LoadReplay.filePath, a known string field.
        let buf = len_field(1, b"C:\\\\replay.aoe2record");
        let m = Message::parse(&buf).expect("parses");
        let Value::LenDelim(ld) = &m.fields[0].value else {
            panic!("expected length-delimited");
        };
        assert_eq!(ld.as_text.as_deref(), Some("C:\\\\replay.aoe2record"));
        assert!(matches!(ld.preferred(), Interpretation::Text(_)));
    }

    #[test]
    fn recognises_nested_message() {
        let inner = {
            let mut b = tag(1, 0);
            b.extend(varint(7));
            b.extend(tag(2, 0));
            b.extend(varint(9));
            b
        };
        let buf = len_field(3, &inner);
        let m = Message::parse(&buf).expect("parses");
        let Value::LenDelim(ld) = &m.fields[0].value else {
            panic!("expected length-delimited");
        };
        let nested = ld.as_message.as_ref().expect("nested parses");
        assert_eq!(nested.fields.len(), 2);
        assert_eq!(nested.fields[0].value, Value::Varint(7));
        // Non-printable bytes, so text must not be offered.
        assert!(ld.as_text.is_none());
        assert!(matches!(ld.preferred(), Interpretation::Message(_)));
    }

    #[test]
    fn packed_readings_do_not_make_a_field_ambiguous() {
        // A nested message whose bytes are not printable: exactly one real
        // interpretation, even though the payload also reads as packed varints.
        let inner = {
            let mut b = tag(1, 0);
            b.extend(varint(300));
            b
        };
        let m = Message::parse(&len_field(1, &inner)).expect("parses");
        let Value::LenDelim(ld) = &m.fields[0].value else {
            panic!("expected length-delimited");
        };
        assert!(ld.as_packed.is_some(), "packed reading should still be offered");
        assert!(!ld.is_ambiguous(), "packed alone must not flag ambiguity");
    }

    #[test]
    fn message_and_text_both_parsing_is_ambiguous() {
        // Fully printable bytes that are also valid wire format: 0x32 = '2' is
        // the tag for field 6 / wire type 2, and 0x20 = ' ' is a length of 32,
        // followed by 32 printable bytes. This is the case the flag exists for.
        let mut payload = b"2 ".to_vec();
        payload.extend(std::iter::repeat_n(b'A', 32));
        let m = Message::parse(&len_field(1, &payload)).expect("parses");
        let Value::LenDelim(ld) = &m.fields[0].value else {
            panic!("expected length-delimited");
        };
        assert!(ld.as_text.is_some() && ld.as_message.is_some());
        assert!(ld.is_ambiguous());
    }

    #[test]
    fn rejects_trailing_garbage() {
        let mut buf = tag(1, 0);
        buf.extend(varint(1));
        buf.push(0xff); // dangling continuation byte
        assert!(Message::parse(&buf).is_err());
    }

    #[test]
    fn rejects_length_past_end() {
        let mut buf = tag(1, 2);
        buf.extend(varint(99));
        buf.extend_from_slice(b"short");
        assert!(matches!(
            Message::parse(&buf),
            Err(Error::LengthOutOfRange { .. })
        ));
    }

    #[test]
    fn rejects_zero_field_number() {
        let mut buf = tag(0, 0);
        buf.extend(varint(1));
        assert_eq!(Message::parse(&buf), Err(Error::ZeroFieldNumber));
    }

    #[test]
    fn rejects_invalid_wire_type() {
        let buf = tag(1, 6);
        assert_eq!(Message::parse(&buf), Err(Error::InvalidWireType(6)));
    }

    #[test]
    fn handles_groups() {
        let mut buf = tag(1, 3);
        buf.extend(tag(2, 0));
        buf.extend(varint(42));
        buf.extend(tag(1, 4));
        let m = Message::parse(&buf).expect("parses");
        let Value::Group(g) = &m.fields[0].value else {
            panic!("expected group");
        };
        assert_eq!(g.fields[0].value, Value::Varint(42));
    }

    #[test]
    fn rejects_mismatched_group_end() {
        let mut buf = tag(1, 3);
        buf.extend(tag(9, 4)); // closes the wrong field
        assert_eq!(Message::parse(&buf), Err(Error::UnbalancedGroup));
    }

    #[test]
    fn varint_overflow_is_rejected() {
        let mut buf = tag(1, 0);
        buf.extend(std::iter::repeat_n(0xff_u8, 11));
        assert_eq!(Message::parse(&buf), Err(Error::VarintOverflow));
    }

    #[test]
    fn zigzag_matches_spec() {
        assert_eq!(decode_zigzag64(0), 0);
        assert_eq!(decode_zigzag64(1), -1);
        assert_eq!(decode_zigzag64(2), 1);
        assert_eq!(decode_zigzag64(4_294_967_294), 2_147_483_647);
    }

    #[test]
    fn infers_repeated_from_multiple_occurrences() {
        let mut buf = tag(1, 0);
        buf.extend(varint(1));
        buf.extend(tag(1, 0));
        buf.extend(varint(2));
        let m = Message::parse(&buf).expect("parses");

        let mut inf = SchemaInference::new();
        inf.observe(&m);
        let draft = inf.to_proto_draft();
        assert!(draft.contains("repeated"), "draft was:\n{draft}");
    }

    #[test]
    fn infers_string_only_when_all_samples_are_text() {
        let mut inf = SchemaInference::new();
        inf.observe(&Message::parse(&len_field(1, b"hello")).expect("parses"));
        inf.observe(&Message::parse(&len_field(1, b"world")).expect("parses"));
        assert!(inf.to_proto_draft().contains("string field_1 = 1;"));

        // One binary sample must demote it away from `string`.
        inf.observe(&Message::parse(&len_field(1, &[0x00, 0x01, 0xff])).expect("parses"));
        let draft = inf.to_proto_draft();
        assert!(!draft.contains("string field_1"), "draft was:\n{draft}");
    }

    #[test]
    fn tracks_optional_fields_across_samples() {
        let mut inf = SchemaInference::new();
        let mut with_both = tag(1, 0);
        with_both.extend(varint(1));
        with_both.extend(tag(2, 0));
        with_both.extend(varint(2));
        inf.observe(&Message::parse(&with_both).expect("parses"));

        let mut only_one = tag(1, 0);
        only_one.extend(varint(1));
        inf.observe(&Message::parse(&only_one).expect("parses"));

        let draft = inf.to_proto_draft();
        assert!(draft.contains("present in 1/2 samples"), "draft was:\n{draft}");
    }

    #[test]
    fn deep_nesting_terminates() {
        // Wrap a payload many times; must not blow the stack.
        let mut payload = {
            let mut b = tag(1, 0);
            b.extend(varint(1));
            b
        };
        for _ in 0..200 {
            payload = len_field(1, &payload);
        }
        // Either it parses to the depth limit or errors — it must not panic.
        let _ = Message::parse(&payload);
    }
}
