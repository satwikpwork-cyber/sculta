//! A small JPEG decoder that returns the luma (brightness) channel only.
//!
//! Zero dependencies. Baseline and progressive Huffman JPEGs (SOF0, SOF1, SOF2), any chroma
//! subsampling, restart markers, and the EXIF orientation tag (phone photos are usually stored
//! sideways and rotated on display). Arithmetic-coded, lossless and 12-bit JPEGs are refused.
//! Only the Y component is kept: chroma scans are parsed and dropped, and progressive AC scans
//! for chroma are skipped without decoding.

use super::image::Gray;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61,
    54, 47, 55, 62, 63,
];

const MAX_PIXELS: usize = 16 << 20;

#[derive(Clone, Default)]
struct Huff {
    // Canonical decoding tables, per code length 1..=16.
    maxcode: [i32; 18],
    valptr: [i32; 17],
    mincode: [i32; 17],
    vals: Vec<u8>,
    // 8-bit lookahead: (length, value), length 0 = longer code.
    fast: Vec<(u8, u8)>,
}

impl Huff {
    fn new(counts: &[u8; 16], vals: Vec<u8>) -> Result<Self, String> {
        let mut h = Huff { vals, fast: vec![(0, 0); 256], ..Default::default() };
        let mut code = 0i32;
        let mut k = 0i32;
        for len in 1..=16 {
            let n = i32::from(counts[len - 1]);
            if n == 0 {
                h.maxcode[len] = -1;
            } else {
                h.valptr[len] = k;
                h.mincode[len] = code;
                if len <= 8 {
                    for i in 0..n {
                        let c = (code + i) << (8 - len);
                        for j in 0..(1 << (8 - len)) {
                            h.fast[(c + j) as usize] = (len as u8, h.vals[(k + i) as usize]);
                        }
                    }
                }
                code += n;
                k += n;
                h.maxcode[len] = code - 1;
            }
            if code > (1 << len) {
                return Err("JPEG: bad Huffman table".into());
            }
            code <<= 1;
        }
        h.maxcode[17] = i32::MAX;
        if k as usize > h.vals.len() {
            return Err("JPEG: bad Huffman table".into());
        }
        Ok(h)
    }
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    acc: u32,
    n: u32,
    hit_marker: bool,
}

impl<'a> Bits<'a> {
    fn fill(&mut self) {
        while self.n <= 24 {
            let mut byte = 0u32;
            if !self.hit_marker && self.pos < self.d.len() {
                let b = self.d[self.pos];
                if b == 0xFF {
                    let nx = self.d.get(self.pos + 1).copied().unwrap_or(0xD9);
                    if nx == 0x00 {
                        self.pos += 2;
                        byte = 0xFF;
                    } else if nx == 0xFF {
                        // Fill bytes before a marker.
                        self.pos += 1;
                        continue;
                    } else {
                        self.hit_marker = true;
                    }
                } else {
                    self.pos += 1;
                    byte = u32::from(b);
                }
            }
            self.acc |= byte << (24 - self.n);
            self.n += 8;
        }
    }
    fn bits(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        self.fill();
        let v = self.acc >> (32 - k);
        self.acc <<= k;
        self.n -= k;
        v
    }
    fn bit(&mut self) -> bool {
        self.bits(1) == 1
    }
    fn receive_extend(&mut self, s: u32) -> i32 {
        if s == 0 {
            return 0;
        }
        let v = self.bits(s) as i32;
        if v < (1 << (s - 1)) { v - (1 << s) + 1 } else { v }
    }
    fn decode(&mut self, h: &Huff) -> Result<u8, String> {
        self.fill();
        let (len, val) = h.fast[(self.acc >> 24) as usize];
        if len > 0 {
            self.acc <<= len;
            self.n -= u32::from(len);
            return Ok(val);
        }
        let mut code = 0i32;
        for len in 1..=16usize {
            code = (code << 1) | self.bits(1) as i32;
            if h.maxcode[len] >= code && h.maxcode[len] >= 0 {
                let idx = h.valptr[len] + code - h.mincode[len];
                return h.vals.get(idx as usize).copied().ok_or_else(|| "JPEG: bad Huffman code".to_string());
            }
        }
        Err("JPEG: bad Huffman code".into())
    }
    /// Skip to the byte after the next RSTn marker and reset the bit buffer.
    fn restart(&mut self) {
        self.acc = 0;
        self.n = 0;
        self.hit_marker = false;
        while self.pos + 1 < self.d.len() {
            if self.d[self.pos] == 0xFF && (0xD0..=0xD7).contains(&self.d[self.pos + 1]) {
                self.pos += 2;
                return;
            }
            self.pos += 1;
        }
    }
}

#[derive(Clone)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
}

fn be16(b: &[u8], i: usize) -> Result<usize, String> {
    match b.get(i..i + 2) {
        Some(s) => Ok(usize::from(s[0]) << 8 | usize::from(s[1])),
        None => Err("JPEG: truncated".into()),
    }
}

/// The EXIF orientation (1..=8) from an APP1 segment, if present.
fn exif_orientation(seg: &[u8]) -> Option<u16> {
    let t = seg.strip_prefix(b"Exif\0\0")?;
    let le = match t.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let r16 = |i: usize| -> Option<u16> {
        let s = t.get(i..i + 2)?;
        Some(if le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) })
    };
    let r32 = |i: usize| -> Option<u32> {
        let s = t.get(i..i + 4)?;
        let a = [s[0], s[1], s[2], s[3]];
        Some(if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    };
    let ifd = r32(4)? as usize;
    let n = r16(ifd)? as usize;
    for e in 0..n.min(64) {
        let at = ifd + 2 + e * 12;
        if r16(at)? == 0x0112 {
            return r16(at + 8);
        }
    }
    None
}

/// Decode a JPEG to grayscale.
///
/// # Errors
/// Corrupt data or an unsupported JPEG flavour.
pub fn decode(b: &[u8]) -> Result<Gray, String> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return Err("JPEG: not a JPEG file".into());
    }
    let mut qt = [[0u16; 64]; 4];
    let mut dc: Vec<Huff> = vec![Huff::default(); 4];
    let mut ac: Vec<Huff> = vec![Huff::default(); 4];
    let mut comps: Vec<Comp> = Vec::new();
    let (mut w, mut h) = (0usize, 0usize);
    let mut progressive = false;
    let mut ri = 0usize;
    let mut orient = 1u16;
    let mut adobe_transform: Option<u8> = None;
    // Y coefficients (natural order), allocated at SOF.
    let mut coef: Vec<[i32; 64]> = Vec::new();
    let (mut hmax, mut vmax, mut mcux, mut mcuy, mut yb_w) = (1usize, 1usize, 0usize, 0usize, 0usize);
    let mut i = 2;
    loop {
        // Find the next marker.
        while i < b.len() && b[i] != 0xFF {
            i += 1;
        }
        while i < b.len() && b[i] == 0xFF {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let m = b[i];
        i += 1;
        match m {
            0xD8 | 0x01 | 0xD0..=0xD7 => continue,
            0xD9 => break,
            _ => {}
        }
        let len = be16(b, i)?;
        if len < 2 {
            return Err("JPEG: bad segment".into());
        }
        let seg = b.get(i + 2..i + len).ok_or("JPEG: truncated segment")?;
        let next = i + len;
        match m {
            0xDB => {
                let mut p = 0;
                while p < seg.len() {
                    let pq = seg[p] >> 4;
                    let tq = usize::from(seg[p] & 15);
                    if tq > 3 {
                        return Err("JPEG: bad quantization table".into());
                    }
                    p += 1;
                    for k in 0..64 {
                        let v = if pq == 0 {
                            u16::from(*seg.get(p + k).ok_or("JPEG: truncated DQT")?)
                        } else {
                            be16(seg, p + 2 * k)? as u16
                        };
                        qt[tq][ZIGZAG[k]] = v;
                    }
                    p += if pq == 0 { 64 } else { 128 };
                }
            }
            0xC4 => {
                let mut p = 0;
                while p + 17 <= seg.len() {
                    let tc = seg[p] >> 4;
                    let th = usize::from(seg[p] & 15);
                    if th > 3 {
                        return Err("JPEG: bad Huffman table id".into());
                    }
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(&seg[p + 1..p + 17]);
                    let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    let vals = seg.get(p + 17..p + 17 + total).ok_or("JPEG: truncated DHT")?.to_vec();
                    let t = Huff::new(&counts, vals)?;
                    if tc == 0 {
                        dc[th] = t;
                    } else {
                        ac[th] = t;
                    }
                    p += 17 + total;
                }
            }
            0xDD => ri = be16(seg, 0)?,
            0xE1 => {
                if let Some(o) = exif_orientation(seg) {
                    orient = o;
                }
            }
            0xEE => {
                if seg.starts_with(b"Adobe") && seg.len() >= 12 {
                    adobe_transform = Some(seg[11]);
                }
            }
            0xC0..=0xC2 => {
                if seg.len() < 6 || seg[0] != 8 {
                    return Err("JPEG: only 8-bit JPEGs are supported".into());
                }
                progressive = m == 0xC2;
                h = be16(seg, 1)?;
                w = be16(seg, 3)?;
                let n = usize::from(seg[5]);
                if w == 0 || h == 0 || w * h > MAX_PIXELS {
                    return Err("JPEG: bad or too large image (max 16 megapixels)".into());
                }
                if n == 0 || n > 4 || seg.len() < 6 + 3 * n {
                    return Err("JPEG: bad frame header".into());
                }
                comps = (0..n)
                    .map(|c| {
                        let s = &seg[6 + 3 * c..];
                        Comp { id: s[0], h: usize::from(s[1] >> 4).max(1), v: usize::from(s[1] & 15).max(1), tq: usize::from(s[2] & 3) }
                    })
                    .collect();
                if n == 4 {
                    return Err("JPEG: CMYK JPEGs are not supported (save as RGB or grayscale)".into());
                }
                if n == 3 && (adobe_transform == Some(0) || (comps[0].id == b'R' && comps[1].id == b'G')) {
                    return Err("JPEG: RGB-coded JPEGs are not supported (save as a normal YCbCr JPEG or PNG)".into());
                }
                hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
                vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
                mcux = w.div_ceil(8 * hmax);
                mcuy = h.div_ceil(8 * vmax);
                yb_w = mcux * comps[0].h;
                coef = vec![[0i32; 64]; yb_w * mcuy * comps[0].v];
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err("JPEG: lossless or arithmetic-coded JPEGs are not supported".into());
            }
            0xDA => {
                if comps.is_empty() {
                    return Err("JPEG: scan before frame header".into());
                }
                let ns = usize::from(*seg.first().ok_or("JPEG: bad scan")?);
                if ns == 0 || seg.len() < 1 + 2 * ns + 3 {
                    return Err("JPEG: bad scan header".into());
                }
                let mut sc: Vec<(usize, usize, usize)> = Vec::new(); // (comp index, dc table, ac table)
                for k in 0..ns {
                    let id = seg[1 + 2 * k];
                    let t = seg[2 + 2 * k];
                    let ci = comps.iter().position(|c| c.id == id).ok_or("JPEG: scan names an unknown component")?;
                    sc.push((ci, usize::from(t >> 4) & 3, usize::from(t & 15) & 3));
                }
                let ss = usize::from(seg[1 + 2 * ns]);
                let se = usize::from(seg[2 + 2 * ns]).min(63);
                let ah = u32::from(seg[3 + 2 * ns] >> 4);
                let al = u32::from(seg[3 + 2 * ns] & 15);
                let data = &b[next..];
                let mut bits = Bits { d: data, pos: 0, acc: 0, n: 0, hit_marker: false };
                let skip_ac = progressive && ss > 0 && sc[0].0 != 0;
                if !skip_ac {
                    decode_scan(
                        &mut bits, &comps, &sc, &dc, &ac, &mut coef, yb_w, mcux, mcuy, hmax, vmax, w, h, ri, progressive,
                        ss, se, ah, al,
                    )?;
                }
                // Continue after the entropy-coded data.
                let mut p = if skip_ac { 0 } else { bits.pos };
                loop {
                    while p < data.len() && data[p] != 0xFF {
                        p += 1;
                    }
                    if p + 1 >= data.len() {
                        p = data.len();
                        break;
                    }
                    let nx = data[p + 1];
                    if nx == 0x00 || (0xD0..=0xD7).contains(&nx) || nx == 0xFF {
                        p += 1;
                        continue;
                    }
                    break;
                }
                i = next + p;
                continue;
            }
            _ => {}
        }
        i = next;
    }
    if coef.is_empty() {
        return Err("JPEG: no image data".into());
    }
    // Dequantize, inverse DCT and place the Y plane.
    let c0 = &comps[0];
    let q = qt[c0.tq];
    let yw = yb_w * 8;
    let yh = mcuy * c0.v * 8;
    let mut plane = vec![0f32; yw * yh];
    let cosv: Vec<f32> = (0..64)
        .map(|k| {
            let (x, u) = (k / 8, k % 8);
            let cu = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            cu * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos() / 2.0
        })
        .collect();
    let bh = mcuy * c0.v;
    let mut tmp = [0f32; 64];
    for by in 0..bh {
        for bx in 0..yb_w {
            let blk = &coef[by * yb_w + bx];
            let mut f = [0f32; 64];
            for k in 0..64 {
                f[k] = (blk[k] * i32::from(q[k])) as f32;
            }
            // Rows: along u (columns of frequency).
            for v in 0..8 {
                for x in 0..8 {
                    let mut s = 0.0;
                    for u in 0..8 {
                        s += cosv[x * 8 + u] * f[v * 8 + u];
                    }
                    tmp[v * 8 + x] = s;
                }
            }
            for y in 0..8 {
                for x in 0..8 {
                    let mut s = 0.0;
                    for v in 0..8 {
                        s += cosv[y * 8 + v] * tmp[v * 8 + x];
                    }
                    plane[(by * 8 + y) * yw + bx * 8 + x] = (s + 128.0).clamp(0.0, 255.0);
                }
            }
        }
    }
    // Upsample Y if it is subsampled relative to the frame (rare), crop to the image.
    let (sx, sy) = (c0.h as f64 / hmax as f64, c0.v as f64 / vmax as f64);
    let mut px = vec![0f32; w * h];
    for y in 0..h {
        let yy = ((y as f64 * sy) as usize).min(yh - 1);
        for x in 0..w {
            let xx = ((x as f64 * sx) as usize).min(yw - 1);
            px[y * w + x] = plane[yy * yw + xx] / 255.0;
        }
    }
    Ok(orient_image(Gray { w, h, px }, orient))
}

/// Apply an EXIF orientation so the image reads as it is displayed.
fn orient_image(g: Gray, o: u16) -> Gray {
    if !(2..=8).contains(&o) {
        return g;
    }
    let (w, h) = (g.w, g.h);
    let swap = o >= 5;
    let (nw, nh) = if swap { (h, w) } else { (w, h) };
    let mut px = vec![0f32; w * h];
    for y in 0..nh {
        for x in 0..nw {
            // Source pixel for display pixel (x, y).
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            px[y * nw + x] = g.px[sy * w + sx];
        }
    }
    Gray { w: nw, h: nh, px }
}

#[expect(clippy::too_many_arguments, reason = "scan state passed explicitly")]
fn decode_scan(
    bits: &mut Bits,
    comps: &[Comp],
    sc: &[(usize, usize, usize)],
    dc: &[Huff],
    ac: &[Huff],
    coef: &mut [[i32; 64]],
    yb_w: usize,
    mcux: usize,
    mcuy: usize,
    hmax: usize,
    vmax: usize,
    w: usize,
    h: usize,
    ri: usize,
    progressive: bool,
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
) -> Result<(), String> {
    let mut pred = [0i32; 4];
    let mut eobrun = 0u32;
    let mut scratch = [0i32; 64];
    // Blocks visited, in order: (scan component, block x, block y).
    let single = sc.len() == 1;
    let (cw_blocks, ch_blocks) = if single {
        let c = &comps[sc[0].0];
        ((w * c.h).div_ceil(hmax).div_ceil(8), (h * c.v).div_ceil(vmax).div_ceil(8))
    } else {
        (0, 0)
    };
    let units = if single { cw_blocks * ch_blocks } else { mcux * mcuy };
    let mut do_block = |bits: &mut Bits, k: usize, bx: usize, by: usize, eobrun: &mut u32, pred: &mut [i32; 4]| -> Result<(), String> {
        let (ci, td, ta) = sc[k];
        let blk: &mut [i32; 64] = if ci == 0 { &mut coef[by * yb_w + bx] } else {
            scratch = [0; 64];
            &mut scratch
        };
        if !progressive {
            let t = bits.decode(&dc[td])?;
            pred[k] += bits.receive_extend(u32::from(t));
            blk[0] = pred[k];
            let mut z = 1;
            while z < 64 {
                let rs = bits.decode(&ac[ta])?;
                let (r, s) = (usize::from(rs >> 4), u32::from(rs & 15));
                if s == 0 {
                    if r == 15 {
                        z += 16;
                        continue;
                    }
                    break;
                }
                z += r;
                if z > 63 {
                    break;
                }
                blk[ZIGZAG[z]] = bits.receive_extend(s);
                z += 1;
            }
            return Ok(());
        }
        if ss == 0 {
            if ah == 0 {
                let t = bits.decode(&dc[td])?;
                pred[k] += bits.receive_extend(u32::from(t));
                blk[0] = pred[k] * (1 << al);
            } else if bits.bit() {
                blk[0] |= 1 << al;
            }
            return Ok(());
        }
        if ah == 0 {
            if *eobrun > 0 {
                *eobrun -= 1;
                return Ok(());
            }
            let mut z = ss;
            while z <= se {
                let rs = bits.decode(&ac[ta])?;
                let (r, s) = (u32::from(rs >> 4), u32::from(rs & 15));
                if s == 0 {
                    if r < 15 {
                        *eobrun = (1 << r) - 1;
                        if r > 0 {
                            *eobrun += bits.bits(r);
                        }
                        break;
                    }
                    z += 16;
                    continue;
                }
                z += r as usize;
                if z > 63 {
                    break;
                }
                blk[ZIGZAG[z]] = bits.receive_extend(s) * (1 << al);
                z += 1;
            }
            return Ok(());
        }
        // AC refinement.
        let p1 = 1i32 << al;
        let m1 = -1i32 << al;
        let mut z = ss;
        let refine = |bits: &mut Bits, c: &mut i32| {
            if bits.bit() && (*c & p1) == 0 {
                *c += if *c >= 0 { p1 } else { m1 };
            }
        };
        if *eobrun == 0 {
            while z <= se {
                let rs = bits.decode(&ac[ta])?;
                let mut r = i32::from(rs >> 4);
                let s = rs & 15;
                let mut val = 0;
                if s != 0 {
                    val = if bits.bit() { p1 } else { m1 };
                } else if r != 15 {
                    *eobrun = 1 << r;
                    if r > 0 {
                        *eobrun += bits.bits(r as u32);
                    }
                    break;
                }
                while z <= se {
                    let c = &mut blk[ZIGZAG[z]];
                    if *c != 0 {
                        refine(bits, c);
                    } else {
                        if r == 0 {
                            break;
                        }
                        r -= 1;
                    }
                    z += 1;
                }
                if val != 0 && z <= 63 {
                    blk[ZIGZAG[z]] = val;
                }
                z += 1;
            }
        }
        if *eobrun > 0 {
            while z <= se {
                let c = &mut blk[ZIGZAG[z]];
                if *c != 0 {
                    refine(bits, c);
                }
                z += 1;
            }
            *eobrun -= 1;
        }
        Ok(())
    };
    for u in 0..units {
        if ri > 0 && u > 0 && u % ri == 0 {
            bits.restart();
            pred = [0; 4];
            eobrun = 0;
        }
        if single {
            let (bx, by) = (u % cw_blocks, u / cw_blocks);
            do_block(bits, 0, bx, by, &mut eobrun, &mut pred)?;
        } else {
            let (mx, my) = (u % mcux, u / mcux);
            for (k, &(ci, _, _)) in sc.iter().enumerate() {
                let c = &comps[ci];
                for v in 0..c.v {
                    for hh in 0..c.h {
                        do_block(bits, k, mx * c.h + hh, my * c.v + v, &mut eobrun, &mut pred)?;
                    }
                }
            }
        }
    }
    Ok(())
}
