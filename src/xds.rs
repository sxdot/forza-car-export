//! .xds textures: a big-endian D3DBaseTexture header and tiled Xenos texture memory. Only the top level is read.
//! Layout after ForzaStudio EVO (GPL-3.0) and Xenia's texture address rules.
use crate::rd::be32;
use anyhow::{bail, Result};

#[derive(Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

fn tiled(x: usize, y: usize, pitch: usize, log2: u32) -> usize {
    let outer = ((y >> 5) * (pitch >> 5) + (x >> 5)) << 6;
    let inner = ((y >> 1) & 7) << 3 | (x & 7);
    let b = (outer | inner) << log2;
    let bank = (y >> 4) & 1;
    let pipe = ((x >> 3) & 3) ^ (((y >> 3) & 1) << 1);
    (y & 1) << 4 | pipe << 6 | bank << 11 | (b & 15) | ((b >> 4) & 1) << 5 | ((b >> 5) & 7) << 8 | (b >> 8) << 12
}

fn swap(d: &mut [u8], endian: u32) {
    match endian {
        1 => d.chunks_exact_mut(2).for_each(|c| c.swap(0, 1)),
        2 => d.chunks_exact_mut(4).for_each(|c| c.reverse()),
        3 => d.chunks_exact_mut(4).for_each(|c| c.rotate_left(2)),
        _ => {}
    }
}

impl Image {
    pub fn from_xds(f: &[u8]) -> Result<Image> {
        if f.len() < 52 || be32(f, 0) != 3 || be32(f, 4) != 1 {
            bail!("not an XDS texture");
        }
        let fetch = |i: usize| be32(f, 28 + i * 4);
        let (f0, f1, f2) = (fetch(0), fetch(1), fetch(2));
        let fmt = f1 & 0x3F;
        let (w, h) = ((f2 & 0x1FFF) as usize + 1, ((f2 >> 13) & 0x1FFF) as usize + 1);
        let (bs, bpb) = match fmt {
            6 | 50 => (1, 4),
            18 | 51 | 59 => (4, 8),
            19 | 52 | 20 | 53 | 49 => (4, 16),
            _ => bail!("unsupported texture format 0x{fmt:X}"),
        };
        let data = &f[52..];
        let pitch = ((((f0 >> 22) & 0x1FF) as usize) << 5).max(1).div_ceil(bs).next_multiple_of(32);
        let base = (f1 >> 12) as usize * 4096;
        let (wb, hb) = (w.div_ceil(bs), h.div_ceil(bs));
        // a texture with a side of 16 or less keeps even its top level in the packed mip tail
        let (mut ox, mut oy) = (0, 0);
        let log = |v: usize| v.next_power_of_two().trailing_zeros();
        if fetch(5) >> 11 & 1 != 0 && log(w.min(h)) <= 4 {
            if log(w) > log(h) { oy = 16 / bs } else { ox = 16 / bs }
        }
        let mut blocks = vec![0u8; wb * hb * bpb];
        for y in 0..hb {
            for x in 0..wb {
                let at = base
                    + if f0 >> 31 != 0 {
                        tiled(x + ox, y + oy, pitch, bpb.trailing_zeros())
                    } else {
                        (y + oy) * (pitch * bpb).next_multiple_of(256) + (x + ox) * bpb
                    };
                if at + bpb <= data.len() {
                    let o = (y * wb + x) * bpb;
                    blocks[o..o + bpb].copy_from_slice(&data[at..at + bpb]);
                }
            }
        }
        swap(&mut blocks, f1 >> 6 & 3);
        let mut rgba = vec![255u8; w * h * 4];
        if bs == 1 {
            for (o, i) in rgba.chunks_exact_mut(4).zip(blocks.chunks_exact(4)) {
                o.copy_from_slice(&[i[2], i[1], i[0], i[3]]);
            }
            return Ok(Image { w, h, rgba });
        }
        for by in 0..hb {
            for bx in 0..wb {
                let b = &blocks[(by * wb + bx) * bpb..][..bpb];
                let px = block(fmt, b);
                for (i, p) in px.iter().enumerate() {
                    let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                    if x < w && y < h {
                        rgba[(y * w + x) * 4..][..4].copy_from_slice(p);
                    }
                }
            }
        }
        Ok(Image { w, h, rgba })
    }

    /// Alpha below one half somewhere that matters: more than one pixel in 200.
    pub fn has_cutout(&self) -> bool {
        self.rgba.chunks_exact(4).filter(|p| p[3] < 128).count() > self.w * self.h / 200
    }

    pub fn png(&self, alpha: bool) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        e.set_color(if alpha { png::ColorType::Rgba } else { png::ColorType::Rgb });
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header()?;
        if alpha {
            wr.write_image_data(&self.rgba)?;
        } else {
            let rgb: Vec<u8> = self.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            wr.write_image_data(&rgb)?;
        }
        wr.finish()?;
        Ok(out)
    }
}

fn block(fmt: u32, b: &[u8]) -> [[u8; 4]; 16] {
    let mut px = [[0, 0, 0, 255u8]; 16];
    match fmt {
        18 | 51 => color(b, &mut px, true),
        19 | 52 => {
            color(&b[8..], &mut px, false);
            for (i, p) in px.iter_mut().enumerate() {
                p[3] = ((b[i / 2] >> (i % 2 * 4)) & 15) * 17;
            }
        }
        20 | 53 => {
            color(&b[8..], &mut px, false);
            let a = ramp(b);
            px.iter_mut().zip(a).for_each(|(p, a)| p[3] = a);
        }
        49 => {
            let (x, y) = (ramp(b), ramp(&b[8..]));
            for i in 0..16 {
                px[i] = [x[i], y[i], 255, 255];
            }
        }
        _ => {
            let v = ramp(b);
            px.iter_mut().zip(v).for_each(|(p, v)| *p = [v, v, v, 255]);
        }
    }
    px
}

fn color(b: &[u8], px: &mut [[u8; 4]; 16], cut: bool) {
    let c = [b[0] as u32 | (b[1] as u32) << 8, b[2] as u32 | (b[3] as u32) << 8];
    let ex = c.map(|c| {
        let (r, g, b) = (c >> 11, c >> 5 & 63, c & 31);
        [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
    });
    let mix = |a: u32, b: u32, d: u32| [0, 1, 2].map(|i| ((ex[0][i] * a + ex[1][i] * b) / d) as u8);
    let solid = |c: [u8; 3]| [c[0], c[1], c[2], 255];
    let pal = if c[0] > c[1] || !cut {
        [solid(mix(1, 0, 1)), solid(mix(0, 1, 1)), solid(mix(2, 1, 3)), solid(mix(1, 2, 3))]
    } else {
        [solid(mix(1, 0, 1)), solid(mix(0, 1, 1)), solid(mix(1, 1, 2)), [0; 4]]
    };
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, p) in px.iter_mut().enumerate() {
        *p = pal[(bits >> (i * 2) & 3) as usize];
    }
}

fn ramp(b: &[u8]) -> [u8; 16] {
    let (a, c) = (b[0] as u32, b[1] as u32);
    let mut v = [a, c, 0, 0, 0, 0, 0, 255];
    if a > c {
        for i in 1..7 {
            v[i as usize + 1] = ((7 - i) * a + i * c) / 7;
        }
    } else {
        for i in 1..5 {
            v[i as usize + 1] = ((5 - i) * a + i * c) / 5;
        }
    }
    let bits = (0..6).fold(0u64, |s, i| s | (b[2 + i] as u64) << (8 * i));
    std::array::from_fn(|i| v[(bits >> (i * 3) & 7) as usize] as u8)
}
