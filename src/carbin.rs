//! The .carbin model format of FM2, FM3, FM4, FH1 and FH2.
//! Layout after ForzaStudio EVO (GPL-3.0) docs/CARBIN_ALL_GAMES.md and its 010 templates.
use crate::rd::{be16, be32, half, Rd};
use anyhow::{bail, Result};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Game {
    Fm2,
    Fm3,
    Fm4,
    Horizon,
}

impl Game {
    pub fn name(self) -> &'static str {
        match self {
            Game::Fm2 => "Forza Motorsport 2",
            Game::Fm3 => "Forza Motorsport 3",
            Game::Fm4 => "Forza Motorsport 4",
            Game::Horizon => "Forza Horizon",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Body,
    Wheel,
    Brake,
}

#[derive(Default, Clone)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    /// Raw set 0 / set 1 coordinates; a mesh's `uv` transform applies to them.
    pub uv: [[f32; 2]; 2],
}

pub struct Mesh {
    pub material: String,
    pub lod: u32,
    pub tris: Vec<[u32; 3]>,
    /// offset U, scale U, offset V, scale V for UV set 0 and 1
    pub uv: [[f32; 4]; 2],
}

pub struct Part {
    pub name: String,
    pub origin: [f32; 3],
    pub verts: Vec<Vertex>,
    pub verts0: Vec<Vertex>,
    /// Wheels: where each LOD 0 vertex goes at the largest rim size.
    pub morph0: Vec<[f32; 3]>,
    pub meshes: Vec<Mesh>,
}

impl Part {
    pub fn buffer(&self, lod: u32) -> &[Vertex] {
        if lod == 0 && !self.verts0.is_empty() {
            &self.verts0
        } else {
            &self.verts
        }
    }
}

pub struct Model {
    pub game: Game,
    pub kind: Kind,
    /// Wheel header: lip min/max x, tyre min/max x, rim max radius, tyre max radius (two values each).
    pub tire: Option<[f32; 12]>,
    pub parts: Vec<Part>,
    /// Bytes left after the model (0 when everything was understood).
    pub trailing: usize,
}

const IDENT: [[f32; 4]; 2] = [[0.0, 1.0, 0.0, 1.0]; 2];

fn settings_game(v: u32) -> Option<Game> {
    match v {
        713 | 714 => Some(Game::Fm2),
        13 => Some(Game::Fm3),
        14..=16 => Some(Game::Fm4),
        17 => Some(Game::Horizon),
        _ => None,
    }
}

fn peek(d: &[u8], o: usize) -> Option<Game> {
    (o + 4 <= d.len()).then(|| be32(d, o)).and_then(settings_game)
}

impl Model {
    pub fn parse(d: &[u8]) -> Result<Model> {
        let mut r = Rd::new(d);
        let head = r.u32()?;
        let (kind, game, tire) = if let (1, Some(g)) = (head, peek(d, 4)) {
            (Kind::Brake, g, None)
        } else if let (2, Some(g)) = (head, peek(d, 24)) {
            r.skip(20)?;
            (Kind::Wheel, g, None)
        } else if let (3, Some(g)) = (head, peek(d, 72)) {
            r.skip(20)?;
            let mut t = [0f32; 12];
            for v in &mut t {
                *v = r.f32()?;
            }
            (Kind::Wheel, g, Some(t))
        } else if (1..=5).contains(&head) {
            r.skip(256)?;
            if peek(d, r.p) != Some(Game::Fm2) {
                if head > 1 {
                    r.skip(80)?;
                }
                if head >= 3 {
                    let n = r.count(27)?;
                    r.skip(n * (27 + if head >= 4 { 3 } else { 0 } + if head >= 5 { 2 } else { 0 }))?;
                }
            }
            match peek(d, r.p) {
                Some(g) => (Kind::Body, g, None),
                None => bail!("not a known Forza car model (no ModelSettings after the header)"),
            }
        } else {
            bail!("not a Forza car model (first word {head})");
        };
        settings(&mut r, game)?;
        r.u32()?; // Model version
        draw_order(&mut r)?;
        r.u32()?;
        let n = r.count(40)?;
        let mut parts = Vec::new();
        if game == Game::Fm2 {
            let mut ranges = Vec::new();
            for _ in 0..n {
                let (part, range) = part_fm2(&mut r)?;
                parts.push(part);
                ranges.push(range);
            }
            let transparent = buffer_fm2(&mut r)?;
            let opaque = buffer_fm2(&mut r)?;
            for (part, (first, last, flag)) in parts.iter_mut().zip(ranges) {
                let buf = if flag { &transparent } else { &opaque };
                if buf.is_empty() || first > last {
                    continue;
                }
                if last >= buf.len() {
                    bail!("part {} points outside the vertex buffer", part.name);
                }
                part.verts = buf[first..=last].to_vec();
                for v in &mut part.verts {
                    for a in 0..3 {
                        v.pos[a] += part.origin[a];
                    }
                }
            }
        } else {
            for _ in 0..n {
                parts.push(part(&mut r, game)?);
            }
            // three lists, empty in every known file
            let left = d.len() - r.p;
            r.p += left.min(24);
        }
        for p in &mut parts {
            let (n0, n1) = (p.verts0.len(), p.verts.len());
            for m in &mut p.meshes {
                let n = if m.lod == 0 && n0 > 0 { n0 } else { n1 };
                m.tris.retain(|t| t.iter().all(|&i| (i as usize) < n));
            }
        }
        Ok(Model { game, kind, tire, parts, trailing: d.len() - r.p })
    }
}

fn settings(r: &mut Rd, game: Game) -> Result<()> {
    let version = r.u32()?;
    if game != Game::Fm2 {
        r.u32()?; // shader version
    }
    r.u32()?;
    let emitters = r.count(72)?;
    for _ in 0..emitters {
        let v = r.u32()?;
        r.skip(4 + 64 + if v >= 2 { 4 + 64 } else { 0 })?;
    }
    let driver = r.u32()?;
    r.skip(16 * match driver { 3 => 16, 2 => 13, _ => 6 })?;
    if game == Game::Fm2 {
        return Ok(());
    }
    r.skip(8)?; // LOD range
    r.skip(36 * if version >= 16 { 15 } else if version >= 13 { 4 } else { 3 })?;
    r.skip(8)?; // lighting
    if version >= 14 {
        r.u32()?;
    }
    if version >= 15 {
        r.u32()?;
        for _ in 0..r.count(4)? {
            r.string()?;
        }
    }
    Ok(())
}

fn draw_order(r: &mut Rd) -> Result<()> {
    r.u32()?;
    let lods = r.count(8)?;
    for _ in 0..lods * 2 {
        let n = r.count(4)?;
        r.skip(n * 4)?;
    }
    Ok(())
}

fn glass(r: &mut Rd) -> Result<()> {
    r.skip(8)?;
    let n = r.count(16)?;
    r.skip(n * 16)?;
    r.u32()?;
    let n = r.count(2)?;
    r.skip(n * 2)
}

fn strip(r: &mut Rd, primitive: u32, count: usize, size: usize) -> Result<Vec<[u32; 3]>> {
    let raw = r.bytes(count * size)?;
    let idx: Vec<Option<u32>> = if size == 4 {
        raw.chunks_exact(4).map(|c| Some(be32(c, 0) & 0xff_ffff).filter(|&v| v != 0xff_ffff)).collect()
    } else {
        raw.chunks_exact(2).map(|c| Some(be16(c, 0) as u32).filter(|&v| v != 0xffff)).collect()
    };
    let mut out = Vec::new();
    let mut push = |a: u32, b: u32, c: u32| {
        if a != b && b != c && a != c {
            out.push([a, b, c]);
        }
    };
    if primitive == 4 {
        for t in idx.chunks_exact(3) {
            if let [Some(a), Some(b), Some(c)] = *t {
                push(a, b, c);
            }
        }
    } else {
        for run in idx.split(|v| v.is_none()) {
            for (i, t) in run.windows(3).enumerate() {
                let (a, b, c) = (t[0].unwrap(), t[1].unwrap(), t[2].unwrap());
                if i % 2 == 0 { push(a, b, c) } else { push(b, a, c) }
            }
        }
    }
    Ok(out)
}

fn index_header(r: &mut Rd) -> Result<(usize, usize, bool)> {
    let version = r.u32()?;
    let stripped = buffer_flags(r, version >= 4)?;
    let count = r.u32()? as usize;
    let size = r.u32()? as usize;
    if count > 0 && size != 2 && size != 4 {
        bail!("index size {size} at 0x{:X}", r.p);
    }
    if !stripped && count.saturating_mul(size) > r.d.len() - r.p {
        bail!("implausible index count {count} at 0x{:X}", r.p);
    }
    Ok((count, size, stripped))
}

fn buffer_flags(r: &mut Rd, has: bool) -> Result<bool> {
    let flags = if has { r.u32()? } else { 0 };
    if flags & 1 != 0 {
        r.u32()?;
    }
    Ok(flags & 2 != 0)
}

/// Vertex buffer: (count, stride, data); no data when empty or stripped.
fn raw_buffer<'a>(r: &mut Rd<'a>) -> Result<(usize, usize, &'a [u8])> {
    let version = r.u32()?;
    let count = r.u32()? as usize;
    let stride = r.u32()? as usize;
    if buffer_flags(r, version >= 3)? || count == 0 {
        return Ok((0, stride, &[]));
    }
    let n = count.checked_mul(stride).unwrap_or(usize::MAX);
    Ok((count, stride, r.bytes(n)?))
}

fn sn(d: &[u8], o: usize) -> f32 {
    (be16(d, o) as i16) as f32 / 32767.0
}

fn packed(v: u32) -> [f32; 3] {
    let x = ((v << 21) as i32) >> 21;
    let y = ((v << 10) as i32) >> 21;
    let z = (v as i32) >> 22;
    norm([x as f32 / 1023.0, y as f32 / 1023.0, z as f32 / 511.0])
}

pub fn norm(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-6 && l.is_finite() { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 1.0, 0.0] }
}

/// Four halves: direction and length.
fn hpos(d: &[u8], o: usize, c: [f32; 3]) -> [f32; 3] {
    let w = half(be16(d, o + 6));
    [0, 1, 2].map(|a| c[a] + half(be16(d, o + a * 2)) * w)
}

fn vertices(game: Game, count: usize, stride: usize, d: &[u8], c: [f32; 3], radius: f32) -> Result<Vec<Vertex>> {
    let mut out = Vec::with_capacity(count);
    for v in (0..count).map(|i| &d[i * stride..(i + 1) * stride]) {
        let huv = |o: usize| [half(be16(v, o)), half(be16(v, o + 2))];
        let nuv = |o: usize| [be16(v, o) as f32 / 65535.0, be16(v, o + 2) as f32 / 65535.0];
        out.push(match (game, stride) {
            (Game::Fm4 | Game::Horizon, 28 | 32) => {
                let w = sn(v, 6) * radius;
                let mut q = [sn(v, 16), sn(v, 18), sn(v, 20), sn(v, 22)];
                let l = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                q.iter_mut().for_each(|x| *x /= l);
                Vertex {
                    pos: [0, 1, 2].map(|a| c[a] + sn(v, a * 2) * w),
                    normal: norm([
                        1.0 - 2.0 * (q[1] * q[1] + q[2] * q[2]),
                        2.0 * (q[0] * q[1] + q[2] * q[3]),
                        2.0 * (q[0] * q[2] - q[1] * q[3]),
                    ]),
                    uv: [nuv(8), nuv(12)],
                }
            }
            (Game::Fm3, 40) => Vertex { pos: hpos(v, 0, c), normal: packed(be32(v, 16)), uv: [huv(8), huv(12)] },
            (Game::Fm3, 16 | 44) => Vertex { pos: hpos(v, 0, c), normal: packed(be32(v, 12)), uv: [huv(8), [0.0; 2]] },
            _ => bail!("unknown vertex size {stride} for {}", game.name()),
        });
    }
    Ok(out)
}

/// Offset, bounds and the rest of the physics block up to the glass shards; returns (origin, min, max).
fn physics(r: &mut Rd) -> Result<([f32; 3], [f32; 3], [f32; 3])> {
    let o = r.vec3()?;
    let a = r.vec3()?;
    let b = r.vec3()?;
    r.skip(20)?;
    glass(r)?;
    Ok((o, a, b))
}

fn part(r: &mut Rd, game: Game) -> Result<Part> {
    let version = r.u32()?;
    if !(2..=5).contains(&version) {
        bail!("unknown part version {version} at 0x{:X}", r.p - 4);
    }
    let (origin, lo, hi) = physics(r)?;
    r.u8()?;
    if version >= 4 {
        r.u32()?;
    }
    r.u32()?;
    let name = r.string()?;
    let c = [0, 1, 2].map(|a| origin[a] + (lo[a] + hi[a]) / 2.0);
    let h = [0, 1, 2].map(|a| (hi[a] - lo[a]) / 2.0);
    let radius = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
    let (n, s, d) = raw_buffer(r)?;
    let verts = vertices(game, n, s, d, c, radius)?;
    r.u32()?;
    let mut meshes = Vec::new();
    for _ in 0..r.count(60)? {
        let mv = r.u32()?;
        if mv >= 2 {
            r.u8()?;
        }
        let mut uv = IDENT;
        if mv >= 3 {
            for set in &mut uv {
                for v in set.iter_mut() {
                    *v = r.f32()?;
                }
            }
            r.skip(32)?;
        }
        let version = r.u32()?;
        let material = r.string()?;
        let lod = r.u32()?;
        let primitive = r.u32()?;
        r.skip(56)?; // material index, unpacking
        let (count, size, stripped) = index_header(r)?;
        let tris = if stripped { vec![] } else { strip(r, primitive, count, size)? };
        if version >= 2 {
            r.u32()?;
        }
        meshes.push(Mesh { material, lod, tris, uv });
    }
    let (n, s, d) = raw_buffer(r)?;
    let verts0 = vertices(game, n, s, d, c, radius)?;
    let mut morph0 = Vec::new();
    if version >= 5 {
        r.u32()?;
        r.u8()?;
        raw_buffer(r)?;
        let (n, s, d) = raw_buffer(r)?;
        if s == 16 && n == verts0.len() {
            // (y, x, length, z) halves around the part's bounds centre
            morph0 = (0..n)
                .map(|i| {
                    let f = |k: usize| half(be16(d, i * 16 + k * 2));
                    [f(1) * f(2), f(0) * f(2), f(3) * f(2)]
                })
                .collect();
        }
    }
    Ok(Part { name, origin, verts, verts0, morph0, meshes })
}

fn part_fm2(r: &mut Rd) -> Result<(Part, (usize, usize, bool))> {
    let version = r.u32()?;
    if version != 713 {
        bail!("unknown FM2 part version {version} at 0x{:X}", r.p - 4);
    }
    let (origin, _, _) = physics(r)?;
    let first = r.u16()? as usize;
    let last = r.u16()? as usize;
    let flag = r.u8()? != 0;
    r.u32()?;
    let name = r.string()?;
    buffer_fm2(r)?;
    r.u32()?;
    let mut meshes = Vec::new();
    for _ in 0..r.count(32)? {
        r.skip(8)?;
        let material = r.string()?;
        let primitive = r.u32()?;
        let lod = r.u32()?;
        let (count, size, _) = index_header(r)?;
        let tris = strip(r, primitive, count, size)?;
        meshes.push(Mesh { material, lod, tris, uv: IDENT });
    }
    Ok((Part { name, origin, verts: vec![], verts0: vec![], morph0: vec![], meshes }, (first, last, flag)))
}

fn buffer_fm2(r: &mut Rd) -> Result<Vec<Vertex>> {
    r.skip(8)?;
    let count = r.u32()? as usize;
    let stride = r.u32()? as usize;
    if count == 0 {
        return Ok(vec![]);
    }
    if stride != 60 && stride != 64 {
        bail!("unknown FM2 vertex size {stride}");
    }
    if r.u32()? != 0xDECAF {
        bail!("FM2 vertex buffer marker missing at 0x{:X}", r.p - 4);
    }
    let d = r.bytes(count * stride)?;
    r.u32()?;
    let uv = |v: u16| (v as f32 - 32768.0) / 1310.72;
    Ok(d.chunks_exact(stride)
        .map(|v| Vertex {
            pos: hpos(v, 0, [0.0; 3]),
            normal: packed(be32(v, 16)),
            uv: [[uv(be16(v, 8)), uv(be16(v, 10))], [0.0; 2]],
        })
        .collect())
}
