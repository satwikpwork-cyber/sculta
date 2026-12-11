//! A small SVG reader for engraving art: filled shapes to closed 2D outlines.
//!
//! Reads `path` (every command, arcs included), `polygon`, `polyline`, `rect` (with `rx`/`ry`),
//! `circle` and `ellipse`, with `transform` on them and on enclosing `g` groups
//! (`matrix`, `translate`, `scale`, `rotate`, `skewX`, `skewY`). Skips `defs`, `clipPath`,
//! `mask`, `symbol`, `pattern`, `marker`, `style` and `title` content. Text must be converted to
//! paths first (Inkscape: Object to Path). Coordinates stay in SVG units, y down.

type Pt = (f64, f64);
type Mat = [f64; 6]; // a b c d e f: x' = a x + c y + e, y' = b x + d y + f

const ID: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(m: &Mat, n: &Mat) -> Mat {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

fn apply(m: &Mat, p: Pt) -> Pt {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

/// Number scanner that handles SVG's compact forms: `1.5.3`, `1-2`, `1e-3`.
struct Nums<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Nums<'a> {
    fn new(s: &'a str) -> Self {
        Nums { s: s.as_bytes(), i: 0 }
    }
    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn at_number(&mut self) -> bool {
        self.skip_sep();
        self.i < self.s.len() && matches!(self.s[self.i], b'0'..=b'9' | b'.' | b'-' | b'+')
    }
    fn num(&mut self) -> Result<f64, String> {
        self.skip_sep();
        let st = self.i;
        if self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+') {
            self.i += 1;
        }
        let mut dot = false;
        while self.i < self.s.len() {
            match self.s[self.i] {
                b'0'..=b'9' => self.i += 1,
                b'.' if !dot => {
                    dot = true;
                    self.i += 1;
                }
                b'e' | b'E' => {
                    self.i += 1;
                    if self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+') {
                        self.i += 1;
                    }
                    while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                    break;
                }
                _ => break,
            }
        }
        std::str::from_utf8(&self.s[st..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| format!("bad number near '{}'", String::from_utf8_lossy(&self.s[st..(st + 12).min(self.s.len())])))
    }
    /// Arc flags may be written without separators (`a1 1 0 00 1 1`).
    fn flag(&mut self) -> Result<bool, String> {
        self.skip_sep();
        match self.s.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => Err("bad arc flag".into()),
        }
    }
}

fn parse_transform(t: &str) -> Result<Mat, String> {
    let mut m = ID;
    let mut rest = t.trim();
    while !rest.is_empty() {
        let open = rest.find('(').ok_or("bad transform")?;
        let close = rest.find(')').ok_or("bad transform")?;
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let mut nums = Nums::new(&rest[open + 1..close]);
        let mut a = Vec::new();
        while nums.at_number() {
            a.push(nums.num()?);
        }
        let g = |k: usize, d: f64| a.get(k).copied().unwrap_or(d);
        let n: Mat = match name {
            "matrix" if a.len() == 6 => [a[0], a[1], a[2], a[3], a[4], a[5]],
            "translate" => [1.0, 0.0, 0.0, 1.0, g(0, 0.0), g(1, 0.0)],
            "scale" => [g(0, 1.0), 0.0, 0.0, g(1, g(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let (s, c) = g(0, 0.0).to_radians().sin_cos();
                let (cx, cy) = (g(1, 0.0), g(2, 0.0));
                mul(&mul(&[1.0, 0.0, 0.0, 1.0, cx, cy], &[c, s, -s, c, 0.0, 0.0]), &[1.0, 0.0, 0.0, 1.0, -cx, -cy])
            }
            "skewX" => [1.0, 0.0, g(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, g(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => return Err(format!("unknown transform '{name}'")),
        };
        m = mul(&m, &n);
        rest = rest[close + 1..].trim();
    }
    Ok(m)
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut search = 0;
    while let Some(p) = tag[search..].find(name) {
        let at = search + p;
        let before_ok = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = tag[at + name.len()..].trim_start();
        if before_ok && rest.starts_with('=') {
            let rest = rest[1..].trim_start();
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                let end = rest[1..].find(q)?;
                return Some(&rest[1..1 + end]);
            }
        }
        search = at + name.len();
    }
    None
}

fn num_attr(tag: &str, name: &str) -> Result<f64, String> {
    match attr(tag, name) {
        None => Ok(0.0),
        Some(v) => {
            let v = v.trim().trim_end_matches("px").trim_end_matches("mm");
            v.parse().map_err(|_| format!("bad {name}='{v}'"))
        }
    }
}

fn ellipse_pts(cx: f64, cy: f64, rx: f64, ry: f64, segs: usize) -> Vec<Pt> {
    let n = (segs * 4).max(12);
    (0..n)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / n as f64;
            (cx + rx * t.cos(), cy + ry * t.sin())
        })
        .collect()
}

/// Flatten SVG path data into closed loops (open subpaths are closed, as filling does).
///
/// # Errors
/// Malformed path data.
pub fn path_loops(d: &str, segs: usize) -> Result<Vec<Vec<Pt>>, String> {
    let segs = segs.clamp(2, 128);
    let mut loops: Vec<Vec<Pt>> = Vec::new();
    let mut cur: Vec<Pt> = Vec::new();
    let mut p: Pt = (0.0, 0.0);
    let mut start: Pt = (0.0, 0.0);
    let mut last_ctrl: Option<(char, Pt)> = None;
    let mut nums = Nums::new(d);
    let mut cmd = ' ';
    let bytes = d.as_bytes();
    let flush = |cur: &mut Vec<Pt>, loops: &mut Vec<Vec<Pt>>| {
        if cur.len() >= 3 {
            loops.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
    };
    loop {
        nums.skip_sep();
        if nums.i >= bytes.len() {
            break;
        }
        let c = bytes[nums.i] as char;
        if c.is_ascii_alphabetic() {
            cmd = c;
            nums.i += 1;
        } else if cmd == ' ' {
            return Err("path data must start with a command".into());
        } else if cmd == 'M' {
            cmd = 'L';
        } else if cmd == 'm' {
            cmd = 'l';
        }
        let rel = cmd.is_ascii_lowercase();
        let off = if rel { p } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            'Z' => {
                flush(&mut cur, &mut loops);
                p = start;
                last_ctrl = None;
                continue;
            }
            'M' => {
                flush(&mut cur, &mut loops);
                let x = nums.num()? + off.0;
                let y = nums.num()? + off.1;
                p = (x, y);
                start = p;
                cur.push(p);
                last_ctrl = None;
                continue;
            }
            'L' => {
                p = (nums.num()? + off.0, nums.num()? + off.1);
                cur.push(p);
                last_ctrl = None;
            }
            'H' => {
                p = (nums.num()? + off.0, p.1);
                cur.push(p);
                last_ctrl = None;
            }
            'V' => {
                p = (p.0, nums.num()? + off.1);
                cur.push(p);
                last_ctrl = None;
            }
            u @ ('C' | 'S') => {
                let c1 = if u == 'C' {
                    (nums.num()? + off.0, nums.num()? + off.1)
                } else {
                    match last_ctrl {
                        Some(('C', q)) => (2.0 * p.0 - q.0, 2.0 * p.1 - q.1),
                        _ => p,
                    }
                };
                let c2 = (nums.num()? + off.0, nums.num()? + off.1);
                let e = (nums.num()? + off.0, nums.num()? + off.1);
                for k in 1..=segs {
                    let t = k as f64 / segs as f64;
                    let mt = 1.0 - t;
                    let w = [mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t];
                    cur.push((
                        w[0] * p.0 + w[1] * c1.0 + w[2] * c2.0 + w[3] * e.0,
                        w[0] * p.1 + w[1] * c1.1 + w[2] * c2.1 + w[3] * e.1,
                    ));
                }
                last_ctrl = Some(('C', c2));
                p = e;
            }
            u @ ('Q' | 'T') => {
                let c1 = if u == 'Q' {
                    (nums.num()? + off.0, nums.num()? + off.1)
                } else {
                    match last_ctrl {
                        Some(('Q', q)) => (2.0 * p.0 - q.0, 2.0 * p.1 - q.1),
                        _ => p,
                    }
                };
                let e = (nums.num()? + off.0, nums.num()? + off.1);
                for k in 1..=segs {
                    let t = k as f64 / segs as f64;
                    let mt = 1.0 - t;
                    cur.push((
                        mt * mt * p.0 + 2.0 * mt * t * c1.0 + t * t * e.0,
                        mt * mt * p.1 + 2.0 * mt * t * c1.1 + t * t * e.1,
                    ));
                }
                last_ctrl = Some(('Q', c1));
                p = e;
            }
            'A' => {
                let mut rx = nums.num()?.abs();
                let mut ry = nums.num()?.abs();
                let phi = nums.num()?.to_radians();
                let large = nums.flag()?;
                let sweep = nums.flag()?;
                let e = (nums.num()? + off.0, nums.num()? + off.1);
                last_ctrl = None;
                if rx < 1e-12 || ry < 1e-12 {
                    p = e;
                    cur.push(p);
                    continue;
                }
                // SVG 1.1 F.6.5: endpoint to centre parameterisation.
                let (sp, cp) = phi.sin_cos();
                let dx = (p.0 - e.0) / 2.0;
                let dy = (p.1 - e.1) / 2.0;
                let x1 = cp * dx + sp * dy;
                let y1 = -sp * dx + cp * dy;
                let lam = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
                if lam > 1.0 {
                    rx *= lam.sqrt();
                    ry *= lam.sqrt();
                }
                let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
                let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
                let mut co = if den > 0.0 { (num / den).max(0.0).sqrt() } else { 0.0 };
                if large == sweep {
                    co = -co;
                }
                let cx1 = co * rx * y1 / ry;
                let cy1 = -co * ry * x1 / rx;
                let cx = cp * cx1 - sp * cy1 + (p.0 + e.0) / 2.0;
                let cy = sp * cx1 + cp * cy1 + (p.1 + e.1) / 2.0;
                let ang = |ux: f64, uy: f64| uy.atan2(ux);
                let t1 = ang((x1 - cx1) / rx, (y1 - cy1) / ry);
                let mut dt = ang((-x1 - cx1) / rx, (-y1 - cy1) / ry) - t1;
                if sweep && dt < 0.0 {
                    dt += std::f64::consts::TAU;
                } else if !sweep && dt > 0.0 {
                    dt -= std::f64::consts::TAU;
                }
                let n = ((dt.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize * segs).max(2);
                for k in 1..=n {
                    let t = t1 + dt * k as f64 / n as f64;
                    let (st, ct) = t.sin_cos();
                    cur.push((cx + cp * rx * ct - sp * ry * st, cy + sp * rx * ct + cp * ry * st));
                }
                p = e;
            }
            other => return Err(format!("unknown path command '{other}'")),
        }
    }
    flush(&mut cur, &mut loops);
    Ok(loops)
}

/// Every filled outline in an SVG document (or in bare path data), in SVG units, y down.
///
/// # Errors
/// Malformed markup or path data, or no filled shapes.
pub fn svg_loops(src: &str, segs: usize) -> Result<Vec<Vec<Pt>>, String> {
    let trimmed = src.trim_start();
    if !trimmed.starts_with('<') {
        let loops = path_loops(trimmed, segs)?;
        if loops.is_empty() {
            return Err("path data holds no closed shape".into());
        }
        return Ok(loops);
    }
    let mut out: Vec<Vec<Pt>> = Vec::new();
    let mut stack: Vec<Mat> = vec![ID];
    let mut skip_depth = 0usize;
    const SKIP: [&str; 9] = ["defs", "clipPath", "mask", "symbol", "pattern", "marker", "style", "title", "metadata"];
    let mut i = 0;
    while let Some(open) = src[i..].find('<') {
        let at = i + open;
        if src[at..].starts_with("<!--") {
            i = at + src[at..].find("-->").map_or(src.len() - at, |e| e + 3);
            continue;
        }
        let close = at + src[at..].find('>').ok_or("unterminated tag")?;
        let tag = &src[at + 1..close];
        i = close + 1;
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let closing = tag.starts_with('/');
        let self_closing = tag.ends_with('/');
        let body = tag.trim_start_matches('/').trim_end_matches('/');
        let name = body.split(|c: char| c.is_ascii_whitespace()).next().unwrap_or("");
        let name = name.rsplit(':').next().unwrap_or(name);
        if SKIP.contains(&name) {
            if closing {
                skip_depth = skip_depth.saturating_sub(1);
            } else if !self_closing {
                skip_depth += 1;
            }
            continue;
        }
        if skip_depth > 0 {
            continue;
        }
        let parent = *stack.last().unwrap_or(&ID);
        if name == "g" || name == "svg" || name == "a" {
            if closing {
                if stack.len() > 1 {
                    stack.pop();
                }
            } else if !self_closing {
                let t = attr(body, "transform").map(parse_transform).transpose()?.unwrap_or(ID);
                stack.push(mul(&parent, &t));
            }
            continue;
        }
        if closing {
            continue;
        }
        if attr(body, "fill").is_some_and(|f| f.trim() == "none") {
            continue;
        }
        let m = mul(&parent, &attr(body, "transform").map(parse_transform).transpose()?.unwrap_or(ID));
        let loops: Vec<Vec<Pt>> = match name {
            "path" => path_loops(attr(body, "d").unwrap_or(""), segs)?,
            "polygon" | "polyline" => {
                let mut nums = Nums::new(attr(body, "points").unwrap_or(""));
                let mut pts = Vec::new();
                while nums.at_number() {
                    pts.push((nums.num()?, nums.num()?));
                }
                if pts.len() >= 3 { vec![pts] } else { vec![] }
            }
            "rect" => {
                let (x, y) = (num_attr(body, "x")?, num_attr(body, "y")?);
                let (w, h) = (num_attr(body, "width")?, num_attr(body, "height")?);
                let mut rx = num_attr(body, "rx")?;
                let mut ry = num_attr(body, "ry")?;
                if rx == 0.0 {
                    rx = ry;
                }
                if ry == 0.0 {
                    ry = rx;
                }
                rx = rx.min(w / 2.0);
                ry = ry.min(h / 2.0);
                if w <= 0.0 || h <= 0.0 {
                    vec![]
                } else if rx <= 0.0 {
                    vec![vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]]
                } else {
                    let mut pts = Vec::new();
                    let corners = [(x + w - rx, y + ry, -90.0), (x + w - rx, y + h - ry, 0.0), (x + rx, y + h - ry, 90.0), (x + rx, y + ry, 180.0)];
                    for (cx, cy, a0) in corners {
                        for k in 0..=segs {
                            let t = (a0 + 90.0 * k as f64 / segs as f64).to_radians();
                            pts.push((cx + rx * t.cos(), cy + ry * t.sin()));
                        }
                    }
                    vec![pts]
                }
            }
            "circle" => {
                let r = num_attr(body, "r")?;
                if r > 0.0 { vec![ellipse_pts(num_attr(body, "cx")?, num_attr(body, "cy")?, r, r, segs)] } else { vec![] }
            }
            "ellipse" => {
                let (rx, ry) = (num_attr(body, "rx")?, num_attr(body, "ry")?);
                if rx > 0.0 && ry > 0.0 { vec![ellipse_pts(num_attr(body, "cx")?, num_attr(body, "cy")?, rx, ry, segs)] } else { vec![] }
            }
            _ => vec![],
        };
        for l in loops {
            out.push(l.into_iter().map(|p| apply(&m, p)).collect());
        }
    }
    if out.is_empty() {
        return Err("the SVG holds no filled shapes (convert text and strokes to paths first)".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(l: &[Pt]) -> f64 {
        let mut a = 0.0;
        for i in 0..l.len() {
            let (p, q) = (l[i], l[(i + 1) % l.len()]);
            a += p.0 * q.1 - q.0 * p.1;
        }
        a / 2.0
    }

    #[test]
    fn path_commands_and_compact_numbers() {
        let l = path_loops("M0,0 h10 v10 H0 z m2-8 l6.0.0 0 6-6 0z", 8).unwrap();
        assert_eq!(l.len(), 2);
        assert!((area(&l[0]).abs() - 100.0).abs() < 1e-9);
        assert!((area(&l[1]).abs() - 36.0).abs() < 1e-9);
        // Two semicircle arcs make a full circle of radius 5.
        let c = path_loops("M0 5 A5 5 0 1 0 10 5 A5 5 0 1 0 0 5Z", 32).unwrap();
        assert!((area(&c[0]).abs() - std::f64::consts::PI * 25.0).abs() < 0.05);
        // Packed arc flags.
        assert!(path_loops("M0 5a5 5 0 1010 0a5 5 0 10-10 0z", 16).is_ok());
    }

    #[test]
    fn document_shapes_transforms_and_skips() {
        let svg = r#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<defs><rect width="999" height="999"/></defs>
<!-- a comment <rect width="5" height="5"/> -->
<g transform="translate(10,20) scale(2)">
  <rect x="0" y="0" width="5" height="5"/>
  <circle cx="20" cy="0" r="3"/>
</g>
<polygon points="0,0 4,0 0,3" transform="rotate(90)"/>
<rect width="4" height="4" fill="none"/>
</svg>"#;
        let l = svg_loops(svg, 16).unwrap();
        assert_eq!(l.len(), 3);
        assert!((area(&l[0]).abs() - 100.0).abs() < 1e-9);
        assert_eq!(l[0][0], (10.0, 20.0));
        assert!((area(&l[1]).abs() - std::f64::consts::PI * 36.0).abs() < 1.0);
        assert!((l[2][1].0 - 0.0).abs() < 1e-9 && (l[2][1].1 - 4.0).abs() < 1e-9);
    }
}
