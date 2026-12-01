//! JASC-PAL palettes, used here for player colours.
//!
//! The game ships one palette per player colour
//! (`resources/_common/palettes/playercolor_<name>.pal`). Each is 256 RGB
//! entries forming a brightness ramp of that colour (entry 0 brightest). The
//! player-colour mask layer in an SLD stores, per masked pixel, an index into
//! this ramp.

/// A 256-entry RGB palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub colors: Box<[[u8; 3]; 256]>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Missing or wrong `JASC-PAL` magic / version header.
    BadHeader,
    /// Declared entry count was not 256, or fewer entries were present.
    WrongCount { declared: usize, parsed: usize },
    /// A colour line was not three integers in 0..=255.
    BadColor { line: usize },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadHeader => write!(f, "not a JASC-PAL palette"),
            Self::WrongCount { declared, parsed } => {
                write!(f, "expected 256 colours (declared {declared}), parsed {parsed}")
            }
            Self::BadColor { line } => write!(f, "bad colour on line {line}"),
        }
    }
}

impl std::error::Error for Error {}

impl Palette {
    /// Parse a JASC-PAL palette:
    ///
    /// ```text
    /// JASC-PAL
    /// 0100
    /// 256
    /// R G B      (×256)
    /// ```
    pub fn parse(text: &str) -> Result<Self, Error> {
        let mut lines = text.lines().enumerate();

        let magic = lines.next().ok_or(Error::BadHeader)?.1.trim();
        if magic != "JASC-PAL" {
            return Err(Error::BadHeader);
        }
        let _version = lines.next().ok_or(Error::BadHeader)?;
        let declared: usize =
            lines.next().ok_or(Error::BadHeader)?.1.trim().parse().map_err(|_| Error::BadHeader)?;

        let mut colors = Box::new([[0u8; 3]; 256]);
        let mut n = 0;
        for (idx, line) in lines {
            if n >= 256 {
                break;
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let mut next = || -> Result<u8, Error> {
                parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or(Error::BadColor { line: idx + 1 })
            };
            colors[n] = [next()?, next()?, next()?];
            n += 1;
        }
        if n != 256 {
            return Err(Error::WrongCount { declared, parsed: n });
        }
        Ok(Self { colors })
    }

    pub fn get(&self, index: u8) -> [u8; 3] {
        self.colors[index as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(first: [u8; 3]) -> String {
        let mut s = String::from("JASC-PAL\n0100\n256\n");
        s.push_str(&format!("{} {} {}\n", first[0], first[1], first[2]));
        for _ in 1..256 {
            s.push_str("0 0 0\n");
        }
        s
    }

    #[test]
    fn parses_256_colors() {
        let p = Palette::parse(&sample([0, 0, 255])).expect("parses");
        assert_eq!(p.get(0), [0, 0, 255]);
        assert_eq!(p.get(255), [0, 0, 0]);
    }

    #[test]
    fn rejects_bad_magic() {
        assert_eq!(Palette::parse("NOPE\n0100\n256\n").unwrap_err(), Error::BadHeader);
    }

    #[test]
    fn rejects_short_palette() {
        let short = "JASC-PAL\n0100\n256\n255 0 0\n";
        assert!(matches!(Palette::parse(short), Err(Error::WrongCount { .. })));
    }
}
