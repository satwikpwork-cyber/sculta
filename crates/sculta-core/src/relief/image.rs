//! Grayscale image decoding for heightmaps and tracing: PNG (with a small built-in inflate),
//! JPEG (see [`super::jpeg`]) and PGM.
//!
//! Zero dependencies. PNG: every color type, bit depths 1-16, all five row filters,
//! non-interlaced only. Alpha is composited over black (transparent = lowest).

/// A grayscale image with samples in `0.0..=1.0`, row 0 at the top.
#[derive(Debug, Clone)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Gray {
    /// Bilinear sample at `(u, v)` in `0..=1`, `v = 0` at the top row.
    pub fn sample(&self, u: f64, v: f64) -> f32 {
        let x = (u.clamp(0.0, 1.0) * (self.w - 1) as f64).max(0.0);
        let y = (v.clamp(0.0, 1.0) * (self.h - 1) as f64).max(0.0);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(self.w - 1);
        let y1 = (y0 + 1).min(self.h - 1);
        let fx = (x - x0 as f64) as f32;
        let fy = (y - y0 as f64) as f32;
        let p = |x: usize, y: usize| self.px[y * self.w + x];
        let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
        let bot = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
        top * (1.0 - fy) + bot * fy
    }
}

/// Decode a PNG, JPEG or PGM (P2/P5) file into grayscale.
///
/// # Errors
/// Unknown format, corrupt data, interlaced PNG, or an image over 16 megapixels.
pub fn decode_gray(bytes: &[u8]) -> Result<Gray, String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        decode_png(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        super::jpeg::decode(bytes)
    } else if bytes.starts_with(b"P5") || bytes.starts_with(b"P2") {
        decode_pgm(bytes)
    } else {
        Err("unsupported image (use a PNG, JPEG or PGM)".into())
    }
}

const MAX_PIXELS: usize = 16 << 20;

fn decode_pgm(b: &[u8]) -> Result<Gray, String> {
    let binary = b[1] == b'5';
    let mut i = 2;
    let mut fields = [0usize; 3];
    for f in &mut fields {
        loop {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && b[i] == b'#' {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            } else {
                break;
            }
        }
        let s = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        *f = std::str::from_utf8(&b[s..i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or("PGM: bad header")?;
    }
    let [w, h, max] = fields;
    if w == 0 || h == 0 || max == 0 || max > 65535 || w * h > MAX_PIXELS {
        return Err("PGM: bad size".into());
    }
    let mut px = Vec::with_capacity(w * h);
    if binary {
        i += 1;
        let bps = if max > 255 { 2 } else { 1 };
        let data = b.get(i..i + w * h * bps).ok_or("PGM: truncated")?;
        for k in 0..w * h {
            let v = if bps == 2 { u32::from(data[2 * k]) << 8 | u32::from(data[2 * k + 1]) } else { u32::from(data[k]) };
            px.push(v as f32 / max as f32);
        }
    } else {
        let text = std::str::from_utf8(&b[i..]).map_err(|_| "PGM: bad text")?;
        for t in text.split_ascii_whitespace().take(w * h) {
            let v: u32 = t.parse().map_err(|_| "PGM: bad sample")?;
            px.push(v as f32 / max as f32);
        }
        if px.len() != w * h {
            return Err("PGM: truncated".into());
        }
    }
    Ok(Gray { w, h, px })
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn decode_png(b: &[u8]) -> Result<Gray, String> {
    let mut i = 8;
    let (mut w, mut h, mut depth, mut ctype) = (0usize, 0usize, 0u8, 0u8);
    let mut idat = Vec::new();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    while i + 8 <= b.len() {
        let len = be32(&b[i..]) as usize;
        let kind = &b[i + 4..i + 8];
        let data = b.get(i + 8..i + 8 + len).ok_or("PNG: truncated chunk")?;
        match kind {
            b"IHDR" => {
                if len < 13 {
                    return Err("PNG: bad IHDR".into());
                }
                w = be32(data) as usize;
                h = be32(&data[4..]) as usize;
                depth = data[8];
                ctype = data[9];
                if data[12] != 0 {
                    return Err("PNG: interlaced images are not supported (re-save without interlacing)".into());
                }
            }
            b"PLTE" => palette = data.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            b"tRNS" => trns = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + len;
    }
    if w == 0 || h == 0 || w * h > MAX_PIXELS {
        return Err("PNG: bad or too large image (max 16 megapixels)".into());
    }
    let channels = match ctype {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err(format!("PNG: unknown color type {ctype}")),
    };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16) || (depth < 8 && !matches!(ctype, 0 | 3)) || (depth == 16 && ctype == 3) {
        return Err(format!("PNG: unsupported bit depth {depth}"));
    }
    if idat.len() < 2 {
        return Err("PNG: no image data".into());
    }
    let raw = inflate(&idat[2..])?; // skip the zlib header
    let bpp_bits = channels * depth as usize;
    let stride = (w * bpp_bits).div_ceil(8);
    let bpp = bpp_bits.div_ceil(8).max(1);
    if raw.len() < h * (stride + 1) {
        return Err("PNG: truncated image data".into());
    }
    let mut cur = vec![0u8; stride];
    let mut prev = vec![0u8; stride];
    let mut px = Vec::with_capacity(w * h);
    let maxv = ((1u32 << depth) - 1) as f32;
    for y in 0..h {
        let row = &raw[y * (stride + 1)..(y + 1) * (stride + 1)];
        let filter = row[0];
        cur.copy_from_slice(&row[1..]);
        for x in 0..stride {
            let a = if x >= bpp { cur[x - bpp] } else { 0 };
            let up = prev[x];
            let c = if x >= bpp { prev[x - bpp] } else { 0 };
            let pred = match filter {
                0 => 0,
                1 => a,
                2 => up,
                3 => ((u16::from(a) + u16::from(up)) / 2) as u8,
                4 => {
                    let p = i16::from(a) + i16::from(up) - i16::from(c);
                    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(up)).abs(), (p - i16::from(c)).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        up
                    } else {
                        c
                    }
                }
                _ => return Err(format!("PNG: bad row filter {filter}")),
            };
            cur[x] = cur[x].wrapping_add(pred);
        }
        let sample = |k: usize| -> u32 {
            // k-th sample of `depth` bits in this row.
            match depth {
                8 => u32::from(cur[k]),
                16 => u32::from(cur[2 * k]) << 8 | u32::from(cur[2 * k + 1]),
                d => {
                    let bit = k * d as usize;
                    let byte = cur[bit / 8];
                    let shift = 8 - d as usize - bit % 8;
                    u32::from((byte >> shift) & ((1u8 << d) - 1))
                }
            }
        };
        for x in 0..w {
            let v = match ctype {
                0 => {
                    let g = sample(x) as f32 / maxv;
                    let transparent = trns.len() >= 2 && sample(x) == u32::from(trns[0]) << 8 | u32::from(trns[1]);
                    if transparent { 0.0 } else { g }
                }
                3 => {
                    let k = sample(x) as usize;
                    let c = palette.get(k).copied().unwrap_or([0, 0, 0]);
                    let a = trns.get(k).copied().unwrap_or(255);
                    luma(f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0) * f32::from(a) / 255.0
                }
                2 => luma(sample(3 * x) as f32 / maxv, sample(3 * x + 1) as f32 / maxv, sample(3 * x + 2) as f32 / maxv),
                4 => sample(2 * x) as f32 / maxv * (sample(2 * x + 1) as f32 / maxv),
                _ => {
                    let a = sample(4 * x + 3) as f32 / maxv;
                    luma(sample(4 * x) as f32 / maxv, sample(4 * x + 1) as f32 / maxv, sample(4 * x + 2) as f32 / maxv) * a
                }
            };
            px.push(v);
        }
        std::mem::swap(&mut cur, &mut prev);
    }
    Ok(Gray { w, h, px })
}

#[inline]
fn luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

// ----- inflate (RFC 1951) -----

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    nbits: u32,
}

impl Bits<'_> {
    fn need(&mut self, n: u32) -> Result<(), String> {
        while self.nbits < n {
            let byte = *self.d.get(self.pos).ok_or("inflate: unexpected end of data")?;
            self.pos += 1;
            self.bit |= u32::from(byte) << self.nbits;
            self.nbits += 8;
        }
        Ok(())
    }
    fn get(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = self.bit & ((1u32 << n) - 1);
        self.bit >>= n;
        self.nbits -= n;
        Ok(v)
    }
}

/// Canonical Huffman decoder: counts per length and symbols sorted by code.
struct Huff {
    count: [u16; 16],
    sym: Vec<u16>,
}

impl Huff {
    fn new(lengths: &[u8]) -> Self {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut offs = [0u16; 16];
        for l in 1..16 {
            offs[l] = offs[l - 1] + count[l - 1];
        }
        let mut sym = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                sym[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Huff { count, sym }
    }
    fn decode(&self, br: &mut Bits) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.get(1)? as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                return Ok(self.sym[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("inflate: bad Huffman code".into())
    }
}

const LBASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEXT: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DBASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DEXT: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

/// Decompress a raw DEFLATE stream.
///
/// # Errors
/// Corrupt or truncated data, or output over 256 MB.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    const MAX_OUT: usize = 256 << 20;
    let mut br = Bits { d: data, pos: 0, bit: 0, nbits: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 4);
    loop {
        let last = br.get(1)?;
        match br.get(2)? {
            0 => {
                br.bit = 0;
                br.nbits = 0;
                let hdr = data.get(br.pos..br.pos + 4).ok_or("inflate: truncated stored block")?;
                let len = usize::from(u16::from_le_bytes([hdr[0], hdr[1]]));
                br.pos += 4;
                out.extend_from_slice(data.get(br.pos..br.pos + len).ok_or("inflate: truncated stored block")?);
                br.pos += len;
            }
            t @ (1 | 2) => {
                let (lit, dist) = if t == 1 {
                    let mut l = [0u8; 288];
                    l[..144].fill(8);
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    l[280..].fill(8);
                    (Huff::new(&l), Huff::new(&[5u8; 30]))
                } else {
                    let hlit = br.get(5)? as usize + 257;
                    let hdist = br.get(5)? as usize + 1;
                    let hclen = br.get(4)? as usize + 4;
                    const ORD: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                    let mut cl = [0u8; 19];
                    for &o in ORD.iter().take(hclen) {
                        cl[o] = br.get(3)? as u8;
                    }
                    let clh = Huff::new(&cl);
                    let mut lens = vec![0u8; hlit + hdist];
                    let mut k = 0;
                    while k < hlit + hdist {
                        let s = clh.decode(&mut br)?;
                        let (val, rep) = match s {
                            0..=15 => (s as u8, 1),
                            16 => (*lens.get(k.wrapping_sub(1)).ok_or("inflate: bad repeat")?, 3 + br.get(2)? as usize),
                            17 => (0, 3 + br.get(3)? as usize),
                            _ => (0, 11 + br.get(7)? as usize),
                        };
                        if k + rep > lens.len() {
                            return Err("inflate: bad code lengths".into());
                        }
                        lens[k..k + rep].fill(val);
                        k += rep;
                    }
                    (Huff::new(&lens[..hlit]), Huff::new(&lens[hlit..]))
                };
                loop {
                    let s = lit.decode(&mut br)? as usize;
                    if s < 256 {
                        out.push(s as u8);
                    } else if s == 256 {
                        break;
                    } else {
                        let si = s - 257;
                        if si >= 29 {
                            return Err("inflate: bad length symbol".into());
                        }
                        let len = LBASE[si] as usize + br.get(u32::from(LEXT[si]))? as usize;
                        let ds = dist.decode(&mut br)? as usize;
                        if ds >= 30 {
                            return Err("inflate: bad distance symbol".into());
                        }
                        let d = DBASE[ds] as usize + br.get(u32::from(DEXT[ds]))? as usize;
                        if d > out.len() {
                            return Err("inflate: distance too far back".into());
                        }
                        let start = out.len() - d;
                        for j in 0..len {
                            out.push(out[start + j]);
                        }
                    }
                    if out.len() > MAX_OUT {
                        return Err("inflate: output too large".into());
                    }
                }
            }
            _ => return Err("inflate: bad block type".into()),
        }
        if last == 1 {
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_sculta_own_png_render() {
        // The renderer writes stored/fixed deflate PNGs; round-trip a gradient through it.
        let (w, h) = (17usize, 9usize);
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = (x * 255 / (w - 1)) as u8;
                rgb.extend_from_slice(&[v, v, (y * 20) as u8]);
            }
        }
        let png = crate::render::encode_png_rgb(w as u32, h as u32, &rgb);
        let g = decode_gray(&png).unwrap();
        assert_eq!((g.w, g.h), (w, h));
        assert!(g.px[0] < 0.01);
        assert!((g.px[w - 1] - (0.2126 + 0.7152)).abs() < 0.01);
    }

    #[test]
    fn decodes_pgm() {
        let g = decode_gray(b"P2\n# c\n3 2\n255\n0 128 255\n255 128 0\n").unwrap();
        assert_eq!((g.w, g.h), (3, 2));
        assert!((g.px[1] - 128.0 / 255.0).abs() < 1e-6);
        assert!((g.sample(1.0, 0.0) - 1.0).abs() < 1e-6);
    }
}
