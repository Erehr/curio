//! Facts of the models 3D programs exchange: FBX, Collada and 3DS. What the viewer shows of them is read by its own loaders.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use super::models::{apply_mat4, mul_mat4, scale_of, BBox, Mat4, ModelFacts, Solid, MAT4_ID};

/// Corners counted over all uses of a model's shapes; a small file can use one shape any number of times.
const MAX_CORNERS: usize = 200_000_000;
const MAX_DEPTH: usize = 64;
const MAX_XML: u64 = 256 << 20;

/// A shape's points and the corners of its faces, one face after another.
#[derive(Default)]
struct Shape {
    points: Vec<[f32; 3]>,
    corners: Vec<usize>,
    /// Where each face's corners end.
    ends: Vec<usize>,
}

impl Shape {
    fn face(&mut self, corners: impl IntoIterator<Item = usize>) {
        self.corners.extend(corners);
        self.ends.push(self.corners.len());
    }

    fn triangles(&self) -> u64 {
        let mut from = 0;
        self.ends.iter().map(|&end| (end - std::mem::replace(&mut from, end)).saturating_sub(2) as u64).sum()
    }

    fn volume(&self) -> Option<f64> {
        let mut solid = Solid::default();
        let mut from = 0;
        for &end in &self.ends {
            solid.add_face(&self.points, &self.corners[from..end]);
            from = end;
        }
        solid.volume()
    }
}

/// What the shapes placed in a scene come to.
struct Scene<'a, K> {
    shapes: &'a HashMap<K, Shape>,
    volumes: HashMap<&'a K, Option<f64>>,
    bbox: BBox,
    triangles: u64,
    vertices: u64,
    objects: u64,
    volume: Option<f64>,
    left: usize,
}

impl<'a, K: std::hash::Hash + Eq> Scene<'a, K> {
    fn new(shapes: &'a HashMap<K, Shape>) -> Self {
        Self { shapes, volumes: HashMap::new(), bbox: BBox::new(), triangles: 0, vertices: 0, objects: 0, volume: Some(0.0), left: MAX_CORNERS }
    }

    fn place(&mut self, key: &K, world: &Mat4) {
        let Some((key, shape)) = self.shapes.get_key_value(key) else { return };
        let Some(left) = self.left.checked_sub(shape.corners.len() + shape.points.len() + 1) else { return self.volume = None };
        self.left = left;
        self.objects += 1;
        self.triangles += shape.triangles();
        self.vertices += shape.points.len() as u64;
        for p in &shape.points {
            self.bbox.include(apply_mat4(world, p.map(f64::from)));
        }
        let own = *self.volumes.entry(key).or_insert_with(|| shape.volume());
        let scale = scale_of([world[0], world[1], world[2]], [world[4], world[5], world[6]], [world[8], world[9], world[10]]);
        self.volume = self.volume.zip(own).map(|(all, v)| all + v * scale);
    }

    /// `unit` names `scale` when it is a usual one; any other is worked into the numbers.
    fn facts(self, textured: bool, z_up: bool, unit_mm: Option<f64>) -> Option<ModelFacts> {
        if self.objects == 0 {
            return None;
        }
        let unit = unit_mm.and_then(unit_of);
        let odd = unit_mm.filter(|mm| unit.is_none() && mm.is_finite() && *mm > 0.0).unwrap_or(1.0);
        let bbox = self.bbox.is_valid().then(|| BBox { min: self.bbox.min.map(|v| v * odd), max: self.bbox.max.map(|v| v * odd) });
        Some(ModelFacts { triangles: self.triangles, vertices: Some(self.vertices), objects: self.objects, textured, unit, z_up, bbox, volume: self.volume.map(|v| v * odd.powi(3)) })
    }
}

fn unit_of(mm: f64) -> Option<&'static str> {
    [(0.001, "µm"), (1.0, "mm"), (10.0, "cm"), (1000.0, "m"), (25.4, "in"), (304.8, "ft")].into_iter().find(|(v, _)| (mm / v - 1.0).abs() < 1e-3).map(|(_, u)| u)
}

fn read_up_to(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    file.take(limit + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok((out.len() as u64 <= limit).then_some(out))
}

// ------------------------------------------------------------------ 3DS

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at + 2).map(|v| u16::from_le_bytes([v[0], v[1]]) as usize)
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize)
}

/// The chunks in `b`, as their kind and content.
fn chunks(mut b: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    std::iter::from_fn(move || {
        let (kind, len) = (u16_at(b, 0)?, u32_at(b, 2)?);
        let body = b.get(6..len.min(b.len()))?;
        b = &b[len.min(b.len())..];
        Some((kind, body))
    })
}

fn text_end(b: &[u8]) -> usize {
    b.iter().position(|c| *c == 0).map_or(b.len(), |n| n + 1)
}

const MAIN_3DS: usize = 0x4D4D;
const EDITOR_3DS: usize = 0x3D3D;
const MATERIAL_3DS: usize = 0xAFFF;
const PICTURE_3DS: usize = 0xA300;

fn editor_3ds(b: &[u8]) -> Vec<(usize, &[u8])> {
    chunks(b).filter(|(k, _)| *k == MAIN_3DS).flat_map(|(_, main)| chunks(main)).filter(|(k, _)| *k == EDITOR_3DS).flat_map(|(_, editor)| chunks(editor)).collect()
}

fn pictures_3ds(parts: &[(usize, &[u8])]) -> Vec<String> {
    let maps = parts.iter().filter(|(k, _)| *k == MATERIAL_3DS).flat_map(|(_, m)| chunks(m));
    maps.flat_map(|(_, map)| chunks(map).filter(|(k, _)| *k == PICTURE_3DS).map(|(_, name)| String::from_utf8_lossy(&name[..text_end(name)]).trim_end_matches('\0').to_string()).collect::<Vec<_>>()).filter(|n| !n.is_empty()).collect()
}

/// A 3DS file's points are where they stand in the scene already.
pub(super) fn read_3ds(path: &Path, limit: u64) -> Result<Option<ModelFacts>, String> {
    let Some(bytes) = read_up_to(path, limit)? else { return Ok(None) };
    let parts = editor_3ds(&bytes);
    let mut shapes: HashMap<usize, Shape> = HashMap::new();
    for (_, object) in parts.iter().filter(|(k, _)| *k == 0x4000) {
        for (_, mesh) in chunks(&object[text_end(object)..]).filter(|(k, _)| *k == 0x4100) {
            let mut s = Shape::default();
            for (kind, body) in chunks(mesh) {
                let n = u16_at(body, 0).unwrap_or(0);
                match kind {
                    0x4110 => s.points = body[2.min(body.len())..].chunks_exact(12).take(n).map(|p| [0, 4, 8].map(|i| f32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]))).collect(),
                    0x4120 => body[2.min(body.len())..].chunks_exact(8).take(n).for_each(|f| s.face([0, 2, 4].map(|i| u16::from_le_bytes([f[i], f[i + 1]]) as usize))),
                    _ => {}
                }
            }
            if !s.ends.is_empty() {
                shapes.insert(shapes.len(), s);
            }
        }
    }
    let mut scene = Scene::new(&shapes);
    for i in 0..shapes.len() {
        scene.place(&i, &MAT4_ID);
    }
    Ok(scene.facts(!pictures_3ds(&parts).is_empty(), true, None))
}

// ------------------------------------------------------------------ Collada

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

fn named<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn numbers(n: Node) -> Vec<f64> {
    n.text().unwrap_or_default().split_ascii_whitespace().map(|v| v.parse().unwrap_or(f64::NAN)).collect()
}

fn reference(n: Node, attr: &str) -> Option<String> {
    n.attribute(attr)?.strip_prefix('#').map(String::from)
}

fn dae_shape(mesh: Node) -> Option<Shape> {
    let mut s = Shape::default();
    let source = named(mesh, "vertices").next().and_then(|v| named(v, "input").find(|i| i.attribute("semantic") == Some("POSITION"))).and_then(|i| reference(i, "source"))?;
    let source = named(mesh, "source").find(|n| n.attribute("id") == Some(source.as_str()))?;
    let stride = source.descendants().find(|n| n.tag_name().name() == "accessor").and_then(|a| a.attribute("stride")).and_then(|v| v.parse().ok()).unwrap_or(3usize).max(3);
    s.points = numbers(named(source, "float_array").next()?).chunks_exact(stride).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    for part in mesh.children().filter(|n| matches!(n.tag_name().name(), "triangles" | "polylist" | "polygons" | "tristrips" | "trifans")) {
        let offset_of = |i: Node| i.attribute("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        let width = named(part, "input").map(offset_of).max().unwrap_or(0) + 1;
        let at = named(part, "input").find(|i| i.attribute("semantic") == Some("VERTEX")).map(offset_of)?;
        let corners = |p: Node| -> Vec<usize> { p.text().unwrap_or_default().split_ascii_whitespace().skip(at).step_by(width).map(|v| v.parse().unwrap_or(usize::MAX)).collect() };
        for p in named(part, "p") {
            let c = corners(p);
            match part.tag_name().name() {
                "triangles" => c.chunks_exact(3).for_each(|t| s.face(t.iter().copied())),
                "polylist" => {
                    let mut rest = c.as_slice();
                    for n in named(part, "vcount").next().map(numbers).unwrap_or_default() {
                        let Some((face, after)) = rest.split_at_checked(n as usize) else { break };
                        s.face(face.iter().copied());
                        rest = after;
                    }
                }
                "polygons" => s.face(c),
                // every other triangle of a strip goes round the other way
                "tristrips" => c.windows(3).enumerate().for_each(|(i, t)| s.face(if i % 2 == 0 { [t[0], t[1], t[2]] } else { [t[1], t[0], t[2]] })),
                _ => c.windows(2).skip(1).for_each(|t| s.face([c[0], t[0], t[1]])),
            }
        }
    }
    (!s.ends.is_empty()).then_some(s)
}

fn turn(axis: [f64; 3], degrees: f64) -> Mat4 {
    let len = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
    if len == 0.0 {
        return MAT4_ID;
    }
    let [x, y, z] = axis.map(|v| v / len);
    let (s, c) = degrees.to_radians().sin_cos();
    let t = 1.0 - c;
    [t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0.0, t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0.0, t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0.0, 0.0, 0.0, 0.0, 1.0]
}

fn shift(t: [f64; 3]) -> Mat4 {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
}

fn stretch(s: [f64; 3]) -> Mat4 {
    [s[0], 0.0, 0.0, 0.0, 0.0, s[1], 0.0, 0.0, 0.0, 0.0, s[2], 0.0, 0.0, 0.0, 0.0, 1.0]
}

fn dae_step(n: Node) -> Option<Mat4> {
    let v = numbers(n);
    Some(match (n.tag_name().name(), v.len()) {
        // written row by row
        ("matrix", 16) => std::array::from_fn(|i| v[(i % 4) * 4 + i / 4]),
        ("translate", 3) => shift([v[0], v[1], v[2]]),
        ("rotate", 4) => turn([v[0], v[1], v[2]], v[3]),
        ("scale", 3) => stretch([v[0], v[1], v[2]]),
        _ => return None,
    })
}

fn with_xml<T>(path: &Path, f: impl FnOnce(&roxmltree::Document) -> T) -> Result<Option<T>, String> {
    let Some(bytes) = read_up_to(path, MAX_XML)? else { return Ok(None) };
    let text = String::from_utf8_lossy(&bytes);
    let options = roxmltree::ParsingOptions { nodes_limit: 20_000_000, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}'), options).map_err(|e| e.to_string())?;
    Ok(Some(f(&doc)))
}

pub(super) fn read_dae(path: &Path) -> Result<Option<ModelFacts>, String> {
    with_xml(path, |doc| {
        let root = doc.root_element();
        let all = |library: &'static str, kind: &'static str| named(root, library).flat_map(move |l| named(l, kind)).filter_map(|n| Some((n.attribute("id")?.to_string(), n)));
        let shapes: HashMap<String, Shape> = all("library_geometries", "geometry").filter_map(|(id, g)| Some((id, dae_shape(named(g, "mesh").next()?)?))).collect();
        // a figure with bones is the shape it bends
        let skins: HashMap<String, String> = all("library_controllers", "controller").filter_map(|(id, c)| Some((id, reference(c.children().find(|n| matches!(n.tag_name().name(), "skin" | "morph"))?, "source")?))).collect();
        let nodes: HashMap<&str, Node> = root.descendants().filter(|n| n.tag_name().name() == "node").filter_map(|n| Some((n.attribute("id")?, n))).collect();

        struct Walk<'s, 'a, 'i> {
            scene: Scene<'s, String>,
            skins: HashMap<String, String>,
            nodes: HashMap<&'a str, Node<'a, 'i>>,
            steps: usize,
        }
        fn visit(w: &mut Walk, n: Node, parent: &Mat4, depth: usize) {
            w.steps += 1;
            if depth > MAX_DEPTH || w.steps > 1_000_000 {
                return;
            }
            let world = n.children().filter_map(dae_step).fold(*parent, |m, step| mul_mat4(&m, &step));
            for c in n.children().filter(Node::is_element) {
                match c.tag_name().name() {
                    "node" => visit(w, c, &world, depth + 1),
                    "instance_node" => {
                        if let Some(other) = reference(c, "url").and_then(|u| w.nodes.get(u.as_str()).copied()) {
                            visit(w, other, &world, depth + 1);
                        }
                    }
                    "instance_geometry" => {
                        if let Some(u) = reference(c, "url") {
                            w.scene.place(&u, &world);
                        }
                    }
                    "instance_controller" => {
                        let mut at = reference(c, "url");
                        for _ in 0..4 {
                            let Some(next) = at.as_ref().and_then(|u| w.skins.get(u)).cloned() else { break };
                            at = Some(next);
                        }
                        if let Some(u) = at {
                            w.scene.place(&u, &world);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut w = Walk { scene: Scene::new(&shapes), skins, nodes, steps: 0 };
        let shown = named(root, "scene").flat_map(|s| named(s, "instance_visual_scene")).find_map(|s| reference(s, "url"));
        let scenes: Vec<(String, Node)> = all("library_visual_scenes", "visual_scene").collect();
        if let Some((_, scene)) = scenes.iter().find(|(id, _)| Some(id) == shown.as_ref()).or(scenes.first()) {
            for n in named(*scene, "node") {
                visit(&mut w, n, &MAT4_ID, 0);
            }
        }
        let asset = named(root, "asset").next();
        let metre = asset.and_then(|a| named(a, "unit").next()).and_then(|u| u.attribute("meter")).and_then(|v| v.trim().parse::<f64>().ok());
        let z_up = asset.and_then(|a| named(a, "up_axis").next()).and_then(|u| u.text()).is_some_and(|t| t.trim() == "Z_UP");
        let textured = named(root, "library_effects").flat_map(|l| l.descendants()).any(|n| n.tag_name().name() == "texture");
        // without a unit it is a metre
        w.scene.facts(textured, z_up, Some(metre.unwrap_or(1.0) * 1000.0))
    })
    .map(Option::flatten)
}

// ------------------------------------------------------------------ FBX

const FBX_MAGIC: &[u8] = b"Kaydara FBX Binary  \0";
/// Before it numbers had other sizes and objects no ids; the viewer doesn't open those either.
const FBX_OLDEST: u32 = 7000;

/// One record of a binary FBX, whose properties and inner records are read when asked for.
#[derive(Clone, Copy)]
struct Fbx<'a> {
    name: &'a [u8],
    props: &'a [u8],
    /// The file up to the record's end, as records say where they end counted from its start.
    data: &'a [u8],
    /// Where its inner records begin.
    from: usize,
    wide: bool,
}

enum Prop<'a> {
    Int(i64),
    Num(f64),
    Text(&'a [u8]),
    Array(u8, usize, bool, &'a [u8]),
}

impl<'a> Fbx<'a> {
    fn children(self) -> impl Iterator<Item = Fbx<'a>> {
        let Fbx { data, wide, from: mut at, .. } = self;
        let n = if wide { 8 } else { 4 };
        std::iter::from_fn(move || {
            let field = |i: usize| data.get(at + i * n..at + (i + 1) * n).and_then(|b| usize::try_from(b.iter().rev().fold(0u64, |v, x| v << 8 | *x as u64)).ok());
            let (end, props_len) = (field(0)?, field(2)?);
            let name_at = at + 3 * n + 1;
            let props_at = name_at + *data.get(name_at - 1)? as usize;
            let from = props_at.checked_add(props_len)?;
            // one of zeros closes a list
            if end > data.len() || from > end {
                return None;
            }
            at = end;
            Some(Fbx { name: &data[name_at..props_at], props: &data[props_at..from], data: &data[..end], from, wide })
        })
    }

    fn child(self, name: &str) -> Option<Fbx<'a>> {
        self.children().find(|c| c.name == name.as_bytes())
    }

    fn values(self) -> Vec<Prop<'a>> {
        let mut b = self.props;
        let mut out = Vec::new();
        while let Some((&kind, rest)) = b.split_first() {
            let size = match kind {
                b'C' | b'B' => 1,
                b'Y' => 2,
                b'I' | b'F' => 4,
                b'D' | b'L' => 8,
                b'S' | b'R' => match u32_at(rest, 0) {
                    Some(n) => n + 4,
                    None => break,
                },
                _ => match u32_at(rest, 8) {
                    Some(n) => n + 12,
                    None => break,
                },
            };
            let Some((v, after)) = rest.split_at_checked(size) else { break };
            b = after;
            out.push(match kind {
                b'C' | b'B' => Prop::Int(v[0] as i64),
                b'Y' => Prop::Int(i16::from_le_bytes([v[0], v[1]]) as i64),
                b'I' => Prop::Int(i32::from_le_bytes(v.try_into().unwrap()) as i64),
                b'L' => Prop::Int(i64::from_le_bytes(v.try_into().unwrap())),
                b'F' => Prop::Num(f32::from_le_bytes(v.try_into().unwrap()) as f64),
                b'D' => Prop::Num(f64::from_le_bytes(v.try_into().unwrap())),
                b'S' | b'R' => Prop::Text(&v[4..]),
                _ => Prop::Array(kind, u32_at(v, 0).unwrap_or(0), u32_at(v, 4) == Some(1), &v[12..]),
            });
        }
        out
    }

    fn id(self) -> Option<i64> {
        self.values().first().and_then(Prop::int)
    }

    /// The bytes of its first property, a list of numbers of `kind`.
    fn array(self, kinds: &[u8]) -> Option<(u8, Vec<u8>)> {
        let Some(Prop::Array(kind, count, packed, bytes)) = self.values().into_iter().next() else { return None };
        let size = if matches!(kind, b'd' | b'l') { 8 } else { 4 };
        let len = count.checked_mul(size).filter(|n| kinds.contains(&kind) && *n <= super::models::FILE_LIMIT as usize)?;
        let out = if packed {
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(bytes).take(len as u64).read_to_end(&mut out).ok()?;
            out
        } else {
            bytes.get(..len)?.to_vec()
        };
        (out.len() == len).then_some((kind, out))
    }

    fn floats(self) -> Option<Vec<f32>> {
        let (kind, b) = self.array(b"df")?;
        Some(if kind == b'd' { b.chunks_exact(8).map(|v| f64::from_le_bytes(v.try_into().unwrap()) as f32).collect() } else { b.chunks_exact(4).map(|v| f32::from_le_bytes(v.try_into().unwrap())).collect() })
    }

    fn ints(self) -> Option<Vec<i32>> {
        Some(self.array(b"i")?.1.chunks_exact(4).map(|v| i32::from_le_bytes(v.try_into().unwrap())).collect())
    }

    /// The settings listed in a record, by name.
    fn settings(self) -> HashMap<&'a [u8], Vec<f64>> {
        let Some(list) = self.child("Properties70") else { return HashMap::new() };
        list.children()
            .filter(|p| p.name == b"P")
            .filter_map(|p| {
                let all = p.values();
                let Some(Prop::Text(name)) = all.first() else { return None };
                Some((*name, all.iter().skip(4).filter_map(Prop::num).collect()))
            })
            .collect()
    }
}

impl Prop<'_> {
    fn int(&self) -> Option<i64> {
        if let Prop::Int(v) = self { Some(*v) } else { None }
    }

    fn num(&self) -> Option<f64> {
        match self {
            Prop::Int(v) => Some(*v as f64),
            Prop::Num(v) => Some(*v),
            _ => None,
        }
    }

    fn is(&self, text: &str) -> bool {
        matches!(self, Prop::Text(t) if *t == text.as_bytes())
    }
}

/// An FBX written as text, turned into the records of a binary one.
struct FbxText<'a> {
    text: &'a [u8],
    at: usize,
}

impl FbxText<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    /// Goes past spaces and comments, and past line ends too with `lines`.
    fn skip(&mut self, lines: bool) {
        while let Some(c) = self.peek() {
            match c {
                b';' => while self.peek().is_some_and(|c| c != b'\n') { self.at += 1 },
                b'\n' if !lines => return,
                c if c.is_ascii_whitespace() => self.at += 1,
                _ => return,
            }
        }
    }

    fn word(&mut self) -> &str {
        let from = self.at;
        while self.peek().is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b',' | b':' | b'{' | b'}')) {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[from..self.at]).unwrap_or_default()
    }

    /// A list `*24 { a: 1,2,3 }`, of whole numbers for a shape's corners.
    fn list(&mut self, whole: bool, out: &mut Vec<u8>) -> Option<()> {
        let end = self.at + self.text[self.at..].iter().position(|c| *c == b'}')?;
        let from = self.at + self.text[self.at..end].iter().position(|c| *c == b':')? + 1;
        let values = self.text[from..end].split(|c| *c == b',').map(|v| std::str::from_utf8(v).unwrap_or_default().trim()).filter(|v| !v.is_empty());
        out.push(if whole { b'i' } else { b'd' });
        let head = out.len();
        out.extend([0; 12]);
        let mut count = 0u32;
        for v in values {
            if whole {
                out.extend(v.parse::<i32>().unwrap_or(0).to_le_bytes());
            } else {
                out.extend(v.parse::<f64>().unwrap_or(0.0).to_le_bytes());
            }
            count += 1;
        }
        out[head..head + 4].copy_from_slice(&count.to_le_bytes());
        let len = u32::try_from(out.len() - head - 12).ok()?;
        out[head + 8..head + 12].copy_from_slice(&len.to_le_bytes());
        self.at = end + 1;
        Some(())
    }

    fn records(&mut self, out: &mut Vec<u8>, depth: usize) -> Option<()> {
        loop {
            self.skip(true);
            if depth > MAX_DEPTH || self.peek().is_none_or(|c| c == b'}') {
                return (depth <= MAX_DEPTH).then_some(());
            }
            let start = out.len();
            out.extend([0; 24]);
            let name = self.word().to_string();
            out.push(u8::try_from(name.len()).ok().filter(|n| *n > 0)?);
            out.extend(name.as_bytes());
            let values = out.len();
            (self.peek() == Some(b':')).then(|| self.at += 1)?;
            let mut list = false;
            loop {
                self.skip(false);
                match self.peek() {
                    Some(b'"') => {
                        let from = self.at + 1;
                        let to = from + self.text[from..].iter().position(|c| *c == b'"')?;
                        out.push(b'S');
                        out.extend(u32::try_from(to - from).ok()?.to_le_bytes());
                        out.extend(&self.text[from..to]);
                        self.at = to + 1;
                    }
                    Some(b'*') => {
                        self.word();
                        list = true;
                    }
                    Some(b',') => {
                        self.at += 1;
                        self.skip(true);
                    }
                    None | Some(b'\n' | b'{' | b'}') => break,
                    Some(b':') => return None,
                    Some(_) => {
                        let w = self.word();
                        if let Ok(v) = w.parse::<i64>() {
                            out.push(b'L');
                            out.extend(v.to_le_bytes());
                        } else {
                            out.push(b'D');
                            out.extend(w.parse::<f64>().unwrap_or(0.0).to_le_bytes());
                        }
                    }
                }
            }
            let open = self.peek() == Some(b'{');
            if open && list {
                self.list(name == "PolygonVertexIndex", out)?;
            }
            let values = out.len() - values;
            if open && !list {
                self.at += 1;
                self.records(out, depth + 1)?;
                (self.peek() == Some(b'}')).then(|| self.at += 1)?;
                out.extend([0; 25]);
            }
            let end = out.len() as u64;
            out[start..start + 8].copy_from_slice(&end.to_le_bytes());
            out[start + 16..start + 24].copy_from_slice(&(values as u64).to_le_bytes());
        }
    }
}

/// The file's bytes as those of a binary FBX.
fn fbx_binary(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if bytes.starts_with(FBX_MAGIC) {
        return Some(bytes);
    }
    let head = &bytes[..bytes.len().min(4096)];
    let version = String::from_utf8_lossy(head).split_once("FBXVersion:").and_then(|(_, v)| v.split_whitespace().next()?.parse::<u32>().ok())?;
    let mut out = [FBX_MAGIC, &[0x1a, 0], &7500u32.to_le_bytes()].concat();
    FbxText { text: &bytes, at: 0 }.records(&mut out, 0).filter(|_| version >= FBX_OLDEST)?;
    Some(out)
}

fn fbx_root(bytes: &[u8]) -> Option<Fbx<'_>> {
    let version = bytes.starts_with(FBX_MAGIC).then(|| u32_at(bytes, 23)).flatten()? as u32;
    (version >= FBX_OLDEST).then_some(Fbx { name: b"", props: b"", data: bytes, from: 27, wide: version >= 7500 })
}

fn fbx_shape(g: Fbx) -> Option<Shape> {
    let mut s = Shape { points: g.child("Vertices")?.floats()?.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect(), ..Default::default() };
    let mut face = Vec::new();
    // a face's last corner is written as its opposite, less one
    for i in g.child("PolygonVertexIndex")?.ints()? {
        face.push(if i < 0 { !i } else { i } as usize);
        if i < 0 {
            s.face(face.drain(..));
        }
    }
    (!s.ends.is_empty()).then_some(s)
}

fn vec3(all: &HashMap<&[u8], Vec<f64>>, name: &str, otherwise: f64) -> [f64; 3] {
    all.get(name.as_bytes()).filter(|v| v.len() >= 3).map_or([otherwise; 3], |v| [v[0], v[1], v[2]])
}

/// Turns around the three axes, in one of FBX's six orders.
fn euler(r: [f64; 3], order: usize) -> Mat4 {
    let one = |axis: usize| turn(std::array::from_fn(|i| (i == axis) as u8 as f64), r[axis]);
    let [a, b, c] = [[2, 1, 0], [1, 2, 0], [0, 2, 1], [2, 0, 1], [1, 0, 2], [0, 1, 2]].get(order).copied().unwrap_or([2, 1, 0]);
    mul_mat4(&mul_mat4(&one(a), &one(b)), &one(c))
}

/// Undoes turns, whose matrix turned over is its opposite.
fn back(m: Mat4) -> Mat4 {
    std::array::from_fn(|i| m[(i % 4) * 4 + i / 4])
}

/// Where a part stands in the one it belongs to, and where its shape stands in it.
fn fbx_places(model: Fbx) -> (Mat4, Mat4) {
    let all = model.settings();
    let at = |name: &str| vec3(&all, name, 0.0);
    let order = all.get(b"RotationOrder".as_slice()).and_then(|v| v.first()).map_or(0, |v| *v as usize);
    let minus = |v: [f64; 3]| v.map(|x| -x);
    let steps = [
        shift(at("Lcl Translation")), shift(at("RotationOffset")), shift(at("RotationPivot")),
        euler(at("PreRotation"), 0), euler(at("Lcl Rotation"), order), back(euler(at("PostRotation"), 0)),
        shift(minus(at("RotationPivot"))), shift(at("ScalingOffset")), shift(at("ScalingPivot")),
        stretch(vec3(&all, "Lcl Scaling", 1.0)), shift(minus(at("ScalingPivot"))),
    ];
    let own = [shift(at("GeometricTranslation")), euler(at("GeometricRotation"), 0), stretch(vec3(&all, "GeometricScaling", 1.0))];
    let product = |list: &[Mat4]| list.iter().fold(MAT4_ID, |m, s| mul_mat4(&m, s));
    (product(&steps), product(&own))
}

pub(super) fn read_fbx(path: &Path, limit: u64) -> Result<Option<ModelFacts>, String> {
    let Some(bytes) = read_up_to(path, limit)?.and_then(fbx_binary) else { return Ok(None) };
    let Some(root) = fbx_root(&bytes) else { return Ok(None) };
    let Some(objects) = root.child("Objects") else { return Ok(None) };
    let mut shapes: HashMap<i64, Shape> = HashMap::new();
    let mut models: HashMap<i64, (Mat4, Mat4)> = HashMap::new();
    let mut textured = false;
    for o in objects.children() {
        match o.name {
            b"Geometry" => {
                if let Some((id, s)) = o.id().zip(fbx_shape(o)) {
                    shapes.insert(id, s);
                }
            }
            b"Model" => {
                if let Some(id) = o.id() {
                    models.insert(id, fbx_places(o));
                }
            }
            b"Texture" => textured = true,
            _ => {}
        }
    }
    let links: Vec<(i64, i64)> = root.child("Connections").into_iter().flat_map(|c| c.children()).filter_map(|c| {
        let p = c.values();
        (p.first()?.is("OO")).then(|| Some((p.get(1)?.int()?, p.get(2)?.int()?))).flatten()
    }).collect();
    let parents: HashMap<i64, i64> = links.iter().filter(|(c, p)| models.contains_key(c) && models.contains_key(p)).copied().collect();
    let mut worlds: HashMap<i64, Mat4> = HashMap::new();
    let mut scene = Scene::new(&shapes);
    for (shape, model) in links.iter().filter(|(c, p)| shapes.contains_key(c) && models.contains_key(p)) {
        let mut line = vec![*model];
        let mut seen = HashSet::from([*model]);
        while let Some(p) = parents.get(line.last().unwrap()).filter(|p| !worlds.contains_key(line.last().unwrap()) && seen.insert(**p)) {
            line.push(*p);
        }
        let mut world = MAT4_ID;
        for id in line.iter().rev() {
            world = *worlds.entry(*id).or_insert_with(|| mul_mat4(&world, &models[id].0));
        }
        scene.place(shape, &mul_mat4(&world, &models[model].1));
    }
    let settings = root.child("GlobalSettings").map(Fbx::settings).unwrap_or_default();
    let number = |name: &str| settings.get(name.as_bytes()).and_then(|v| v.first()).copied();
    // one is a centimetre
    Ok(scene.facts(textured, number("UpAxis") == Some(2.0), Some(number("UnitScaleFactor").unwrap_or(1.0) * 10.0)))
}

/// The names of the picture files a model refers to, leaving out those it holds itself.
pub(super) fn pictures(path: &Path, ext: &str, limit: u64) -> Vec<String> {
    match ext {
        "3ds" => read_up_to(path, limit).ok().flatten().map(|b| pictures_3ds(&editor_3ds(&b))).unwrap_or_default(),
        "dae" => with_xml(path, |doc| {
            let images = named(doc.root_element(), "library_images").flat_map(|l| l.descendants()).filter(|n| n.tag_name().name() == "init_from");
            images.filter_map(|n| n.descendants().find_map(|t| t.text().map(str::trim).filter(|t| !t.is_empty()))).map(|t| crate::core::plugins::pages::percent_decode(t).unwrap_or_else(|| t.to_string())).map(|t| t.trim_start_matches("file://").to_string()).collect()
        })
        .ok()
        .flatten()
        .unwrap_or_default(),
        "fbx" => {
            let Some(bytes) = read_up_to(path, limit).ok().flatten().and_then(fbx_binary) else { return vec![] };
            let objects = fbx_root(&bytes).and_then(|r| r.child("Objects"));
            let text = |v: Fbx, name: &str| v.child(name).and_then(|c| c.values().into_iter().find_map(|p| if let Prop::Text(t) = p { Some(String::from_utf8_lossy(t).into_owned()) } else { None })).filter(|t| !t.is_empty());
            let held = |v: &Fbx| v.child("Content").is_some_and(|c| c.values().iter().any(|p| matches!(p, Prop::Text(t) if !t.is_empty())));
            objects.into_iter().flat_map(|o| o.children()).filter(|o| o.name == b"Video" && !held(o)).filter_map(|v| text(v, "RelativeFilename").or_else(|| text(v, "Filename"))).collect()
        }
        _ => vec![],
    }
}
