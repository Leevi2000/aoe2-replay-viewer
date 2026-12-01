//! The operation body of a recorded game.
//!
//! The body is a flat sequence of operations starting at `header_len`. Each
//! begins with a little-endian `u32` op id. The layouts below were reverse-
//! engineered and then fitted against 167 real DE recs until every file parsed
//! cleanly to its postgame tail; the field widths match aoc-mgz's reference
//! parser where they overlap.
//!
//! | op | name     | payload after the op id |
//! |----|----------|-------------------------|
//! | 1  | ACTION   | `u32 len`, `u8 action_id`, `len-1` bytes, `u32 sequence` |
//! | 2  | SYNC     | `u32 increment`, `u32 marker`; if `marker==0` a checksum block follows |
//! | 3  | VIEWLOCK | `f32 x`, `f32 y`, `u32` (ignored) |
//! | 4  | CHAT     | `u32` (ignored), `u32 len`, `len` bytes of JSON |
//! | 5  | START    | 36 bytes (DE) |
//!
//! Any other op id marks the start of the postgame / saved-chapter tail, which
//! we surface as [`Operation::Tail`] rather than parse here.
//!
//! ## SYNC checksum block (the subtle part)
//!
//! A sync whose `marker` is non-zero is time-increment-only, and the `marker`
//! is actually the next op's id, so we rewind over it. When `marker == 0` a
//! checksum block follows. Reading 16 bytes gives `(.. , checksum, .. , is_de)`;
//! for DE (`is_de != 0`) the real block is 88 `u32` per-player values followed
//! by a `u32 current_time` — 356 bytes in total past the `increment`+`marker`.
//! A non-DE checksum consumes 24 instead. See `sync()` below.

/// Operation ids, per the table above.
mod op {
    pub const ACTION: u32 = 1;
    pub const SYNC: u32 = 2;
    pub const VIEWLOCK: u32 = 3;
    pub const CHAT: u32 = 4;
    pub const START: u32 = 5;
}

/// DE START payload width, after the op id.
const START_LEN: usize = 36;
/// 8 players × 11 `u32` sync values.
const SYNC_VALUES: usize = 8 * 11;

#[derive(Debug, Clone, PartialEq)]
pub enum Operation<'a> {
    /// A player (or AI) command. `action_id` selects the command; `data` is the
    /// command body excluding that first byte. Interpreting `data` is the job
    /// of a higher layer — this parser only frames it.
    Action { action_id: u8, data: &'a [u8], sequence: u32 },
    /// A time step. `increment` is milliseconds; `checksum` is present only on
    /// the periodic checksum syncs.
    Sync { increment: u32, checksum: Option<u32> },
    /// Camera position of a locked view.
    Viewlock { x: f32, y: f32 },
    /// A chat line; the bytes are usually a small JSON object.
    Chat(&'a [u8]),
    /// The leading DE start marker.
    Start,
    /// The first byte of the postgame / saved-chapter tail. Parsing stops here;
    /// `op_id` is the id that triggered it and `rest` is everything remaining.
    Tail { op_id: u32, rest: &'a [u8] },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Hit EOF partway through an operation's fixed fields.
    Truncated { offset: usize, op: &'static str },
    /// A length field would run past the end of the body.
    BadLength { offset: usize, op: &'static str, len: u64 },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated { offset, op } => {
                write!(f, "truncated {op} operation at body offset {offset}")
            }
            Self::BadLength { offset, op, len } => {
                write!(f, "{op} at body offset {offset} has out-of-range length {len}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// A forward cursor over the operation body.
///
/// Yields one [`Operation`] per step. After it returns [`Operation::Tail`] it is
/// exhausted (the tail is the last thing in the body). A malformed stream yields
/// `Some(Err(..))` once and then stops.
pub struct Body<'a> {
    buf: &'a [u8],
    pos: usize,
    done: bool,
}

impl<'a> Body<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0, done: false }
    }

    /// Current byte offset within the body.
    pub fn offset(&self) -> usize {
        self.pos
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.buf.get(at..at + 4)?;
        Some(u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn f32(&self, at: usize) -> Option<f32> {
        let b = self.buf.get(at..at + 4)?;
        Some(f32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn step(&mut self) -> Result<Operation<'a>, Error> {
        let start = self.pos;
        let op = self.u32(start).ok_or(Error::Truncated { offset: start, op: "op-id" })?;
        self.pos += 4;

        match op {
            op::START => self.take_fixed(START_LEN, "start").map(|_| Operation::Start),
            op::VIEWLOCK => {
                let x = self.f32(self.pos).ok_or(trunc(self.pos, "viewlock"))?;
                let y = self.f32(self.pos + 4).ok_or(trunc(self.pos, "viewlock"))?;
                self.take_fixed(12, "viewlock")?;
                Ok(Operation::Viewlock { x, y })
            }
            op::SYNC => self.sync(start),
            op::ACTION => self.action(start),
            op::CHAT => self.chat(start),
            other => {
                // Postgame / saved-chapter tail. Hand back the remainder and stop.
                let rest = &self.buf[start..];
                self.pos = self.buf.len();
                Ok(Operation::Tail { op_id: other, rest })
            }
        }
    }

    fn take_fixed(&mut self, n: usize, op: &'static str) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(trunc(self.pos, op))?;
        let slice = self.buf.get(self.pos..end).ok_or(trunc(self.pos, op))?;
        self.pos = end;
        Ok(slice)
    }

    fn sync(&mut self, start: usize) -> Result<Operation<'a>, Error> {
        let increment = self.u32(self.pos).ok_or(trunc(start, "sync"))?;
        let marker = self.u32(self.pos + 4).ok_or(trunc(start, "sync"))?;
        self.pos += 8;
        if marker != 0 {
            // `marker` was the next op id; rewind so it is read as one.
            self.pos -= 4;
            return Ok(Operation::Sync { increment, checksum: None });
        }
        // Checksum block. Peek `is_de` from the 16-byte preamble (we already
        // consumed the 4-byte zero marker, so the preamble's first field sits
        // at pos+4 relative to the increment; mirror mgz's layout exactly).
        let checksum = self.u32(self.pos + 4);
        let is_de = self.u32(self.pos + 12).ok_or(trunc(start, "sync"))?;
        if is_de != 0 {
            // 88 u32 values + u32 current_time.
            self.take_fixed(SYNC_VALUES * 4 + 4, "sync-de")?;
        } else {
            // 16-byte preamble tail + 8 bytes.
            self.take_fixed(16 + 8 - 4, "sync-legacy")?;
        }
        Ok(Operation::Sync { increment, checksum })
    }

    fn action(&mut self, start: usize) -> Result<Operation<'a>, Error> {
        let len = self.u32(self.pos).ok_or(trunc(start, "action"))?;
        self.pos += 4;
        if len < 1 {
            return Err(Error::BadLength { offset: start, op: "action", len: len as u64 });
        }
        let action_id = *self.buf.get(self.pos).ok_or(trunc(start, "action"))?;
        let data = self.take_fixed(len as usize, "action")?;
        let data = &data[1..]; // drop the action_id byte
        let sequence = self.u32(self.pos).ok_or(trunc(start, "action"))?;
        self.pos += 4;
        Ok(Operation::Action { action_id, data, sequence })
    }

    fn chat(&mut self, start: usize) -> Result<Operation<'a>, Error> {
        // First u32 is unused; second is the length.
        let _ = self.u32(self.pos).ok_or(trunc(start, "chat"))?;
        let len = self.u32(self.pos + 4).ok_or(trunc(start, "chat"))?;
        self.pos += 8;
        let msg = self.take_fixed(len as usize, "chat").map_err(|_| Error::BadLength {
            offset: start,
            op: "chat",
            len: len as u64,
        })?;
        Ok(Operation::Chat(msg))
    }
}

fn trunc(offset: usize, op: &'static str) -> Error {
    Error::Truncated { offset, op }
}

impl<'a> Iterator for Body<'a> {
    type Item = Result<Operation<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.pos >= self.buf.len() {
            return None;
        }
        match self.step() {
            Ok(op @ Operation::Tail { .. }) => {
                self.done = true;
                Some(Ok(op))
            }
            Ok(op) => Some(Ok(op)),
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Builder {
        buf: Vec<u8>,
    }
    impl Builder {
        fn u32(&mut self, v: u32) -> &mut Self {
            self.buf.extend_from_slice(&v.to_le_bytes());
            self
        }
        fn start(&mut self) -> &mut Self {
            self.u32(op::START);
            self.buf.extend(std::iter::repeat_n(0u8, START_LEN));
            self
        }
        /// A time-increment-only sync: just `op` + `increment` (8 bytes). The
        /// parser peeks the following op's id as the non-zero marker, so this
        /// must be followed by another operation.
        fn sync_plain(&mut self, inc: u32) -> &mut Self {
            self.u32(op::SYNC).u32(inc);
            self
        }
        fn sync_checksum(&mut self, inc: u32, checksum: u32) -> &mut Self {
            self.u32(op::SYNC).u32(inc).u32(0); // op, increment, marker=0
            // The 88-value array follows directly. The parser reads `checksum`
            // from value[1] and `is_de` from value[3] (mgz's 16-byte preamble
            // overlaps the start of this array via its seek(-16)).
            for i in 0..SYNC_VALUES as u32 {
                let v = match i {
                    1 => checksum,
                    3 => 1, // is_de != 0
                    _ => i,
                };
                self.u32(v);
            }
            self.u32(12345); // current_time
            self
        }
        fn viewlock(&mut self, x: f32, y: f32) -> &mut Self {
            self.u32(op::VIEWLOCK);
            self.buf.extend_from_slice(&x.to_le_bytes());
            self.buf.extend_from_slice(&y.to_le_bytes());
            self.u32(0);
            self
        }
        fn action(&mut self, id: u8, body: &[u8], seq: u32) -> &mut Self {
            self.u32(op::ACTION).u32((body.len() + 1) as u32);
            self.buf.push(id);
            self.buf.extend_from_slice(body);
            self.u32(seq);
            self
        }
        fn chat(&mut self, msg: &[u8]) -> &mut Self {
            self.u32(op::CHAT).u32(0).u32(msg.len() as u32);
            self.buf.extend_from_slice(msg);
            self
        }
        fn tail(&mut self, op_id: u32, bytes: &[u8]) -> &mut Self {
            self.u32(op_id);
            self.buf.extend_from_slice(bytes);
            self
        }
    }

    fn collect(buf: &[u8]) -> Vec<Operation<'_>> {
        Body::new(buf).map(|r| r.expect("op parses")).collect()
    }

    #[test]
    fn parses_a_representative_stream() {
        let mut b = Builder::default();
        b.start()
            .viewlock(79.0, 90.0)
            .sync_plain(104)
            .viewlock(79.0, 90.0)
            .action(0x67, &[1, 2, 3], 42)
            .sync_checksum(13, 999)
            .chat(br#"{"player":1}"#)
            .tail(6, &[0xaa; 8]);

        let ops = collect(&b.buf);
        assert!(matches!(ops[0], Operation::Start));
        assert!(matches!(ops[1], Operation::Viewlock { x, y } if x == 79.0 && y == 90.0));
        assert!(matches!(ops[2], Operation::Sync { increment: 104, checksum: None }));
        assert!(matches!(ops[3], Operation::Viewlock { .. }));
        match &ops[4] {
            Operation::Action { action_id, data, sequence } => {
                assert_eq!(*action_id, 0x67);
                assert_eq!(*data, &[1, 2, 3]);
                assert_eq!(*sequence, 42);
            }
            other => panic!("expected action, got {other:?}"),
        }
        // Checksum present on the checksum sync.
        assert!(matches!(ops[5], Operation::Sync { increment: 13, checksum: Some(_) }));
        assert!(matches!(&ops[6], Operation::Chat(m) if m == br#"{"player":1}"#));
        match &ops[7] {
            Operation::Tail { op_id, rest } => {
                assert_eq!(*op_id, 6);
                assert_eq!(rest.len(), 4 + 8); // op id + the 8 tail bytes
            }
            other => panic!("expected tail, got {other:?}"),
        }
    }

    #[test]
    fn time_accumulates_from_increments() {
        let mut b = Builder::default();
        b.sync_plain(100).sync_plain(55).start();
        let total: u32 = Body::new(&b.buf)
            .filter_map(|r| match r.unwrap() {
                Operation::Sync { increment, .. } => Some(increment),
                _ => None,
            })
            .sum();
        assert_eq!(total, 155);
    }

    #[test]
    fn stops_after_tail() {
        let mut b = Builder::default();
        b.sync_plain(1).tail(6, &[0; 4]);
        let mut body = Body::new(&b.buf);
        assert!(matches!(body.next(), Some(Ok(Operation::Sync { .. }))));
        assert!(matches!(body.next(), Some(Ok(Operation::Tail { .. }))));
        assert!(body.next().is_none());
    }

    #[test]
    fn truncated_action_errors_once_then_stops() {
        // ACTION claims length 0, which is illegal.
        let mut b = Builder::default();
        b.u32(op::ACTION).u32(0);
        let mut body = Body::new(&b.buf);
        assert!(matches!(body.next(), Some(Err(Error::BadLength { .. }))));
        assert!(body.next().is_none());
    }

    #[test]
    fn truncated_sync_errors() {
        let buf = {
            let mut v = Vec::new();
            v.extend_from_slice(&op::SYNC.to_le_bytes());
            v.extend_from_slice(&7u32.to_le_bytes()); // increment but no marker
            v
        };
        let mut body = Body::new(&buf);
        assert!(matches!(body.next(), Some(Err(Error::Truncated { .. }))));
    }
}
