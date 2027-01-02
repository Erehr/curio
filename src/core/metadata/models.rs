//! Pure-Rust metadata extraction for 3D models (`stl`, `3mf`, `obj`, `glb`, `gltf`, `ply`, and those of `scene_models`): triangles, vertices, objects, bounding box in millimetres, volume of closed ones, declared unit and whether materials use textures.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use base64::Engine;

use crate::core::archive;
use crate::core::metadata::readers::{PartFile, Values};
use crate::core::metadata::scene_models;
use crate::core::model::RawValue;

pub(super) const FILE_LIMIT: u64 = 512 << 20;
const UNZIPPED_LIMIT: u64 = 1024 << 20;
const WELD_LIMIT: usize = 10_000_000;
const BUFFER_READ_LIMIT: u64 = 64 << 20;

pub(super) struct ModelFacts {
    pub triangles: u64,
    pub vertices: Option<u64>,
    pub objects: u64,
    pub textured: bool,
    pub unit: Option<&'static str>,
    /// It stands along Z rather than Y.
    pub z_up: bool,
    pub bbox: Option<BBox>,
    /// In the file's unit, cubed.
    pub volume: Option<f64>,
}

#[derive(Clone, Copy)]
pub(super) struct BBox {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl BBox {
    pub fn new() -> Self {
        Self { min: [f64::INFINITY; 3], max: [f64::NEG_INFINITY; 3] }
    }

    pub fn include(&mut self, p: [f64; 3]) {
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return;
        }
        for i in 0..3 {
            if p[i] < self.min[i] {
                self.min[i] = p[i];
            }
            if p[i] > self.max[i] {
                self.max[i] = p[i];
            }
        }
    }

    pub fn is_valid(&self) -> bool {
        self.min[0].is_finite() && self.max[0].is_finite() && self.min[0] <= self.max[0]
    }

    fn size(&self) -> [f64; 3] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1], self.max[2] - self.min[2]]
    }
}

/// Points kept to find a face's corners by their numbers; a model with more gets no volume.
const POINTS_KEPT: usize = 5_000_000;
/// Corners one face is read with; a file that says more is likely broken.
const FACE_CORNERS: usize = 100_000;

/// The volume inside triangles, added up as they are read.
#[derive(Default)]
pub(super) struct Solid {
    origin: Option<[f32; 3]>,
    volume: f64,
    /// Every edge as a number, added one way round and taken away the other: nothing is left of a closed surface, whose triangles meet two to an edge.
    open: u64,
    broken: bool,
}

impl Solid {
    fn add(&mut self, t: [[f32; 3]; 3]) {
        let o = *self.origin.get_or_insert(t[0]);
        let [a, b, c] = t.map(|p| [0, 1, 2].map(|i| p[i] as f64 - o[i] as f64));
        self.volume += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0;
        let k = t.map(|p| p.iter().fold(0, |h, v| mixed(h ^ norm_f32_bits(*v) as u64)));
        for (p, q) in [(k[0], k[1]), (k[1], k[2]), (k[2], k[0])] {
            let edge = mixed(p.min(q)).wrapping_add(p.max(q));
            self.open = match p.cmp(&q) {
                std::cmp::Ordering::Less => self.open.wrapping_add(mixed(edge)),
                std::cmp::Ordering::Greater => self.open.wrapping_sub(mixed(edge)),
                std::cmp::Ordering::Equal => self.open,
            };
        }
    }

    /// A face of any number of corners, as triangles around its first.
    pub fn add_face(&mut self, points: &[[f32; 3]], corners: &[usize]) {
        let found: Option<Vec<[f32; 3]>> = corners.iter().map(|&i| points.get(i).copied()).collect();
        let Some(found) = found else { return self.broken = true };
        for i in 2..found.len() {
            self.add([found[0], found[i - 1], found[i]]);
        }
    }

    /// None for a surface with holes, which holds nothing.
    pub fn volume(&self) -> Option<f64> {
        (!self.broken && self.open == 0 && self.volume.is_finite() && self.volume != 0.0).then(|| self.volume.abs())
    }
}

/// Spreads a number over all 64 bits (the finalizer of SplitMix64).
fn mixed(v: u64) -> u64 {
    let v = v.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^ (v >> 31)
}

fn unit_to_mm(unit: Option<&str>) -> f64 {
    match unit {
        Some("µm") => 0.001,
        Some("cm") => 10.0,
        Some("m") => 1000.0,
        Some("in") => 25.4,
        Some("ft") => 304.8,
        _ => 1.0,
    }
}

fn round_mm(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn norm_f32_bits(v: f32) -> u32 {
    let b = v.to_bits();
    if b == 0x8000_0000 { 0 } else { b }
}

pub fn read_model(path: &Path, ext: &str, parts: &[PartFile]) -> Result<Values, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() == 0 || meta.len() > FILE_LIMIT {
        return Ok(Vec::new());
    }
    let ext = ext.to_ascii_lowercase();
    let facts = match ext.as_str() {
        "stl" => read_stl(path)?,
        "ply" => read_ply(path)?,
        "obj" => read_obj(path, parts)?,
        "3mf" => read_3mf(path)?,
        "glb" => read_glb(path)?,
        "gltf" => read_gltf(path, parts)?,
        "fbx" => scene_models::read_fbx(path, FILE_LIMIT)?,
        "dae" => scene_models::read_dae(path)?,
        "3ds" => scene_models::read_3ds(path, FILE_LIMIT)?,
        _ => return Ok(Vec::new()),
    };
    let Some(f) = facts else { return Ok(Vec::new()) };
    let z_up = f.z_up || matches!(ext.as_str(), "stl" | "3mf" | "ply");
    let mut out: Values = vec![
        ("model_triangles".into(), RawValue::Num(f.triangles as f64)),
        ("model_objects".into(), RawValue::Num(f.objects.max(1) as f64)),
        ("model_textured".into(), RawValue::Bool(f.textured)),
    ];
    if let Some(v) = f.vertices {
        out.push(("model_vertices".into(), RawValue::Num(v as f64)));
    }
    if let Some(u) = f.unit {
        out.push(("model_unit".into(), RawValue::text(u)));
    }
    if let Some(bb) = f.bbox.filter(BBox::is_valid) {
        let s = bb.size();
        let scale = unit_to_mm(f.unit);
        // After Z-up rotation (-90° around X), X stays width, Y becomes depth and Z becomes height.
        let (w, d, h) = if z_up { (s[0], s[1], s[2]) } else { (s[0], s[2], s[1]) };
        out.push(("model_width".into(), RawValue::Num(round_mm(w * scale))));
        out.push(("model_depth".into(), RawValue::Num(round_mm(d * scale))));
        out.push(("model_height".into(), RawValue::Num(round_mm(h * scale))));
    }
    // cubic millimetres to centimetres, to the nearest cubic millimetre
    if let Some(v) = f.volume.map(|v| (v * unit_to_mm(f.unit).powi(3)).round() / 1000.0).filter(|v| *v > 0.0) {
        out.push(("model_volume".into(), RawValue::Num(v)));
    }
    Ok(out)
}

// ------------------------------------------------------------------ STL

fn is_binary_stl(path: &Path, len: u64) -> bool {
    if len < 84 {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut head = [0u8; 84];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    let tri_count = u32::from_le_bytes([head[80], head[81], head[82], head[83]]) as u64;
    let expected = 84 + tri_count * 50;
    if expected == len {
        return true;
    }
    // Check if the first bytes look like ASCII "solid" + "facet"
    let mut sample = [0u8; 512];
    let n = f.read(&mut sample).unwrap_or(0);
    let mut combined = Vec::with_capacity(84 + n);
    combined.extend_from_slice(&head);
    combined.extend_from_slice(&sample[..n]);
    let s = String::from_utf8_lossy(&combined);
    let trimmed = s.trim_start();
    !(trimmed.starts_with("solid") && (trimmed.contains("facet") || trimmed.contains("endsolid")))
}

fn read_stl(path: &Path) -> Result<Option<ModelFacts>, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if is_binary_stl(path, len) {
        read_stl_binary(path, len)
    } else {
        read_stl_ascii(path)
    }
}

fn read_stl_binary(path: &Path, len: u64) -> Result<Option<ModelFacts>, String> {
    let mut f = BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let mut head = [0u8; 84];
    f.read_exact(&mut head).map_err(|e| e.to_string())?;
    let declared = u32::from_le_bytes([head[80], head[81], head[82], head[83]]) as u64;
    let max_tris = (len.saturating_sub(84)) / 50;
    let tri_count = declared.min(max_tris);
    let weld = (tri_count as usize).saturating_mul(3) <= WELD_LIMIT;
    let mut verts: HashSet<[u32; 3]> = if weld { HashSet::with_capacity((tri_count as usize).min(1 << 20)) } else { HashSet::new() };
    let mut bb = BBox::new();
    let mut solid = Solid::default();
    let mut rec = [0u8; 50];
    for _ in 0..tri_count {
        if f.read_exact(&mut rec).is_err() {
            break;
        }
        let mut corners = [[0f32; 3]; 3];
        for (vi, corner) in corners.iter_mut().enumerate() {
            let off = 12 + vi * 12;
            let x = f32::from_le_bytes([rec[off], rec[off + 1], rec[off + 2], rec[off + 3]]);
            let y = f32::from_le_bytes([rec[off + 4], rec[off + 5], rec[off + 6], rec[off + 7]]);
            let z = f32::from_le_bytes([rec[off + 8], rec[off + 9], rec[off + 10], rec[off + 11]]);
            bb.include([x as f64, y as f64, z as f64]);
            *corner = [x, y, z];
            if weld {
                verts.insert([norm_f32_bits(x), norm_f32_bits(y), norm_f32_bits(z)]);
            }
        }
        solid.add(corners);
    }
    Ok(Some(ModelFacts {
        triangles: tri_count,
        vertices: weld.then_some(verts.len() as u64),
        objects: 1,
        textured: false,
        unit: None,
        z_up: false,
        bbox: bb.is_valid().then_some(bb),
        volume: solid.volume(),
    }))
}

fn read_stl_ascii(path: &Path) -> Result<Option<ModelFacts>, String> {
    let f = BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let mut corners = 0usize;
    let mut verts: HashSet<[u32; 3]> = HashSet::new();
    let mut weld = true;
    let mut bb = BBox::new();
    let mut solid = Solid::default();
    let mut triangle = [[0f32; 3]; 3];
    for line in f.lines() {
        let Ok(line) = line else { break };
        let t = line.trim_start();
        let rest = if let Some(r) = t.strip_prefix("vertex") {
            r
        } else if t.as_bytes().get(..6).is_some_and(|b| b.eq_ignore_ascii_case(b"vertex")) {
            &t[6..]
        } else {
            continue;
        };
        let mut it = rest.split_whitespace();
        let (Some(sx), Some(sy), Some(sz)) = (it.next(), it.next(), it.next()) else { continue };
        let (Ok(x), Ok(y), Ok(z)) = (sx.parse::<f32>(), sy.parse::<f32>(), sz.parse::<f32>()) else { continue };
        triangle[corners % 3] = [x, y, z];
        corners += 1;
        if corners % 3 == 0 {
            solid.add(triangle);
        }
        bb.include([x as f64, y as f64, z as f64]);
        if weld {
            if corners > WELD_LIMIT {
                weld = false;
                verts.clear();
                verts.shrink_to_fit();
            } else {
                verts.insert([norm_f32_bits(x), norm_f32_bits(y), norm_f32_bits(z)]);
            }
        }
    }
    Ok(Some(ModelFacts {
        triangles: (corners / 3) as u64,
        vertices: weld.then_some(verts.len() as u64),
        objects: 1,
        textured: false,
        unit: None,
        z_up: false,
        bbox: bb.is_valid().then_some(bb),
        volume: solid.volume(),
    }))
}

// ------------------------------------------------------------------ PLY

#[derive(Clone, Copy)]
enum PlyType {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl PlyType {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "char" | "int8" => Some(Self::I8),
            "uchar" | "uint8" => Some(Self::U8),
            "short" | "int16" => Some(Self::I16),
            "ushort" | "uint16" => Some(Self::U16),
            "int" | "int32" => Some(Self::I32),
            "uint" | "uint32" => Some(Self::U32),
            "float" | "float32" => Some(Self::F32),
            "double" | "float64" => Some(Self::F64),
            _ => None,
        }
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    fn read_f64(self, r: &mut impl Read, le: bool) -> std::io::Result<f64> {
        Ok(match self {
            Self::I8 => {
                let mut b = [0u8; 1];
                r.read_exact(&mut b)?;
                (b[0] as i8) as f64
            }
            Self::U8 => {
                let mut b = [0u8; 1];
                r.read_exact(&mut b)?;
                b[0] as f64
            }
            Self::I16 => {
                let mut b = [0u8; 2];
                r.read_exact(&mut b)?;
                (if le { i16::from_le_bytes(b) } else { i16::from_be_bytes(b) }) as f64
            }
            Self::U16 => {
                let mut b = [0u8; 2];
                r.read_exact(&mut b)?;
                (if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }) as f64
            }
            Self::I32 => {
                let mut b = [0u8; 4];
                r.read_exact(&mut b)?;
                (if le { i32::from_le_bytes(b) } else { i32::from_be_bytes(b) }) as f64
            }
            Self::U32 => {
                let mut b = [0u8; 4];
                r.read_exact(&mut b)?;
                (if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }) as f64
            }
            Self::F32 => {
                let mut b = [0u8; 4];
                r.read_exact(&mut b)?;
                (if le { f32::from_le_bytes(b) } else { f32::from_be_bytes(b) }) as f64
            }
            Self::F64 => {
                let mut b = [0u8; 8];
                r.read_exact(&mut b)?;
                if le { f64::from_le_bytes(b) } else { f64::from_be_bytes(b) }
            }
        })
    }

    fn read_usize(self, r: &mut impl Read, le: bool) -> std::io::Result<usize> {
        Ok(self.read_f64(r, le)?.max(0.0) as usize)
    }
}

enum PlyProp {
    Scalar(String, PlyType),
    List(String, PlyType, PlyType),
}

struct PlyElement {
    name: String,
    count: usize,
    props: Vec<PlyProp>,
}

/// The points faces refer to, in the order of the file; those after the last one kept are found missing.
fn keep_point(points: &mut Vec<[f32; 3]>, p: [f64; 3]) {
    if points.len() < POINTS_KEPT {
        points.push(p.map(|v| v as f32));
    }
}

fn read_ply(path: &Path) -> Result<Option<ModelFacts>, String> {
    let mut r = BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.trim() != "ply" {
        return Ok(None);
    }
    let mut fmt = String::new();
    let mut elements: Vec<PlyElement> = Vec::new();
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(None);
        }
        let t = line.trim();
        if t == "end_header" {
            break;
        }
        let parts: Vec<&str> = t.split_whitespace().collect();
        match parts.as_slice() {
            ["format", f, ..] => fmt = (*f).to_string(),
            ["element", name, count] => {
                let c = count.parse::<usize>().unwrap_or(0);
                elements.push(PlyElement { name: (*name).to_string(), count: c, props: Vec::new() });
            }
            ["property", "list", ct, it, name] => {
                if let (Some(el), Some(c), Some(i)) = (elements.last_mut(), PlyType::parse(ct), PlyType::parse(it)) {
                    el.props.push(PlyProp::List((*name).to_string(), c, i));
                }
            }
            ["property", ty, name] => {
                if let (Some(el), Some(t)) = (elements.last_mut(), PlyType::parse(ty)) {
                    el.props.push(PlyProp::Scalar((*name).to_string(), t));
                }
            }
            _ => {}
        }
    }
    let mut bb = BBox::new();
    let mut vertex_count = 0u64;
    let mut triangles = 0u64;
    let mut solid = Solid::default();
    let mut points: Vec<[f32; 3]> = Vec::new();
    let mut corners: Vec<usize> = Vec::new();
    if fmt == "ascii" {
        for el in &elements {
            let is_vert = el.name == "vertex";
            let is_face = el.name == "face";
            let (mut ix, mut iy, mut iz) = (None, None, None);
            if is_vert {
                vertex_count = el.count as u64;
                for (idx, p) in el.props.iter().enumerate() {
                    if let PlyProp::Scalar(n, _) = p {
                        match n.as_str() {
                            "x" => ix = Some(idx),
                            "y" => iy = Some(idx),
                            "z" => iz = Some(idx),
                            _ => {}
                        }
                    }
                }
            }
            for _ in 0..el.count {
                line.clear();
                if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                    break;
                }
                if is_vert {
                    let mut at = [f64::NAN; 3];
                    if let (Some(ax), Some(ay), Some(az)) = (ix, iy, iz) {
                        let cols: Vec<&str> = line.split_whitespace().collect();
                        if let (Some(x), Some(y), Some(z)) = (
                            cols.get(ax).and_then(|s| s.parse::<f64>().ok()),
                            cols.get(ay).and_then(|s| s.parse::<f64>().ok()),
                            cols.get(az).and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            at = [x, y, z];
                            bb.include(at);
                        }
                    }
                    keep_point(&mut points, at);
                } else if is_face {
                    let mut cols = line.split_whitespace();
                    if let Some(n) = cols.next().and_then(|s| s.parse::<u64>().ok()) {
                        if n >= 3 {
                            triangles = triangles.saturating_add(n - 2);
                            corners.clear();
                            corners.extend(cols.take(n.min(line.len() as u64) as usize).map_while(|s| s.parse::<usize>().ok()));
                            solid.broken |= corners.len() as u64 != n;
                            solid.add_face(&points, &corners);
                        }
                    }
                }
            }
        }
    } else if fmt == "binary_little_endian" || fmt == "binary_big_endian" {
        let le = fmt == "binary_little_endian";
        let mut scratch = [0u8; 64];
        for el in &elements {
            let is_vert = el.name == "vertex";
            let is_face = el.name == "face";
            if is_vert {
                vertex_count = el.count as u64;
            }
            // nothing is stored for it, however many the header says there are
            if el.props.is_empty() {
                continue;
            }
            for _ in 0..el.count {
                let (mut x, mut y, mut z) = (f64::NAN, f64::NAN, f64::NAN);
                for prop in &el.props {
                    match prop {
                        PlyProp::Scalar(name, ty) => {
                            if is_vert && matches!(name.as_str(), "x" | "y" | "z") {
                                let v = ty.read_f64(&mut r, le).map_err(|e| e.to_string())?;
                                match name.as_str() {
                                    "x" => x = v,
                                    "y" => y = v,
                                    "z" => z = v,
                                    _ => {}
                                }
                            } else {
                                r.read_exact(&mut scratch[..ty.size()]).map_err(|e| e.to_string())?;
                            }
                        }
                        PlyProp::List(name, ct, it) => {
                            let n = ct.read_usize(&mut r, le).map_err(|e| e.to_string())?;
                            let face = is_face && matches!(name.as_str(), "vertex_indices" | "vertex_index");
                            if face && n <= FACE_CORNERS {
                                corners.clear();
                                for _ in 0..n {
                                    corners.push(it.read_usize(&mut r, le).map_err(|e| e.to_string())?);
                                }
                                // counted once its corners are there, not as the file says
                                if n >= 3 {
                                    triangles = triangles.saturating_add((n - 2) as u64);
                                    solid.add_face(&points, &corners);
                                }
                                continue;
                            }
                            let skip = n.saturating_mul(it.size());
                            let mut left = skip;
                            while left > 0 {
                                let take = left.min(scratch.len());
                                r.read_exact(&mut scratch[..take]).map_err(|e| e.to_string())?;
                                left -= take;
                            }
                            if face {
                                triangles = triangles.saturating_add((n - 2) as u64);
                                solid.broken = true;
                            }
                        }
                    }
                }
                if is_vert {
                    bb.include([x, y, z]);
                    keep_point(&mut points, [x, y, z]);
                }
            }
        }
    } else {
        return Ok(None);
    }
    Ok(Some(ModelFacts {
        triangles,
        vertices: (vertex_count as usize <= WELD_LIMIT).then_some(vertex_count),
        objects: 1,
        textured: false,
        unit: None,
        z_up: false,
        bbox: bb.is_valid().then_some(bb),
        volume: solid.volume(),
    }))
}

// ------------------------------------------------------------------ OBJ

fn read_obj(path: &Path, parts: &[PartFile]) -> Result<Option<ModelFacts>, String> {
    let f = BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let mut bb = BBox::new();
    let mut vertices = 0u64;
    let mut triangles = 0u64;
    let mut objects = 0u64;
    let mut cur_has_faces = false;
    let mut mtllibs: Vec<String> = Vec::new();
    let mut solid = Solid::default();
    let mut points: Vec<[f32; 3]> = Vec::new();
    let mut corners: Vec<usize> = Vec::new();
    for line in f.lines() {
        let Ok(line) = line else { break };
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix("v ").or_else(|| t.strip_prefix("v\t")) {
            let mut it = rest.split_whitespace();
            if let (Some(x), Some(y), Some(z)) = (
                it.next().and_then(|s| s.parse::<f64>().ok()),
                it.next().and_then(|s| s.parse::<f64>().ok()),
                it.next().and_then(|s| s.parse::<f64>().ok()),
            ) {
                bb.include([x, y, z]);
                keep_point(&mut points, [x, y, z]);
                vertices += 1;
            }
        } else if let Some(rest) = t.strip_prefix("f ").or_else(|| t.strip_prefix("f\t")) {
            corners.clear();
            // `7/1/3` starts with the point's number, counted from 1, or back from the last one when negative
            corners.extend(rest.split_whitespace().map(|c| match c.split('/').next().and_then(|n| n.parse::<i64>().ok()) {
                Some(n) if n < 0 => (vertices as i64 + n).try_into().unwrap_or(usize::MAX),
                Some(n) => (n - 1).try_into().unwrap_or(usize::MAX),
                None => usize::MAX,
            }));
            let n = corners.len() as u64;
            if n >= 3 {
                triangles += n - 2;
                solid.add_face(&points, &corners);
                if !cur_has_faces {
                    objects += 1;
                    cur_has_faces = true;
                }
            }
        } else if t.starts_with("o ") || t.starts_with("o\t") || t.starts_with("g ") || t.starts_with("g\t") {
            cur_has_faces = false;
        } else if let Some(rest) = t.strip_prefix("mtllib ").or_else(|| t.strip_prefix("mtllib\t")) {
            let name = rest.trim();
            if !name.is_empty() {
                mtllibs.push(name.to_string());
            }
        }
    }
    let textured = obj_has_textures(path, &mtllibs, parts);
    Ok(Some(ModelFacts {
        triangles,
        vertices: (vertices as usize <= WELD_LIMIT).then_some(vertices),
        objects: objects.max(1),
        textured,
        unit: None,
        z_up: false,
        bbox: bb.is_valid().then_some(bb),
        volume: solid.volume(),
    }))
}

/// Which of the files grouped into a model is the one it calls `wanted`: that name, or that name numbered because it was taken.
pub fn part_named(names: &[String], wanted: &str) -> Option<usize> {
    let wanted = wanted.to_lowercase();
    names.iter().position(|n| n.to_lowercase() == wanted).or_else(|| names.iter().position(|n| crate::core::store::is_variant(&n.to_lowercase(), &wanted)))
}

/// The model's only material or buffer file, for a `wanted` one no file is called any more: both used to take the model's name when it was renamed.
pub fn only_part(names: &[String], wanted: &str) -> Option<usize> {
    let ext = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_lowercase()).filter(|e| matches!(e.as_str(), "mtl" | "bin"));
    let want = ext(wanted)?;
    let mut same = names.iter().enumerate().filter(|(_, n)| ext(n).as_deref() == Some(want.as_str())).map(|(i, _)| i);
    same.next().filter(|_| same.next().is_none())
}

/// The file a model beside `dir` calls `name`: one grouped into it, else one in its folder.
fn named_file(dir: Option<&Path>, name: &str, parts: &[PartFile]) -> Option<PathBuf> {
    let plain = name.replace('\\', "/");
    let base = plain.rsplit('/').next().unwrap_or(&plain);
    let names: Vec<String> = parts.iter().map(|p| p.name.clone()).collect();
    part_named(&names, base).map(|i| parts[i].path.clone()).or_else(|| dir.and_then(|d| beside(d, &plain))).or_else(|| only_part(&names, base).map(|i| parts[i].path.clone()))
}

/// `rel` in `dir`, or a file of that name right in `dir`, as the viewer looks for it.
fn beside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let base = rel.rsplit('/').next().unwrap_or(rel);
    let inside = !rel.starts_with('/') && !rel.contains(':') && !rel.split('/').any(|s| s == "..");
    inside.then(|| dir.join(rel)).filter(|p| p.is_file()).or_else(|| (!base.is_empty() && !base.contains(':')).then(|| dir.join(base)).filter(|p| p.is_file()))
}

/// A picture called `name` in one of the folders beside a model that programs put its pictures in, whatever path it was written with.
pub fn in_picture_folder(model: &Path, name: &str) -> Option<PathBuf> {
    let base = name.rsplit(['/', '\\']).next().filter(|n| !n.is_empty() && !n.contains(':') && !n.starts_with('.'))?;
    let own = format!("{}.fbm", model.file_stem()?.to_string_lossy().to_lowercase());
    let folders = std::fs::read_dir(model.parent()?).ok()?.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n == own || matches!(n.as_str(), "textures" | "texture" | "tex" | "maps" | "images" | "materials")
    });
    folders.map(|e| e.path().join(base)).find(|p| p.is_file())
}

/// The picture a line of a material file names, with its options before it.
fn texture_of(line: &str) -> Option<&str> {
    let line = line.trim();
    let (key, rest) = line.split_once(char::is_whitespace)?;
    let key = key.to_ascii_lowercase();
    (key.starts_with("map_") || matches!(key.as_str(), "bump" | "disp" | "decal" | "refl" | "norm")).then(|| rest.trim())
}

fn textures_in(mtl: &Path) -> Vec<String> {
    let Ok(file) = std::fs::File::open(mtl) else { return vec![] };
    BufReader::new(file).lines().take(50_000).map_while(Result::ok).filter_map(|l| texture_of(&l).map(String::from)).collect()
}

fn obj_has_textures(obj_path: &Path, mtllibs: &[String], parts: &[PartFile]) -> bool {
    mtllibs.iter().filter_map(|name| named_file(obj_path.parent(), name, parts)).any(|mtl| !textures_in(&mtl).is_empty())
}

/// How much of an OBJ is read for the material files it names, which programs write before its shapes.
const OBJ_HEAD: u64 = 1 << 20;

/// The files in its folder a model refers to: materials, buffers and pictures.
pub fn files_used(model: &Path) -> Vec<PathBuf> {
    let Some(dir) = model.parent() else { return vec![] };
    let ext = model.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut out = vec![];
    match ext.as_str() {
        "obj" => {
            let Ok(file) = std::fs::File::open(model) else { return out };
            let named: Vec<String> = BufReader::new(file.take(OBJ_HEAD)).lines().map_while(Result::ok).filter_map(|l| l.trim().strip_prefix("mtllib").filter(|r| r.starts_with(char::is_whitespace)).map(|r| r.trim().replace('\\', "/"))).collect();
            for mtl in named.iter().filter_map(|n| beside(dir, n)) {
                for t in textures_in(&mtl) {
                    let t = t.replace('\\', "/");
                    // options come before the name, which may hold spaces
                    out.extend(beside(dir, &t).or_else(|| t.split_whitespace().last().and_then(|n| beside(dir, n))));
                }
                out.push(mtl);
            }
        }
        "gltf" => {
            if std::fs::metadata(model).map_or(true, |m| m.len() > BUFFER_READ_LIMIT) {
                return out;
            }
            let Some(root) = std::fs::read(model).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return out };
            for key in ["buffers", "images"] {
                for uri in root[key].as_array().into_iter().flatten().filter_map(|v| v["uri"].as_str()).filter(|u| !u.starts_with("data:")) {
                    out.extend(crate::core::plugins::pages::percent_decode(uri).and_then(|u| beside(dir, &u.replace('\\', "/"))));
                }
            }
        }
        "fbx" | "dae" | "3ds" => out.extend(scene_models::pictures(model, &ext, FILE_LIMIT).iter().filter_map(|n| beside(dir, &n.replace('\\', "/")).or_else(|| in_picture_folder(model, n)))),
        _ => {}
    }
    out
}

// ------------------------------------------------------------------ 3MF

type Mat34 = [f64; 12];

const MAT34_ID: Mat34 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

fn parse_3mf_transform(s: Option<&str>) -> Mat34 {
    let Some(s) = s else { return MAT34_ID };
    let nums: Vec<f64> = s.split_whitespace().filter_map(|t| t.parse::<f64>().ok()).collect();
    if nums.len() != 12 {
        return MAT34_ID;
    }
    let mut m = [0.0; 12];
    m.copy_from_slice(&nums);
    m
}

/// Row-vector multiply `p * m` as defined by the 3MF specification.
fn apply_mat34(p: [f64; 3], m: &Mat34) -> [f64; 3] {
    [
        p[0] * m[0] + p[1] * m[3] + p[2] * m[6] + m[9],
        p[0] * m[1] + p[1] * m[4] + p[2] * m[7] + m[10],
        p[0] * m[2] + p[1] * m[5] + p[2] * m[8] + m[11],
    ]
}

fn mul_mat34(a: &Mat34, b: &Mat34) -> Mat34 {
    let mut out = [0.0; 12];
    for row in 0..3 {
        for col in 0..3 {
            out[row * 3 + col] = a[row * 3] * b[col] + a[row * 3 + 1] * b[3 + col] + a[row * 3 + 2] * b[6 + col];
        }
    }
    let t = apply_mat34([a[9], a[10], a[11]], b);
    out[9] = t[0];
    out[10] = t[1];
    out[11] = t[2];
    out
}

/// How many times larger a shape gets, by the three rows or columns it is turned and stretched with.
pub(super) fn scale_of(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])).abs()
}

struct ThreeMfMesh {
    verts: Vec<[f64; 3]>,
    tris: u64,
    volume: Option<f64>,
}

struct ThreeMfComponent {
    path: String,
    object_id: String,
    transform: Mat34,
}

enum ThreeMfObj {
    Mesh(ThreeMfMesh),
    Components(Vec<ThreeMfComponent>),
}

/// Points and parts read of one 3MF, those of a part used again counted each time.
const WORK_3MF: u64 = 100_000_000;

fn read_3mf(path: &Path) -> Result<Option<ModelFacts>, String> {
    let entries = archive::list(path)?;
    // the sizes are the archive's own claims, which can add up to more than fits
    let unzipped = entries.iter().fold(0u64, |n, e| n.saturating_add(e.size));
    if unzipped > UNZIPPED_LIMIT {
        return Ok(None);
    }
    let root_entry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("3d/3dmodel.model"))
        .or_else(|| entries.iter().find(|e| e.name.to_ascii_lowercase().ends_with("3dmodel.model")))
        .or_else(|| entries.iter().find(|e| e.name.to_ascii_lowercase().ends_with(".model")));
    let Some(root_entry) = root_entry else { return Ok(None) };
    let root_name = root_entry.name.clone();
    let mut textured = entries.iter().any(|e| {
        let low = e.name.to_ascii_lowercase();
        low.contains("3d/textures/") && (low.ends_with(".png") || low.ends_with(".jpg") || low.ends_with(".jpeg"))
    });

    let mut objects: HashMap<(String, String), ThreeMfObj> = HashMap::new();
    let mut loaded_models: HashSet<String> = HashSet::new();
    let mut build_items: Vec<(String, String, Mat34)> = Vec::new();
    let mut unit: &'static str = "mm";

    let parse_model_xml = |model_path: &str, is_root: bool, objects: &mut HashMap<(String, String), ThreeMfObj>, build_items: &mut Vec<(String, String, Mat34)>, textured: &mut bool, unit: &mut &'static str| -> Vec<String> {
        let mut extra_paths = Vec::new();
        let Ok(bytes) = archive::read(path, model_path) else { return extra_paths };
        let xml = String::from_utf8_lossy(&bytes);
        let Ok(doc) = roxmltree::Document::parse(&xml) else { return extra_paths };
        let root = doc.root_element();
        if is_root {
            if let Some(u) = root.attribute("unit") {
                *unit = match u.to_ascii_lowercase().as_str() {
                    "micron" => "µm",
                    "centimeter" => "cm",
                    "meter" => "m",
                    "inch" => "in",
                    "foot" => "ft",
                    _ => "mm",
                };
            }
        }
        let key_path = model_path.trim_start_matches('/').to_ascii_lowercase();
        for node in doc.descendants() {
            let tag = node.tag_name().name();
            if tag == "texture2d" {
                *textured = true;
            } else if tag == "object" {
                let Some(id) = node.attribute("id") else { continue };
                if let Some(mesh_node) = node.children().find(|c| c.tag_name().name() == "mesh") {
                    let mut verts = Vec::new();
                    let mut tris = 0u64;
                    let mut solid = Solid::default();
                    let mut points: Vec<[f32; 3]> = Vec::new();
                    for child in mesh_node.children() {
                        match child.tag_name().name() {
                            "vertices" => {
                                for v in child.children().filter(|c| c.tag_name().name() == "vertex") {
                                    if let (Some(x), Some(y), Some(z)) = (
                                        v.attribute("x").and_then(|s| s.parse::<f64>().ok()),
                                        v.attribute("y").and_then(|s| s.parse::<f64>().ok()),
                                        v.attribute("z").and_then(|s| s.parse::<f64>().ok()),
                                    ) {
                                        verts.push([x, y, z]);
                                        keep_point(&mut points, [x, y, z]);
                                    }
                                }
                            }
                            "triangles" => {
                                for t in child.children().filter(|c| c.tag_name().name() == "triangle") {
                                    tris += 1;
                                    solid.add_face(&points, &["v1", "v2", "v3"].map(|k| t.attribute(k).and_then(|s| s.parse().ok()).unwrap_or(usize::MAX)));
                                }
                            }
                            _ => {}
                        }
                    }
                    objects.insert((key_path.clone(), id.to_string()), ThreeMfObj::Mesh(ThreeMfMesh { verts, tris, volume: solid.volume() }));
                } else if let Some(comps_node) = node.children().find(|c| c.tag_name().name() == "components") {
                    let mut list = Vec::new();
                    for comp in comps_node.children().filter(|c| c.tag_name().name() == "component") {
                        let Some(oid) = comp.attribute("objectid") else { continue };
                        let ref_path = comp
                            .attributes()
                            .find(|a| a.name() == "path")
                            .map(|a| a.value().trim_start_matches('/').to_string())
                            .unwrap_or_else(|| model_path.to_string());
                        if !ref_path.eq_ignore_ascii_case(model_path) {
                            extra_paths.push(ref_path.clone());
                        }
                        list.push(ThreeMfComponent {
                            path: ref_path.to_ascii_lowercase(),
                            object_id: oid.to_string(),
                            transform: parse_3mf_transform(comp.attribute("transform")),
                        });
                    }
                    objects.insert((key_path.clone(), id.to_string()), ThreeMfObj::Components(list));
                }
            } else if is_root && tag == "build" {
                for item in node.children().filter(|c| c.tag_name().name() == "item") {
                    let Some(oid) = item.attribute("objectid") else { continue };
                    let ref_path = item
                        .attributes()
                        .find(|a| a.name() == "path")
                        .map(|a| a.value().trim_start_matches('/').to_string())
                        .unwrap_or_else(|| model_path.to_string());
                    if !ref_path.eq_ignore_ascii_case(model_path) {
                        extra_paths.push(ref_path.clone());
                    }
                    build_items.push((ref_path.to_ascii_lowercase(), oid.to_string(), parse_3mf_transform(item.attribute("transform"))));
                }
            }
        }
        extra_paths
    };

    loaded_models.insert(root_name.to_ascii_lowercase());
    let mut queue = parse_model_xml(&root_name, true, &mut objects, &mut build_items, &mut textured, &mut unit);
    while let Some(next_path) = queue.pop() {
        let low = next_path.to_ascii_lowercase();
        if !loaded_models.insert(low.clone()) {
            continue;
        }
        if let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(&next_path)) {
            let more = parse_model_xml(&entry.name, false, &mut objects, &mut build_items, &mut textured, &mut unit);
            queue.extend(more);
        }
    }

    struct Sum {
        bb: BBox,
        triangles: u64,
        vertices: u64,
        objects: u64,
        work: u64,
        volume: Option<f64>,
    }
    /// Adds an object and what it is made of; false once that took more than `WORK_3MF`, as a small file of parts used by parts many times over can stand for billions.
    fn visit_3mf(key: &(String, String), mat: &Mat34, depth: usize, objects: &HashMap<(String, String), ThreeMfObj>, sum: &mut Sum) -> bool {
        let Some(obj) = objects.get(key).filter(|_| depth <= 32) else { return true };
        sum.work += 1;
        match obj {
            ThreeMfObj::Mesh(m) => {
                sum.work += m.verts.len() as u64;
                sum.objects += 1;
                sum.triangles += m.tris;
                sum.volume = sum.volume.zip(m.volume).map(|(all, v)| all + v * scale_of([mat[0], mat[1], mat[2]], [mat[3], mat[4], mat[5]], [mat[6], mat[7], mat[8]]));
                sum.vertices += m.verts.len() as u64;
                for v in &m.verts {
                    sum.bb.include(apply_mat34(*v, mat));
                }
                sum.work <= WORK_3MF
            }
            ThreeMfObj::Components(list) => sum.work <= WORK_3MF && list.iter().all(|c| visit_3mf(&(c.path.clone(), c.object_id.clone()), &mul_mat34(&c.transform, mat), depth + 1, objects, sum)),
        }
    }

    let mut sum = Sum { bb: BBox::new(), triangles: 0, vertices: 0, objects: 0, work: 0, volume: Some(0.0) };
    let whole = if build_items.is_empty() {
        objects.iter().filter(|(_, o)| matches!(o, ThreeMfObj::Mesh(_))).all(|(k, _)| visit_3mf(k, &MAT34_ID, 0, &objects, &mut sum))
    } else {
        build_items.iter().all(|(path, id, mat)| visit_3mf(&(path.clone(), id.clone()), mat, 0, &objects, &mut sum))
    };
    if !whole {
        return Ok(None);
    }
    let Sum { bb, triangles, vertices, objects: obj_count, volume, .. } = sum;

    Ok(Some(ModelFacts {
        triangles,
        vertices: (vertices as usize <= WELD_LIMIT).then_some(vertices),
        objects: obj_count.max(1),
        textured,
        unit: Some(unit),
        z_up: false,
        bbox: bb.is_valid().then_some(bb),
        volume,
    }))
}

// ------------------------------------------------------------------ glTF / GLB

pub(super) type Mat4 = [f64; 16];

pub(super) const MAT4_ID: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

pub(super) fn mul_mat4(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
        }
    }
    out
}

pub(super) fn apply_mat4(m: &Mat4, p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

fn trs_mat4(t: [f64; 3], q: [f64; 4], s: [f64; 3]) -> Mat4 {
    let [x, y, z, w] = q;
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (xx, xy, xz) = (x * x2, x * y2, x * z2);
    let (yy, yz, zz) = (y * y2, y * z2, z * z2);
    let (wx, wy, wz) = (w * x2, w * y2, w * z2);
    [
        (1.0 - (yy + zz)) * s[0], (xy + wz) * s[0], (xz - wy) * s[0], 0.0,
        (xy - wz) * s[1], (1.0 - (xx + zz)) * s[1], (yz + wx) * s[1], 0.0,
        (xz + wy) * s[2], (yz - wx) * s[2], (1.0 - (xx + yy)) * s[2], 0.0,
        t[0], t[1], t[2], 1.0,
    ]
}

fn node_local_mat(node: &serde_json::Value) -> Mat4 {
    if let Some(arr) = node.get("matrix").and_then(|v| v.as_array()).filter(|a| a.len() == 16) {
        let mut m = [0.0; 16];
        for (i, v) in arr.iter().enumerate() {
            m[i] = v.as_f64().unwrap_or(0.0);
        }
        return m;
    }
    let vec3 = |k: &str, def: [f64; 3]| -> [f64; 3] {
        node.get(k)
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 3)
            .map(|a| [a[0].as_f64().unwrap_or(def[0]), a[1].as_f64().unwrap_or(def[1]), a[2].as_f64().unwrap_or(def[2])])
            .unwrap_or(def)
    };
    let t = vec3("translation", [0.0, 0.0, 0.0]);
    let s = vec3("scale", [1.0, 1.0, 1.0]);
    let q = node
        .get("rotation")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 4)
        .map(|a| [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(0.0), a[3].as_f64().unwrap_or(1.0)])
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    trs_mat4(t, q, s)
}

fn read_glb(path: &Path) -> Result<Option<ModelFacts>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hdr = [0u8; 12];
    if f.read_exact(&mut hdr).is_err() || &hdr[0..4] != b"glTF" {
        return Ok(None);
    }
    let mut json_bytes: Option<Vec<u8>> = None;
    let mut bin_bytes: Option<Vec<u8>> = None;
    let mut ch = [0u8; 8];
    while f.read_exact(&mut ch).is_ok() {
        let clen = u32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]) as u64;
        let ctype = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]);
        if ctype == 0x4E4F_534A && clen <= BUFFER_READ_LIMIT {
            let mut buf = vec![0u8; clen as usize];
            f.read_exact(&mut buf).map_err(|e| e.to_string())?;
            json_bytes = Some(buf);
        } else if ctype == 0x004E_4942 && clen <= BUFFER_READ_LIMIT {
            let mut buf = vec![0u8; clen as usize];
            f.read_exact(&mut buf).map_err(|e| e.to_string())?;
            bin_bytes = Some(buf);
        } else {
            break;
        }
    }
    let Some(jb) = json_bytes else { return Ok(None) };
    let root: serde_json::Value = serde_json::from_slice(&jb).map_err(|e| e.to_string())?;
    parse_gltf_json(&root, path, bin_bytes, &[])
}

fn read_gltf(path: &Path, parts: &[PartFile]) -> Result<Option<ModelFacts>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let root: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    parse_gltf_json(&root, path, None, parts)
}

fn load_gltf_buffer<'a>(idx: usize, root: &serde_json::Value, gltf_path: &Path, glb_bin: &'a Option<Vec<u8>>, parts: &[PartFile], cache: &'a mut HashMap<usize, Option<Vec<u8>>>) -> Option<&'a [u8]> {
    let buf_val = root.get("buffers").and_then(|v| v.as_array()).and_then(|a| a.get(idx));
    let uri = buf_val.and_then(|b| b.get("uri")).and_then(|u| u.as_str());
    if uri.is_none() {
        return (idx == 0).then(|| glb_bin.as_deref()).flatten();
    }
    if !cache.contains_key(&idx) {
        let loaded = match uri {
            None => None,
            Some(uri) if uri.starts_with("data:") => uri.split_once(";base64,").and_then(|(_, b64)| base64::engine::general_purpose::STANDARD.decode(b64).ok()),
            Some(uri) => {
                let name = crate::core::plugins::pages::percent_decode(uri).unwrap_or_else(|| uri.to_string());
                named_file(gltf_path.parent(), &name, parts).filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= BUFFER_READ_LIMIT)).and_then(|p| std::fs::read(p).ok())
            }
        };
        cache.insert(idx, loaded);
    }
    cache.get(&idx).and_then(|o| o.as_deref())
}

/// The corners of a part's triangles by their numbers, read from the file's buffers; None for kinds not read.
fn gltf_corners(prim: &serde_json::Value, points: usize, root: &serde_json::Value, path: &Path, glb_bin: &Option<Vec<u8>>, parts: &[PartFile], cache: &mut HashMap<usize, Option<Vec<u8>>>) -> Option<Vec<usize>> {
    if prim.get("mode").and_then(|v| v.as_u64()).unwrap_or(4) != 4 {
        return None;
    }
    let Some(i) = prim.get("indices").and_then(|v| v.as_u64()) else { return Some((0..points).collect()) };
    let acc = root.get("accessors")?.get(i as usize).filter(|a| a.get("sparse").is_none())?;
    let view = root.get("bufferViews")?.get(acc.get("bufferView")?.as_u64()? as usize).filter(|v| v.get("extensions").is_none())?;
    let size = match acc.get("componentType")?.as_u64()? {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => return None,
    };
    let at = |v: &serde_json::Value| v.get("byteOffset").and_then(|o| o.as_u64()).unwrap_or(0) as usize;
    let from = at(view).checked_add(at(acc))?;
    let bytes = load_gltf_buffer(view.get("buffer")?.as_u64()? as usize, root, path, glb_bin, parts, cache)?;
    let all = bytes.get(from..from.checked_add((acc.get("count")?.as_u64()? as usize).checked_mul(size)?)?)?;
    Some(all.chunks_exact(size).map(|b| b.iter().rev().fold(0, |n, x| n << 8 | *x as usize)).collect())
}

fn material_has_texture(mat: &serde_json::Value) -> bool {
    let Some(obj) = mat.as_object() else { return false };
    for (k, v) in obj {
        if k.ends_with("Texture") && v.is_object() {
            return true;
        }
        if matches!(k.as_str(), "pbrMetallicRoughness" | "extensions") && v.is_object() {
            if material_has_texture(v) {
                return true;
            }
            if let Some(exts) = v.as_object() {
                for ev in exts.values() {
                    if material_has_texture(ev) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn parse_gltf_json(root: &serde_json::Value, path: &Path, glb_bin: Option<Vec<u8>>, parts: &[PartFile]) -> Result<Option<ModelFacts>, String> {
    let accessors = root.get("accessors").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);
    let buffer_views = root.get("bufferViews").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);
    let meshes = root.get("meshes").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);
    let nodes = root.get("nodes").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);
    let materials = root.get("materials").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);

    let mut mesh_instances: Vec<(usize, Mat4)> = Vec::new();
    // a node has one parent, so one met again is a circle or a copy that would double at each level
    let mut seen = vec![false; nodes.len()];
    fn visit_node(idx: usize, parent: &Mat4, depth: usize, nodes: &[serde_json::Value], seen: &mut [bool], out: &mut Vec<(usize, Mat4)>) {
        if depth > 64 || seen.get_mut(idx).is_none_or(|s| std::mem::replace(s, true)) {
            return;
        }
        let Some(node) = nodes.get(idx) else { return };
        let world = mul_mat4(parent, &node_local_mat(node));
        if let Some(m) = node.get("mesh").and_then(|v| v.as_u64()) {
            out.push((m as usize, world));
        }
        if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
            for c in children {
                if let Some(ci) = c.as_u64() {
                    visit_node(ci as usize, &world, depth + 1, nodes, seen, out);
                }
            }
        }
    }

    let scene_idx = root.get("scene").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    if let Some(scene) = root.get("scenes").and_then(|v| v.as_array()).and_then(|a| a.get(scene_idx).or_else(|| a.first())) {
        if let Some(roots) = scene.get("nodes").and_then(|v| v.as_array()) {
            for r in roots {
                if let Some(ni) = r.as_u64() {
                    visit_node(ni as usize, &MAT4_ID, 0, nodes, &mut seen, &mut mesh_instances);
                }
            }
        }
    } else {
        for m in 0..meshes.len() {
            mesh_instances.push((m, MAT4_ID));
        }
    }

    let mut bb = BBox::new();
    let mut triangles = 0u64;
    let mut vertices = 0u64;
    let mut objects = 0u64;
    let mut textured = false;
    let mut buf_cache: HashMap<usize, Option<Vec<u8>>> = HashMap::new();
    // a mesh may be used many times over
    let mut volumes: HashMap<usize, Option<f64>> = HashMap::new();
    let mut volume = Some(0.0);

    for (mi, world) in &mesh_instances {
        let Some(mesh) = meshes.get(*mi) else { continue };
        let Some(prims) = mesh.get("primitives").and_then(|v| v.as_array()) else { continue };
        let measured = volumes.contains_key(mi);
        let mut solid = Solid::default();
        for prim in prims {
            objects += 1;
            let mode = prim.get("mode").and_then(|v| v.as_u64()).unwrap_or(4);
            let pos_idx = prim.get("attributes").and_then(|a| a.get("POSITION")).and_then(|v| v.as_u64()).map(|n| n as usize);
            let pos_acc = pos_idx.and_then(|i| accessors.get(i));
            let pos_count = pos_acc.and_then(|a| a.get("count")).and_then(|v| v.as_u64()).unwrap_or(0);
            vertices += pos_count;

            let idx_count = prim.get("indices").and_then(|v| v.as_u64()).and_then(|i| accessors.get(i as usize)).and_then(|a| a.get("count")).and_then(|v| v.as_u64()).unwrap_or(pos_count);
            triangles += match mode {
                4 => idx_count / 3,
                5 | 6 => idx_count.saturating_sub(2),
                _ => 0,
            };

            if let Some(mat_i) = prim.get("material").and_then(|v| v.as_u64()).and_then(|i| materials.get(i as usize)) {
                if material_has_texture(mat_i) {
                    textured = true;
                }
            }

            // Compute exact world-space bounding box from POSITION buffer when uncompressed, falling back to transformed accessor min/max corners (which also covers Draco/Meshopt meshes).
            let mut exact_done = false;
            let mut points: Vec<[f32; 3]> = Vec::new();
            if let Some(acc) = pos_acc {
                let compressed = prim.get("extensions").is_some_and(|e| e.get("KHR_draco_mesh_compression").is_some());
                let comp_type = acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(0);
                let acc_type = acc.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if !compressed && comp_type == 5126 && acc_type == "VEC3" && pos_count > 0 && pos_count <= 2_000_000 {
                    if let Some(bv_idx) = acc.get("bufferView").and_then(|v| v.as_u64()).map(|n| n as usize) {
                        if let Some(bv) = buffer_views.get(bv_idx) {
                            let bv_compressed = bv.get("extensions").is_some_and(|e| e.get("EXT_meshopt_compression").is_some());
                            if !bv_compressed {
                                if let Some(bi) = bv.get("buffer").and_then(|v| v.as_u64()).map(|n| n as usize) {
                                    if let Some(bytes) = load_gltf_buffer(bi, root, path, &glb_bin, parts, &mut buf_cache) {
                                        let bv_off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                        let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                        let stride = bv.get("byteStride").and_then(|v| v.as_u64()).unwrap_or(12).max(12) as usize;
                                        let base = bv_off.saturating_add(acc_off);
                                        if base.saturating_add((pos_count as usize - 1).saturating_mul(stride)).saturating_add(12) <= bytes.len() {
                                            for k in 0..pos_count as usize {
                                                let o = base + k * stride;
                                                let p = [0, 4, 8].map(|i| f32::from_le_bytes([bytes[o + i], bytes[o + i + 1], bytes[o + i + 2], bytes[o + i + 3]]));
                                                bb.include(apply_mat4(world, p.map(f64::from)));
                                                if !measured {
                                                    points.push(p);
                                                }
                                            }
                                            exact_done = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !exact_done {
                    if let (Some(lo), Some(hi)) = (
                        acc.get("min").and_then(|v| v.as_array()).filter(|a| a.len() == 3),
                        acc.get("max").and_then(|v| v.as_array()).filter(|a| a.len() == 3),
                    ) {
                        let xs = [lo[0].as_f64().unwrap_or(0.0), hi[0].as_f64().unwrap_or(0.0)];
                        let ys = [lo[1].as_f64().unwrap_or(0.0), hi[1].as_f64().unwrap_or(0.0)];
                        let zs = [lo[2].as_f64().unwrap_or(0.0), hi[2].as_f64().unwrap_or(0.0)];
                        for &x in &xs {
                            for &y in &ys {
                                for &z in &zs {
                                    bb.include(apply_mat4(world, [x, y, z]));
                                }
                            }
                        }
                    }
                }
            }
            if !measured {
                let whole = exact_done && pos_acc.is_some_and(|a| a.get("sparse").is_none());
                match whole.then(|| gltf_corners(prim, points.len(), root, path, &glb_bin, parts, &mut buf_cache)).flatten() {
                    Some(corners) => corners.chunks_exact(3).for_each(|t| solid.add_face(&points, t)),
                    None => solid.broken = true,
                }
            }
        }
        let own = *volumes.entry(*mi).or_insert_with(|| solid.volume());
        volume = volume.zip(own).map(|(all, v)| all + v * scale_of([world[0], world[1], world[2]], [world[4], world[5], world[6]], [world[8], world[9], world[10]]));
    }

    Ok(Some(ModelFacts {
        triangles,
        vertices: (vertices as usize <= WELD_LIMIT).then_some(vertices),
        objects: objects.max(1),
        textured,
        unit: Some("m"),
        z_up: false,
        bbox: bb.is_valid().then_some(bb),
        volume,
    }))
}
