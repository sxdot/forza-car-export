//! A small binary glTF writer.
use anyhow::Result;
use serde_json::{json, Value};

pub struct Glb {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    pub materials: Vec<Value>,
    meshes: Vec<Value>,
    pub nodes: Vec<Value>,
}

impl Glb {
    pub fn new() -> Self {
        Glb { bin: vec![], views: vec![], accessors: vec![], images: vec![], textures: vec![], materials: vec![], meshes: vec![], nodes: vec![] }
    }

    fn view(&mut self, d: &[u8], target: Option<u32>) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let mut v = json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": d.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.bin.extend_from_slice(d);
        self.views.push(v);
        self.views.len() - 1
    }

    pub fn texture(&mut self, name: &str, png: &[u8]) -> usize {
        let v = self.view(png, None);
        self.images.push(json!({"name": name, "mimeType": "image/png", "bufferView": v}));
        self.textures.push(json!({"source": self.images.len() - 1, "sampler": 0}));
        self.textures.len() - 1
    }

    fn floats<const N: usize>(&mut self, d: &[[f32; N]], bounds: bool) -> usize {
        let raw: Vec<u8> = d.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let v = self.view(&raw, Some(34962));
        let mut a = json!({"bufferView": v, "componentType": 5126, "count": d.len(), "type": if N == 2 { "VEC2" } else { "VEC3" }});
        if bounds {
            let mut lo = [f32::MAX; N];
            let mut hi = [f32::MIN; N];
            for p in d {
                for i in 0..N {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            a["min"] = json!(lo.to_vec());
            a["max"] = json!(hi.to_vec());
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    pub fn primitive(&mut self, g: &Geometry, material: usize) -> Value {
        let p = self.floats(&g.pos, true);
        let n = self.floats(&g.normal, false);
        let t = self.floats(&g.uv, false);
        let raw: Vec<u8> = g.index.iter().flat_map(|i| i.to_le_bytes()).collect();
        let v = self.view(&raw, Some(34963));
        self.accessors.push(json!({"bufferView": v, "componentType": 5125, "count": g.index.len(), "type": "SCALAR"}));
        json!({"attributes": {"POSITION": p, "NORMAL": n, "TEXCOORD_0": t}, "indices": self.accessors.len() - 1, "material": material})
    }

    /// Adds a node with a mesh; returns the node's index.
    pub fn node(&mut self, name: &str, primitives: Vec<Value>) -> usize {
        self.meshes.push(json!({"name": name, "primitives": primitives}));
        self.nodes.push(json!({"name": name, "mesh": self.meshes.len() - 1}));
        self.nodes.len() - 1
    }

    pub fn finish(mut self, root: &str, extras: Value) -> Result<Vec<u8>> {
        let children: Vec<usize> = (0..self.nodes.len()).collect();
        self.nodes.push(json!({"name": root, "children": children}));
        let mut doc = json!({
            "asset": {"version": "2.0", "generator": concat!("Forza Car Export ", env!("CARGO_PKG_VERSION")), "extras": extras},
            "scene": 0,
            "scenes": [{"name": root, "nodes": [self.nodes.len() - 1]}],
            "nodes": self.nodes, "meshes": self.meshes, "materials": self.materials,
            "accessors": self.accessors, "bufferViews": self.views,
            "buffers": [{"byteLength": self.bin.len().next_multiple_of(4)}],
        });
        if !self.images.is_empty() {
            doc["images"] = json!(self.images);
            doc["textures"] = json!(self.textures);
            doc["samplers"] = json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]);
        }
        let mut text = serde_json::to_vec(&doc)?;
        text.resize(text.len().next_multiple_of(4), b' ');
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let mut out = Vec::with_capacity(28 + text.len() + self.bin.len());
        let total = 28 + text.len() + self.bin.len();
        out.extend_from_slice(b"glTF");
        for v in [2u32, total as u32, text.len() as u32] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&text);
        out.extend_from_slice(&(self.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&self.bin);
        Ok(out)
    }
}

#[derive(Default, Clone)]
pub struct Geometry {
    pub pos: Vec<[f32; 3]>,
    pub normal: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub index: Vec<u32>,
}

impl Geometry {
    /// The triangles of `index` with only the vertices they use.
    pub fn subset(&self, index: &[u32]) -> Geometry {
        let mut g = Geometry::default();
        let mut at = std::collections::HashMap::new();
        for &i in index {
            let n = *at.entry(i).or_insert_with(|| {
                g.pos.push(self.pos[i as usize]);
                g.normal.push(self.normal[i as usize]);
                g.uv.push(self.uv[i as usize]);
                g.pos.len() as u32 - 1
            });
            g.index.push(n);
        }
        g
    }
}
