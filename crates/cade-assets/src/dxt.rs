//! S3TC / DXT block decompression for SLD layers.
//!
//! SLD layers store pixels in 8-byte 4×4 blocks:
//! - **BC1** (DXT1) for colour layers (main graphics, damage mask): 2 RGB565
//!   reference colours + 16 two-bit indices, with a transparent fourth entry
//!   when `color0 <= color1`.
//! - **BC4** (called "DXT4" in the SLD spec) for single-channel layers (shadow,
//!   player-colour mask): 2 eight-bit reference values + 16 three-bit indices.
//!
//! Both decoders emit pixels in row-major order, left-to-right, top-to-bottom,
//! matching the block's on-screen layout. Verified against the worked examples
//! in openage's `doc/media/sld-files.md`.

/// A decoded 4×4 RGBA block, row-major (16 pixels × 4 channels).
pub type RgbaBlock = [[u8; 4]; 16];

/// A decoded 4×4 single-channel block (16 values), row-major.
pub type ScalarBlock = [u8; 16];

/// Expand an RGB565 value to 8-bit-per-channel RGB.
fn rgb565(c: u16) -> [u8; 3] {
    let r = ((c & 0xF800) >> 11) as u8; // 5 bits
    let g = ((c & 0x07E0) >> 5) as u8; // 6 bits
    let b = (c & 0x001F) as u8; // 5 bits
    // Scale to 8-bit by bit-replication (more accurate than *8/*4).
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

/// Decode a BC1 (DXT1) block to 16 RGBA pixels.
pub fn decode_bc1(block: &[u8; 8]) -> RgbaBlock {
    let color0 = u16::from_le_bytes([block[0], block[1]]);
    let color1 = u16::from_le_bytes([block[2], block[3]]);
    let indices = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);

    let c0 = rgb565(color0);
    let c1 = rgb565(color1);

    // Build the 4-entry palette (RGBA). The ordering of color0/color1 as 16-bit
    // integers selects the interpolation mode.
    let palette: [[u8; 4]; 4] = if color0 > color1 {
        [
            [c0[0], c0[1], c0[2], 255],
            [c1[0], c1[1], c1[2], 255],
            [mix(c0[0], c1[0], 2, 1), mix(c0[1], c1[1], 2, 1), mix(c0[2], c1[2], 2, 1), 255],
            [mix(c0[0], c1[0], 1, 2), mix(c0[1], c1[1], 1, 2), mix(c0[2], c1[2], 1, 2), 255],
        ]
    } else {
        [
            [c0[0], c0[1], c0[2], 255],
            [c1[0], c1[1], c1[2], 255],
            [avg(c0[0], c1[0]), avg(c0[1], c1[1]), avg(c0[2], c1[2]), 255],
            [0, 0, 0, 0], // fully transparent
        ]
    };

    let mut out: RgbaBlock = [[0; 4]; 16];
    let mut idx = indices;
    for px in out.iter_mut() {
        *px = palette[(idx & 0b11) as usize];
        idx >>= 2;
    }
    out
}

/// Decode a BC4 block to 16 single-channel values.
pub fn decode_bc4(block: &[u8; 8]) -> ScalarBlock {
    let r0 = block[0];
    let r1 = block[1];
    let mut lut = [0u8; 8];
    lut[0] = r0;
    lut[1] = r1;
    if r0 > r1 {
        for (i, slot) in lut.iter_mut().enumerate().take(8).skip(2) {
            // color_i = ((8-i)*r0 + (i-1)*r1) / 7
            let w0 = (8 - i) as u32;
            let w1 = (i - 1) as u32;
            *slot = ((w0 * r0 as u32 + w1 * r1 as u32) / 7) as u8;
        }
    } else {
        for (i, slot) in lut.iter_mut().enumerate().take(6).skip(2) {
            // color_i = ((6-i)*r0 + (i-1)*r1) / 5
            let w0 = (6 - i) as u32;
            let w1 = (i - 1) as u32;
            *slot = ((w0 * r0 as u32 + w1 * r1 as u32) / 5) as u8;
        }
        lut[6] = 0;
        lut[7] = 255;
    }

    // 16 three-bit indices packed into 6 bytes, split into two 24-bit halves.
    let lo = u32::from_le_bytes([block[2], block[3], block[4], 0]);
    let hi = u32::from_le_bytes([block[5], block[6], block[7], 0]);
    let mut out = [0u8; 16];
    let mut half = lo;
    for (i, px) in out.iter_mut().enumerate() {
        if i == 8 {
            half = hi;
        }
        *px = lut[(half & 0b111) as usize];
        half >>= 3;
    }
    out
}

/// `(a*wa + b*wb) / (wa+wb)` per channel component.
fn mix(a: u8, b: u8, wa: u32, wb: u32) -> u8 {
    ((a as u32 * wa + b as u32 * wb) / (wa + wb)) as u8
}

fn avg(a: u8, b: u8) -> u8 {
    ((a as u16 + b as u16) / 2) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_worked_example() {
        // From the spec: block 00 00 82 10 FB 37 17 77.
        // color0 =0x0000, color1=0x1082 → color0<=color1 so c3 is transparent.
        let block = [0x00, 0x00, 0x82, 0x10, 0xFB, 0x37, 0x17, 0x77];
        let px = decode_bc1(&block);

        // Expected index grid (row-major), per the spec's worked table:
        //  y0: 11 10 11 11   y1: 11 01 11 00
        //  y2: 11 01 01 00   y3: 11 01 11 01
        let expected_idx = [
            3, 2, 3, 3, 3, 1, 3, 0, 3, 1, 1, 0, 3, 1, 3, 1u8,
        ];
        // c0=(0,0,0), c1=rgb565(0x1082), c2=avg, c3=transparent.
        let c1 = rgb565(0x1082);
        let c2 = [avg(0, c1[0]), avg(0, c1[1]), avg(0, c1[2]), 255];
        let pal = [[0, 0, 0, 255], [c1[0], c1[1], c1[2], 255], c2, [0, 0, 0, 0]];
        for (i, &e) in expected_idx.iter().enumerate() {
            assert_eq!(px[i], pal[e as usize], "pixel {i} index {e}");
        }
        // Spot the transparent corner (0,0) is index 11 = c3 = transparent.
        assert_eq!(px[0], [0, 0, 0, 0]);
    }

    #[test]
    fn bc4_worked_example() {
        // From the spec: block 10 82 33 45 FB 37 17 77.
        // color0=16, color1=130 → color0<=color1 path.
        let block = [0x10, 0x82, 0x33, 0x45, 0xFB, 0x37, 0x17, 0x77];
        let px = decode_bc4(&block);

        // Spec lookup table: c0=16,c1=130,c2=38,c3=61,c4=84,c5=107,c6=0,c7=255.
        let lut = [16u8, 130, 38, 61, 84, 107, 0, 255];
        // Expected index grid (row-major) from the spec's table:
        //  y0: 011 110 100 010   y1: 100 110 110 111
        //  y2: 111 110 100 011   y3: 001 110 101 011
        let expected_idx = [
            3, 6, 4, 2, 4, 6, 6, 7, 7, 6, 4, 3, 1, 6, 5, 3u8,
        ];
        for (i, &e) in expected_idx.iter().enumerate() {
            assert_eq!(px[i], lut[e as usize], "pixel {i} index {e}");
        }
    }

    #[test]
    fn bc1_opaque_mode_has_no_transparency() {
        // color0 > color1 → 4 opaque colours, no transparent entry.
        let block = [0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let px = decode_bc1(&block);
        assert!(px.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn rgb565_endpoints() {
        assert_eq!(rgb565(0x0000), [0, 0, 0]);
        assert_eq!(rgb565(0xFFFF), [255, 255, 255]);
    }
}
