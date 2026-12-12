//! Sculta-Pipe: Declarative pipeline modeling dialect (`name = prim(...) | op(...)`).
//!
//! Grammar overview:
//!   stmt  := ID '=' expr | expr
//!   expr  := pipe_item ('|' pipe_item)*
//!   item  := call | ID | scalar_expr | tuple | list
//!   call  := ID '(' [arg (',' arg)*] ')'
//!   arg   := [ID '='] expr

use sculta_core::boolean::BoolOp;
use sculta_core::math::{Aabb, Vec3};
use sculta_core::selector::{EdgeSelector, FaceSelector};
use sculta_core::{PolyMesh, Scene};
use std::collections::HashMap;
use std::sync::Arc;
use std::f64::consts::PI;

#[derive(Default)]
struct ArgNames {
    pos: Vec<Option<String>>,
    kw: HashMap<String, String>,
}

type ParsedCallArgs = (Vec<Val>, HashMap<String, Val>, ArgNames);

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Num(f64),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Eq,
    Pipe,
    Plus,
    Minus,
    Star,
    Percent,
    Slash,
    Newline,
    Eof,
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::Ident(s) => format!("identifier '{s}'"),
            Tok::Num(v) => format!("number '{v}'"),
            Tok::Str(s) => format!("string \"{s}\""),
            Tok::LParen => "'('".into(),
            Tok::RParen => "')'".into(),
            Tok::LBracket => "'['".into(),
            Tok::RBracket => "']'".into(),
            Tok::Comma => "','".into(),
            Tok::Eq => "'='".into(),
            Tok::Pipe => "'|'".into(),
            Tok::Plus => "'+'".into(),
            Tok::Minus => "'-'".into(),
            Tok::Star => "'*'".into(),
            Tok::Percent => "'%'".into(),
            Tok::Slash => "'/'".into(),
            Tok::Newline => "end of line".into(),
            Tok::Eof => "end of input".into(),
        }
    }
}

fn tokenize(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut line = 1usize;
    let mut depth = 0i32;

    while i < chars.len() {
        let c = chars[i];
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '\\' && i + 1 < chars.len() && chars[i + 1] == '\n' {
            i += 2;
            line += 1;
            continue;
        }
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '\n' {
            line += 1;
            i += 1;
            if depth == 0 {
                // Consume the entire contiguous run of whitespace/newlines/comments in O(N) total
                // time; if the next real character is '|', suppress the newline (multi-line pipe).
                while i < chars.len() {
                    if chars[i] == '\n' {
                        line += 1;
                        i += 1;
                    } else if chars[i] == ' ' || chars[i] == '\t' || chars[i] == '\r' {
                        i += 1;
                    } else if chars[i] == '#' {
                        while i < chars.len() && chars[i] != '\n' {
                            i += 1;
                        }
                    } else {
                        break;
                    }
                }
                if i < chars.len() && chars[i] == '|' {
                    continue;
                }
                out.push((Tok::Newline, line));
            }
            continue;
        }
        match c {
            '(' => {
                depth += 1;
                out.push((Tok::LParen, line));
                i += 1;
            }
            ')' => {
                depth -= 1;
                out.push((Tok::RParen, line));
                i += 1;
            }
            '[' => {
                depth += 1;
                out.push((Tok::LBracket, line));
                i += 1;
            }
            ']' => {
                depth -= 1;
                out.push((Tok::RBracket, line));
                i += 1;
            }
            ',' => {
                out.push((Tok::Comma, line));
                i += 1;
            }
            '=' => {
                out.push((Tok::Eq, line));
                i += 1;
            }
            '|' => {
                out.push((Tok::Pipe, line));
                i += 1;
            }
            '+' => {
                out.push((Tok::Plus, line));
                i += 1;
            }
            '-' => {
                out.push((Tok::Minus, line));
                i += 1;
            }
            '*' => {
                out.push((Tok::Star, line));
                i += 1;
            }
            '/' => {
                out.push((Tok::Slash, line));
                i += 1;
            }
            '%' => {
                out.push((Tok::Percent, line));
                i += 1;
            }
            ';' => {
                out.push((Tok::Newline, line));
                i += 1;
            }
            '"' | '\'' => {
                let q = c;
                i += 1;
                let mut s = String::new();
                while i < chars.len() && chars[i] != q {
                    s.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(format!("line {line}: unterminated string literal"));
                }
                i += 1;
                out.push((Tok::Str(s), line));
            }
            c if c.is_ascii_digit()
                || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) =>
            {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_digit()
                        || chars[i] == '.'
                        || chars[i] == 'e'
                        || chars[i] == 'E'
                        || ((chars[i] == '+' || chars[i] == '-')
                            && i > start
                            && (chars[i - 1] == 'e' || chars[i - 1] == 'E')))
                {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                let v: f64 = s
                    .parse()
                    .map_err(|_| format!("line {line}: invalid number '{s}'"))?;
                // `1e999` parses fine but overflows to inf, which would leak into geometry and exports.
                if !v.is_finite() {
                    return Err(format!(
                        "line {line}: non-finite number '{s}' (out of range)"
                    ));
                }
                out.push((Tok::Num(v), line));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                out.push((Tok::Ident(s), line));
            }
            _ => return Err(format!("line {line}: unexpected character '{c}'")),
        }
    }
    out.push((Tok::Eof, line));
    Ok(out)
}

#[derive(Debug, Clone)]
enum Val {
    Num(f64),
    Bool(bool),
    Str(String),
    List(Vec<Val>),
    /// Shared with the scene part and the variable it came from, so reading a part into a
    /// boolean costs no copy of its mesh.
    Mesh(Arc<PolyMesh>),
}

impl Val {
    fn as_num(&self, ctx: &str) -> Result<f64, String> {
        match self {
            Val::Num(n) => Ok(*n),
            _ => Err(format!("{ctx}: expected number")),
        }
    }
    fn as_bool(&self, ctx: &str) -> Result<bool, String> {
        match self {
            Val::Bool(b) => Ok(*b),
            Val::Num(n) => Ok(*n != 0.0),
            _ => Err(format!("{ctx}: expected bool")),
        }
    }
    fn as_str(&self, ctx: &str) -> Result<&str, String> {
        match self {
            Val::Str(s) => Ok(s.as_str()),
            _ => Err(format!("{ctx}: expected string")),
        }
    }
    fn as_vec3(&self, ctx: &str) -> Result<Vec3, String> {
        match self {
            Val::List(v) if v.len() == 3 => Ok(Vec3::new(
                v[0].as_num(ctx)?,
                v[1].as_num(ctx)?,
                v[2].as_num(ctx)?,
            )),
            _ => Err(format!("{ctx}: expected 3-tuple (x, y, z)")),
        }
    }
    fn as_rgba(&self, ctx: &str) -> Result<[f32; 4], String> {
        match self {
            Val::List(v) if v.len() == 3 => Ok([
                v[0].as_num(ctx)? as f32,
                v[1].as_num(ctx)? as f32,
                v[2].as_num(ctx)? as f32,
                1.0,
            ]),
            Val::List(v) if v.len() == 4 => Ok([
                v[0].as_num(ctx)? as f32,
                v[1].as_num(ctx)? as f32,
                v[2].as_num(ctx)? as f32,
                v[3].as_num(ctx)? as f32,
            ]),
            _ => Err(format!(
                "{ctx}: expected RGB (r, g, b) or RGBA (r, g, b, a) tuple"
            )),
        }
    }
    fn as_vec3_list(&self, ctx: &str) -> Result<Vec<Vec3>, String> {
        match self {
            Val::List(v) if v.len() == 3 && matches!(v[0], Val::Num(_)) => {
                Ok(vec![self.as_vec3(ctx)?])
            }
            Val::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(it.as_vec3(ctx)?);
                }
                Ok(out)
            }
            _ => Err(format!("{ctx}: expected (x,y,z) or [(x,y,z), ...]")),
        }
    }
    fn as_vec2_list(&self, ctx: &str) -> Result<Vec<(f64, f64)>, String> {
        match self {
            Val::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    match it {
                        Val::List(p) if p.len() == 2 => {
                            out.push((p[0].as_num(ctx)?, p[1].as_num(ctx)?));
                        }
                        _ => return Err(format!("{ctx}: expected list of (a, b) pairs")),
                    }
                }
                Ok(out)
            }
            _ => Err(format!("{ctx}: expected list of (a, b) pairs")),
        }
    }
    fn as_mesh(&self, ctx: &str) -> Result<PolyMesh, String> {
        match self {
            Val::Mesh(m) => Ok((**m).clone()),
            _ => Err(format!("{ctx}: expected mesh")),
        }
    }
}

const MAX_PARSE_DEPTH: usize = 128;
const MAX_BATCH_POINTS: usize = 512;

/// Every item of a non-empty list as a mesh (a list piped or passed where a mesh is expected).
/// The target and settings of `drape()`.
fn drape_settings(first: Option<&Val>, kw: &HashMap<String, Val>, ctx: &str) -> Result<(PolyMesh, sculta_core::relief::drape::Drape), String> {
    use sculta_core::relief::drape::{Drape, Mode};
    let target = first
        .or_else(|| kw.get("target"))
        .or_else(|| kw.get("on"))
        .ok_or(format!("{ctx}: missing the target surface (a mesh)"))?
        .as_mesh(ctx)?;
    let axis_of = |v: &Val| -> Result<Vec3, String> {
        match v {
            Val::Str(a) => match a.to_ascii_lowercase().as_str() {
                "x" => Ok(Vec3::new(1.0, 0.0, 0.0)),
                "y" => Ok(Vec3::new(0.0, 1.0, 0.0)),
                "z" => Ok(Vec3::new(0.0, 0.0, 1.0)),
                other => Err(format!("{ctx}: axis must be \"x\", \"y\", \"z\" or a vector, got \"{other}\"")),
            },
            other => other.as_vec3(ctx),
        }
    };
    let mode = if let Some(a) = kw.get("axis") {
        if kw.contains_key("dir") {
            return Err(format!("{ctx}: give dir= (project) or axis= (around an axis), not both"));
        }
        Mode::Radial {
            axis: axis_of(a)?,
            angle_deg: kw.get("angle").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0),
            inside: kw.get("inside").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
        }
    } else {
        if kw.contains_key("angle") || kw.contains_key("inside") {
            return Err(format!("{ctx}: angle= and inside= need axis= (drape around an axis)"));
        }
        Mode::Project { dir: kw.get("dir").map(axis_of).transpose()?.map_or(Vec3::new(0.0, 0.0, -1.0), |d| d) }
    };
    let bb = target.aabb();
    let origin = kw.get("at").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or((bb.min + bb.max) * 0.5);
    let step = kw.get("step").map(|v| v.as_num(ctx)).transpose()?;
    Ok((target, Drape { mode, origin, step }))
}

/// Image tracing options shared by `trace()` and `silhouette()`.
fn trace_opts(kw: &HashMap<String, Val>, ctx: &str) -> Result<sculta_core::relief::trace::Opts, String> {
    use sculta_core::relief::trace::{Ink, Opts};
    let mut o = Opts::default();
    let num = |k: &str| kw.get(k).map(|v| v.as_num(ctx)).transpose();
    if let Some(v) = num("detail")? {
        if !(16.0..=4096.0).contains(&v) {
            return Err(format!("{ctx}: detail must be 16..4096 pixels"));
        }
        o.detail = v as usize;
    }
    if let Some(v) = num("threshold")? {
        if !(0.0..=1.0).contains(&v) {
            return Err(format!("{ctx}: threshold must be 0..1"));
        }
        o.threshold = Some(v);
    }
    if let Some(v) = kw.get("ink") {
        o.ink = match v.as_str(ctx)? {
            "auto" => Ink::Auto,
            "dark" | "black" => Ink::Dark,
            "light" | "white" => Ink::Light,
            other => return Err(format!("{ctx}: ink must be \"auto\", \"dark\" or \"light\", got \"{other}\"")),
        };
    }
    if let Some(v) = kw.get("adaptive") {
        o.adaptive = v.as_bool(ctx)?;
    }
    for (k, slot) in [("blur", &mut o.blur), ("simplify", &mut o.simplify), ("speckle", &mut o.speckle)] {
        if let Some(v) = num(k)? {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{ctx}: {k} must be >= 0"));
            }
            *slot = v;
        }
    }
    Ok(o)
}

/// A point list with 2D `(x, y)` or 3D `(x, y, z)` points.
fn point_list(v: &Val, ctx: &str) -> Result<Vec<Vec3>, String> {
    match v {
        Val::List(items) => items
            .iter()
            .map(|it| match it {
                Val::List(c) if c.len() == 2 => Ok(Vec3::new(c[0].as_num(ctx)?, c[1].as_num(ctx)?, 0.0)),
                other => other.as_vec3(ctx),
            })
            .collect(),
        _ => Err(format!("{ctx}: expected a list of points")),
    }
}

fn mesh_list(items: Vec<Val>, ctx: &str) -> Result<Vec<PolyMesh>, String> {
    if items.is_empty() {
        return Err(format!("{ctx}: expected mesh, got an empty list"));
    }
    if items.len() > MAX_BATCH_POINTS {
        return Err(format!(
            "{ctx}: list of {} meshes exceeds limit ({MAX_BATCH_POINTS})",
            items.len()
        ));
    }
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| match v {
            Val::Mesh(m) => Ok(Arc::unwrap_or_clone(m)),
            _ => Err(format!("{ctx}: expected mesh or list of meshes (item {i} is not a mesh)")),
        })
        .collect()
}
const MAX_COMP_ITERS: usize = 512;
const MAX_TOTAL_COMP_STEPS: usize = 8192;
const MAX_MACRO_DEPTH: usize = 16;
const MAX_MACRO_CALLS: usize = 2048;

/// Count-like arguments (segs, levels, n, degree) must be whole non-negative integers.
fn whole_count(v: f64, ctx: &str) -> Result<usize, String> {
    if v.is_finite() && v >= 0.0 && v.fract() == 0.0 && v <= 1.0e9 {
        Ok(v as usize)
    } else {
        Err(format!(
            "{ctx}: count arguments (segs, levels, n, degree) must be whole numbers >= 0 (got {v})"
        ))
    }
}

/// Whole signed integer helper for `range(start, stop, step)` bounds.
fn whole_int(v: f64, ctx: &str) -> Result<i64, String> {
    if v.is_finite() && v.fract() == 0.0 && v.abs() <= 1.0e9 {
        Ok(v as i64)
    } else {
        Err(format!(
            "{ctx}: range bounds/step must be finite whole integers (got {v})"
        ))
    }
}

/// Orients a z-axis primitive (cyl/cone/pipe) along `axis=` x, y or z in any case (default z).
/// Any other value is an error, never a silent z.
fn orient_along_axis(m: &mut PolyMesh, axis: Option<&Val>, ctx: &str) -> Result<(), String> {
    match axis {
        None => {}
        Some(Val::Str(s)) => match s.to_lowercase().as_str() {
            "x" => m.rotate_deg(0.0, 90.0, 0.0),
            "y" => m.rotate_deg(90.0, 0.0, 0.0),
            "z" => {}
            _ => return Err(format!("{ctx}: invalid axis '{s}' (use x, y, z)")),
        },
        // A bare x, y or z that names a variable or part arrives here as that value.
        Some(v) => {
            let got = match v {
                Val::Num(n) => n.to_string(),
                Val::Bool(b) => b.to_string(),
                Val::List(_) => "a list".into(),
                _ => "a mesh".into(),
            };
            return Err(format!("{ctx}: invalid axis: got {got}, not x, y or z (quote the axis if a variable or part has that name)"));
        }
    }
    Ok(())
}

fn check_finite(v: f64, ctx: &str) -> Result<f64, String> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(format!("{ctx}: non-finite numeric result ({v})"))
    }
}

/// The axis of radial and deform, given by keyword or position: z when absent, else the first
/// letter of a string, as mirror and align read it; the kernel refuses a letter other than x, y or
/// z. Any other value used to mean z.
fn axis_letter(v: Option<&Val>, ctx: &str) -> Result<char, String> {
    let got = match v {
        None => return Ok('z'),
        Some(Val::Str(s)) => {
            return s
                .chars()
                .next()
                .ok_or_else(|| format!("{ctx}: invalid axis '' (use x, y, z)"))
        }
        // A bare x, y or z that names a variable or part arrives here as that value.
        Some(Val::Num(n)) => n.to_string(),
        Some(Val::Bool(b)) => b.to_string(),
        Some(Val::List(_)) => "a list".to_string(),
        Some(Val::Mesh(_)) => "a mesh".to_string(),
    };
    Err(format!("{ctx}: invalid axis: got {got}, not x, y or z (quote the axis if a variable or part has that name)"))
}

/// A result of `-0.0` becomes `0.0`, so it never prints or exports as `-0`.
fn no_negative_zero(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// Result of a new maths function: an error if not finite (as `sqrt`), and `0.0` for `-0.0`.
fn finite_result(v: f64, ctx: &str) -> Result<Val, String> {
    Ok(Val::Num(no_negative_zero(check_finite(v, ctx)?)))
}

/// `a % b` as in Python: the remainder takes the sign of `b`, so `-1 % 3` is 2. `None` when `b` is 0.
fn floored_rem(a: f64, b: f64) -> Option<f64> {
    if b == 0.0 {
        return None;
    }
    let r = a % b;
    let r = if r != 0.0 && (r < 0.0) != (b < 0.0) {
        r + b
    } else {
        r
    };
    Some(no_negative_zero(r))
}

/// SplitMix64 finaliser: every input bit affects every output bit.
fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A `rand` argument must be a whole number within 2^32. Platform maths (`sin`, `cos`, `atan2`, `pow`)
/// can differ in the last bit between native and WASM; below 2^32 that cannot turn one whole number into
/// another, so such a value passed straight in fails on at least one target (from 2^52 up every double is
/// whole). A whole number computed from it (`round`, a subtraction) can still differ between targets.
/// The message leaves the value out: the targets print it with different digits.
fn rand_arg(v: f64, arg: &str, ctx: &str) -> Result<f64, String> {
    if v.fract() == 0.0 && v.abs() <= 4_294_967_296.0 {
        Ok(v)
    } else {
        Err(format!("{ctx}: {arg} must be a whole number from -2^32 to 2^32, such as a loop index or a literal seed"))
    }
}

/// `rand(i, seed)`: a number in `[0, 1)` fixed by its two arguments. There is no generator state,
/// so the same arguments give the same number on every run and platform, whatever the call order.
fn seeded_rand(i: f64, seed: f64) -> f64 {
    let h = mix64(no_negative_zero(i).to_bits() ^ mix64(no_negative_zero(seed).to_bits()));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

fn edit_distance(a: &str, b: &str) -> usize {
    let ab: Vec<char> = a.chars().collect();
    let bb: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=bb.len()).collect();
    let mut curr = vec![0usize; bb.len() + 1];
    for (i, &ca) in ab.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in bb.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bb.len()]
}

fn check_allowed_kwargs(
    kw: &HashMap<String, Val>,
    allowed: &[&str],
    ctx: &str,
) -> Result<(), String> {
    if kw.is_empty() {
        return Ok(());
    }
    let mut unknown: Vec<&str> = kw
        .keys()
        .map(|k| k.as_str())
        .filter(|k| !allowed.contains(k))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    let first = unknown[0];
    let suggestion = allowed
        .iter()
        .map(|&cand| (edit_distance(first, cand), cand))
        .filter(|&(d, _)| d <= 2)
        .min_by_key(|&(d, _)| d)
        .map(|(_, cand)| format!(" — did you mean '{cand}'?"))
        .unwrap_or_default();
    if allowed.is_empty() {
        Err(format!(
            "{ctx}: unknown keyword argument '{first}' (accepts positional arguments only)"
        ))
    } else {
        Err(format!(
            "{ctx}: unknown keyword argument '{first}'{suggestion} (valid: {})",
            allowed.join(", ")
        ))
    }
}

fn warn_if_clamped(
    scene: &mut Scene,
    op: &str,
    param: &str,
    requested: usize,
    lo: usize,
    hi: usize,
) {
    if requested < lo || requested > hi {
        let clamped = requested.clamp(lo, hi);
        scene.push_warning(format!(
            "{op}: {param}={requested} clamped to {clamped} (supported range {lo}..={hi})"
        ));
    }
}

/// Maximum number of positional arguments each function accepts.
fn max_call_positional(name: &str) -> Option<usize> {
    Some(match name {
        "sqrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "abs" | "deg" | "rad" => 1,
        "atan2" => 2,
        "floor" | "ceil" | "round" => 1,
        "pow" | "rand" => 2,
        "clamp" => 3,
        "bezier" => 2,
        "spiral" => 3,
        "scroll" => 3,
        "wire" => 2,
        "beads" => 2,
        "trace" => 2,
        "silhouette" => 3,
        "filigree" => 2,
        "nurbs" | "bspline" => 3,
        "clearance" | "section" => 2,
        "features" | "facts" => 1,
        "checkpoint" | "rollback" | "del" | "remove" | "units" | "unit" => 1,
        "undo" => 0,
        "box" => 3,
        "cyl" | "cylinder" | "prism" => 4,
        "cone" | "frustum" => 4,
        "sphere" => 2,
        "torus" => 3,
        "revolve" => 2,
        "arc_tube" => 7,
        "tube" => 3,
        "extrude2d" => 3,
        "pipe" | "hollow_cyl" => 5,
        "loft" => 3,
        "sheet" => 3,
        "thread" | "helix" => 5,
        "sweep" => 2,
        "text3d" | "text" => 3,
        "svg" => 3,
        "heightmap" | "relief" => 3,
        "gear" => 5,
        "gem" => 3,
        "gems" => 1,
        "gem_overlap" => 2,
        "distribute" => 2,
        "instance_faces" => 2,
        "relax" => 1,
        "size_curve" | "ring_size" => 1,
        "curve_length" => 1,
        "weight" => 1,
        "design_report" => 0,
        "cutter" | "cutters" | "prongs" | "microprongs" | "microprong" | "auto_prongs" => 1,
        "load_scene" | "load_solid" => 2,
        "load" | "import" => 2,
        "pivot" => 2,
        "smooth" => 3,
        "flat" => 1,
        "between" => 2,
        "tangents" => 4,
        "decal_anchor" | "anchor" => 6,
        _ => return None,
    })
}

/// Most positional arguments each pipeline op reads (not counting the piped mesh).
fn max_pipe_positional(op_name: &str) -> Option<usize> {
    Some(match op_name {
        "add" | "union" | "cut" | "sub" | "diff" | "intersect" => 1,
        "bevel" => 3,
        "shell" | "extrude" | "subsurf" | "subdiv" => 2,
        "inset" => 3,
        "move" | "translate" | "rot" | "rotate" | "scale" => 3,
        "color" => 4,
        "align_z0" => 1,
        "align" => 3,
        "on" | "place_on" => 2,
        "mat" | "material" => 5,
        "mirror" => 2,
        "pattern_linear" | "array" | "pattern_radial" | "radial" => 3,
        "decimate" | "lod" | "remesh" | "group" => 1,
        "flat" => 0,
        "pivot" => 1,
        "smooth" | "unwrap" | "uv" => 2,
        "tangents" => 3,
        "decal_anchor" | "anchor" => 6,
        "vcolor" | "bake_color" => 1,
        "solidify" | "deform" | "bisect" => 3,
        "blend" | "blend_cut" | "blend_intersect" | "offset" => 1,
        "drape" => 1,
        "wrap" => 3,
        _ => return None,
    })
}

fn check_positional_count(
    n: usize,
    max: Option<usize>,
    allowed_kw: Option<&[&str]>,
    ctx: &str,
) -> Result<(), String> {
    let Some(max) = max else { return Ok(()) };
    if n <= max {
        return Ok(());
    }
    let kws = match allowed_kw {
        Some(k) if !k.is_empty() => format!("; keywords: {}", k.join(", ")),
        _ => String::new(),
    };
    Err(format!(
        "{ctx}: takes at most {max} positional argument(s), got {n}{kws}"
    ))
}

/// `slots` names the parameter each positional argument fills, in order. Fails when there are more
/// positional arguments than slots, or when a filled slot's parameter is also given by keyword. Such
/// an argument used to be ignored: deform("curve", path=p, "x") warped along z.
fn check_positional_slots(
    n: usize,
    slots: &[&str],
    kw: &HashMap<String, Val>,
    ctx: &str,
) -> Result<(), String> {
    if n > slots.len() {
        return Err(format!(
            "{ctx}: takes at most {} positional argument(s) ({}), got {n}",
            slots.len(),
            slots.join(", ")
        ));
    }
    match slots[..n].iter().find(|s| kw.contains_key(**s)) {
        Some(s) => Err(format!(
            "{ctx}: parameter '{s}' passed both positionally and by keyword (positional order: {})",
            slots.join(", ")
        )),
        None => Ok(()),
    }
}

const CALL_NAMES: &[&str] = &[
    "box",
    "cyl",
    "cylinder",
    "prism",
    "cone",
    "frustum",
    "sphere",
    "torus",
    "revolve",
    "arc_tube",
    "tube",
    "extrude2d",
    "pipe",
    "hollow_cyl",
    "loft",
    "sheet",
    "thread",
    "helix",
    "sweep",
    "text3d",
    "spiral",
    "scroll",
    "wire",
    "beads",
    "filigree",
    "svg",
    "heightmap",
    "trace",
    "silhouette",
    "relief",
    "text",
    "gear",
    "gem",
    "gems",
    "gem_overlap",
    "distribute",
    "instance_faces",
    "relax",
    "size_curve",
    "ring_size",
    "curve_length",
    "weight",
    "design_report",
    "cutter",
    "cutters",
    "prongs",
    "microprongs",
    "microprong",
    "auto_prongs",
    "load",
    "import",
    "load_scene",
    "load_solid",
    "bezier",
    "nurbs",
    "bspline",
    "clearance",
    "section",
    "features",
    "facts",
    "checkpoint",
    "rollback",
    "undo",
    "units",
    "unit",
    "del",
    "remove",
    "group",
    "inst",
    "instance",
    "between",
    "tangents",
    "decal_anchor",
    "anchor",
    "sqrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "abs",
    "deg",
    "rad",
    "floor",
    "ceil",
    "round",
    "min",
    "max",
    "clamp",
    "pow",
    "rand",
];

const PIPE_OP_NAMES: &[&str] = &[
    "add",
    "union",
    "cut",
    "sub",
    "diff",
    "intersect",
    "bevel",
    "shell",
    "extrude",
    "inset",
    "subsurf",
    "subdiv",
    "move",
    "translate",
    "rot",
    "rotate",
    "scale",
    "align_z0",
    "align",
    "on",
    "place_on",
    "mat",
    "material",
    "color",
    "mirror",
    "pattern_linear",
    "array",
    "pattern_radial",
    "radial",
    "decimate",
    "lod",
    "smooth",
    "flat",
    "solidify",
    "deform",
    "unwrap",
    "uv",
    "tangents",
    "decal_anchor",
    "anchor",
    "vcolor",
    "bake_color",
    "remesh",
    "bisect",
    "pivot",
    "group",
    "blend",
    "blend_cut",
    "blend_intersect",
    "offset",
    "wrap",
    "drape",
];

/// " — did you mean 'x'?" for the closest known name, plus the full list of accepted names.
fn unknown_name_hint(name: &str, known: &[&str]) -> String {
    let lower = name.to_lowercase();
    let best = known.iter().map(|k| (edit_distance(&lower, k), *k)).min();
    let suggestion = match best {
        Some((d, k)) if d <= 2.max(name.len() / 3) => format!(" (did you mean '{k}'?)"),
        _ => String::new(),
    };
    format!("{suggestion}; accepted: {}", known.join(", "))
}

/// Append a compact 1-line usage signature when a progressive-topic op fails so agents can self-correct without an extra `inspect(topic=...)` turn.
fn attach_topic_usage_hint(name: &str, err: String) -> String {
    if let Some(usage) = crate::op_usage_hint(name) {
        if !err.contains("usage:") {
            return format!("{err} (usage: {usage})");
        }
    }
    err
}

fn is_reserved_constant(name: &str) -> bool {
    matches!(name, "true" | "True" | "false" | "False" | "pi" | "PI")
}

fn is_bare_selector_kw(id: &str) -> bool {
    matches!(
        id,
        "vertical"
            | "horizontal"
            | "top_rim"
            | "bottom_rim"
            | "outer_rim"
            | "rim"
            | "sharp"
            | "seam"
            | "cut_rim"
            | "boundary"
            | "all"
            | "top"
            | "bottom"
            | "front"
            | "back"
            | "left"
            | "right"
            | "sides"
            | "side"
            | "x"
            | "y"
            | "z"
            | "min"
            | "center"
            | "mid"
            | "max"
    )
}

fn is_builtin_name(name: &str) -> bool {
    CALL_NAMES.contains(&name)
        || PIPE_OP_NAMES.contains(&name)
        || matches!(name, "def" | "for" | "in" | "range")
        || is_reserved_constant(name)
}

fn allowed_call_kwargs(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "sqrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "abs" | "deg" | "rad" => &["x"],
        "atan2" => &["y", "x"],
        "floor" | "ceil" | "round" => &["x"],
        "min" | "max" => &[],
        "clamp" => &["x", "lo", "hi"],
        "pow" => &["base", "exp"],
        "rand" => &["i", "seed"],
        "bezier" => &["points", "pts", "segs", "segments"],
        "spiral" => &["r0", "r1", "turns", "segs", "at", "rot"],
        "scroll" => &["w", "width", "size", "turns", "kind", "segs", "at", "rot"],
        "wire" => &["path", "paths", "r", "radius", "r_end", "strands", "twist", "pitch", "closed", "k", "res"],
        "beads" => &["path", "d", "diameter", "spacing", "closed", "k", "res"],
        "trace" => &["src", "file", "size", "mode", "ink", "threshold", "adaptive", "blur", "simplify", "speckle", "detail", "at", "rot"],
        "silhouette" => &["src", "file", "size", "depth", "d", "ink", "threshold", "adaptive", "blur", "simplify", "speckle", "detail", "rot", "rotate", "at", "center", "z0"],
        "filigree" => &["outline", "motif", "size", "wire", "frame", "rim", "strands", "granules", "k", "res"],
        "nurbs" | "bspline" => &[
            "points", "pts", "degree", "deg", "segs", "segments", "weights",
        ],
        "clearance" => &["a", "b"],
        "section" => &["part", "p", "z"],
        "features" | "facts" => &["part", "p"],
        "checkpoint" | "rollback" | "del" | "remove" => &["name", "tag"],
        "group" => &["path", "name", "parts", "children"],
        "inst" | "instance" => &[
            "part", "mesh", "proto", "at", "pos", "rot", "rotate", "scale", "group", "parent",
            "name",
        ],
        "units" | "unit" => &["name", "unit"],
        "undo" => &[],
        "box" => &["sx", "x", "w", "width", "sy", "y", "d", "depth", "sz", "z", "h", "height", "rot", "rotate", "at", "center", "z0"],
        "cyl" | "cylinder" | "prism" => &["r", "radius", "h", "height", "len", "length", "segs", "segments", "sides", "axis", "rot", "rotate", "at", "center", "z0"],
        "cone" | "frustum" => &["r0", "r_bot", "r_bottom", "r1", "r_top", "h", "height", "segs", "segments", "axis", "rot", "rotate", "at", "center", "z0"],
        "sphere" => &["r", "radius", "segs", "segments", "rings", "rot", "rotate", "at", "center", "z0"],
        "torus" => &["R", "major", "r", "minor", "segs", "segments", "rings", "rot", "rotate", "at", "center", "z0"],
        "revolve" => &["profile", "points", "pts", "segs", "segments", "rot", "rotate", "at", "center", "z0"],
        "arc_tube" => &["center", "at", "rx", "r_x", "rz", "r_z", "start", "start_deg", "a0", "end", "end_deg", "a1", "r", "tube_r", "radius", "segs", "segments", "arc_segs", "rot", "rotate", "z0"],
        "tube" => &["points", "pts", "r", "radius", "segs", "segments", "closed", "rot", "rotate", "at", "center", "z0"],
        "extrude2d" => &["points", "pts", "z0", "z1", "holes", "rot", "rotate", "at", "center"],
        "pipe" | "hollow_cyl" => &["r_out", "ro", "outer", "r", "r_in", "ri", "inner", "h", "height", "len", "length", "segs", "segments", "axis", "rot", "rotate", "at", "center", "z0"],
        "loft" => &["sections", "profiles", "segs", "segments", "thickness", "t", "wall", "align", "exact", "rot", "rotate", "at", "center", "z0"],
        "sheet" => &["rows", "grid", "points", "pts", "thickness", "t", "wall", "wrap_u", "closed", "rot", "rotate", "at", "center", "z0"],
        "thread" | "helix" => &["r_minor", "r_min", "r_in", "r0", "r", "r_major", "r_maj", "r_out", "r1", "pitch", "p", "turns", "n", "segs", "segments", "rot", "rotate", "at", "center", "z0"],
        "sweep" => &["profile", "path", "closed", "scale_end", "taper", "twist", "twist_deg", "rot", "rotate", "at", "center", "z0"],
        "text3d" | "text" => &["text", "size", "h", "height", "depth", "d", "t", "rot", "rotate", "at", "center", "z0"],
        "svg" => &["src", "file", "path", "size", "depth", "d", "segs", "rot", "rotate", "at", "center", "z0"],
        "heightmap" | "relief" => &["src", "file", "path", "size", "depth", "d", "base", "invert", "res", "cells", "rot", "rotate", "at", "center", "z0"],
        "gear" => &["teeth", "z", "n", "module", "m", "h", "height", "pressure_angle", "pa", "bore", "bore_r", "rot", "rotate", "at", "center", "z0"],
        "gem" => &["cut", "size", "stone", "w", "width", "l", "length", "h", "depth", "ct", "rot", "rotate", "at", "center", "z0"],
        "gems" => &["part", "p"],
        "gem_overlap" => &["part", "p", "gap"],
        "distribute" => &[
            "gem", "path", "n", "count", "size", "sizes", "start", "end", "spacing", "gap", "tilt", "rot_x",
            "rotation", "rot_z", "offset", "loc_z", "up",
        ],
        "instance_faces" => &["part", "faces", "pivot"],
        "relax" => &["gems", "fixed", "surface", "spacing", "tether", "tolerance", "strength", "radius", "steps", "attract"],
        "size_curve" => &["size", "fmt", "format", "diameter", "d", "circumference", "start", "segs", "segments"],
        "ring_size" => &["size", "fmt", "format", "diameter", "d", "circumference", "part"],
        "weight" => &["part", "parts", "metal", "density"],
        "design_report" => &["metal", "density", "ring", "parts", "json"],
        "curve_length" => &["path"],
        "cutter" | "cutters" => &["gems", "hole", "handle", "seat", "curve_seat", "detail", "segs"],
        "prongs" => &[
            "gems", "n", "count", "d", "diameter", "top", "bottom", "position", "intersection",
            "alignment", "symmetry", "pivot", "bump", "taper", "detail", "segs",
        ],
        "microprongs" | "microprong" => &[
            "gems", "between", "side", "closed", "side_w", "side_l", "side_h", "wedge",
            "side_offset", "between_w", "between_l", "between_h", "between_wedge",
            "between_offset", "tilt", "rotation", "bevel_top", "bevel_bottom", "bevel_wedge",
            "segs", "path", "up", "channel", "channel_d", "channel_diameter", "channel_offset",
        ],
        "auto_prongs" => &[
            "gems", "size", "height", "gap", "max_gap", "merge", "uniformity", "step", "bump",
            "taper", "detail", "segs",
        ],
        "load_scene" | "load_solid" => &["path", "yup"],
        "load" | "import" => &["path", "file", "yup", "rot", "rotate", "at", "center", "z0"],
        "pivot" => &["mode", "at"],
        "smooth" => &["angle", "weighted"],
        "flat" => &[],
        "between" => &["a", "b"],
        "tangents" => &["mode", "origin", "at", "axis"],
        "decal_anchor" | "anchor" => &[
            "part", "name", "size", "at", "origin", "normal", "up", "mode",
        ],
        _ => return None,
    })
}

fn allowed_pipe_kwargs(op_name: &str) -> Option<&'static [&'static str]> {
    Some(match op_name {
        "add" | "union" | "cut" | "sub" | "diff" | "intersect" => &["other", "at"],
        "bevel" => &["edges", "w", "width", "r", "radius", "segs", "segments"],
        "shell" => &["t", "thickness", "wall", "open_top"],
        "extrude" => &["faces", "dist", "d"],
        "inset" => &["faces", "amt", "amount", "depth"],
        "subsurf" | "subdiv" => &["levels", "level", "n", "crease"],
        "move" | "translate" | "rot" | "rotate" | "scale" | "align_z0" | "flat" => &[],
        "color" => &["alpha", "opacity", "a", "faces", "tag"],
        "align" => &["axis", "mode", "val", "to"],
        "on" | "place_on" => &["base", "gap"],
        "mat" | "material" => &[
            "name",
            "color",
            "metallic",
            "m",
            "roughness",
            "r",
            "alpha",
            "opacity",
            "a",
            "emissive",
            "emissive_strength",
            "transmission",
            "ior",
            "double_sided",
            "dispersion",
            "thickness",
            "metal",
            "stone",
            "faces",
            "tag",
        ],
        "mirror" => &["axis", "union"],
        "pattern_linear" | "array" => &["count", "n", "step", "union"],
        "pattern_radial" | "radial" => &["count", "n", "r", "radius", "axis", "union"],
        "decimate" | "lod" => &["ratio", "faces", "target_faces"],
        "smooth" => &["angle", "weighted"],
        "pivot" => &["mode", "at"],
        "solidify" => &["t", "thickness", "offset", "open_top"],
        "deform" => &[
            "mode", "axis", "path", "corners", "angle", "factor", "subdivs",
        ],
        "unwrap" | "uv" => &["angle", "margin"],
        "tangents" => &["mode", "origin", "at", "axis"],
        "decal_anchor" | "anchor" => &["name", "size", "at", "origin", "normal", "up", "mode"],
        "vcolor" | "bake_color" => &[
            "color", "low", "high", "axis", "sun", "shadow", "ambient", "steps", "ao", "faces",
            "multiply",
        ],
        "remesh" => &["voxel_size", "size"],
        "blend" | "blend_cut" | "blend_intersect" => &["other", "k", "radius", "res", "sharp"],
        "offset" => &["d", "dist", "res", "sharp"],
        "wrap" => &["r", "radius", "at", "angle", "inside"],
        "drape" => &["target", "on", "dir", "axis", "at", "angle", "inside", "step"],
        "bisect" => &["normal", "offset", "clear_inner"],
        "group" => &["path", "name"],
        _ => return None,
    })
}

#[derive(Clone)]
struct MacroParam {
    name: String,
    default_range: Option<(usize, usize)>,
}

#[derive(Clone)]
struct MacroDef {
    params: Vec<MacroParam>,
    body_start: usize,
    body_end: usize,
}

struct Parser<'a> {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    depth: usize,
    stmts: usize,
    comp_steps: usize,
    macro_depth: usize,
    macro_calls: usize,
    scene: &'a mut Scene,
    vars: HashMap<String, Val>,
    macros: HashMap<String, MacroDef>,
    last_stmt_bare_selector: Option<(usize, String, String)>,
    pending_group: Option<String>,
    bool_read_depth: usize,
    consumed_reads: Vec<String>,
    refined_reads: Vec<String>,
    invariant_err: Option<crate::LangError>,
    gem_unit_warned: bool,
}

#[inline]
fn is_boolean_op(name: &str) -> bool {
    matches!(name, "add" | "union" | "cut" | "sub" | "diff" | "intersect")
}

#[inline]
fn is_inplace_refinement_op(name: &str) -> bool {
    matches!(
        name,
        "bevel"
            | "shell"
            | "extrude"
            | "inset"
            | "subsurf"
            | "subdiv"
            | "mat"
            | "material"
            | "color"
            | "decimate"
            | "lod"
            | "smooth"
            | "flat"
            | "solidify"
            | "deform"
            | "unwrap"
            | "uv"
            | "remesh"
            | "bisect"
    )
}

impl<'a> Parser<'a> {
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(format!(
                "line {}: expression nesting exceeds limit ({MAX_PARSE_DEPTH})",
                self.line()
            ));
        }
        Ok(())
    }
    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].0
    }
    fn line(&self) -> usize {
        self.toks[self.pos].1
    }
    fn bump(&mut self) -> Tok {
        let t = self.toks[self.pos].0.clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn expect(&mut self, expected: &Tok) -> Result<(), String> {
        if self.peek() == expected {
            self.bump();
            Ok(())
        } else {
            Err(format!(
                "line {}: expected {}, got {}",
                self.line(),
                expected.describe(),
                self.peek().describe()
            ))
        }
    }

    fn run(&mut self) -> Result<(), String> {
        while !matches!(self.peek(), Tok::Eof) {
            while matches!(self.peek(), Tok::Newline) {
                self.bump();
            }
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            self.stmts += 1;
            let max_stmts = self.scene.max_statements;
            if max_stmts > 0 && self.stmts > max_stmts {
                return Err(format!(
                    "script exceeds maximum statement limit ({max_stmts})"
                ));
            }
            self.parse_stmt()?;
            if !matches!(self.peek(), Tok::Newline | Tok::Eof) {
                return Err(format!(
                    "line {}: unexpected {} after end of statement (one statement per line, or separate with ';')",
                    self.line(),
                    self.peek().describe()
                ));
            }
            while matches!(self.peek(), Tok::Newline) {
                self.bump();
            }
        }
        if let Some((line, name, sel)) = self.last_stmt_bare_selector.take() {
            let fallback = self.scene.last_part_name().unwrap_or("none").to_string();
            if self.scene.strict_manifold {
                return Err(format!(
                    "line {line}: '{name} = {sel}' evaluates to selector keyword '{sel}', not a part (no part '{name}' was created; export would fall back to '{fallback}')"
                ));
            }
            self.scene.push_warning(format!(
                "line {line}: '{name} = {sel}' evaluates to selector keyword '{sel}', not a part; exporting '{fallback}'"
            ));
        }
        Ok(())
    }

    fn map_scene_err(&mut self, ctx: &str, err: sculta_core::SceneError) -> String {
        let typed = crate::LangError::from_scene(ctx, err);
        let msg = typed.to_string();
        if typed.is_invariant_violation() {
            self.invariant_err = Some(typed);
        }
        msg
    }

    fn parse_stmt(&mut self) -> Result<(), String> {
        let stmt_line = self.line();
        self.last_stmt_bare_selector = None;
        self.pending_group = None;
        self.consumed_reads.clear();
        self.refined_reads.clear();
        // Check `def name(p1, p2=default) = expr`
        if matches!(self.peek(), Tok::Ident(s) if s == "def")
            && !matches!(self.toks.get(self.pos + 1).map(|t| &t.0), Some(Tok::Eq))
        {
            return self.parse_def_stmt();
        }
        // Check `ID = expr`
        if let Tok::Ident(name) = self.peek().clone() {
            if self.pos + 1 < self.toks.len() && matches!(self.toks[self.pos + 1].0, Tok::Eq) {
                if is_reserved_constant(&name) {
                    return Err(format!(
                        "line {stmt_line}: cannot assign to built-in constant '{name}'"
                    ));
                }
                self.bump(); // ident
                self.bump(); // '='
                let rhs_start = self.pos;
                let (val, val_certs) = self.parse_pipe_certified()?;
                let rhs_end = self.pos;
                if rhs_end == rhs_start + 1 {
                    if let Tok::Ident(ref rhs_id) = self.toks[rhs_start].0 {
                        if is_bare_selector_kw(rhs_id) && matches!(&val, Val::Str(s) if s == rhs_id)
                        {
                            self.last_stmt_bare_selector =
                                Some((stmt_line, name.clone(), rhs_id.clone()));
                        }
                    }
                }
                let stored_val = match val {
                    Val::Mesh(mut m) => {
                        if !name.starts_with('_') {
                            let ctx = format!("line {stmt_line}");
                            self.scene
                                .set_part_certified(name.clone(), Arc::unwrap_or_clone(m), val_certs)
                                .map_err(|e| self.map_scene_err(&ctx, e))?;
                            if let Some(grp) = self.pending_group.take() {
                                self.scene
                                    .set_part_group(&name, grp)
                                    .map_err(|e| self.map_scene_err(&ctx, e))?;
                            }
                            for consumed in std::mem::take(&mut self.consumed_reads) {
                                if consumed != name {
                                    self.scene.mark_consumed_operand(&consumed);
                                }
                            }
                            let dst_bb = self.scene.get_part(&name).ok().map(|p| p.aabb());
                            for refined in std::mem::take(&mut self.refined_reads) {
                                if refined != name {
                                    if let (Some(dbb), Ok(src)) =
                                        (dst_bb, self.scene.get_part(&refined))
                                    {
                                        if dbb.is_valid() && src.aabb().overlaps(&dbb, 0.0) {
                                            self.scene.mark_consumed_operand(&refined);
                                        }
                                    }
                                }
                            }
                            // Keep Parser::vars synced with the winding-corrected mesh stored in Scene.
                            Val::Mesh(Arc::clone(
                                self.scene
                                    .get_part(&name)
                                    .map_err(|e| format!("line {stmt_line}: {e}"))?,
                            ))
                        } else {
                            if let Some((si, mf)) = val_certs {
                                if let Some(inner) = Arc::get_mut(&mut m) {
                                    inner.add_certificates(si, mf);
                                }
                            }
                            Val::Mesh(m)
                        }
                    }
                    Val::Num(n) => {
                        if !name.starts_with('_') && n.is_finite() {
                            self.scene.set_scalar(name.clone(), n);
                        }
                        Val::Num(n)
                    }
                    other => other,
                };
                self.vars.insert(name, stored_val);
                return Ok(());
            }
        }
        let (val, val_certs) = self.parse_pipe_certified()?;
        let pending_consumed = std::mem::take(&mut self.consumed_reads);
        let pending_refined = std::mem::take(&mut self.refined_reads);
        // If a standalone expression evaluates to a mesh and scene has no parts yet, keep it as "result"
        if let Val::Mesh(m) = val {
            if self.scene.part_names().is_empty() {
                let ctx = format!("line {stmt_line}");
                self.scene
                    .set_part_certified("result", Arc::unwrap_or_clone(m), val_certs)
                    .map_err(|e| self.map_scene_err(&ctx, e))?;
                for consumed in pending_consumed {
                    if consumed != "result" {
                        self.scene.mark_consumed_operand(&consumed);
                    }
                }
                let dst_bb = self.scene.get_part("result").ok().map(|p| p.aabb());
                for refined in pending_refined {
                    if refined != "result" {
                        if let (Some(dbb), Ok(src)) = (dst_bb, self.scene.get_part(&refined)) {
                            if dbb.is_valid() && src.aabb().overlaps(&dbb, 0.0) {
                                self.scene.mark_consumed_operand(&refined);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_def_stmt(&mut self) -> Result<(), String> {
        let def_line = self.line();
        self.bump(); // 'def'
        let macro_name = match self.bump() {
            Tok::Ident(s) => s,
            other => {
                return Err(format!(
                    "line {def_line}: expected macro name after 'def', got {}",
                    other.describe()
                ))
            }
        };
        if is_builtin_name(&macro_name) {
            return Err(format!(
                "line {def_line}: cannot redefine built-in '{macro_name}'"
            ));
        }
        self.expect(&Tok::LParen)?;
        let mut params: Vec<MacroParam> = Vec::new();
        let mut seen_default = false;
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            let p_line = self.line();
            let pname = match self.bump() {
                Tok::Ident(s) => s,
                other => {
                    return Err(format!(
                        "line {p_line}: expected parameter name in macro '{macro_name}', got {}",
                        other.describe()
                    ))
                }
            };
            if params.iter().any(|p| p.name == pname) {
                return Err(format!(
                    "line {p_line}: duplicate parameter '{pname}' in macro '{macro_name}'"
                ));
            }
            let default_range = if matches!(self.peek(), Tok::Eq) {
                self.bump(); // '='
                let d_start = self.pos;
                let mut p_depth = 0usize;
                let mut b_depth = 0usize;
                while !matches!(self.peek(), Tok::Eof) {
                    if p_depth == 0
                        && b_depth == 0
                        && matches!(self.peek(), Tok::Comma | Tok::RParen)
                    {
                        break;
                    }
                    match self.peek() {
                        Tok::LParen => p_depth += 1,
                        Tok::RParen => p_depth = p_depth.saturating_sub(1),
                        Tok::LBracket => b_depth += 1,
                        Tok::RBracket => b_depth = b_depth.saturating_sub(1),
                        _ => {}
                    }
                    self.bump();
                }
                let d_end = self.pos;
                if d_start == d_end {
                    return Err(format!(
                        "line {p_line}: missing default expression for parameter '{pname}' in macro '{macro_name}'"
                    ));
                }
                seen_default = true;
                Some((d_start, d_end))
            } else {
                if seen_default {
                    return Err(format!(
                        "line {p_line}: non-default parameter '{pname}' follows default parameter in macro '{macro_name}'"
                    ));
                }
                None
            };
            params.push(MacroParam {
                name: pname,
                default_range,
            });
            if matches!(self.peek(), Tok::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        self.expect(&Tok::Eq)?;
        let body_start = self.pos;
        let mut p_depth = 0usize;
        let mut b_depth = 0usize;
        while !matches!(self.peek(), Tok::Newline | Tok::Eof) {
            match self.peek() {
                Tok::LParen => p_depth += 1,
                Tok::RParen => {
                    if p_depth == 0 {
                        return Err(format!(
                            "line {}: unmatched ')' in macro '{macro_name}'",
                            self.line()
                        ));
                    }
                    p_depth -= 1;
                }
                Tok::LBracket => b_depth += 1,
                Tok::RBracket => {
                    if b_depth == 0 {
                        return Err(format!(
                            "line {}: unmatched ']' in macro '{macro_name}'",
                            self.line()
                        ));
                    }
                    b_depth -= 1;
                }
                _ => {}
            }
            self.bump();
        }
        if p_depth != 0 || b_depth != 0 {
            return Err(format!(
                "line {def_line}: unclosed delimiter in macro '{macro_name}'"
            ));
        }
        let body_end = self.pos;
        if body_start == body_end {
            return Err(format!(
                "line {def_line}: macro '{macro_name}' requires a body expression after '='"
            ));
        }
        self.macros.insert(
            macro_name,
            MacroDef {
                params,
                body_start,
                body_end,
            },
        );
        Ok(())
    }

    fn parse_pipe(&mut self) -> Result<Val, String> {
        let (mut val, certs) = self.parse_pipe_certified()?;
        if let (Val::Mesh(ref mut m), Some((si, mf))) = (&mut val, certs) {
            if let Some(inner) = Arc::get_mut(m) {
                inner.add_certificates(si, mf);
            }
        }
        Ok(val)
    }

    fn parse_pipe_certified(&mut self) -> Result<(Val, Option<(bool, bool)>), String> {
        self.enter()?;
        let res = (|| {
            let head_start = self.pos;
            let mut cur = self.parse_add()?;
            let head_ident = if self.pos == head_start + 1 {
                if let Tok::Ident(ref id) = self.toks[head_start].0 {
                    Some(id.clone())
                } else {
                    None
                }
            } else {
                None
            };
            let mut used_bool_op = false;
            let mut used_refine_op = false;
            let mut pipe_certs: Option<(bool, bool)> = None;
            let mut first_pipe = true;
            while matches!(self.peek(), Tok::Pipe) {
                self.bump();
                let line = self.line();
                let op_name = match self.bump() {
                    Tok::Ident(s) => s,
                    other => {
                        return Err(format!(
                            "line {line}: expected op name after '|', got {}",
                            other.describe()
                        ))
                    }
                };
                let is_bool = is_boolean_op(&op_name);
                if is_inplace_refinement_op(&op_name) {
                    used_refine_op = true;
                }
                if is_bool {
                    self.bool_read_depth += 1;
                }
                let args_res = self.parse_call_args();
                if is_bool {
                    self.bool_read_depth = self.bool_read_depth.saturating_sub(1);
                    used_bool_op = true;
                }
                let (pos_args, kw_args) = args_res?;
                let base = self.mesh_or_union(cur, &format!("line {line}: pipe into '{op_name}'"))?;
                let in_certs = if first_pipe {
                    head_ident
                        .as_deref()
                        .and_then(|id| self.scene.part_certificates_for_arc(id, &base))
                } else {
                    pipe_certs
                };
                first_pipe = false;
                let (next_mesh, next_certs) =
                    self.apply_pipe_op_certified(base, in_certs, &op_name, pos_args, kw_args, line)?;
                pipe_certs = next_certs;
                cur = Val::Mesh(Arc::new(next_mesh));
            }
            if let Some(id) = head_ident {
                if self.scene.get_part(&id).is_ok() {
                    if used_bool_op {
                        self.consumed_reads.push(id);
                    } else if used_refine_op {
                        self.refined_reads.push(id);
                    }
                }
            }
            Ok((cur, pipe_certs))
        })();
        self.leave();
        res
    }

    fn parse_add(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_mul()?;
        while matches!(self.peek(), Tok::Plus | Tok::Minus) {
            let line = self.line();
            let op = self.bump();
            let rhs = self.parse_mul()?;
            let ctx = format!("line {line}: arithmetic");
            let a = lhs.as_num(&ctx)?;
            let b = rhs.as_num(&ctx)?;
            let r = if op == Tok::Plus { a + b } else { a - b };
            lhs = Val::Num(check_finite(r, &ctx)?);
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_unary()?;
        while matches!(self.peek(), Tok::Star | Tok::Slash | Tok::Percent) {
            let line = self.line();
            let op = self.bump();
            let rhs = self.parse_unary()?;
            let ctx = format!("line {line}: arithmetic");
            let a = lhs.as_num(&ctx)?;
            let b = rhs.as_num(&ctx)?;
            let r = match op {
                Tok::Star => a * b,
                Tok::Slash => a / b,
                _ => floored_rem(a, b).ok_or_else(|| format!("{ctx}: '%' by zero"))?,
            };
            lhs = Val::Num(check_finite(r, &ctx)?);
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Val, String> {
        self.enter()?;
        let res = if matches!(self.peek(), Tok::Minus) {
            let line = self.line();
            self.bump();
            let v = self.parse_unary()?;
            match v {
                Val::Str(ref s) if matches!(s.as_str(), "x" | "y" | "z") => {
                    Ok(Val::Str(format!("-{s}")))
                }
                other => Ok(Val::Num(-other.as_num(&format!("line {line}: unary '-'"))?)),
            }
        } else if matches!(self.peek(), Tok::Plus) {
            self.bump();
            self.parse_unary()
        } else {
            self.parse_atom()
        };
        self.leave();
        res
    }

    fn parse_atom(&mut self) -> Result<Val, String> {
        let line = self.line();
        match self.bump() {
            Tok::Num(n) => Ok(Val::Num(n)),
            Tok::Str(s) => Ok(Val::Str(s)),
            Tok::LParen => {
                if matches!(self.peek(), Tok::RParen) {
                    self.bump();
                    return Ok(Val::List(Vec::new()));
                }
                let first = self.parse_pipe()?;
                if matches!(self.peek(), Tok::Comma) {
                    let mut items = vec![first];
                    while matches!(self.peek(), Tok::Comma) {
                        self.bump();
                        if matches!(self.peek(), Tok::RParen) {
                            break;
                        }
                        items.push(self.parse_pipe()?);
                    }
                    self.expect(&Tok::RParen)?;
                    Ok(Val::List(items))
                } else {
                    self.expect(&Tok::RParen)?;
                    Ok(first)
                }
            }
            Tok::LBracket => {
                if let Some(for_pos) = self.find_list_comp_for() {
                    return self.parse_list_comp(self.pos, for_pos, line);
                }
                let mut items = Vec::new();
                while !matches!(self.peek(), Tok::RBracket | Tok::Eof) {
                    items.push(self.parse_pipe()?);
                    if matches!(self.peek(), Tok::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                }
                self.expect(&Tok::RBracket)?;
                Ok(Val::List(items))
            }
            Tok::Ident(id) => {
                if matches!(self.peek(), Tok::LParen) {
                    let is_bool = is_boolean_op(&id);
                    if is_bool {
                        self.bool_read_depth += 1;
                    }
                    let args_res = self.parse_call_args_named();
                    if is_bool {
                        self.bool_read_depth = self.bool_read_depth.saturating_sub(1);
                    }
                    let (pos_args, kw_args, arg_names) = args_res?;
                    if is_inplace_refinement_op(&id) {
                        if let Some(Some(src_name)) = arg_names.pos.first() {
                            if self.scene.get_part(src_name).is_ok() {
                                self.refined_reads.push(src_name.clone());
                            }
                        }
                    }
                    return self.eval_call(&id, pos_args, kw_args, &arg_names, line);
                }
                match id.as_str() {
                    "true" | "True" => Ok(Val::Bool(true)),
                    "false" | "False" => Ok(Val::Bool(false)),
                    "pi" | "PI" => Ok(Val::Num(PI)),
                    _ => {
                        if let Some(v) = self.vars.get(&id) {
                            if self.bool_read_depth > 0 && self.scene.get_part(&id).is_ok() {
                                self.consumed_reads.push(id.clone());
                            }
                            Ok(v.clone())
                        } else if let Ok(m) = self.scene.get_part(&id) {
                            if self.bool_read_depth > 0 {
                                self.consumed_reads.push(id.clone());
                            }
                            Ok(Val::Mesh(Arc::clone(m)))
                        } else if is_bare_selector_kw(id.as_str()) {
                            Ok(Val::Str(id))
                        } else {
                            let mut candidates: Vec<String> = self.vars.keys().cloned().collect();
                            for p in self.scene.part_names() {
                                if !self.vars.contains_key(&p) {
                                    candidates.push(p);
                                }
                            }
                            let lower = id.to_lowercase();
                            let best = candidates
                                .iter()
                                .map(|k| (edit_distance(&lower, &k.to_lowercase()), k.as_str()))
                                .min();
                            let hint = match best {
                                Some((d, k)) if d <= 2.max(id.len() / 3) => {
                                    format!(" (did you mean '{k}'?)")
                                }
                                _ => String::new(),
                            };
                            Err(format!("line {line}: unknown identifier '{id}'{hint}"))
                        }
                    }
                }
            }
            other => Err(format!("line {line}: unexpected {}", other.describe())),
        }
    }

    /// Look ahead from just after `[` for a top-level `for` keyword before any depth-0 `,` or `]`.
    fn find_list_comp_for(&self) -> Option<usize> {
        let mut k = self.pos;
        let mut p_depth = 0usize;
        let mut b_depth = 0usize;
        while k < self.toks.len() {
            match &self.toks[k].0 {
                Tok::Eof => return None,
                Tok::LParen => p_depth += 1,
                Tok::RParen => p_depth = p_depth.saturating_sub(1),
                Tok::LBracket => b_depth += 1,
                Tok::RBracket => {
                    if b_depth == 0 && p_depth == 0 {
                        return None;
                    }
                    b_depth = b_depth.saturating_sub(1);
                }
                Tok::Comma if p_depth == 0 && b_depth == 0 => return None,
                Tok::Ident(s) if p_depth == 0 && b_depth == 0 && s == "for" => return Some(k),
                _ => {}
            }
            k += 1;
        }
        None
    }

    fn parse_list_comp(
        &mut self,
        body_start: usize,
        for_pos: usize,
        line: usize,
    ) -> Result<Val, String> {
        let ctx = format!("line {line}: list comprehension");
        if body_start == for_pos {
            return Err(format!("{ctx}: missing expression before 'for'"));
        }
        self.pos = for_pos + 1; // past 'for'
        let var_name = match self.bump() {
            Tok::Ident(s) if !matches!(s.as_str(), "for" | "in" | "def") => s,
            other => {
                return Err(format!(
                    "{ctx}: expected loop variable name after 'for', got {}",
                    other.describe()
                ))
            }
        };
        match self.bump() {
            Tok::Ident(ref s) if s == "in" => {}
            other => {
                return Err(format!(
                    "{ctx}: expected 'in' after '{var_name}', got {}",
                    other.describe()
                ))
            }
        }
        match self.bump() {
            Tok::Ident(ref s) if s == "range" => {}
            other => {
                return Err(format!(
                    "{ctx}: expected 'range(...)' after 'in', got {}",
                    other.describe()
                ))
            }
        }
        let (r_pos, r_kw) = self.parse_call_args()?;
        if !r_kw.is_empty() {
            return Err(format!("{ctx}: range() accepts positional arguments only"));
        }
        let (start, stop, step) = match r_pos.len() {
            1 => (0i64, whole_int(r_pos[0].as_num(&ctx)?, &ctx)?, 1i64),
            2 => (
                whole_int(r_pos[0].as_num(&ctx)?, &ctx)?,
                whole_int(r_pos[1].as_num(&ctx)?, &ctx)?,
                1i64,
            ),
            3 => (
                whole_int(r_pos[0].as_num(&ctx)?, &ctx)?,
                whole_int(r_pos[1].as_num(&ctx)?, &ctx)?,
                whole_int(r_pos[2].as_num(&ctx)?, &ctx)?,
            ),
            n => return Err(format!("{ctx}: range() takes 1 to 3 arguments, got {n}")),
        };
        if step == 0 {
            return Err(format!("{ctx}: range() step must not be 0"));
        }
        self.expect(&Tok::RBracket)?;
        let after_bracket = self.pos;

        let count_i64: i64 = if step > 0 {
            if stop <= start {
                0
            } else {
                (stop - start + step - 1) / step
            }
        } else if stop >= start {
            0
        } else {
            (start - stop + (-step) - 1) / (-step)
        };
        if count_i64 as usize > MAX_COMP_ITERS {
            return Err(format!(
                "{ctx}: range count ({count_i64}) exceeds limit ({MAX_COMP_ITERS})"
            ));
        }
        let count = count_i64 as usize;

        let prev_var = self.vars.get(&var_name).cloned();
        let eval_res: Result<Vec<Val>, String> = (|| {
            let mut out = Vec::with_capacity(count);
            for idx in 0..count {
                self.comp_steps += 1;
                if self.comp_steps > MAX_TOTAL_COMP_STEPS {
                    return Err(format!(
                        "{ctx}: total list comprehension iterations exceed limit ({MAX_TOTAL_COMP_STEPS})"
                    ));
                }
                let cur_val = start + (idx as i64) * step;
                self.vars.insert(var_name.clone(), Val::Num(cur_val as f64));
                self.pos = body_start;
                let item = self.parse_pipe()?;
                if self.pos != for_pos {
                    return Err(format!(
                        "line {}: unexpected {} before 'for' in list comprehension",
                        self.line(),
                        self.peek().describe()
                    ));
                }
                out.push(item);
            }
            Ok(out)
        })();

        match prev_var {
            Some(v) => {
                self.vars.insert(var_name, v);
            }
            None => {
                self.vars.remove(&var_name);
            }
        }
        self.pos = after_bracket;
        Ok(Val::List(eval_res?))
    }

    fn eval_macro_call(
        &mut self,
        name: &str,
        mdef: MacroDef,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<Val, String> {
        let ctx = format!("line {line}: {name}()");
        if self.macro_depth >= MAX_MACRO_DEPTH {
            return Err(format!(
                "{ctx}: macro call depth exceeds limit ({MAX_MACRO_DEPTH})"
            ));
        }
        self.macro_calls += 1;
        if self.macro_calls > MAX_MACRO_CALLS {
            return Err(format!(
                "{ctx}: total macro calls exceed limit ({MAX_MACRO_CALLS})"
            ));
        }
        if pos.len() > mdef.params.len() {
            return Err(format!(
                "{ctx}: takes at most {} positional argument(s), got {}",
                mdef.params.len(),
                pos.len()
            ));
        }
        let param_names: Vec<&str> = mdef.params.iter().map(|p| p.name.as_str()).collect();
        check_allowed_kwargs(&kw, &param_names, &ctx)?;
        for (i, p) in mdef.params.iter().enumerate() {
            if i < pos.len() && kw.contains_key(&p.name) {
                return Err(format!(
                    "{ctx}: parameter '{}' passed both positionally and by keyword",
                    p.name
                ));
            }
        }

        let saved_pos = self.pos;
        self.macro_depth += 1;
        let mut shadowed: Vec<(String, Option<Val>)> = Vec::with_capacity(mdef.params.len());

        let result: Result<Val, String> = (|| {
            for (i, param) in mdef.params.iter().enumerate() {
                let val = if i < pos.len() {
                    pos[i].clone()
                } else if let Some(v) = kw.get(&param.name) {
                    v.clone()
                } else if let Some((d_start, d_end)) = param.default_range {
                    self.pos = d_start;
                    let v = self.parse_pipe()?;
                    if self.pos != d_end {
                        return Err(format!(
                            "line {}: unexpected {} in default value for parameter '{}'",
                            self.line(),
                            self.peek().describe(),
                            param.name
                        ));
                    }
                    v
                } else {
                    return Err(format!("{ctx}: missing required argument '{}'", param.name));
                };
                let old = self.vars.insert(param.name.clone(), val);
                shadowed.push((param.name.clone(), old));
            }
            self.pos = mdef.body_start;
            let val = self.parse_pipe()?;
            if self.pos != mdef.body_end {
                return Err(format!(
                    "line {}: unexpected {} in body of macro '{name}'",
                    self.line(),
                    self.peek().describe()
                ));
            }
            Ok(val)
        })();

        for (pname, old) in shadowed.into_iter().rev() {
            match old {
                Some(v) => {
                    self.vars.insert(pname, v);
                }
                None => {
                    self.vars.remove(&pname);
                }
            }
        }
        self.pos = saved_pos;
        self.macro_depth = self.macro_depth.saturating_sub(1);
        result
    }

    fn parse_call_args(&mut self) -> Result<(Vec<Val>, HashMap<String, Val>), String> {
        let (pos, kw, _) = self.parse_call_args_named()?;
        Ok((pos, kw))
    }

    fn parse_call_args_named(&mut self) -> Result<ParsedCallArgs, String> {
        self.expect(&Tok::LParen)?;
        let mut pos_args = Vec::new();
        let mut kw_args = HashMap::new();
        let mut names = ArgNames::default();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            if let Tok::Ident(k) = self.peek().clone() {
                if self.pos + 1 < self.toks.len() && matches!(self.toks[self.pos + 1].0, Tok::Eq) {
                    if kw_args.contains_key(&k) {
                        return Err(format!(
                            "line {}: duplicate keyword argument '{k}'",
                            self.line()
                        ));
                    }
                    self.bump();
                    self.bump();
                    let arg_start = self.pos;
                    let v = self.parse_pipe()?;
                    if self.pos == arg_start + 1 {
                        if let Tok::Ident(ref id) = self.toks[arg_start].0 {
                            names.kw.insert(k.clone(), id.clone());
                        }
                    }
                    kw_args.insert(k, v);
                } else {
                    let arg_start = self.pos;
                    let v = self.parse_pipe()?;
                    let arg_name = if self.pos == arg_start + 1 {
                        if let Tok::Ident(ref id) = self.toks[arg_start].0 {
                            Some(id.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    pos_args.push(v);
                    names.pos.push(arg_name);
                }
            } else {
                let arg_start = self.pos;
                let v = self.parse_pipe()?;
                let arg_name = if self.pos == arg_start + 1 {
                    if let Tok::Ident(ref id) = self.toks[arg_start].0 {
                        Some(id.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };
                pos_args.push(v);
                names.pos.push(arg_name);
            }
            if matches!(self.peek(), Tok::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        Ok((pos_args, kw_args, names))
    }

    fn eval_call(
        &mut self,
        name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        arg_names: &ArgNames,
        line: usize,
    ) -> Result<Val, String> {
        self.eval_call_inner(name, pos, kw, arg_names, line)
            .map_err(|err| attach_topic_usage_hint(name, err))
    }

    fn eval_call_inner(
        &mut self,
        name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        arg_names: &ArgNames,
        line: usize,
    ) -> Result<Val, String> {
        if let Some(mdef) = self.macros.get(name).cloned() {
            return self.eval_macro_call(name, mdef, pos, kw, line);
        }
        let ctx = format!("line {line}: {name}()");
        if let Some(allowed) = allowed_call_kwargs(name) {
            check_allowed_kwargs(&kw, allowed, &ctx)?;
        }
        check_positional_count(
            pos.len(),
            max_call_positional(name),
            allowed_call_kwargs(name),
            &ctx,
        )?;
        let get_num_any = |idx: usize, keys: &[&str], def: Option<f64>| -> Result<f64, String> {
            for &k in keys {
                if let Some(v) = kw.get(k) {
                    return v.as_num(&ctx);
                }
            }
            if idx < pos.len() {
                pos[idx].as_num(&ctx)
            } else if let Some(d) = def {
                Ok(d)
            } else {
                Err(format!("{ctx}: missing argument '{}' (pos {idx})", keys[0]))
            }
        };
        let get_num = |idx: usize, key: &str, def: Option<f64>| -> Result<f64, String> {
            get_num_any(idx, &[key], def)
        };

        // Math helpers & spatial inspection queries
        match name {
            "sqrt" => {
                return Ok(Val::Num(check_finite(
                    get_num(0, "x", None)?.sqrt(),
                    "sqrt",
                )?))
            }
            "sin" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.sin(), "sin")?)),
            "cos" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.cos(), "cos")?)),
            "tan" => return Ok(Val::Num(check_finite(get_num(0, "x", None)?.tan(), "tan")?)),
            "asin" => {
                return Ok(Val::Num(check_finite(
                    get_num(0, "x", None)?.asin(),
                    "asin",
                )?))
            }
            "acos" => {
                return Ok(Val::Num(check_finite(
                    get_num(0, "x", None)?.acos(),
                    "acos",
                )?))
            }
            "atan" => {
                return Ok(Val::Num(check_finite(
                    get_num(0, "x", None)?.atan(),
                    "atan",
                )?))
            }
            "atan2" => {
                let y = get_num(0, "y", None)?;
                let x = get_num(1, "x", None)?;
                return Ok(Val::Num(check_finite(y.atan2(x), "atan2")?));
            }
            "abs" => return Ok(Val::Num(get_num(0, "x", None)?.abs())),
            "deg" => {
                return Ok(Val::Num(check_finite(
                    get_num(0, "x", None)?.to_degrees(),
                    "deg",
                )?))
            }
            "rad" => return Ok(Val::Num(get_num(0, "x", None)?.to_radians())),
            "floor" | "ceil" | "round" => {
                let x = get_num(0, "x", None)?;
                let r = match name {
                    "floor" => x.floor(),
                    "ceil" => x.ceil(),
                    _ => x.round(),
                };
                return finite_result(r, &ctx);
            }
            "min" | "max" => {
                if pos.len() < 2 {
                    return Err(format!(
                        "{ctx}: takes at least 2 positional arguments, got {}",
                        pos.len()
                    ));
                }
                let mut acc = if name == "min" {
                    f64::INFINITY
                } else {
                    f64::NEG_INFINITY
                };
                for v in &pos {
                    let x = v.as_num(&ctx)?;
                    acc = if name == "min" {
                        acc.min(x)
                    } else {
                        acc.max(x)
                    };
                }
                return finite_result(acc, &ctx);
            }
            "clamp" => {
                let x = get_num(0, "x", None)?;
                let lo = get_num(1, "lo", None)?;
                let hi = get_num(2, "hi", None)?;
                if lo > hi {
                    return Err(format!(
                        "{ctx}: lo ({lo}) must not be greater than hi ({hi})"
                    ));
                }
                // max/min rather than f64::clamp, which panics on a NaN bound.
                return finite_result(x.max(lo).min(hi), &ctx);
            }
            "pow" => {
                let base = get_num(0, "base", None)?;
                let exp = get_num(1, "exp", None)?;
                return finite_result(base.powf(exp), &ctx);
            }
            "rand" => {
                let i = rand_arg(get_num(0, "i", None)?, "i", &ctx)?;
                let seed = rand_arg(get_num(1, "seed", Some(0.0))?, "seed", &ctx)?;
                return Ok(Val::Num(seeded_rand(i, seed)));
            }
            "spiral" | "scroll" => {
                let segs = whole_count(kw.get("segs").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(32.0), &ctx)?.clamp(8, 128);
                let pts = if name == "spiral" {
                    let r0 = get_num_any(0, &["r0"], Some(0.0))?;
                    let r1 = get_num_any(1, &["r1"], None)?;
                    let turns = get_num_any(2, &["turns"], Some(3.0))?;
                    if !(r1.is_finite() && r0 >= 0.0 && r1 > 0.0 && turns.is_finite() && turns.abs() > 0.0) {
                        return Err(format!("{ctx}: needs r0 >= 0, r1 > 0 and turns != 0"));
                    }
                    let mut p = sculta_core::filigree::spiral(r0, r1, turns, segs);
                    if turns < 0.0 {
                        for q in &mut p {
                            q.y = -q.y;
                        }
                    }
                    p
                } else {
                    let w = get_num_any(0, &["w", "width", "size"], None)?;
                    let turns = get_num_any(1, &["turns"], Some(1.5))?;
                    let kind = kw.get("kind").or_else(|| pos.get(2)).map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("s");
                    if !(w.is_finite() && w > 0.0 && turns > 0.0) {
                        return Err(format!("{ctx}: needs width w > 0 and turns > 0"));
                    }
                    sculta_core::filigree::scroll(w, turns, kind, segs).map_err(|e| format!("{ctx}: {e}"))?
                };
                let rot = match kw.get("rot") {
                    None => Vec3::ZERO,
                    Some(Val::Num(a)) => Vec3::new(0.0, 0.0, *a),
                    Some(v) => v.as_vec3(&ctx)?,
                };
                let at = kw.get("at").map(|v| v.as_vec3(&ctx)).transpose()?.unwrap_or(Vec3::ZERO);
                let mut m = PolyMesh::new();
                m.verts = pts;
                m.rotate_deg(rot.x, rot.y, rot.z);
                return Ok(Val::List(
                    m.verts
                        .into_iter()
                        .map(|p| {
                            let p = p + at;
                            Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)])
                        })
                        .collect(),
                ));
            }
            "trace" => {
                let src = kw
                    .get("src")
                    .or_else(|| kw.get("file"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing image file (PNG, JPEG or PGM)"))?
                    .as_str(&ctx)?
                    .to_string();
                let size = get_num_any(1, &["size"], Some(10.0))?;
                let mode = kw.get("mode").map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("center");
                let center = match mode {
                    "center" | "centre" | "centerline" | "lines" => true,
                    "outline" | "outlines" | "edge" | "edges" => false,
                    other => return Err(format!("{ctx}: mode must be \"center\" or \"outline\", got \"{other}\"")),
                };
                let o = trace_opts(&kw, &ctx)?;
                let bytes = self.scene.load_asset_bytes(&src).map_err(|e| format!("{ctx}: {e}"))?;
                let img = sculta_core::relief::image::decode_gray(&bytes).map_err(|e| format!("{ctx}: {e}"))?;
                let t = sculta_core::relief::trace_paths(&img, &o, size, center).map_err(|e| format!("{ctx}: {e}"))?;
                let rot = match kw.get("rot") {
                    None => Vec3::ZERO,
                    Some(Val::Num(a)) => Vec3::new(0.0, 0.0, *a),
                    Some(v) => v.as_vec3(&ctx)?,
                };
                let at = kw.get("at").map(|v| v.as_vec3(&ctx)).transpose()?.unwrap_or(Vec3::ZERO);
                let n = t.paths.len();
                if center {
                    self.scene.push_warning(format!(
                        "{ctx}: {n} line(s), stroke width about {:.3} (wire r={:.3} matches the drawing)",
                        t.stroke,
                        t.stroke / 2.0
                    ));
                }
                let paths: Vec<Val> = t
                    .paths
                    .into_iter()
                    .map(|(p, closed)| {
                        let mut m = PolyMesh::new();
                        m.verts = p.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect();
                        // A closed loop repeats its first point so a sweep or wire closes it.
                        if closed && !m.verts.is_empty() {
                            let first = m.verts[0];
                            m.verts.push(first);
                        }
                        m.rotate_deg(rot.x, rot.y, rot.z);
                        Val::List(
                            m.verts
                                .into_iter()
                                .map(|q| {
                                    let q = q + at;
                                    Val::List(vec![Val::Num(q.x), Val::Num(q.y), Val::Num(q.z)])
                                })
                                .collect(),
                        )
                    })
                    .collect();
                return Ok(Val::List(paths));
            }
            "bezier" => {
                let ctrl = kw
                    .get("points")
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing control points"))?
                    .as_vec3_list(&ctx)?;
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(24.0))?, &ctx)?;
                warn_if_clamped(self.scene, "bezier", "segs", segs, 4, 128);
                let pts = sculta_core::curves::eval_bezier_3d(&ctrl, segs)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::List(
                    pts.into_iter()
                        .map(|p| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)]))
                        .collect(),
                ));
            }
            "nurbs" | "bspline" => {
                let ctrl = kw
                    .get("points")
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing control points"))?
                    .as_vec3_list(&ctx)?;
                let degree = whole_count(get_num_any(1, &["degree", "deg"], Some(3.0))?, &ctx)?;
                let segs = whole_count(get_num_any(2, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "nurbs", "segs", segs, 4, 128);
                let weights: Option<Vec<f64>> = kw
                    .get("weights")
                    .map(|v| match v {
                        Val::List(items) => items
                            .iter()
                            .map(|it| it.as_num(&ctx))
                            .collect::<Result<Vec<_>, _>>(),
                        _ => Err(format!("{ctx}: weights must be list of numbers")),
                    })
                    .transpose()?;
                let pts =
                    sculta_core::curves::eval_nurbs_3d(&ctrl, weights.as_deref(), degree, segs)
                        .map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::List(
                    pts.into_iter()
                        .map(|p| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)]))
                        .collect(),
                ));
            }
            "weight" | "design_report" => {
                use sculta_core::jewel::report as jr;
                let mpu = self.scene.unit.meters_per_unit() * 1000.0;
                let metal_name = kw.get("metal").map(|v| v.as_str(&ctx)).transpose()?;
                let density = kw.get("density").map(|v| v.as_num(&ctx)).transpose()?;
                let custom;
                let metal: &jr::Metal = match (metal_name, density) {
                    (Some(_), Some(_)) => return Err(format!("{ctx}: give metal= or density=, not both")),
                    (_, Some(d)) => {
                        if !(d.is_finite() && d > 0.0) {
                            return Err(format!("{ctx}: density must be positive (g/cm³)"));
                        }
                        custom = jr::Metal { name: "custom", composition: "", density: d, f0: [0.8; 3] };
                        &custom
                    }
                    (Some(n), None) => jr::metal(n).map_err(|e| format!("{ctx}: {e}"))?,
                    (None, None) => jr::metal("Yellow Gold 14K").map_err(|e| format!("{ctx}: {e}"))?,
                };
                // Metal parts: the ones named (part / parts=), else every scene part without gems.
                let mut named: Vec<(String, Arc<PolyMesh>)> = Vec::new();
                let first = if name == "weight" {
                    pos.first().map(|v| (v, arg_names.pos.first().and_then(|o| o.clone())))
                } else {
                    None
                };
                let first = first.or_else(|| kw.get("part").map(|v| (v, arg_names.kw.get("part").cloned())));
                if let Some((v, n)) = first {
                    named.push((n.unwrap_or_else(|| "part".into()), Arc::new(v.as_mesh(&ctx)?)));
                }
                if let Some(v) = kw.get("parts") {
                    let Val::List(items) = v else {
                        return Err(format!("{ctx}: parts must be a list of part names or parts"));
                    };
                    for (i, it) in items.iter().enumerate() {
                        match it {
                            Val::Str(n) => named.push((
                                n.clone(),
                                self.scene.get_part(n).map_err(|e| format!("{ctx}: {e}")).map(Arc::clone)?,
                            )),
                            other => named.push((format!("part {}", i + 1), Arc::new(other.as_mesh(&ctx)?))),
                        }
                    }
                }
                let mut names = self.scene.part_names();
                names.sort();
                if named.is_empty() {
                    for n in &names {
                        if let Ok(m) = self.scene.get_part(n) {
                            if m.gems().is_empty() && !m.faces.is_empty() {
                                named.push((n.clone(), Arc::clone(m)));
                            }
                        }
                    }
                }
                if name == "weight" {
                    if named.is_empty() {
                        return Err(format!("{ctx}: no metal parts to weigh"));
                    }
                    let v3 = mpu.powi(3);
                    let mut note = String::new();
                    let mut total_vol = 0.0;
                    for (n, m) in &named {
                        let vol = jr::mesh_volume(m) * v3;
                        total_vol += vol;
                        note.push_str(&format!("\n  {n}: {:.2} g ({vol:.2} mm³)", jr::weight_g(vol, metal.density)));
                    }
                    let grams = jr::weight_g(total_vol, metal.density);
                    let label = if metal.name == "custom" { format!("{} g/cm³", metal.density) } else { format!("{} ({} g/cm³)", metal.name, metal.density) };
                    self.scene.push_note(format!("weight: {grams:.2} g in {label}{}", if named.len() > 1 { note } else { String::new() }));
                    return Ok(Val::Num(grams));
                }
                let mut gems = Vec::new();
                let mut bb = sculta_core::math::Aabb::empty();
                for n in &names {
                    if let Ok(m) = self.scene.get_part(n) {
                        gems.extend_from_slice(m.gems());
                        let b = m.aabb();
                        if b.is_valid() {
                            bb.include(b.min);
                            bb.include(b.max);
                        }
                    }
                }
                let ring = match kw.get("ring") {
                    Some(v) => Some((
                        arg_names.kw.get("ring").cloned().unwrap_or_else(|| "ring".into()),
                        Arc::new(v.as_mesh(&ctx)?),
                    )),
                    None => None,
                };
                let dims = bb.is_valid().then(|| {
                    let e = (bb.max - bb.min) * mpu;
                    [e.x, e.y, e.z].map(|v| (v * 100.0).round() / 100.0)
                });
                let metal_parts: Vec<(String, &PolyMesh)> = named.iter().map(|(n, m)| (n.clone(), m.as_ref())).collect();
                let rep = jr::DesignReport::build(
                    &gems,
                    &metal_parts,
                    Some(metal),
                    ring.as_ref().map(|(n, m)| (n.clone(), m.as_ref())),
                    dims,
                    mpu,
                );
                self.scene.push_note(rep.to_text());
                if kw.get("json").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false) {
                    self.scene.push_note(format!("design_report json: {}", rep.to_json()));
                }
                let total = rep.weights.last().map_or(0.0, |w| w.grams);
                return Ok(Val::Num(total));
            }
            "size_curve" | "ring_size" => {
                use sculta_core::jewel::layout as jl;
                let mpu = self.scene.unit.meters_per_unit() * 1000.0;
                if name == "ring_size" {
                    let part = match pos.first() {
                        Some(v @ Val::Mesh(_)) => Some((v, arg_names.pos.first().and_then(|o| o.clone()))),
                        _ => kw.get("part").map(|v| (v, arg_names.kw.get("part").cloned())),
                    };
                    if let Some((v, n)) = part {
                        let m = v.as_mesh(&ctx)?;
                        let n = n.unwrap_or_else(|| "part".into());
                        let bore = sculta_core::jewel::report::ring_bore(&m)
                            .ok_or_else(|| format!("{ctx}: '{n}' has no finger hole to measure (the hole must run along X, Y or Z)"))?;
                        // Rounded to 0.01 mm before sizing, as JewelCraft's report does.
                        let dia_mm = (bore.diameter * mpu * 100.0).round() / 100.0;
                        let sizes: Vec<String> = sculta_core::jewel::report::ring_sizes(dia_mm)
                            .into_iter()
                            .map(|(f, s)| format!("{f} {s}"))
                            .collect();
                        self.scene.push_note(format!(
                            "ring_size({n}): inner diameter {dia_mm:.2} mm, circumference {:.2} mm ({})",
                            dia_mm * std::f64::consts::PI,
                            sizes.join(", ")
                        ));
                        return Ok(Val::Num((bore.diameter * 1e4).round() / 1e4));
                    }
                }
                let fmt = jl::RingFormat::parse(
                    kw.get("fmt").or_else(|| kw.get("format")).map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("us"),
                )
                .map_err(|e| format!("{ctx}: {e}"))?;
                let size_arg = kw.get("size").or_else(|| pos.first());
                let given = [size_arg.is_some(), kw.contains_key("diameter") || kw.contains_key("d"), kw.contains_key("circumference")]
                    .iter()
                    .filter(|b| **b)
                    .count();
                if given != 1 {
                    return Err(format!("{ctx}: give one of size= (with fmt=), diameter= or circumference="));
                }
                // Circumference in mm.
                let cir_mm = if let Some(v) = size_arg {
                    let s = match v {
                        Val::Str(s) => s.clone(),
                        _ => format!("{}", v.as_num(&ctx)?),
                    };
                    jl::size_to_circumference(&s, fmt).map_err(|e| format!("{ctx}: {e}"))?
                } else if let Some(v) = kw.get("diameter").or_else(|| kw.get("d")) {
                    v.as_num(&ctx)? * mpu * std::f64::consts::PI
                } else {
                    kw["circumference"].as_num(&ctx)? * mpu
                };
                if !(cir_mm.is_finite() && cir_mm > 0.0) {
                    return Err(format!("{ctx}: the ring size must be positive"));
                }
                let dia_mm = cir_mm / std::f64::consts::PI;
                if name == "ring_size" {
                    let sizes: Vec<String> = [jl::RingFormat::Us, jl::RingFormat::Uk, jl::RingFormat::Ch, jl::RingFormat::Jp, jl::RingFormat::Hk]
                        .iter()
                        .map(|f| format!("{} {}", f.label(), jl::circumference_to_size(cir_mm, *f).unwrap_or_else(|| "-".into())))
                        .collect();
                    self.scene.push_note(format!(
                        "ring_size: diameter {dia_mm:.2} mm, circumference {cir_mm:.2} mm ({})",
                        sizes.join(", ")
                    ));
                    return Ok(Val::Num((dia_mm / mpu * 1e4).round() / 1e4));
                }
                let segs = whole_count(get_num_any(usize::MAX, &["segs", "segments"], Some(128.0))?, &ctx)?;
                warn_if_clamped(self.scene, "size_curve", "segs", segs, 16, 512);
                let start_bottom = match kw.get("start").map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("top") {
                    "top" => false,
                    "bottom" => true,
                    o => return Err(format!("{ctx}: start must be \"top\" or \"bottom\" (got \"{o}\")")),
                };
                let pts = jl::size_curve(dia_mm / mpu, segs.clamp(16, 512), start_bottom);
                return Ok(Val::List(
                    pts.into_iter()
                        .map(|p| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)]))
                        .collect(),
                ));
            }
            "curve_length" => {
                let pts = kw
                    .get("path")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing path (a point list)"))?
                    .as_vec3_list(&ctx)?;
                let len: f64 = pts.windows(2).map(|w| (w[1] - w[0]).len()).sum();
                return Ok(Val::Num(len));
            }
            "clearance" => {
                let (ma, a_name) = if let Some(v) = pos.first() {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names
                            .pos
                            .first()
                            .and_then(|o| o.as_deref())
                            .unwrap_or("a"),
                    )
                } else if let Some(v) = kw.get("a") {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names.kw.get("a").map(String::as_str).unwrap_or("a"),
                    )
                } else {
                    return Err(format!("{ctx}: missing part a"));
                };
                let (mb, b_name) = if let Some(v) = pos.get(1) {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names
                            .pos
                            .get(1)
                            .and_then(|o| o.as_deref())
                            .unwrap_or("b"),
                    )
                } else if let Some(v) = kw.get("b") {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names.kw.get("b").map(String::as_str).unwrap_or("b"),
                    )
                } else {
                    return Err(format!("{ctx}: missing part b"));
                };
                let rep = sculta_core::spatial::clearance(&ma, &mb);
                self.scene.push_note(rep.summary(a_name, b_name));
                return Ok(Val::Num(rep.min_distance));
            }
            "gems" | "gem_overlap" => {
                let mpu = self.scene.unit.meters_per_unit() * 1000.0;
                let part_arg = pos
                    .first()
                    .map(|v| (v, arg_names.pos.first().and_then(|o| o.as_deref())))
                    .or_else(|| {
                        kw.get("part")
                            .map(|v| (v, arg_names.kw.get("part").map(String::as_str)))
                    })
                    .or_else(|| kw.get("p").map(|v| (v, arg_names.kw.get("p").map(String::as_str))));
                let (gems, label) = if let Some((v, n)) = part_arg {
                    (v.as_mesh(&ctx)?.gems().to_vec(), n.unwrap_or("part").to_string())
                } else {
                    let mut all = Vec::new();
                    for part in self.scene.part_names() {
                        if let Ok(m) = self.scene.get_part(&part) {
                            all.extend_from_slice(m.gems());
                        }
                    }
                    (all, "scene".to_string())
                };
                if name == "gems" {
                    let rows = sculta_core::jewel::gem_table(&gems, mpu);
                    self.scene
                        .push_note(sculta_core::jewel::gem_table_summary(&label, &rows));
                    let total: f64 = rows.iter().map(|r| r.ct_sum).sum();
                    return Ok(Val::Num((total * 1000.0).round() / 1000.0));
                }
                // Gap threshold in mm, like JewelCraft's spacing overlay (0 = touching counts as OK).
                let gap_mm = get_num_any(1, &["gap"], Some(0.0))?;
                let pairs = sculta_core::jewel::gem_overlaps(&gems, gap_mm / mpu);
                let mut note = format!(
                    "gem_overlap({label}, gap={gap_mm}mm): {} pair(s) closer than {gap_mm} mm among {} gem(s)",
                    pairs.len(),
                    gems.len()
                );
                for (i, j, gap) in pairs.iter().take(12) {
                    let (a, b) = (&gems[*i], &gems[*j]);
                    note.push_str(&format!(
                        "\n  #{i} at ({:.2},{:.2},{:.2}) ~ #{j} at ({:.2},{:.2},{:.2}): gap {:.3} mm",
                        a.origin.x, a.origin.y, a.origin.z, b.origin.x, b.origin.y, b.origin.z, gap * mpu
                    ));
                }
                if pairs.len() > 12 {
                    note.push_str(&format!("\n  ... {} more", pairs.len() - 12));
                }
                self.scene.push_note(note);
                return Ok(Val::Num(pairs.len() as f64));
            }
            "section" => {
                let (m, part_name) = if let Some(v) = pos.first() {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names
                            .pos
                            .first()
                            .and_then(|o| o.as_deref())
                            .unwrap_or("part"),
                    )
                } else if let Some(v) = kw.get("part") {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names
                            .kw
                            .get("part")
                            .map(String::as_str)
                            .unwrap_or("part"),
                    )
                } else if let Some(v) = kw.get("p") {
                    (
                        v.as_mesh(&ctx)?,
                        arg_names.kw.get("p").map(String::as_str).unwrap_or("part"),
                    )
                } else {
                    return Err(format!("{ctx}: missing part"));
                };
                let z = get_num(1, "z", Some(0.0))?;
                let rep = sculta_core::spatial::section_z(&m, z);
                self.scene.push_note(rep.summary(part_name));
                return Ok(Val::Num(rep.area));
            }
            "features" | "facts" => {
                let (val, part_name) = if let Some(v) = pos.first() {
                    (v, arg_names.pos.first().and_then(|o| o.as_deref()))
                } else if let Some(v) = kw.get("part") {
                    (v, arg_names.kw.get("part").map(String::as_str))
                } else if let Some(v) = kw.get("p") {
                    (v, arg_names.kw.get("p").map(String::as_str))
                } else {
                    return Err(format!("{ctx}: missing part"));
                };
                if let Some(name) = part_name {
                    if let Ok((_, rep)) = self.scene.features(Some(name)) {
                        let count = (rep.planes.len() + rep.cylinders.len()) as f64;
                        let summary = rep.summary(name, self.scene.unit);
                        self.scene.push_note(summary);
                        return Ok(Val::Num(count));
                    }
                }
                let m = val.as_mesh(&ctx)?;
                let rep = sculta_core::features::extract_features(&m);
                let count = (rep.planes.len() + rep.cylinders.len()) as f64;
                self.scene
                    .push_note(rep.summary(part_name.unwrap_or("part"), self.scene.unit));
                return Ok(Val::Num(count));
            }
            "checkpoint" => {
                let tag = pos
                    .first()
                    .or_else(|| kw.get("name"))
                    .or_else(|| kw.get("tag"))
                    .ok_or(format!("{ctx}: missing tag"))?
                    .as_str(&ctx)?;
                self.scene.checkpoint(tag);
                return Ok(Val::Bool(true));
            }
            "rollback" => {
                let tag = pos
                    .first()
                    .or_else(|| kw.get("name"))
                    .or_else(|| kw.get("tag"))
                    .ok_or(format!("{ctx}: missing tag"))?
                    .as_str(&ctx)?;
                self.scene
                    .rollback(tag)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                self.vars.clear();
                for (k, &v) in self.scene.scalars() {
                    self.vars.insert(k.clone(), Val::Num(v));
                }
                return Ok(Val::Bool(true));
            }
            "units" | "unit" => {
                let name = pos
                    .first()
                    .or_else(|| kw.get("unit"))
                    .or_else(|| kw.get("name"))
                    .ok_or(format!("{ctx}: missing unit name (m, cm, mm, um, in, ft)"))?
                    .as_str(&ctx)?;
                self.scene.unit =
                    sculta_core::Unit::parse(name).map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::Bool(true));
            }
            "undo" => {
                self.scene.undo().map_err(|e| format!("{ctx}: {e}"))?;
                self.vars.clear();
                for (k, &v) in self.scene.scalars() {
                    self.vars.insert(k.clone(), Val::Num(v));
                }
                return Ok(Val::Bool(true));
            }
            "del" | "remove" => {
                let target = pos
                    .first()
                    .or_else(|| kw.get("name"))
                    .or_else(|| kw.get("tag"))
                    .ok_or(format!("{ctx}: missing part name"))?
                    .as_str(&ctx)?;
                self.scene
                    .remove_part(target)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                self.vars.remove(target);
                return Ok(Val::Bool(true));
            }
            // Scene-wide glTF export defaults: `pivot("base")`, `smooth(50)`, `flat()` (no mesh argument).
            "pivot" | "smooth" | "flat" if !matches!(pos.first(), Some(Val::Mesh(_))) => {
                match name {
                    "pivot" => {
                        let v = pos.first().or_else(|| kw.get("mode")).ok_or(format!(
                            "{ctx}: missing pivot mode (\"origin\", \"center\", \"base\")"
                        ))?;
                        if kw.contains_key("at") || matches!(v, Val::List(_)) {
                            return Err(format!("{ctx}: a point pivot applies to one part: `part | pivot((x, y, z))`"));
                        }
                        self.scene.export_settings.pivot =
                            sculta_core::Pivot::parse(v.as_str(&ctx)?)
                                .map_err(|e| format!("{ctx}: {e}"))?;
                    }
                    "smooth" => {
                        if kw.contains_key("weighted") || pos.len() > 1 {
                            return Err(format!("{ctx}: the scene default takes only an angle; use `part | smooth(angle, weighted)` per part"));
                        }
                        let angle = kw
                            .get("angle")
                            .or_else(|| pos.first())
                            .map(|v| v.as_num(&ctx))
                            .transpose()?
                            .unwrap_or(sculta_core::mesh::DEFAULT_SMOOTH_ANGLE_DEG);
                        self.scene.export_settings.smooth_deg = Some(angle.clamp(0.0, 180.0));
                    }
                    // Bare `flat()`: parts are flat-shaded unless they call `smooth()` themselves.
                    _ => self.scene.export_settings.smooth_deg = Some(0.0),
                }
                return Ok(Val::Bool(true));
            }
            "group" => {
                let path = pos
                    .first()
                    .or_else(|| kw.get("path"))
                    .or_else(|| kw.get("name"))
                    .ok_or(format!(
                        "{ctx}: missing group path (e.g. group(\"pavilion/drum\", [\"a\", \"b\"]))"
                    ))?
                    .as_str(&ctx)?
                    .to_string();
                let parts_val = kw
                    .get("parts")
                    .or_else(|| kw.get("children"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing parts list (e.g. [\"a\", \"b\"])"))?;
                let mut count = 0usize;
                match parts_val {
                    Val::Str(s) => {
                        self.scene
                            .set_part_group(s, &path)
                            .map_err(|e| format!("{ctx}: {e}"))?;
                        count += 1;
                    }
                    Val::List(items) => {
                        for it in items {
                            let pname = it.as_str(&ctx)?;
                            self.scene
                                .set_part_group(pname, &path)
                                .map_err(|e| format!("{ctx}: {e}"))?;
                            count += 1;
                        }
                    }
                    _ => {
                        return Err(format!(
                            "{ctx}: parts must be a part name string or list of part name strings"
                        ))
                    }
                }
                return Ok(Val::Num(count as f64));
            }
            "inst" | "instance" => {
                let proto = kw
                    .get("part")
                    .or_else(|| kw.get("mesh"))
                    .or_else(|| kw.get("proto"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing prototype mesh"))?
                    .as_mesh(&ctx)?;
                let at_val = kw
                    .get("at")
                    .or_else(|| kw.get("pos"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing at=(x,y,z) or at=[(x,y,z), ...]"))?;
                let positions: Vec<Vec3> = if let Ok(v) = at_val.as_vec3(&ctx) {
                    vec![v]
                } else {
                    at_val.as_vec3_list(&ctx)?
                };
                let n = positions.len();
                if n == 0 {
                    return Err(format!("{ctx}: at list must not be empty"));
                }
                let rots: Vec<Vec3> = if let Some(rv) = kw
                    .get("rot")
                    .or_else(|| kw.get("rotate"))
                    .or_else(|| pos.get(2))
                {
                    if let Ok(v) = rv.as_vec3(&ctx) {
                        vec![v; n]
                    } else {
                        let list = rv.as_vec3_list(&ctx)?;
                        if list.len() == 1 {
                            vec![list[0]; n]
                        } else if list.len() == n {
                            list
                        } else {
                            return Err(format!(
                                "{ctx}: rot list length ({}) must match at length ({n})",
                                list.len()
                            ));
                        }
                    }
                } else {
                    vec![Vec3::ZERO; n]
                };
                let parse_scale_item = |v: &Val| -> Result<Vec3, String> {
                    if let Ok(s) = v.as_num(&ctx) {
                        if !s.is_finite() || s <= 1e-9 {
                            return Err(format!("{ctx}: scale must be positive (got {s})"));
                        }
                        Ok(Vec3::splat(s))
                    } else {
                        let sv = v.as_vec3(&ctx)?;
                        if sv.x <= 1e-9 || sv.y <= 1e-9 || sv.z <= 1e-9 {
                            return Err(format!("{ctx}: scale components must be positive"));
                        }
                        Ok(sv)
                    }
                };
                let scales: Vec<Vec3> = if let Some(sv) = kw.get("scale").or_else(|| pos.get(3)) {
                    if let Ok(one) = parse_scale_item(sv) {
                        vec![one; n]
                    } else if let Val::List(items) = sv {
                        let mut out = Vec::with_capacity(items.len());
                        for it in items {
                            out.push(parse_scale_item(it)?);
                        }
                        if out.len() == 1 {
                            vec![out[0]; n]
                        } else if out.len() == n {
                            out
                        } else {
                            return Err(format!(
                                "{ctx}: scale list length ({}) must match at length ({n})",
                                out.len()
                            ));
                        }
                    } else {
                        return Err(format!("{ctx}: invalid scale value"));
                    }
                } else {
                    vec![Vec3::new(1.0, 1.0, 1.0); n]
                };
                let grp = kw
                    .get("group")
                    .or_else(|| kw.get("parent"))
                    .map(|v| v.as_str(&ctx).map(str::to_string))
                    .transpose()?;
                let default_name = arg_names
                    .pos
                    .first()
                    .and_then(|o| o.as_deref())
                    .or_else(|| arg_names.kw.get("part").map(String::as_str))
                    .or_else(|| arg_names.kw.get("proto").map(String::as_str))
                    .map(|s| s.trim_start_matches('_'))
                    .filter(|s| !s.is_empty())
                    .unwrap_or("inst");
                let inst_name = kw
                    .get("name")
                    .map(|v| v.as_str(&ctx))
                    .transpose()?
                    .unwrap_or(default_name)
                    .to_string();
                let transforms: Vec<sculta_core::instancing::Trs> = (0..n)
                    .map(|i| {
                        sculta_core::instancing::Trs::from_translation_rot_deg_scale(
                            positions[i],
                            rots[i],
                            scales[i],
                        )
                    })
                    .collect();
                let added = self
                    .scene
                    .add_instances(inst_name, proto, transforms, grp)
                    .map_err(|e| self.map_scene_err(&ctx, e))?;
                return Ok(Val::Num(added as f64));
            }
            "between" => {
                let a = kw
                    .get("a")
                    .or_else(|| pos.first())
                    .ok_or_else(|| {
                        format!("{ctx}: missing first face selector (e.g. between(top, sides))")
                    })?
                    .as_str(&ctx)?;
                let b = kw
                    .get("b")
                    .or_else(|| pos.get(1))
                    .ok_or_else(|| {
                        format!("{ctx}: missing second face selector (e.g. between(top, sides))")
                    })?
                    .as_str(&ctx)?;
                FaceSelector::parse_simple(a).map_err(|e| format!("{ctx}: {e}"))?;
                FaceSelector::parse_simple(b).map_err(|e| format!("{ctx}: {e}"))?;
                return Ok(Val::Str(format!("between:{a},{b}")));
            }
            "decal_anchor" | "anchor" if !matches!(pos.first(), Some(Val::Mesh(_))) => {
                let part_opt = kw.get("part").map(|v| v.as_str(&ctx)).transpose()?;
                let target_mesh = match part_opt {
                    Some(p) => self.scene.get_part(p).ok(),
                    None => self
                        .scene
                        .last_part_name()
                        .and_then(|p| self.scene.get_part(p).ok()),
                };
                let anchor = parse_decal_anchor_val(
                    &pos,
                    &kw,
                    target_mesh.map(std::sync::Arc::as_ref),
                    &ctx,
                )?;
                self.scene
                    .add_part_decal_anchor(part_opt, anchor)
                    .map_err(|e| self.map_scene_err(&ctx, e))?;
                return Ok(Val::Bool(true));
            }
            // Functional call equivalents of pipeline ops: e.g. cut(base, cyl(...)), bevel(nut, top_rim, 0.1)
            "add" | "union" | "cut" | "sub" | "diff" | "intersect" | "bevel" | "shell"
            | "extrude" | "inset" | "subsurf" | "subdiv" | "move" | "translate" | "rot"
            | "rotate" | "scale" | "align_z0" | "align" | "on" | "place_on" | "mirror"
            | "pattern_linear" | "pattern_radial" | "array" | "radial" | "mat" | "material"
            | "color" | "decimate" | "lod" | "smooth" | "flat" | "solidify" | "deform"
            | "unwrap" | "uv" | "tangents" | "decal_anchor" | "anchor" | "vcolor"
            | "bake_color" | "remesh" | "bisect" | "pivot" | "blend" | "blend_cut"
            | "blend_intersect" | "offset" | "wrap" | "drape" => {
                if pos.is_empty() {
                    return Err(format!("{ctx}: requires target mesh as first argument (or use `mesh | {name}(...)`)"));
                }
                let mut rest = pos;
                let first = rest.remove(0);
                let was_list = matches!(first, Val::List(_));
                // `drape(paths, target, ...)`: point paths in, point paths out (for wire()).
                if name == "drape" && matches!(&first, Val::List(items) if items.first().is_some_and(|it| matches!(it, Val::List(_)))) {
                    let Val::List(items) = &first else { unreachable!() };
                    let nested = items.first().is_some_and(|it| matches!(it, Val::List(inner) if inner.first().is_some_and(|x| matches!(x, Val::List(_)))));
                    let paths: Vec<Vec<Vec3>> = if nested {
                        items.iter().map(|it| point_list(it, &ctx)).collect::<Result<_, _>>()?
                    } else {
                        vec![point_list(&first, &ctx)?]
                    };
                    let (target, d) = drape_settings(rest.first(), &kw, &ctx)?;
                    let out = sculta_core::relief::drape::drape_paths(&paths, &target, &d).map_err(|e| format!("{ctx}: {e}"))?;
                    let to_val = |p: Vec<Vec3>| Val::List(p.into_iter().map(|q| Val::List(vec![Val::Num(q.x), Val::Num(q.y), Val::Num(q.z)])).collect());
                    return Ok(if nested { Val::List(out.into_iter().map(to_val).collect()) } else { to_val(out.into_iter().next().unwrap_or_default()) });
                }
                // `blend([a, b, c], k=)`: blend the list's members with each other, not their
                // hard union with nothing.
                if was_list
                    && rest.is_empty()
                    && matches!(name, "blend" | "blend_cut" | "blend_intersect")
                {
                    let Val::List(items) = first else { unreachable!() };
                    let mut ms = mesh_list(items, &ctx)?;
                    if ms.len() < 2 {
                        return Err(format!("{ctx}: needs at least two meshes to blend"));
                    }
                    let base = ms.remove(0);
                    let out = self.apply_pipe_op(Arc::new(base), name, vec![Val::List(ms.into_iter().map(|m| Val::Mesh(Arc::new(m))).collect())], kw, line)?;
                    return Ok(Val::Mesh(Arc::new(out)));
                }
                let base = self.mesh_or_union(first, &ctx)?;
                // `union([a, b, c])` / `add([a, b, c])`: the list is the whole operation.
                if was_list && rest.is_empty() && kw.is_empty() && matches!(name, "add" | "union") {
                    return Ok(Val::Mesh(base));
                }
                let out = self.apply_pipe_op(base, name, rest, kw, line)?;
                return Ok(Val::Mesh(Arc::new(out)));
            }
            _ => {}
        }

        let op_id = self.scene.next_op();
        let mut mesh = match name {
            "box" => {
                let sx = get_num_any(0, &["sx", "x", "w", "width"], None)?;
                let sy = get_num_any(1, &["sy", "y", "d", "depth"], Some(sx))?;
                let sz = get_num_any(2, &["sz", "z", "h", "height"], Some(sy))?;
                if !sx.is_finite()
                    || !sy.is_finite()
                    || !sz.is_finite()
                    || sx <= 1e-9
                    || sy <= 1e-9
                    || sz <= 1e-9
                {
                    return Err(format!(
                        "{ctx}: box requires positive dimensions (sx={sx}, sy={sy}, sz={sz})"
                    ));
                }
                sculta_core::primitives::make_box(sx, sy, sz, op_id)
            }
            "cyl" | "cylinder" | "prism" => {
                let r = get_num_any(0, &["r", "radius"], None)?;
                let h = get_num_any(1, &["h", "height", "len", "length"], None)?;
                if !r.is_finite() || !h.is_finite() || r <= 1e-9 || h <= 1e-9 {
                    return Err(format!(
                        "{ctx}: cyl requires positive radius and height (r={r}, h={h})"
                    ));
                }
                let segs = whole_count(
                    get_num_any(2, &["segs", "segments", "sides"], Some(32.0))?,
                    &ctx,
                )?;
                warn_if_clamped(self.scene, "cyl", "segs", segs, 3, 128);
                let mut m = sculta_core::primitives::make_cylinder(r, h, segs, op_id);
                orient_along_axis(&mut m, kw.get("axis").or_else(|| pos.get(3)), &ctx)?;
                m
            }
            "cone" | "frustum" => {
                let r0 = get_num_any(0, &["r0", "r_bot", "r_bottom"], None)?;
                let r1 = get_num_any(1, &["r1", "r_top"], None)?;
                let h = get_num_any(2, &["h", "height"], None)?;
                if !h.is_finite()
                    || h <= 1e-9
                    || !r0.is_finite()
                    || !r1.is_finite()
                    || r0 < 0.0
                    || r1 < 0.0
                    || r0.max(r1) <= 1e-9
                {
                    return Err(format!("{ctx}: cone requires positive height and at least one positive radius (r0={r0}, r1={r1}, h={h})"));
                }
                let segs = whole_count(get_num_any(3, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "cone", "segs", segs, 3, 128);
                let mut m = sculta_core::primitives::make_cone(r0, r1, h, segs, op_id);
                orient_along_axis(&mut m, kw.get("axis"), &ctx)?;
                m
            }
            "sphere" => {
                let r = get_num_any(0, &["r", "radius"], None)?;
                if !r.is_finite() || r <= 1e-9 {
                    return Err(format!("{ctx}: sphere requires positive radius (r={r})"));
                }
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "sphere", "segs", segs, 4, 96);
                // rings= sets the latitude bands explicitly, so a low-poly ball
                // (e.g. segs=6, rings=4) is possible; the default keeps at least 12.
                let rings = match kw.get("rings") {
                    Some(v) => {
                        let n = whole_count(v.as_num(&ctx)?, &ctx)?;
                        warn_if_clamped(self.scene, "sphere", "rings", n, 3, 48);
                        n
                    }
                    None => (segs / 2).max(12),
                };
                sculta_core::primitives::make_sphere(r, segs, rings, op_id)
            }
            "torus" => {
                let maj = get_num_any(0, &["R", "major"], None)?;
                let min = get_num_any(1, &["r", "minor"], None)?;
                if !maj.is_finite() || !min.is_finite() || maj <= 1e-9 || min <= 1e-9 {
                    return Err(format!(
                        "{ctx}: torus requires positive major and minor radii (R={maj}, r={min})"
                    ));
                }
                let segs = whole_count(get_num_any(2, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "torus", "segs", segs, 3, 96);
                // rings= sets the tube's cross-section segments explicitly, so a
                // low-poly ring (e.g. segs=8, rings=4) is possible; the default keeps at least 12.
                let rings = match kw.get("rings") {
                    Some(v) => {
                        let n = whole_count(v.as_num(&ctx)?, &ctx)?;
                        warn_if_clamped(self.scene, "torus", "rings", n, 3, 48);
                        n
                    }
                    None => (segs / 2).max(12),
                };
                sculta_core::primitives::make_torus(maj, min, segs, rings, op_id)
            }
            "revolve" => {
                let prof_val = kw
                    .get("profile")
                    .or_else(|| kw.get("points"))
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing profile list"))?;
                let prof = prof_val.as_vec2_list(&ctx)?;
                let segs = whole_count(get_num_any(1, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "revolve", "segs", segs, 3, 128);
                sculta_core::primitives::make_revolve(&prof, segs, op_id).map_err(|e| format!("{ctx}: {e}"))?
            }
            "arc_tube" => {
                let center = if let Some(v) = kw
                    .get("center")
                    .or_else(|| kw.get("at"))
                    .or_else(|| pos.first())
                {
                    v.as_vec3(&ctx)?
                } else {
                    Vec3::ZERO
                };
                let rx = get_num_any(1, &["rx", "r_x"], None)?;
                let rz = get_num_any(2, &["rz", "r_z"], Some(rx))?;
                let start = get_num_any(3, &["start", "start_deg", "a0"], Some(-90.0))?;
                let end = get_num_any(4, &["end", "end_deg", "a1"], Some(90.0))?;
                let r = get_num_any(5, &["r", "tube_r", "radius"], Some(0.08))?;
                let segs = whole_count(
                    get_num_any(6, &["segs", "segments", "arc_segs"], Some(16.0))?,
                    &ctx,
                )?;
                warn_if_clamped(self.scene, "arc_tube", "segs", segs, 4, 128);
                sculta_core::primitives::make_arc_tube(
                    center, rx, rz, start, end, r, segs, 12, op_id,
                )
                .map_err(|e| format!("{ctx}: {e}"))?
            }
            "tube" => {
                let pts = kw
                    .get("points")
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing points"))?
                    .as_vec3_list(&ctx)?;
                let r = get_num_any(1, &["r", "radius"], Some(0.08))?;
                let segs = whole_count(get_num_any(2, &["segs", "segments"], Some(12.0))?, &ctx)?;
                warn_if_clamped(self.scene, "tube", "segs", segs, 6, 64);
                let closed = kw
                    .get("closed")
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                sculta_core::primitives::make_tube(&pts, r, segs, closed, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "extrude2d" => {
                let pts = kw
                    .get("points")
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing points"))?
                    .as_vec2_list(&ctx)?;
                let z0 = get_num(1, "z0", Some(0.0))?;
                let z1 = get_num(2, "z1", Some(1.0))?;
                if let Some(holes_v) = kw.get("holes") {
                    let mut holes: Vec<Vec<(f64, f64)>> = Vec::new();
                    if let Val::List(items) = holes_v {
                        for h in items {
                            holes.push(h.as_vec2_list(&ctx)?);
                        }
                    } else {
                        return Err(format!("{ctx}: holes must be list of 2D polygons"));
                    }
                    sculta_core::curves::make_extrude_2d_with_holes(&pts, &holes, z0, z1, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    sculta_core::primitives::make_extrude_2d(&pts, z0, z1, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                }
            }
            "pipe" | "hollow_cyl" => {
                let r_out = get_num_any(0, &["r_out", "ro", "outer", "r"], None)?;
                let r_in = get_num_any(1, &["r_in", "ri", "inner"], None)?;
                let h = get_num_any(2, &["h", "height", "len", "length"], None)?;
                let segs = whole_count(get_num_any(3, &["segs", "segments"], Some(32.0))?, &ctx)?;
                warn_if_clamped(self.scene, "pipe", "segs", segs, 3, 128);
                let mut m = sculta_core::primitives::make_pipe(r_out, r_in, h, segs, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                orient_along_axis(&mut m, kw.get("axis").or_else(|| pos.get(4)), &ctx)?;
                m
            }
            "loft" => {
                let secs_val = kw
                    .get("sections")
                    .or_else(|| kw.get("profiles"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing sections [(z, [(x,y),...]), ...]"))?;
                let mut sections: Vec<(f64, Vec<(f64, f64)>)> = Vec::new();
                if let Val::List(items) = secs_val {
                    for it in items {
                        if let Val::List(pair) = it {
                            if pair.len() == 2 {
                                let z = pair[0].as_num(&ctx)?;
                                let poly = pair[1].as_vec2_list(&ctx)?;
                                sections.push((z, poly));
                                continue;
                            }
                        }
                        return Err(format!(
                            "{ctx}: each loft section must be (z, [(x,y), ...])"
                        ));
                    }
                } else {
                    return Err(format!("{ctx}: sections must be a list"));
                }
                let exact = kw
                    .get("exact")
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                let k0 = sections.first().map(|(_, p)| p.len()).unwrap_or(0);
                let all_same_k = k0 >= 3 && sections.iter().all(|(_, p)| p.len() == k0);
                let segs = if exact {
                    0
                } else {
                    let s = whole_count(get_num_any(1, &["segs", "segments"], Some(24.0))?, &ctx)?;
                    if !(all_same_k && s == k0 && k0 < 16) {
                        warn_if_clamped(self.scene, "loft", "segs", s, 8, 128);
                    }
                    s
                };
                let thickness = get_num_any(2, &["thickness", "t", "wall"], Some(0.0))?;
                let align = kw
                    .get("align")
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                sculta_core::primitives::make_loft_ext(&sections, segs, thickness, align, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "sheet" => {
                let rows_val = kw
                    .get("rows")
                    .or_else(|| kw.get("grid"))
                    .or_else(|| kw.get("points"))
                    .or_else(|| kw.get("pts"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing 3D point grid [[(x,y,z),...], ...]"))?;
                let mut grid: Vec<Vec<Vec3>> = Vec::new();
                if let Val::List(row_vals) = rows_val {
                    for rv in row_vals {
                        grid.push(rv.as_vec3_list(&ctx)?);
                    }
                } else {
                    return Err(format!("{ctx}: rows must be a list of 3D point lists"));
                }
                let thickness = get_num_any(1, &["thickness", "t", "wall"], Some(0.02))?;
                let wrap_u = kw
                    .get("wrap_u")
                    .or_else(|| kw.get("closed"))
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                sculta_core::primitives::make_sheet(&grid, thickness, wrap_u, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "thread" | "helix" => {
                let r_min = get_num_any(0, &["r_minor", "r_min", "r_in", "r0", "r"], None)?;
                let r_maj =
                    get_num_any(1, &["r_major", "r_maj", "r_out", "r1"], Some(r_min * 1.15))?;
                let pitch = get_num_any(2, &["pitch", "p"], Some(r_min * 0.3))?;
                let turns = get_num_any(3, &["turns", "n"], Some(4.0))?;
                let segs = whole_count(get_num_any(4, &["segs", "segments"], Some(28.0))?, &ctx)?;
                warn_if_clamped(self.scene, "thread", "segs", segs, 12, 96);
                if turns.is_finite() && turns * sculta_core::primitives::THREAD_RINGS_PER_PITCH as f64 > sculta_core::primitives::THREAD_MAX_RINGS as f64 {
                    let per = sculta_core::primitives::THREAD_MAX_RINGS as f64 / turns;
                    self.scene.push_warning(format!(
                        "thread: turns={turns} exceeds full resolution ({} turns); only {per:.1} rings per pitch, the profile is under-sampled: stack shorter thread() segments",
                        sculta_core::primitives::THREAD_MAX_RINGS / sculta_core::primitives::THREAD_RINGS_PER_PITCH
                    ));
                }
                sculta_core::primitives::make_thread(r_min, r_maj, pitch, turns, segs, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "sweep" => {
                let prof = kw
                    .get("profile")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing 2D profile"))?
                    .as_vec2_list(&ctx)?;
                let path = kw
                    .get("path")
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing 3D path"))?
                    .as_vec3_list(&ctx)?;
                let closed = kw
                    .get("closed")
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                let scale_end = kw
                    .get("scale_end")
                    .or_else(|| kw.get("taper"))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(1.0);
                let twist_deg = kw
                    .get("twist")
                    .or_else(|| kw.get("twist_deg"))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                if (scale_end - 1.0).abs() > 1e-6 || twist_deg.abs() > 1e-6 {
                    sculta_core::curves::make_sweep_advanced(
                        &prof, &path, scale_end, twist_deg, closed, op_id,
                    )
                    .map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    sculta_core::primitives::make_sweep(&prof, &path, closed, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?
                }
            }
            "svg" => {
                let src = kw
                    .get("src")
                    .or_else(|| kw.get("file"))
                    .or_else(|| kw.get("path"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing SVG file, markup or path data"))?
                    .as_str(&ctx)?;
                let size = get_num_any(1, &["size"], Some(10.0))?;
                let depth = get_num_any(2, &["depth", "d"], Some(0.5))?;
                let segs = whole_count(kw.get("segs").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(12.0), &ctx)?;
                let text = if src.trim_start().starts_with('<') || !src.trim_end().to_ascii_lowercase().ends_with(".svg") {
                    src.to_string()
                } else {
                    let bytes = self.scene.load_asset_bytes(src).map_err(|e| format!("{ctx}: {e}"))?;
                    String::from_utf8(bytes).map_err(|_| format!("{ctx}: '{src}' is not UTF-8 text"))?
                };
                sculta_core::relief::svg_solid(&text, size, depth, 0.0, segs, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "heightmap" | "relief" => {
                let src = kw
                    .get("src")
                    .or_else(|| kw.get("file"))
                    .or_else(|| kw.get("path"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing image file (PNG or PGM)"))?
                    .as_str(&ctx)?;
                let (w, l) = match kw.get("size").or_else(|| pos.get(1)) {
                    None => (10.0, None),
                    Some(Val::List(items)) if items.len() == 2 => (items[0].as_num(&ctx)?, Some(items[1].as_num(&ctx)?)),
                    Some(v) => (v.as_num(&ctx)?, None),
                };
                let depth = get_num_any(2, &["depth", "d"], Some(0.5))?;
                let base = kw.get("base").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or((depth * 0.3).max(1e-3));
                let invert = kw.get("invert").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let bytes = self.scene.load_asset_bytes(src).map_err(|e| format!("{ctx}: {e}"))?;
                let img = sculta_core::relief::image::decode_gray(&bytes).map_err(|e| format!("{ctx}: {e}"))?;
                // Keep the picture's aspect ratio unless both sides are given.
                let l = l.unwrap_or(w * img.h as f64 / img.w as f64);
                let cells = match kw.get("res") {
                    Some(v) => {
                        let r = v.as_num(&ctx)?;
                        if !(r > 0.0) {
                            return Err(format!("{ctx}: res must be positive"));
                        }
                        (w.max(l) / r).ceil() as usize + 1
                    }
                    None => whole_count(kw.get("cells").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(256.0), &ctx)?,
                };
                sculta_core::relief::heightfield(&img, w, l, depth, base, invert, cells, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "silhouette" => {
                let src = kw
                    .get("src")
                    .or_else(|| kw.get("file"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing image file (PNG, JPEG or PGM)"))?
                    .as_str(&ctx)?;
                let size = get_num_any(1, &["size"], Some(10.0))?;
                let depth = get_num_any(2, &["depth", "d"], Some(0.5))?;
                let o = trace_opts(&kw, &ctx)?;
                let bytes = self.scene.load_asset_bytes(src).map_err(|e| format!("{ctx}: {e}"))?;
                let img = sculta_core::relief::image::decode_gray(&bytes).map_err(|e| format!("{ctx}: {e}"))?;
                sculta_core::relief::silhouette(&img, &o, size, depth, 0.0, op_id).map_err(|e| format!("{ctx}: {e}"))?
            }
            "wire" | "beads" | "filigree" => {
                use sculta_core::filigree as fg;
                let res = kw.get("res").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let closed = kw.get("closed").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(false);
                let first = kw
                    .get("path")
                    .or_else(|| kw.get("paths"))
                    .or_else(|| kw.get("outline"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing the path (a point list, e.g. scroll(10) or bezier([...]))"))?;
                // One path, or a list of paths.
                let paths: Vec<Vec<Vec3>> = match first {
                    Val::List(items) if items.first().is_some_and(|it| matches!(it, Val::List(inner) if inner.first().is_some_and(|x| matches!(x, Val::List(_))))) => {
                        items.iter().map(|it| point_list(it, &ctx)).collect::<Result<_, _>>()?
                    }
                    v => vec![point_list(v, &ctx)?],
                };
                let (strokes, beads, k) = match name {
                    "wire" => {
                        // r= a number, or one radius per point of a single path (a taper of any shape).
                        let r_val = kw.get("r").or_else(|| kw.get("radius")).or_else(|| pos.get(1));
                        let per_point: Option<Vec<f64>> = match r_val {
                            Some(Val::List(items)) => Some(items.iter().map(|v| v.as_num(&ctx)).collect::<Result<_, _>>()?),
                            _ => None,
                        };
                        let r = match (&per_point, r_val) {
                            (Some(list), _) => list.iter().copied().fold(0.0f64, f64::max),
                            (None, Some(v)) => v.as_num(&ctx)?,
                            (None, None) => 0.3,
                        };
                        let r_end = kw.get("r_end").map(|v| v.as_num(&ctx)).transpose()?;
                        let strands = whole_count(kw.get("strands").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(1.0), &ctx)?;
                        let pitch = kw.get("twist").or_else(|| kw.get("pitch")).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(r * 6.0);
                        if !(r > 0.0 && pitch > 0.0) {
                            return Err(format!("{ctx}: r and twist must be positive"));
                        }
                        let tapered = per_point.is_some() || r_end.is_some();
                        if tapered && strands >= 2 {
                            return Err(format!("{ctx}: a tapered wire (r_end= or a list of radii) cannot also be twisted (strands=)"));
                        }
                        if tapered && closed {
                            return Err(format!("{ctx}: a tapered wire must be open (closed=false)"));
                        }
                        if let Some(e) = r_end {
                            if !(e.is_finite() && e > 0.0) {
                                return Err(format!("{ctx}: r_end must be positive"));
                            }
                        }
                        let mut st = Vec::new();
                        for p in &paths {
                            if let Some(list) = &per_point {
                                if paths.len() != 1 || list.len() != p.len() {
                                    return Err(format!(
                                        "{ctx}: a list of radii needs one path and one radius per point (path has {} points, got {} radii)",
                                        p.len(),
                                        list.len()
                                    ));
                                }
                                if list.iter().any(|v| !(v.is_finite() && *v > 0.0)) {
                                    return Err(format!("{ctx}: every radius must be positive"));
                                }
                                let mut s = fg::Stroke::new(p.clone(), r, false);
                                s.radii.clone_from(list);
                                st.push(s);
                            } else if let Some(e) = r_end {
                                st.push(fg::Stroke::tapered(p.clone(), r, e));
                            } else if strands >= 2 {
                                st.extend(fg::twisted(p, closed, r, strands, pitch));
                            } else {
                                st.push(fg::Stroke::new(p.clone(), r, closed));
                            }
                        }
                        let r = if let Some(e) = r_end { r.min(e) } else { per_point.as_ref().map_or(r, |l| l.iter().copied().fold(r, f64::min)) };
                        let k = kw.get("k").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(if strands >= 2 { r * 0.15 } else { r * 0.5 });
                        (st, Vec::new(), k)
                    }
                    "beads" => {
                        let d = get_num_any(1, &["d", "diameter"], Some(0.5))?;
                        let spacing = kw.get("spacing").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(d * 1.05);
                        if !(d > 0.0 && spacing > 0.0) {
                            return Err(format!("{ctx}: d and spacing must be positive"));
                        }
                        let b: Vec<fg::Bead> = paths
                            .iter()
                            .flat_map(|p| fg::bead_points(p, closed, spacing))
                            .map(|c| fg::Bead { c, r: d / 2.0 })
                            .collect();
                        let k = kw.get("k").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(d * 0.1);
                        (Vec::new(), b, k)
                    }
                    _ => {
                        let motif = kw.get("motif").map(|v| v.as_str(&ctx)).transpose()?.unwrap_or("scroll");
                        let size = kw.get("size").or_else(|| pos.get(1)).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(4.0);
                        let wire = kw.get("wire").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.25);
                        let frame = kw.get("frame").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(wire * 1.4);
                        let outline: Vec<(f64, f64)> = paths[0].iter().map(|p| (p.x, p.y)).collect();
                        let mut st = fg::panel(&outline, motif, size, wire, frame).map_err(|e| format!("{ctx}: {e}"))?;
                        let num = |key: &str, d: f64| -> Result<f64, String> {
                            Ok(kw.get(key).map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(d))
                        };
                        // Optional border: a twisted rope rim outside the frame, then a ring of granules.
                        let rim = num("rim", 0.0)?;
                        let strands = whole_count(num("strands", 3.0)?, &ctx)?;
                        let gran = num("granules", 0.0)?;
                        let mut edge = frame.max(wire);
                        if rim > 0.0 {
                            let path = fg::offset_outline(&outline, edge + rim * 0.8);
                            st.extend(fg::twisted(&path, true, rim, strands.max(2), rim * 5.0));
                            edge += rim * 1.6;
                        }
                        let mut beads = Vec::new();
                        if gran > 0.0 {
                            let path = fg::offset_outline(&outline, edge + gran * 0.4);
                            beads = fg::bead_points(&path, true, gran * 1.25)
                                .into_iter()
                                .map(|c| fg::Bead { c, r: gran / 2.0 })
                                .collect();
                        }
                        let k = num("k", wire * 0.5)?;
                        (st, beads, k)
                    }
                };
                if !(k.is_finite() && k >= 0.0) {
                    return Err(format!("{ctx}: k must be >= 0"));
                }
                let (m, info) = fg::build(&strokes, &beads, k, res, sculta_core::organic::DEFAULT_MAX_CELLS, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                if info.coarsened {
                    self.scene.push_warning(format!(
                        "{ctx}: the piece needs too many voxels at this detail; used res={:.4}. Wires thinner than about {:.3} will look faceted",
                        info.res,
                        info.res * 2.5
                    ));
                }
                m
            }
            "text3d" | "text" => {
                let txt = kw
                    .get("text")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing text string"))?
                    .as_str(&ctx)?;
                let h = get_num_any(1, &["size", "h", "height"], Some(0.5))?;
                let d = get_num_any(2, &["depth", "d", "t"], Some(0.1))?;
                sculta_core::primitives::make_text_3d(txt, h, d, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "gear" => {
                let teeth = whole_count(get_num_any(0, &["teeth", "z", "n"], None)?, &ctx)?;
                let module = get_num_any(1, &["module", "m"], Some(1.0))?;
                let h = get_num_any(2, &["h", "height"], Some(1.0))?;
                let pa = get_num_any(3, &["pressure_angle", "pa"], Some(20.0))?;
                let bore = get_num_any(4, &["bore", "bore_r"], Some(0.0))?;
                sculta_core::primitives::make_gear(teeth, module, h, pa, bore, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "cutter" | "cutters" | "prongs" | "microprongs" | "microprong" | "auto_prongs" => {
                use sculta_core::jewel::settings as js;
                let src = kw
                    .get("gems")
                    .or_else(|| pos.first())
                    .ok_or_else(|| format!("{ctx}: missing the gems part (e.g. {name}(stones))"))?
                    .as_mesh(&ctx)?;
                let gems = src.gems().to_vec();
                if gems.is_empty() {
                    return Err(format!("{ctx}: the part holds no gems (make them with gem())"));
                }
                let mpu = self.scene.unit.meters_per_unit() * 1000.0;
                let num = |k: &str| -> Result<Option<f64>, String> {
                    kw.get(k).map(|v| v.as_num(&ctx)).transpose()
                };
                let flag = |k: &str| -> Result<Option<bool>, String> {
                    kw.get(k).map(|v| v.as_bool(&ctx)).transpose()
                };
                let count = |k: &str| -> Result<Option<usize>, String> {
                    num(k)?.map(|x| whole_count(x, &ctx)).transpose()
                };
                // Lengths come in model units; JewelCraft works in mm.
                let mm = |k: &str| -> Result<Option<f64>, String> { Ok(num(k)?.map(|x| x * mpu)) };
                let detail = match count("detail")? {
                    Some(d) => Some(d),
                    None => count("segs")?,
                };
                if let Some(d) = detail {
                    if !(3..=256).contains(&d) {
                        return Err(format!("{ctx}: detail must be in 3..=256 (got {d})"));
                    }
                }
                match name {
                    "cutter" | "cutters" => {
                        let (hole, handle) = (flag("hole")?, flag("handle")?);
                        let (seat, curve) = (num("seat")?, flag("curve_seat")?);
                        if let Some(s) = seat {
                            if !(0.0..=1.0).contains(&s) {
                                return Err(format!("{ctx}: seat is a depth factor in 0..1 (got {s})"));
                            }
                        }
                        let edit = move |p: &mut js::CutterParams, _d: [f64; 3]| {
                            if let Some(h) = hole {
                                p.set_hole(h);
                            }
                            if let Some(h) = handle {
                                p.set_handle(h);
                            }
                            if let Some(s) = seat {
                                p.seat_depth = s;
                            }
                            if let Some(c) = curve {
                                p.use_curve_seat = c;
                            }
                            if let Some(d) = detail {
                                p.detalization = d.max(12);
                            }
                        };
                        js::make_cutters(&gems, mpu, &edit, op_id).map_err(|e| format!("{ctx}: {e}"))?
                    }
                    "prongs" => {
                        let n = match count("n")? {
                            Some(n) => Some(n),
                            None => count("count")?,
                        };
                        let d = match mm("d")? {
                            Some(d) => Some(d),
                            None => mm("diameter")?,
                        };
                        let (top, bottom) = (mm("top")?, mm("bottom")?);
                        let deg = |k: &str| -> Result<Option<f64>, String> { Ok(num(k)?.map(f64::to_radians)) };
                        let (position, alignment, pivot) = (deg("position")?, deg("alignment")?, deg("pivot")?);
                        let inter = num("intersection")?;
                        // An explicit prong count means that many prongs unless symmetry= says otherwise.
                        let sym = match flag("symmetry")? {
                            Some(v) => Some(v),
                            None if n.is_some() => Some(false),
                            None => None,
                        };
                        let (bump, taper) = (num("bump")?, num("taper")?);
                        if n == Some(0) {
                            return Err(format!("{ctx}: n must be at least 1"));
                        }
                        let edit = move |p: &mut js::ProngParams, _d: [f64; 3]| {
                            if let Some(v) = n { p.number = v; }
                            if let Some(v) = d { p.diameter = v; }
                            if let Some(v) = top { p.z1 = v; }
                            if let Some(v) = bottom { p.z2 = v; }
                            if let Some(v) = position { p.position = v; }
                            if let Some(v) = alignment { p.alignment = v; }
                            if let Some(v) = pivot { p.symmetry_pivot = v; }
                            if let Some(v) = inter { p.intersection = v; }
                            if let Some(v) = sym { p.use_symmetry = v; }
                            if let Some(v) = bump { p.bump_scale = v; }
                            if let Some(v) = taper { p.taper = v; }
                            if let Some(v) = detail { p.detalization = v; }
                        };
                        js::make_prongs(&gems, mpu, &edit, op_id).map_err(|e| format!("{ctx}: {e}"))?
                    }
                    "microprongs" | "microprong" => {
                        let vals = [
                            mm("side_w")?, mm("side_l")?, mm("side_h")?, mm("wedge")?, mm("side_offset")?,
                            mm("between_w")?, mm("between_l")?, mm("between_h")?, mm("between_wedge")?,
                            mm("between_offset")?,
                        ];
                        let (tilt, rotz) = (num("tilt")?.map(f64::to_radians), num("rotation")?.map(f64::to_radians));
                        let (bt, bb, bw) = (num("bevel_top")?, num("bevel_bottom")?, num("bevel_wedge")?);
                        let (between, side, closed) = (flag("between")?, flag("side")?, flag("closed")?);
                        let segs = count("segs")?;
                        let channel = flag("channel")?;
                        let channel_d = match mm("channel_d")? {
                            Some(v) => Some(v),
                            None => mm("channel_diameter")?,
                        };
                        let channel_off = mm("channel_offset")?;
                        let path = match kw.get("path") {
                            Some(v) => {
                                let up = kw.get("up").map(|u| u.as_vec3(&ctx)).transpose()?;
                                Some(
                                    sculta_core::jewel::layout::Path::new(&v.as_vec3_list(&ctx)?, up)
                                        .map_err(|e| format!("{ctx}: {e}"))?,
                                )
                            }
                            None => None,
                        };
                        if path.is_none() && (channel == Some(true) || channel_d.is_some() || channel_off.is_some()) {
                            return Err(format!("{ctx}: the channel follows a path; pass path= (the curve the gems were distributed on)"));
                        }
                        let edit = move |p: &mut js::MicroprongParams| {
                            let slots: [&mut f64; 10] = [
                                &mut p.side_x, &mut p.side_y, &mut p.side_z1, &mut p.side_z2, &mut p.side_loc_z,
                                &mut p.between_x, &mut p.between_y, &mut p.between_z1, &mut p.between_z2,
                                &mut p.between_loc_z,
                            ];
                            for (slot, v) in slots.into_iter().zip(vals) {
                                if let Some(v) = v { *slot = v; }
                            }
                            if let Some(v) = tilt { p.rot_x = v; }
                            if let Some(v) = rotz { p.rot_z = v; }
                            if let Some(v) = bt { p.bevel_top = v.clamp(0.0, 50.0); }
                            if let Some(v) = bb { p.bevel_btm = v.clamp(0.0, 50.0); }
                            if let Some(v) = bw { p.bevel_wedge = v.clamp(0.0, 100.0); }
                            if let Some(v) = between { p.use_between = v; }
                            if let Some(v) = side { p.use_side = v; }
                            if let Some(v) = closed { p.closed = v; }
                            if let Some(v) = segs { p.bevel_segments = v.max(1); }
                            if let Some(v) = channel { p.use_channel = v; }
                            if let Some(v) = channel_d { p.channel_diameter = v.max(0.0); }
                            if let Some(v) = channel_off { p.channel_loc_z = v; }
                        };
                        match &path {
                            Some(path) => js::make_microprongs_on_path(&gems, path, mpu, &edit, op_id),
                            None => js::make_microprongs(&gems, mpu, &edit, op_id),
                        }
                        .map_err(|e| format!("{ctx}: {e}"))?
                    }
                    _ => {
                        let mut p = js::AutoProngParams::default();
                        if let Some(v) = num("size")? { p.size_ratio = v.clamp(0.1, 0.5); }
                        if let Some(v) = num("height")? { p.height_ratio = v.clamp(0.1, 1.0); }
                        if let Some(v) = num("gap")? { p.gap = v.clamp(0.1, 1.0); }
                        if let Some(v) = mm("max_gap")? { p.max_gap = v.max(0.0); }
                        if let Some(v) = mm("merge")? { p.merge_distance = v.max(0.0); }
                        if let Some(v) = num("uniformity")? { p.uniformity = v.clamp(0.0, 1.0); }
                        if let Some(v) = mm("step")? { p.size_step = v.max(0.001); }
                        if let Some(v) = num("bump")? { p.bump_scale = v; }
                        if let Some(v) = num("taper")? { p.taper = v.max(0.0); }
                        if let Some(d) = detail { p.detalization = d; }
                        let m = js::make_auto_prongs(&gems, mpu, &p, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                        if m.faces.is_empty() {
                            return Err(format!("{ctx}: no gem pairs within max_gap; raise max_gap= or move the gems closer"));
                        }
                        m
                    }
                }
            }
            "gem" => {
                let cut_name = kw
                    .get("cut")
                    .or_else(|| pos.first())
                    .map(|v| v.as_str(&ctx))
                    .transpose()?
                    .unwrap_or("round");
                let stone_name = kw
                    .get("stone")
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_str(&ctx))
                    .transpose()?
                    .unwrap_or("diamond");
                let opt = |keys: &[&str]| -> Result<Option<f64>, String> {
                    keys.iter()
                        .find_map(|k| kw.get(*k))
                        .map(|v| v.as_num(&ctx))
                        .transpose()
                };
                let mut size = sculta_core::jewel::GemSize {
                    size: match kw.get("size").or_else(|| pos.get(1)) {
                        Some(v) => Some(v.as_num(&ctx)?),
                        None => None,
                    },
                    w: opt(&["w", "width"])?,
                    l: opt(&["l", "length"])?,
                    h: opt(&["h", "depth"])?,
                };
                let mpu = self.scene.unit.meters_per_unit() * 1000.0;
                if let Some(ct) = opt(&["ct"])? {
                    let is_round_diamond = sculta_core::jewel::cut(cut_name).is_some_and(|c| c.key == "ROUND")
                        && sculta_core::jewel::stone(stone_name).is_some_and(|s| s.key == "DIAMOND");
                    if !is_round_diamond {
                        return Err(format!("{ctx}: ct= sizing is for round diamonds only; give size= instead"));
                    }
                    if size.size.is_some() {
                        return Err(format!("{ctx}: give either size= or ct=, not both"));
                    }
                    if !(ct.is_finite() && ct > 0.0) {
                        return Err(format!("{ctx}: ct must be positive"));
                    }
                    size.size = Some(sculta_core::jewel::round_diamond_ct_to_mm(ct) / mpu);
                }
                if (mpu - 1.0).abs() > 1e-9 && !self.gem_unit_warned {
                    self.gem_unit_warned = true;
                    self.scene.push_warning(format!(
                        "gem: sizes are in model units ({}); jewelry is usually modeled with units(\"mm\") first",
                        self.scene.unit.symbol()
                    ));
                }
                sculta_core::jewel::make_gem(cut_name, stone_name, size, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            "instance_faces" => {
                let proto = kw
                    .get("part")
                    .or_else(|| pos.first())
                    .ok_or_else(|| format!("{ctx}: missing the part to copy (e.g. instance_faces(stone, faces))"))?
                    .as_mesh(&ctx)?;
                let faces = kw
                    .get("faces")
                    .or_else(|| pos.get(1))
                    .ok_or_else(|| format!("{ctx}: missing the mesh whose faces get a copy"))?
                    .as_mesh(&ctx)?;
                if faces.faces.len() > 5000 {
                    return Err(format!("{ctx}: {} faces is more than the 5000 supported", faces.faces.len()));
                }
                let pivot = kw.get("pivot").map(|v| v.as_vec3(&ctx)).transpose()?.unwrap_or(Vec3::ZERO);
                let mut m = sculta_core::jewel::layout::instance_faces(&proto, &faces, pivot);
                if m.faces.is_empty() {
                    return Err(format!("{ctx}: no usable faces (all degenerate?)"));
                }
                for f in &mut m.faces {
                    f.op_id = op_id;
                }
                m
            }
            "relax" => {
                use sculta_core::jewel::spacing as sp;
                let mpu = self.scene.unit.meters_per_unit() * 1000.0;
                let src = kw
                    .get("gems")
                    .or_else(|| pos.first())
                    .ok_or_else(|| format!("{ctx}: missing the gems to relax (e.g. relax(pave, fixed=center))"))?
                    .as_mesh(&ctx)?;
                if src.gems().is_empty() {
                    return Err(format!("{ctx}: the part holds no gems (make them with gem())"));
                }
                let fixed = kw.get("fixed").map(|v| v.as_mesh(&ctx)).transpose()?;
                let surface = kw.get("surface").map(|v| v.as_mesh(&ctx)).transpose()?;
                let mut p = sp::RelaxParams::defaults(mpu);
                let opt = |k: &str| -> Result<Option<f64>, String> { kw.get(k).map(|v| v.as_num(&ctx)).transpose() };
                if let Some(v) = opt("spacing")? { p.spacing = v; }
                if let Some(v) = opt("tether")? { p.tether = v.max(0.0); }
                if let Some(v) = opt("tolerance")? { p.tolerance = v.max(0.0); }
                if let Some(v) = opt("strength")? { p.strength = v.clamp(0.01, 10.0); }
                if let Some(v) = opt("radius")? {
                    if v <= 0.0 {
                        return Err(format!("{ctx}: radius must be positive"));
                    }
                    if fixed.is_none() {
                        return Err(format!("{ctx}: radius= limits movement around fixed= gems; give fixed="));
                    }
                    p.radius = Some(v);
                }
                if let Some(v) = opt("steps")? { p.max_steps = whole_count(v, &ctx)?.clamp(1, 20000); }
                if let Some(v) = kw.get("attract") { p.attract = v.as_bool(&ctx)?; }
                if src.gems().len() + fixed.as_ref().map_or(0, |f| f.gems().len()) > 2000 {
                    return Err(format!("{ctx}: more than 2000 gems"));
                }
                let fixed_gems = fixed.as_ref().map_or_else(Vec::new, |f| f.gems().to_vec());
                let (moves, steps) = sp::relax(src.gems(), &fixed_gems, surface.as_ref(), &p);
                let mut m = match sp::apply_moves(&src, &moves) {
                    Ok(m) => m,
                    Err(_) => {
                        // Fused gems (overlapping copies of one batch): make them again apart.
                        self.scene.push_warning(
                            "relax: gems in this part were fused together, so they were rebuilt from their cut, stone and size (custom materials are reset)",
                        );
                        sp::rebuild_moved(&src, &moves, op_id).map_err(|e| format!("{ctx}: {e}"))?
                    }
                };
                let moved = src.gems().iter().zip(&moves).filter(|(g, mv)| (g.origin - mv.origin).len() > p.settle * 10.0).count();
                let pairs = sculta_core::jewel::gem_overlaps(m.gems(), (p.spacing - p.tolerance) / 1.0001);
                self.scene.push_note(format!(
                    "relax: moved {moved} of {} gem(s) in {steps} step(s){}; {} pair(s) still closer than {:.3} mm",
                    moves.len(),
                    if steps >= p.max_steps { " (step limit reached)" } else { "" },
                    pairs.len(),
                    (p.spacing - p.tolerance) * mpu
                ));
                for f in &mut m.faces {
                    f.op_id = op_id;
                }
                m
            }
            "distribute" => {
                use sculta_core::jewel::layout as jl;
                let proto = kw
                    .get("gem")
                    .or_else(|| pos.first())
                    .ok_or_else(|| format!("{ctx}: missing the gem to copy (e.g. distribute(g, path, n=12))"))?
                    .as_mesh(&ctx)?;
                let Some(g0) = proto.gems().first().cloned() else {
                    return Err(format!("{ctx}: the first argument holds no gem (make it with gem())"));
                };
                if proto.gems().len() > 1 {
                    return Err(format!("{ctx}: the first argument must hold exactly one gem"));
                }
                let pts = kw
                    .get("path")
                    .or_else(|| pos.get(1))
                    .ok_or_else(|| format!("{ctx}: missing the path (a point list: size_curve(), bezier(), ...)"))?
                    .as_vec3_list(&ctx)?;
                let opt = |keys: &[&str]| -> Result<Option<f64>, String> {
                    keys.iter().find_map(|k| kw.get(*k)).map(|v| v.as_num(&ctx)).transpose()
                };
                let mut sizes = Vec::new();
                if let Some(v) = kw.get("sizes") {
                    if kw.contains_key("n") || kw.contains_key("count") || kw.contains_key("size") {
                        return Err(format!("{ctx}: give sizes=[(qty, size), ...] or n= with size=, not both"));
                    }
                    let Val::List(items) = v else {
                        return Err(format!("{ctx}: sizes must be a list of (qty, size) pairs"));
                    };
                    for it in items {
                        match it {
                            Val::List(p) if p.len() == 2 => {
                                let q = whole_count(p[0].as_num(&ctx)?, &ctx)?;
                                let s = p[1].as_num(&ctx)?;
                                if !(s.is_finite() && s > 0.0) {
                                    return Err(format!("{ctx}: gem sizes must be positive"));
                                }
                                sizes.extend(std::iter::repeat_n(s, q));
                            }
                            _ => return Err(format!("{ctx}: sizes must be a list of (qty, size) pairs")),
                        }
                    }
                } else {
                    let n = whole_count(
                        opt(&["n", "count"])?.ok_or_else(|| format!("{ctx}: give n= (how many gems) or sizes="))?,
                        &ctx,
                    )?;
                    let s = opt(&["size"])?.unwrap_or_else(|| g0.dims()[1]);
                    if !(s.is_finite() && s > 0.0) {
                        return Err(format!("{ctx}: size must be positive"));
                    }
                    sizes = vec![s; n];
                }
                if sizes.is_empty() {
                    return Err(format!("{ctx}: nothing to distribute (n=0)"));
                }
                if sizes.len() > 2000 {
                    return Err(format!("{ctx}: {} gems is more than the 2000 supported", sizes.len()));
                }
                let up = kw.get("up").map(|v| v.as_vec3(&ctx)).transpose()?;
                if up.is_some_and(|u| u.len_sq() < 1e-24) {
                    return Err(format!("{ctx}: up must be a non-zero vector"));
                }
                let path = jl::Path::new(&pts, up).map_err(|e| format!("{ctx}: {e}"))?;
                let p = jl::DistributeParams {
                    sizes,
                    start: opt(&["start"])?.unwrap_or(0.0),
                    end: opt(&["end"])?.unwrap_or(100.0),
                    spacing: opt(&["spacing", "gap"])?,
                    rot_x: opt(&["tilt", "rot_x"])?.unwrap_or(0.0).to_radians(),
                    rot_z: opt(&["rotation", "rot_z"])?.unwrap_or(0.0).to_radians(),
                    loc_z: opt(&["offset", "loc_z"])?.unwrap_or(0.0),
                };
                let mut m = jl::distribute(&proto, &path, &p).map_err(|e| format!("{ctx}: {e}"))?;
                for f in &mut m.faces {
                    f.op_id = op_id;
                }
                m
            }
            "load_scene" | "load_solid" => {
                let path = kw
                    .get("path")
                    .or_else(|| pos.first())
                    .ok_or_else(|| format!("{ctx}: missing GLB path or asset"))?
                    .as_str(&ctx)?;
                let yup = kw
                    .get("yup")
                    .or_else(|| pos.get(1))
                    .map(|value| value.as_bool(&ctx))
                    .transpose()?;
                let parts = self
                    .scene
                    .load_glb_parts(path, yup)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                if name == "load_solid" {
                    sculta_core::import::union_glb_parts(parts)
                        .map_err(|e| format!("{ctx}: {e}"))?
                } else {
                    let tx = self.scene.begin_transaction();
                    for (part, mesh) in parts {
                        if let Err(err) = self.scene.set_part(part.clone(), mesh) {
                            self.scene.abort_transaction(tx);
                            return Err(self.map_scene_err(&ctx, err));
                        }
                        self.vars.remove(&part);
                    }
                    return Ok(Val::Bool(true));
                }
            }
            "load" | "import" => {
                let path_or_key = kw
                    .get("path")
                    .or_else(|| kw.get("file"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing path/asset string"))?
                    .as_str(&ctx)?;
                let yup = kw
                    .get("yup")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?;
                self.scene
                    .load_asset_mesh_with_opts(path_or_key, yup)
                    .map_err(|e| format!("{ctx}: {e}"))?
            }
            _ => {
                let mut known: Vec<&str> = CALL_NAMES.to_vec();
                known.extend_from_slice(PIPE_OP_NAMES);
                return Err(format!(
                    "{ctx}: unknown function '{name}'{}",
                    unknown_name_hint(name, &known)
                ));
            }
        };

        // Optional placement kwargs common to all primitives: rot=, at= (single OR multi-point!), z0=
        if let Some(rot) = kw.get("rot").or_else(|| kw.get("rotate")) {
            let rv = rot.as_vec3(&ctx)?;
            mesh.rotate_deg(rv.x, rv.y, rv.z);
        }
        if name != "arc_tube" {
            if let Some(at) = kw.get("at").or_else(|| kw.get("center")) {
                let pts = at.as_vec3_list(&ctx)?;
                if pts.len() > MAX_BATCH_POINTS {
                    return Err(format!(
                        "{ctx}: at=[...] count {} exceeds limit ({MAX_BATCH_POINTS})",
                        pts.len()
                    ));
                }
                if pts.len() == 1 {
                    mesh.translate(pts[0]);
                } else if pts.len() > 1 {
                    let base = mesh;
                    let base_bb = base.aabb();
                    let mut combined = PolyMesh::new();
                    let mut inst_bbs: Vec<Aabb> = Vec::with_capacity(pts.len());
                    for p in pts {
                        let mut inst = base.clone();
                        inst.translate(p);
                        let ibb = if base_bb.is_valid() {
                            Aabb {
                                min: base_bb.min + p,
                                max: base_bb.max + p,
                            }
                        } else {
                            inst.aabb()
                        };
                        if combined.faces.is_empty() {
                            combined = inst;
                        } else if inst_bbs.iter().any(|b| b.overlaps(&ibb, 1e-5)) {
                            combined = sculta_core::boolean::boolean_op(
                                &combined,
                                &inst,
                                BoolOp::Union,
                                None,
                                op_id,
                            )
                            .map_err(|e| format!("{ctx}: {e}"))?;
                        } else {
                            combined.append_mesh(&inst);
                        }
                        if self.scene.max_faces_per_part > 0
                            && combined.faces.len() > self.scene.max_faces_per_part
                        {
                            return Err(format!(
                                "{ctx}: at=[...] exceeded face limit ({} > {})",
                                combined.faces.len(),
                                self.scene.max_faces_per_part
                            ));
                        }
                        inst_bbs.push(ibb);
                    }
                    mesh = combined;
                }
            }
        }
        if name != "extrude2d" {
            if let Some(z0v) = kw.get("z0") {
                let z0 = z0v.as_num(&ctx)?;
                let bb = mesh.aabb();
                if bb.is_valid() {
                    mesh.translate(Vec3::new(0.0, 0.0, z0 - bb.min.z));
                }
            }
        }
        Ok(Val::Mesh(Arc::new(mesh)))
    }

    /// A mesh, or a list of meshes taken as their boolean union, so
    /// `[cyl(...) for i in range(n)] | flat()` and `add([a, b])` work.
    fn mesh_or_union(&mut self, v: Val, ctx: &str) -> Result<Arc<PolyMesh>, String> {
        match v {
            Val::List(items) => {
                let mut meshes = mesh_list(items, ctx)?;
                let first = meshes.remove(0);
                if meshes.is_empty() {
                    return Ok(Arc::new(first));
                }
                let op_id = self.scene.next_op();
                sculta_core::boolean::boolean_batch(&first, &meshes, BoolOp::Union, None, op_id)
                    .map(Arc::new)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            Val::Mesh(m) => Ok(m),
            other => other.as_mesh(ctx).map(Arc::new),
        }
    }

    fn apply_pipe_op(
        &mut self,
        mesh: Arc<PolyMesh>,
        op_name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<PolyMesh, String> {
        let (mut out, certs) = self.apply_pipe_op_certified(mesh, None, op_name, pos, kw, line)?;
        if let Some((si, mf)) = certs {
            out.add_certificates(si, mf);
        }
        Ok(out)
    }

    fn apply_pipe_op_certified(
        &mut self,
        mesh: Arc<PolyMesh>,
        known_certs: Option<(bool, bool)>,
        op_name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<(PolyMesh, Option<(bool, bool)>), String> {
        let res = if is_boolean_op(op_name) {
            self.apply_boolean_op_certified(mesh, known_certs, op_name, pos, kw, line)
                .map(|(m, certs)| (m, Some(certs)))
        } else {
            self.apply_pipe_op_inner(Arc::unwrap_or_clone(mesh), op_name, pos, kw, line)
                .map(|m| (m, None))
        };
        res.map_err(|err| attach_topic_usage_hint(op_name, err))
    }

    fn apply_boolean_op_certified(
        &mut self,
        mesh: Arc<PolyMesh>,
        known_certs: Option<(bool, bool)>,
        op_name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<(PolyMesh, (bool, bool)), String> {
        let ctx = format!("line {line}: | {op_name}()");
        if let Some(allowed) = allowed_pipe_kwargs(op_name) {
            check_allowed_kwargs(&kw, allowed, &ctx)?;
        }
        check_positional_count(pos.len(), max_pipe_positional(op_name), allowed_pipe_kwargs(op_name), &ctx)?;
        let op_id = self.scene.next_op();
        let kind = match op_name {
            "add" | "union" => BoolOp::Union,
            "intersect" => BoolOp::Intersect,
            _ => BoolOp::Difference,
        };
        let operand = pos.first().or_else(|| kw.get("other")).ok_or(format!("{ctx}: missing operand"))?;
        // A list operand stands for its union: add/cut take every mesh as a tool;
        // intersect keeps what lies inside any of them.
        let mut others: Vec<PolyMesh> = match operand {
            Val::List(items) => mesh_list(items.clone(), &ctx)?,
            v => vec![v.as_mesh(&ctx)?],
        };
        if kind == BoolOp::Intersect && others.len() > 1 {
            let first = others.remove(0);
            let (u, _) = sculta_core::boolean::boolean_batch_owned_certified(
                first,
                None,
                &others,
                BoolOp::Union,
                None,
                op_id,
            )
            .map_err(|e| format!("{ctx}: {e}"))?;
            others = vec![u];
        }
        let placements = if let Some(at) = kw.get("at") {
            let pts = at.as_vec3_list(&ctx)?;
            if pts.len() > MAX_BATCH_POINTS {
                return Err(format!("{ctx}: at=[...] count {} exceeds limit ({MAX_BATCH_POINTS})", pts.len()));
            }
            pts
        } else {
            vec![Vec3::ZERO]
        };
        if placements.len() * others.len() > MAX_BATCH_POINTS {
            return Err(format!(
                "{ctx}: {} tools x {} placements exceeds limit ({MAX_BATCH_POINTS})",
                others.len(),
                placements.len()
            ));
        }
        if placements.len() * others.len() > 1 {
            let tools: Vec<PolyMesh> = placements
                .iter()
                .flat_map(|&p| {
                    others.iter().map(move |o| {
                        let mut inst = o.clone();
                        if p.len_sq() > 1e-12 {
                            inst.translate(p);
                        }
                        inst
                    })
                })
                .collect();
            match Arc::try_unwrap(mesh) {
                Ok(owned) => sculta_core::boolean::boolean_batch_owned_certified(
                    owned,
                    known_certs,
                    &tools,
                    kind,
                    None,
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}")),
                Err(shared) => sculta_core::boolean::boolean_batch_certified(
                    &shared,
                    known_certs,
                    &tools,
                    kind,
                    None,
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}")),
            }
        } else if let (Some(&p), Some(o)) = (placements.first(), others.pop()) {
            let mut inst = o;
            if p.len_sq() > 1e-12 {
                inst.translate(p);
            }
            match Arc::try_unwrap(mesh) {
                Ok(owned) => sculta_core::boolean::boolean_op_owned_certified(
                    owned,
                    known_certs,
                    &inst,
                    kind,
                    None,
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}")),
                Err(shared) => sculta_core::boolean::boolean_op_certified(
                    &shared,
                    known_certs,
                    &inst,
                    kind,
                    None,
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}")),
            }
        } else {
            let out = Arc::unwrap_or_clone(mesh);
            let certs = known_certs.unwrap_or((false, false));
            Ok((out, certs))
        }
    }

    /// Warn when an organic op's voxels are too coarse for its radius or were coarsened to fit.
    fn organic_note(&mut self, ctx: &str, k: f64, res: f64, info: &sculta_core::organic::BlendInfo) {
        if info.coarsened && res > 0.0 {
            self.scene.push_warning(format!(
                "{ctx}: res={res} needs too many voxels; used res={:.4} ({}x{}x{} grid)",
                info.res, info.cells[0], info.cells[1], info.cells[2]
            ));
        }
        if k > 0.0 && k < 2.0 * info.res {
            self.scene.push_warning(format!(
                "{ctx}: radius {k} is under two voxels (res={:.4}); pass a smaller res= for a visible fillet",
                info.res
            ));
        }
    }

    fn apply_pipe_op_inner(
        &mut self,
        mut mesh: PolyMesh,
        op_name: &str,
        pos: Vec<Val>,
        kw: HashMap<String, Val>,
        line: usize,
    ) -> Result<PolyMesh, String> {
        let ctx = format!("line {line}: | {op_name}()");
        if let Some(allowed) = allowed_pipe_kwargs(op_name) {
            check_allowed_kwargs(&kw, allowed, &ctx)?;
        }
        check_positional_count(
            pos.len(),
            max_pipe_positional(op_name),
            allowed_pipe_kwargs(op_name),
            &ctx,
        )?;
        let op_id = self.scene.next_op();
        match op_name {
            "bevel" => {
                let sel_s = kw
                    .get("edges")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing edges selector"))?
                    .as_str(&ctx)?;
                let sel = EdgeSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let w = kw
                    .get("w")
                    .or_else(|| kw.get("width"))
                    .or_else(|| kw.get("r"))
                    .or_else(|| kw.get("radius"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing width"))?
                    .as_num(&ctx)?;
                let segs = whole_count(
                    kw.get("segs")
                        .or_else(|| kw.get("segments"))
                        .or_else(|| pos.get(2))
                        .map(|v| v.as_num(&ctx))
                        .transpose()?
                        .unwrap_or(1.0),
                    &ctx,
                )?;
                let (out, warn) =
                    sculta_core::ops::bevel_edges_with_warning(&mesh, &sel, w, segs, op_id)
                        .map_err(|e| format!("{ctx}: {e}"))?;
                if let Some(msg) = warn {
                    self.scene.push_warning(msg);
                }
                Ok(out)
            }
            "shell" => {
                let t = kw
                    .get("t")
                    .or_else(|| kw.get("thickness"))
                    .or_else(|| kw.get("wall"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing thickness"))?
                    .as_num(&ctx)?;
                let open_top = kw
                    .get("open_top")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                sculta_core::ops::shell_solid(&mesh, t, open_top, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "extrude" => {
                let sel_s = kw
                    .get("faces")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing faces selector"))?
                    .as_str(&ctx)?;
                let sel = FaceSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let dist = kw
                    .get("dist")
                    .or_else(|| kw.get("d"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing dist"))?
                    .as_num(&ctx)?;
                sculta_core::ops::extrude_faces(&mesh, &sel, dist, None, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "inset" => {
                let sel_s = kw
                    .get("faces")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing faces selector"))?
                    .as_str(&ctx)?;
                let sel = FaceSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
                let amt = kw
                    .get("amt")
                    .or_else(|| kw.get("amount"))
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing amount"))?
                    .as_num(&ctx)?;
                let depth = kw
                    .get("depth")
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                sculta_core::ops::inset_faces(&mesh, &sel, amt, depth, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "subsurf" | "subdiv" => {
                let lv = kw
                    .get("levels")
                    .or_else(|| kw.get("level"))
                    .or_else(|| kw.get("n"))
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(1.0);
                let lv = whole_count(lv, &ctx)?;
                warn_if_clamped(self.scene, "subsurf", "levels", lv, 0, 4);
                let crease_deg = if let Some(cv) = kw.get("crease").or_else(|| pos.get(1)) {
                    match cv {
                        Val::Bool(true) => Some(55.0),
                        Val::Bool(false) => None,
                        Val::Num(deg) if deg.is_finite() && *deg > 0.0 => Some(*deg),
                        Val::Num(deg) if deg.is_finite() && *deg <= 0.0 => None,
                        _ => {
                            return Err(format!(
                                "{ctx}: invalid crease value (expected bool or finite angle in degrees)"
                            ))
                        }
                    }
                } else {
                    None
                };
                let eff_lv = lv.min(4);
                if self.scene.max_faces_per_part > 0 && eff_lv > 0 {
                    let corners: usize = mesh.faces.iter().map(|f| f.verts.len()).sum();
                    let est_faces =
                        corners.saturating_mul(4usize.saturating_pow((eff_lv - 1) as u32));
                    if est_faces > self.scene.max_faces_per_part {
                        return Err(format!(
                            "{ctx}: subsurf({lv}) would produce ~{est_faces} faces, exceeding max_faces_per_part ({})",
                            self.scene.max_faces_per_part
                        ));
                    }
                }
                Ok(sculta_core::ops::subsurf_catmull_clark_creased(
                    &mesh, lv, crease_deg, op_id,
                ))
            }
            "move" | "translate" => {
                let v = if pos.len() == 1 {
                    pos[0].as_vec3(&ctx)?
                } else {
                    Vec3::new(
                        pos.first()
                            .map(|v| v.as_num(&ctx))
                            .transpose()?
                            .unwrap_or(0.0),
                        pos.get(1)
                            .map(|v| v.as_num(&ctx))
                            .transpose()?
                            .unwrap_or(0.0),
                        pos.get(2)
                            .map(|v| v.as_num(&ctx))
                            .transpose()?
                            .unwrap_or(0.0),
                    )
                };
                mesh.translate(v);
                Ok(mesh)
            }
            "rot" | "rotate" => {
                let rx = pos
                    .first()
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                let ry = pos
                    .get(1)
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                let rz = pos
                    .get(2)
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                mesh.rotate_deg(rx, ry, rz);
                Ok(mesh)
            }
            "scale" => {
                let sx = pos
                    .first()
                    .ok_or(format!("{ctx}: missing scale"))?
                    .as_num(&ctx)?;
                let sy = pos
                    .get(1)
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(sx);
                let sz = pos
                    .get(2)
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(sy);
                if !sx.is_finite()
                    || !sy.is_finite()
                    || !sz.is_finite()
                    || sx.abs() <= 1e-9
                    || sy.abs() <= 1e-9
                    || sz.abs() <= 1e-9
                {
                    return Err(format!(
                        "{ctx}: scale requires non-zero finite axes (sx={sx}, sy={sy}, sz={sz})"
                    ));
                }
                mesh.scale(Vec3::new(sx, sy, sz));
                Ok(mesh)
            }
            "align_z0" => {
                let z = pos
                    .first()
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                let bb = mesh.aabb();
                if bb.is_valid() {
                    mesh.translate(Vec3::new(0.0, 0.0, z - bb.min.z));
                }
                Ok(mesh)
            }
            "align" => {
                let ax = kw
                    .get("axis")
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing axis"))?
                    .as_str(&ctx)?
                    .chars()
                    .next()
                    .ok_or_else(|| format!("{ctx}: invalid axis '' (use x, y, z)"))?;
                let mode = kw
                    .get("mode")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_str(&ctx))
                    .transpose()?
                    .unwrap_or("min");
                let val = kw
                    .get("val")
                    .or_else(|| kw.get("to"))
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                sculta_core::spatial::align_mesh(&mut mesh, ax, mode, val)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                Ok(mesh)
            }
            "on" | "place_on" => {
                let base = pos
                    .first()
                    .or_else(|| kw.get("base"))
                    .ok_or(format!("{ctx}: missing base part"))?
                    .as_mesh(&ctx)?;
                let gap = kw
                    .get("gap")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                sculta_core::spatial::place_on_mesh(&mut mesh, &base, gap);
                Ok(mesh)
            }
            "mat" | "material" => {
                // A named metal or stone gives a physically based starting point; any other
                // argument given overrides that field.
                let metal_kw = kw.get("metal").map(|v| v.as_str(&ctx)).transpose()?;
                let stone_kw = kw.get("stone").map(|v| v.as_str(&ctx)).transpose()?;
                let base = match (metal_kw, stone_kw) {
                    (Some(_), Some(_)) => {
                        return Err(format!("{ctx}: give metal= or stone=, not both"))
                    }
                    (Some(n), None) => {
                        let mt = sculta_core::jewel::report::metal(n)
                            .map_err(|e| format!("{ctx}: {e}"))?;
                        sculta_core::jewel::report::metal_material(mt, 0.1)
                    }
                    (None, Some(n)) => {
                        let st = sculta_core::jewel::stone(n).ok_or_else(|| {
                            format!(
                                "{ctx}: unknown stone '{n}' (stones: {})",
                                sculta_core::jewel::STONES
                                    .iter()
                                    .map(|s| s.name)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?;
                        let bb = mesh.aabb();
                        sculta_core::jewel::stone_material(st, (bb.max.z - bb.min.z) as f32)
                    }
                    (None, None) => sculta_core::Material {
                        name: "mat".into(),
                        roughness: 0.5,
                        ..Default::default()
                    },
                };
                let mname = kw
                    .get("name")
                    .or_else(|| pos.first())
                    .map(|v| v.as_str(&ctx))
                    .transpose()?
                    .map_or(base.name.clone(), str::to_string);
                let mut rgba = if let Some(cv) = kw.get("color").or_else(|| pos.get(1)) {
                    cv.as_rgba(&ctx)?
                } else {
                    base.color
                };
                let metallic = kw
                    .get("metallic")
                    .or_else(|| kw.get("m"))
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .map_or(base.metallic, |x| x as f32);
                let roughness = kw
                    .get("roughness")
                    .or_else(|| kw.get("r"))
                    .or_else(|| pos.get(3))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .map_or(base.roughness, |x| x as f32);
                if let Some(av) = kw
                    .get("alpha")
                    .or_else(|| kw.get("opacity"))
                    .or_else(|| kw.get("a"))
                    .or_else(|| pos.get(4))
                {
                    rgba[3] = av.as_num(&ctx)? as f32;
                }
                rgba = [
                    rgba[0].clamp(0.0, 1.0),
                    rgba[1].clamp(0.0, 1.0),
                    rgba[2].clamp(0.0, 1.0),
                    rgba[3].clamp(0.0, 1.0),
                ];
                let emissive = if let Some(ev) = kw.get("emissive") {
                    let v = ev.as_vec3(&ctx)?;
                    [
                        (v.x as f32).clamp(0.0, 1.0),
                        (v.y as f32).clamp(0.0, 1.0),
                        (v.z as f32).clamp(0.0, 1.0),
                    ]
                } else {
                    base.emissive
                };
                let num_or = |key: &str, dflt: f32| -> Result<f32, String> {
                    Ok(kw
                        .get(key)
                        .map(|v| v.as_num(&ctx))
                        .transpose()?
                        .map_or(dflt, |x| x as f32))
                };
                let emissive_strength = num_or("emissive_strength", base.emissive_strength)?;
                let transmission = num_or("transmission", base.transmission)?;
                let ior = num_or("ior", base.ior)?;
                let dispersion = num_or("dispersion", base.dispersion)?;
                let thickness = num_or("thickness", base.thickness)?;
                let double_sided = kw
                    .get("double_sided")
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(base.double_sided);
                let tag_filter = kw
                    .get("faces")
                    .or_else(|| kw.get("tag"))
                    .map(|v| v.as_str(&ctx))
                    .transpose()?;
                let mat = sculta_core::Material {
                    name: mname,
                    color: rgba,
                    metallic: metallic.clamp(0.0, 1.0),
                    roughness: roughness.clamp(0.0, 1.0),
                    emissive,
                    emissive_strength: emissive_strength.max(0.0),
                    transmission: transmission.clamp(0.0, 1.0),
                    ior: ior.clamp(1.0, 3.0),
                    double_sided,
                    dispersion: dispersion.max(0.0),
                    thickness: thickness.max(0.0),
                };
                mesh.assign_material(mat, tag_filter);
                Ok(mesh)
            }
            "color" => {
                let mut rgba = if pos.len() == 1 {
                    pos[0].as_rgba(&ctx)?
                } else {
                    let r = pos
                        .first()
                        .ok_or(format!("{ctx}: missing r"))?
                        .as_num(&ctx)? as f32;
                    let g = pos
                        .get(1)
                        .ok_or(format!("{ctx}: missing g"))?
                        .as_num(&ctx)? as f32;
                    let b = pos
                        .get(2)
                        .ok_or(format!("{ctx}: missing b"))?
                        .as_num(&ctx)? as f32;
                    let a = pos
                        .get(3)
                        .map(|v| v.as_num(&ctx))
                        .transpose()?
                        .unwrap_or(1.0) as f32;
                    [r, g, b, a]
                };
                if let Some(av) = kw
                    .get("alpha")
                    .or_else(|| kw.get("opacity"))
                    .or_else(|| kw.get("a"))
                {
                    rgba[3] = av.as_num(&ctx)? as f32;
                }
                rgba = [
                    rgba[0].clamp(0.0, 1.0),
                    rgba[1].clamp(0.0, 1.0),
                    rgba[2].clamp(0.0, 1.0),
                    rgba[3].clamp(0.0, 1.0),
                ];
                let tag_filter = kw
                    .get("faces")
                    .or_else(|| kw.get("tag"))
                    .map(|v| v.as_str(&ctx))
                    .transpose()?;
                let name = if rgba[3] < 1.0 - 1e-4 {
                    format!(
                        "rgba_{:.2}_{:.2}_{:.2}_{:.2}",
                        rgba[0], rgba[1], rgba[2], rgba[3]
                    )
                } else {
                    format!("rgb_{:.2}_{:.2}_{:.2}", rgba[0], rgba[1], rgba[2])
                };
                let mat = sculta_core::Material {
                    name,
                    color: rgba,
                    metallic: 0.0,
                    roughness: 0.5,
                    ..Default::default()
                };
                mesh.assign_material(mat, tag_filter);
                Ok(mesh)
            }
            "mirror" => {
                let ax = pos
                    .first()
                    .or_else(|| kw.get("axis"))
                    .ok_or(format!("{ctx}: missing axis"))?
                    .as_str(&ctx)?
                    .chars()
                    .next()
                    .ok_or_else(|| format!("{ctx}: invalid axis '' (use x, y, z)"))?;
                let u = kw
                    .get("union")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                sculta_core::ops::mirror_mesh(&mesh, ax, u, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "pattern_linear" | "array" => {
                let cnt = whole_count(
                    kw.get("count")
                        .or_else(|| kw.get("n"))
                        .or_else(|| pos.first())
                        .ok_or(format!("{ctx}: missing count"))?
                        .as_num(&ctx)?,
                    &ctx,
                )?;
                let step = kw
                    .get("step")
                    .or_else(|| pos.get(1))
                    .ok_or(format!("{ctx}: missing step (dx,dy,dz)"))?
                    .as_vec3(&ctx)?;
                let u = kw
                    .get("union")
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                sculta_core::ops::array_linear_bounded(
                    &mesh,
                    cnt,
                    step,
                    u,
                    self.scene.max_faces_per_part,
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}"))
            }
            "pattern_radial" | "radial" => {
                let cnt = whole_count(
                    kw.get("count")
                        .or_else(|| kw.get("n"))
                        .or_else(|| pos.first())
                        .ok_or(format!("{ctx}: missing count"))?
                        .as_num(&ctx)?,
                    &ctx,
                )?;
                let (pos_r, pos_u) = match pos.get(1) {
                    Some(Val::Bool(_)) => (None, pos.get(1)),
                    Some(_) => (pos.get(1), pos.get(2)),
                    None => (None, None),
                };
                let radius = kw
                    .get("r")
                    .or_else(|| kw.get("radius"))
                    .or(pos_r)
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                let axis = axis_letter(kw.get("axis"), &ctx)?;
                let u = kw
                    .get("union")
                    .or(pos_u)
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                sculta_core::ops::array_radial_ex_bounded(
                    &mesh,
                    cnt,
                    radius,
                    axis,
                    u,
                    self.scene.max_faces_per_part,
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}"))
            }
            "decimate" | "lod" => {
                let ratio = kw
                    .get("ratio")
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.5);
                let target_faces = kw
                    .get("faces")
                    .or_else(|| kw.get("target_faces"))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .map(|x| x.max(4.0) as usize);
                sculta_core::ops::decimate_mesh(&mesh, ratio, target_faces, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "smooth" => {
                let angle = kw
                    .get("angle")
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(35.0);
                let weighted = kw
                    .get("weighted")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(true);
                mesh.smooth_angle_deg = Some(angle.clamp(0.0, 180.0));
                mesh.weighted_normals = weighted;
                Ok(mesh)
            }
            "flat" => {
                mesh.smooth_angle_deg = None;
                mesh.weighted_normals = false;
                Ok(mesh)
            }
            "pivot" => {
                let v = kw
                    .get("at")
                    .or_else(|| kw.get("mode"))
                    .or_else(|| pos.first())
                    .ok_or(format!(
                        "{ctx}: missing pivot (\"origin\", \"center\", \"base\" or (x, y, z))"
                    ))?;
                mesh.pivot = Some(match v {
                    Val::List(_) => {
                        let p = v.as_vec3(&ctx)?;
                        sculta_core::Pivot::Point([p.x, p.y, p.z])
                    }
                    _ => sculta_core::Pivot::parse(v.as_str(&ctx)?)
                        .map_err(|e| format!("{ctx}: {e}"))?,
                });
                Ok(mesh)
            }
            "solidify" => {
                let t = kw
                    .get("t")
                    .or_else(|| kw.get("thickness"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing thickness"))?
                    .as_num(&ctx)?;
                let offset = kw
                    .get("offset")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(-1.0);
                let open_top = kw
                    .get("open_top")
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                sculta_core::deform::solidify_mesh(&mesh, t, offset, open_top, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "deform" => {
                let mode = kw
                    .get("mode")
                    .or_else(|| pos.first())
                    .ok_or(format!(
                        "{ctx}: missing deform mode (bend|twist|taper|curve|lattice)"
                    ))?
                    .as_str(&ctx)?;
                // The parameter each positional argument fills, as the arms below read them: the 3rd is
                // the angle for bend and twist and the factor for taper. Any other mode is left unchecked
                // so that deform_simple reports it as unknown.
                let slots: Option<&[&str]> = match mode.to_lowercase().as_str() {
                    "curve" => Some(&["mode", "path", "axis"]),
                    "lattice" => Some(&["mode", "corners"]),
                    "bend" | "twist" => Some(&["mode", "axis", "angle"]),
                    "taper" => Some(&["mode", "axis", "factor"]),
                    _ => None,
                };
                if let Some(slots) = slots {
                    check_positional_slots(pos.len(), slots, &kw, &ctx)?;
                }
                match mode.to_lowercase().as_str() {
                    "curve" => {
                        let path = kw
                            .get("path")
                            .or_else(|| pos.get(1))
                            .ok_or(format!("{ctx}: deform('curve') missing path=[(x,y,z),...]"))?
                            .as_vec3_list(&ctx)?;
                        let axis = axis_letter(kw.get("axis").or_else(|| pos.get(2)), &ctx)?;
                        sculta_core::deform::deform_curve(&mesh, &path, axis, op_id)
                            .map_err(|e| format!("{ctx}: {e}"))
                    }
                    "lattice" => {
                        let pts = kw
                            .get("corners")
                            .or_else(|| pos.get(1))
                            .ok_or(format!("{ctx}: deform('lattice') missing 8 corner points"))?
                            .as_vec3_list(&ctx)?;
                        let corners: [Vec3; 8] = pts.try_into().map_err(|pts: Vec<Vec3>| {
                            format!(
                                "{ctx}: deform('lattice') requires exactly 8 corner points, got {}",
                                pts.len()
                            )
                        })?;
                        sculta_core::deform::deform_lattice(&mesh, &corners, op_id)
                            .map_err(|e| format!("{ctx}: {e}"))
                    }
                    _ => {
                        let axis = axis_letter(kw.get("axis").or_else(|| pos.get(1)), &ctx)?;
                        let angle = kw
                            .get("angle")
                            .or_else(|| pos.get(2))
                            .map(|v| v.as_num(&ctx))
                            .transpose()?
                            .unwrap_or(45.0);
                        let factor = kw
                            .get("factor")
                            .or_else(|| pos.get(2))
                            .map(|v| v.as_num(&ctx))
                            .transpose()?
                            .unwrap_or(0.5);
                        let subdivs = whole_count(
                            kw.get("subdivs")
                                .map(|v| v.as_num(&ctx))
                                .transpose()?
                                .unwrap_or(0.0),
                            &ctx,
                        )?;
                        sculta_core::deform::deform_simple(
                            &mesh, mode, axis, angle, factor, subdivs, op_id,
                        )
                        .map_err(|e| format!("{ctx}: {e}"))
                    }
                }
            }
            "unwrap" | "uv" => {
                let angle = kw
                    .get("angle")
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(45.0);
                let margin = kw
                    .get("margin")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.01) as f32;
                let stats = sculta_core::uv::unwrap_lscm(&mut mesh, angle, margin)
                    .map_err(|e| format!("{ctx}: {e}"))?;
                self.scene.push_note(format!(
                    "uv: charts={} util={:.1}% stretch={:.3} inv={}",
                    stats.charts,
                    stats.utilization * 100.0,
                    stats.mean_stretch,
                    stats.inverted_tris
                ));
                Ok(mesh)
            }
            "tangents" => {
                let mode_s = kw
                    .get("mode")
                    .or_else(|| pos.first())
                    .map(|v| v.as_str(&ctx))
                    .transpose()?
                    .unwrap_or("mikk");
                match mode_s.trim().to_ascii_lowercase().as_str() {
                    "mikk" | "uv" | "auto" => {
                        if kw.contains_key("origin")
                            || kw.contains_key("at")
                            || kw.contains_key("axis")
                            || pos.len() > 1
                        {
                            return Err(format!(
                                "{ctx}: origin=/axis= apply only to tangents(\"radial\", origin=, axis=)"
                            ));
                        }
                        mesh.set_tangent_mode(Some(sculta_core::TangentMode::Mikk));
                    }
                    "radial" | "spun" | "aniso_radial" => {
                        let (def_orig, def_axis) = mesh.infer_radial_axis();
                        let origin = kw
                            .get("origin")
                            .or_else(|| kw.get("at"))
                            .or_else(|| pos.get(1))
                            .map(|v| v.as_vec3(&ctx))
                            .transpose()?
                            .unwrap_or(def_orig);
                        let axis = if let Some(av) = kw.get("axis").or_else(|| pos.get(2)) {
                            parse_dir_vec(av, &ctx)?
                        } else {
                            def_axis
                        };
                        if axis.len_sq() <= 1e-18 {
                            return Err(format!("{ctx}: axis vector must be non-zero"));
                        }
                        mesh.set_tangent_mode(Some(sculta_core::TangentMode::Radial {
                            origin,
                            axis: axis.normalized(),
                        }));
                    }
                    other => {
                        return Err(format!(
                            "{ctx}: unknown tangent mode '{other}' (expected \"mikk\" or \"radial\")"
                        ));
                    }
                }
                Ok(mesh)
            }
            "decal_anchor" | "anchor" => {
                let anchor = parse_decal_anchor_val(&pos, &kw, Some(&mesh), &ctx)?;
                mesh.add_decal_anchor(anchor);
                Ok(mesh)
            }
            "vcolor" | "bake_color" => {
                let mut params = sculta_core::ops::VColorParams::default();
                if let Some(cv) = kw.get("color").or_else(|| pos.first()) {
                    params.color = Some(cv.as_rgba(&ctx)?);
                }
                if let Some(lv) = kw.get("low") {
                    params.low = Some(lv.as_rgba(&ctx)?);
                }
                if let Some(hv) = kw.get("high") {
                    params.high = Some(hv.as_rgba(&ctx)?);
                }
                if params.low.is_some() != params.high.is_some() {
                    return Err(format!(
                        "{ctx}: gradient requires both low= and high= colors"
                    ));
                }
                if let Some(axv) = kw.get("axis") {
                    let s = axv.as_str(&ctx)?;
                    params.axis = match s.to_ascii_lowercase().as_str() {
                        "x" => 0,
                        "y" => 1,
                        "z" => 2,
                        _ => return Err(format!("{ctx}: axis must be x, y, or z (got '{s}')")),
                    };
                }
                if let Some(sv) = kw.get("sun") {
                    params.sun = Some(sv.as_vec3(&ctx)?);
                }
                if let Some(shv) = kw.get("shadow") {
                    params.shadow = Some(shv.as_rgba(&ctx)?);
                }
                if let Some(av) = kw.get("ambient") {
                    params.ambient = av.as_num(&ctx)? as f32;
                }
                if let Some(stv) = kw.get("steps") {
                    params.steps = whole_count(stv.as_num(&ctx)?, &ctx)? as u32;
                }
                if let Some(aov) = kw.get("ao") {
                    params.ao = aov.as_num(&ctx)? as f32;
                }
                if let Some(fv) = kw.get("faces") {
                    let sel_s = fv.as_str(&ctx)?;
                    params.selector =
                        Some(FaceSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?);
                }
                if let Some(mv) = kw.get("multiply") {
                    params.multiply = mv.as_bool(&ctx)?;
                }
                sculta_core::ops::op_vcolor(&mesh, &params).map_err(|e| format!("{ctx}: {e}"))
            }
            "blend" | "blend_cut" | "blend_intersect" => {
                let operand = pos
                    .first()
                    .or_else(|| kw.get("other"))
                    .ok_or(format!("{ctx}: missing the mesh to blend with"))?;
                let others: Vec<PolyMesh> = match operand {
                    Val::List(items) => mesh_list(items.clone(), &ctx)?,
                    v => vec![v.as_mesh(&ctx)?],
                };
                if others.is_empty() {
                    return Err(format!("{ctx}: nothing to blend with"));
                }
                let k = kw
                    .get("k")
                    .or_else(|| kw.get("radius"))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                if !(k.is_finite() && k >= 0.0) {
                    return Err(format!("{ctx}: k must be a blend radius >= 0 (got {k})"));
                }
                let res = kw.get("res").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let mode = match op_name {
                    "blend" => sculta_core::organic::BlendMode::Union,
                    "blend_cut" => sculta_core::organic::BlendMode::Cut,
                    _ => sculta_core::organic::BlendMode::Intersect,
                };
                let (out, info) = sculta_core::organic::blend(
                    &mesh,
                    &others,
                    mode,
                    k,
                    res,
                    sculta_core::organic::DEFAULT_MAX_CELLS,
                    kw.get("sharp").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true),
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}"))?;
                self.organic_note(&ctx, k, res, &info);
                Ok(out)
            }
            "drape" => {
                let (target, d) = drape_settings(pos.first(), &kw, &ctx)?;
                sculta_core::relief::drape::drape_mesh(&mesh, &target, &d).map_err(|e| format!("{ctx}: {e}"))
            }
            "wrap" => {
                let r = kw
                    .get("r")
                    .or_else(|| kw.get("radius"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing radius r"))?
                    .as_num(&ctx)?;
                let at = kw
                    .get("at")
                    .or_else(|| kw.get("angle"))
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                let inside = kw
                    .get("inside")
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                sculta_core::relief::wrap(&mesh, r, at, inside).map_err(|e| format!("{ctx}: {e}"))
            }
            "offset" => {
                let d = kw
                    .get("d")
                    .or_else(|| kw.get("dist"))
                    .or_else(|| pos.first())
                    .ok_or(format!("{ctx}: missing distance d"))?
                    .as_num(&ctx)?;
                let res = kw.get("res").map(|v| v.as_num(&ctx)).transpose()?.unwrap_or(0.0);
                let (out, info) = sculta_core::organic::offset(
                    &mesh,
                    d,
                    res,
                    sculta_core::organic::DEFAULT_MAX_CELLS,
                    kw.get("sharp").map(|v| v.as_bool(&ctx)).transpose()?.unwrap_or(true),
                    op_id,
                )
                .map_err(|e| format!("{ctx}: {e}"))?;
                self.organic_note(&ctx, d.abs(), res, &info);
                Ok(out)
            }
            "remesh" => {
                let vs = kw
                    .get("voxel_size")
                    .or_else(|| kw.get("size"))
                    .or_else(|| pos.first())
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                sculta_core::remesh::remesh_voxel(&mesh, vs, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "bisect" => {
                let n = kw
                    .get("normal")
                    .or_else(|| pos.first())
                    .map(|v| v.as_vec3(&ctx))
                    .transpose()?
                    .unwrap_or(Vec3::Z);
                let offset = kw
                    .get("offset")
                    .or_else(|| pos.get(1))
                    .map(|v| v.as_num(&ctx))
                    .transpose()?
                    .unwrap_or(0.0);
                let clear_inner = kw
                    .get("clear_inner")
                    .or_else(|| pos.get(2))
                    .map(|v| v.as_bool(&ctx))
                    .transpose()?
                    .unwrap_or(false);
                sculta_core::remesh::bisect_mesh(&mesh, n, offset, clear_inner, op_id)
                    .map_err(|e| format!("{ctx}: {e}"))
            }
            "group" => {
                let path = kw
                    .get("path")
                    .or_else(|| kw.get("name"))
                    .or_else(|| pos.first())
                    .ok_or(format!(
                        "{ctx}: missing group path (e.g. | group(\"pavilion/drum\"))"
                    ))?
                    .as_str(&ctx)?;
                self.pending_group = Some(path.to_string());
                Ok(mesh)
            }
            _ => Err(format!(
                "{ctx}: unknown pipeline op '{op_name}'{}",
                unknown_name_hint(op_name, PIPE_OP_NAMES)
            )),
        }
    }
}

pub fn eval_pipe(scene: &mut Scene, src: &str) -> Result<(), String> {
    eval_pipe_typed(scene, src).map_err(|e| e.to_string())
}

fn parse_dir_vec(v: &Val, ctx: &str) -> Result<Vec3, String> {
    if let Ok(vec) = v.as_vec3(ctx) {
        return Ok(vec);
    }
    let s = v.as_str(ctx)?;
    match s.trim().to_ascii_lowercase().as_str() {
        "x" | "+x" | "right" => Ok(Vec3::X),
        "-x" | "left" => Ok(-Vec3::X),
        "y" | "+y" | "back" => Ok(Vec3::Y),
        "-y" | "front" => Ok(-Vec3::Y),
        "z" | "+z" | "top" => Ok(Vec3::Z),
        "-z" | "bottom" => Ok(-Vec3::Z),
        _ => Err(format!(
            "{ctx}: expected direction vector (x,y,z) or axis/face name (x, y, z, top, bottom, front, back, left, right), got '{s}'"
        )),
    }
}

fn parse_decal_anchor_val(
    pos: &[Val],
    kw: &HashMap<String, Val>,
    target_mesh: Option<&PolyMesh>,
    ctx: &str,
) -> Result<sculta_core::DecalAnchor, String> {
    let name = kw
        .get("name")
        .or_else(|| pos.first())
        .ok_or_else(|| format!("{ctx}: missing anchor name"))?
        .as_str(ctx)?
        .to_string();
    let size_val = kw
        .get("size")
        .or_else(|| pos.get(1))
        .ok_or_else(|| format!("{ctx}: missing size=(width, height[, depth])"))?;
    let size: [f64; 3] = match size_val {
        Val::List(items) if items.len() == 2 => {
            let w = items[0].as_num(ctx)?;
            let h = items[1].as_num(ctx)?;
            let d = (0.25 * w.min(h)).max(1e-3);
            [w, h, d]
        }
        _ => {
            let v = size_val.as_vec3(ctx)?;
            [v.x, v.y, v.z]
        }
    };
    let normal = if let Some(nv) = kw.get("normal").or_else(|| pos.get(3)) {
        parse_dir_vec(nv, ctx)?
    } else {
        Vec3::Z
    };
    let origin = if let Some(av) = kw
        .get("at")
        .or_else(|| kw.get("origin"))
        .or_else(|| pos.get(2))
    {
        av.as_vec3(ctx)?
    } else if let Some(m) = target_mesh.filter(|m| !m.verts.is_empty()) {
        let bb = m.aabb();
        let c = bb.center();
        let n_unit = if normal.len_sq() > 1e-18 {
            normal.normalized()
        } else {
            Vec3::Z
        };
        let half = bb.size() * 0.5;
        let reach = n_unit.x.abs() * half.x + n_unit.y.abs() * half.y + n_unit.z.abs() * half.z;
        c + n_unit * reach
    } else {
        return Err(format!("{ctx}: missing at=(x,y,z) anchor position"));
    };
    let up = kw
        .get("up")
        .or_else(|| pos.get(4))
        .map(|uv| parse_dir_vec(uv, ctx))
        .transpose()?;
    let mode = kw
        .get("mode")
        .or_else(|| pos.get(5))
        .map(|mv| mv.as_str(ctx).map(str::to_string))
        .transpose()?;
    sculta_core::DecalAnchor::try_new(name, origin, normal, up, size, mode)
        .map_err(|e| format!("{ctx}: {e}"))
}

pub fn eval_pipe_typed(scene: &mut Scene, src: &str) -> Result<(), crate::LangError> {
    let toks = tokenize(src).map_err(crate::LangError::Message)?;
    let mut vars = HashMap::new();
    for (k, &v) in scene.scalars() {
        vars.insert(k.clone(), Val::Num(v));
    }
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        stmts: 0,
        comp_steps: 0,
        macro_depth: 0,
        macro_calls: 0,
        scene,
        vars,
        macros: HashMap::new(),
        last_stmt_bare_selector: None,
        pending_group: None,
        bool_read_depth: 0,
        consumed_reads: Vec::new(),
        refined_reads: Vec::new(),
        invariant_err: None,
        gem_unit_warned: false,
    };
    p.run().map_err(|msg| {
        p.invariant_err
            .take()
            .unwrap_or(crate::LangError::Message(msg))
    })
}
