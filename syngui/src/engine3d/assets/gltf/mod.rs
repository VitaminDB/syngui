use crate::engine3d::geometry::{Mesh3D, Vertex3D};
use crate::engine3d::materials::{Material3D, OpticalMaterial};
use crate::engine3d::math::{DQuat, DVec3, Mat4, Vec2, Vec3};
use crate::engine3d::scene::Transform3D;
use hashbrown::HashMap;

#[derive(Clone, Debug)]
pub struct GltfNode {
    pub name: String,
    pub transform: Transform3D,
    pub mesh_index: Option<usize>,
    pub children: Vec<usize>,
    pub skin_index: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct GltfSkin {
    pub joints: Vec<usize>,
    pub inverse_bind_matrices: Vec<Mat4>,
}

#[derive(Clone, Debug)]
pub enum GltfChannelTarget {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Debug)]
pub struct GltfAnimChannel {
    pub node: usize,
    pub target: GltfChannelTarget,
    pub times: Vec<f32>,
    pub values: Vec<[f32; 4]>,
}

#[derive(Clone, Debug)]
pub struct GltfAnimation {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<GltfAnimChannel>,
}

#[derive(Clone, Debug)]
pub struct GltfAsset {
    pub meshes: Vec<(Mesh3D, usize)>,
    pub materials: Vec<Material3D>,
    pub nodes: Vec<GltfNode>,
    pub roots: Vec<usize>,
    pub skins: Vec<GltfSkin>,
    pub animations: Vec<GltfAnimation>,
}

#[derive(Clone, Debug)]
enum JsonVal {
    Null,
    Bool,
    Num(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(HashMap<String, JsonVal>),
}

impl JsonVal {
    fn as_obj(&self) -> Option<&HashMap<String, JsonVal>> {
        match self {
            JsonVal::Obj(m) => Some(m),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[JsonVal]> {
        match self {
            JsonVal::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            JsonVal::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn as_usize(&self) -> Option<usize> {
        self.as_f64().map(|n| n as usize)
    }
    fn get(&self, key: &str) -> Option<&JsonVal> {
        self.as_obj()?.get(key)
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }

    fn parse_val(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err("unexpected EOF in JSON".into());
        }
        match self.bytes[self.pos] {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => self.parse_str().map(JsonVal::Str),
            b't' => {
                self.pos += 4;
                Ok(JsonVal::Bool)
            }
            b'f' => {
                self.pos += 5;
                Ok(JsonVal::Bool)
            }
            b'n' => {
                self.pos += 4;
                Ok(JsonVal::Null)
            }
            _ => self.parse_num().map(JsonVal::Num),
        }
    }

    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut map = HashMap::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
            self.pos += 1;
            return Ok(JsonVal::Obj(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_str()?;
            self.skip_ws();
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                return Err("expected ':'".into());
            }
            self.pos += 1;
            let val = self.parse_val()?;
            map.insert(key, val);
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("unterminated object".into());
            }
            match self.bytes[self.pos] {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("expected ',' or '}'".into()),
            }
        }
        Ok(JsonVal::Obj(map))
    }

    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut arr = Vec::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
            self.pos += 1;
            return Ok(JsonVal::Arr(arr));
        }
        loop {
            arr.push(self.parse_val()?);
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("unterminated array".into());
            }
            match self.bytes[self.pos] {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("expected ',' or ']'".into()),
            }
        }
        Ok(JsonVal::Arr(arr))
    }

    fn parse_str(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("expected '\"'".into());
        }
        self.pos += 1;
        let mut s = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(s);
            }
            if b == b'\\' && self.pos < self.bytes.len() {
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => s.push('"'),
                    b'\\' => s.push('\\'),
                    b'/' => s.push('/'),
                    b'n' => s.push('\n'),
                    b'r' => s.push('\r'),
                    b't' => s.push('\t'),
                    b'u' if self.pos + 4 <= self.bytes.len() => {
                        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                            .unwrap_or("0020");
                        let code = u32::from_str_radix(hex, 16).unwrap_or(0x20);
                        if let Some(ch) = char::from_u32(code) {
                            s.push(ch);
                        }
                        self.pos += 4;
                    }
                    other => s.push(other as char),
                }
            } else {
                s.push(b as char);
            }
        }
        Err("unterminated string".into())
    }

    fn parse_num(&mut self) -> Result<f64, String> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'-' | b'+' | b'0'..=b'9' | b'.' | b'e' | b'E'
            )
        {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid number".to_string())?;
        s.parse::<f64>().map_err(|e| format!("bad number {s}: {e}"))
    }
}

pub fn load_glb(bytes: &[u8]) -> Result<GltfAsset, String> {
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err("invalid GLB header".into());
    }
    let mut off = 12usize;
    let mut json_slice: Option<&[u8]> = None;
    let mut bin_slice: Option<&[u8]> = None;
    while off + 8 <= bytes.len() {
        let len = u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
            as usize;
        let kind = u32::from_le_bytes([
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ]);
        off += 8;
        if off + len > bytes.len() {
            break;
        }
        if kind == 0x4E4F534A {
            json_slice = Some(&bytes[off..off + len]);
        } else if kind == 0x004E4942 {
            bin_slice = Some(&bytes[off..off + len]);
        }
        off += len;
    }
    let json_bytes = json_slice.ok_or_else(|| "GLB missing JSON chunk".to_string())?;
    let json_str = std::str::from_utf8(json_bytes).map_err(|_| "invalid UTF-8 in GLB".to_string())?;
    load_gltf_str(json_str, bin_slice.unwrap_or(&[]))
}

pub fn load_gltf_str(json_text: &str, bin: &[u8]) -> Result<GltfAsset, String> {
    let mut parser = JsonParser {
        bytes: json_text.as_bytes(),
        pos: 0,
    };
    let root = parser.parse_val()?;
    let buffer_views = root
        .get("bufferViews")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[]);
    let accessors = root.get("accessors").and_then(|v| v.as_arr()).unwrap_or(&[]);

    let read_accessor_bytes = |acc_idx: usize| -> Option<(&[u8], usize, usize, usize)> {
        let acc = accessors.get(acc_idx)?;
        let bv_idx = acc.get("bufferView")?.as_usize()?;
        let bv = buffer_views.get(bv_idx)?;
        let bv_off = bv.get("byteOffset").and_then(|v| v.as_usize()).unwrap_or(0);
        let acc_off = acc.get("byteOffset").and_then(|v| v.as_usize()).unwrap_or(0);
        let stride = bv.get("byteStride").and_then(|v| v.as_usize()).unwrap_or(0);
        let count = acc.get("count")?.as_usize()?;
        let comp_type = acc.get("componentType")?.as_usize()?;
        let start = bv_off + acc_off;
        (start <= bin.len()).then_some((&bin[start..], count, comp_type, stride))
    };

    let read_vec3 = |acc_idx: usize| -> Vec<Vec3> {
        let Some((slice, count, _, stride)) = read_accessor_bytes(acc_idx) else {
            return Vec::new();
        };
        let step = if stride >= 12 { stride } else { 12 };
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let o = i * step;
            if o + 12 > slice.len() {
                break;
            }
            let x = f32::from_le_bytes([slice[o], slice[o + 1], slice[o + 2], slice[o + 3]]);
            let y = f32::from_le_bytes([slice[o + 4], slice[o + 5], slice[o + 6], slice[o + 7]]);
            let z = f32::from_le_bytes([slice[o + 8], slice[o + 9], slice[o + 10], slice[o + 11]]);
            out.push(Vec3::new(x, y, z));
        }
        out
    };

    let read_vec2 = |acc_idx: usize| -> Vec<Vec2> {
        let Some((slice, count, _, stride)) = read_accessor_bytes(acc_idx) else {
            return Vec::new();
        };
        let step = if stride >= 8 { stride } else { 8 };
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let o = i * step;
            if o + 8 > slice.len() {
                break;
            }
            let u = f32::from_le_bytes([slice[o], slice[o + 1], slice[o + 2], slice[o + 3]]);
            let v = f32::from_le_bytes([slice[o + 4], slice[o + 5], slice[o + 6], slice[o + 7]]);
            out.push(Vec2::new(u, v));
        }
        out
    };

    let read_indices = |acc_idx: usize| -> Vec<u32> {
        let Some((slice, count, comp, _)) = read_accessor_bytes(acc_idx) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(count);
        match comp {
            5121 => {
                for &b in slice.iter().take(count) {
                    out.push(b as u32);
                }
            }
            5123 => {
                for i in 0..count {
                    let o = i * 2;
                    if o + 2 <= slice.len() {
                        out.push(u16::from_le_bytes([slice[o], slice[o + 1]]) as u32);
                    }
                }
            }
            5125 => {
                for i in 0..count {
                    let o = i * 4;
                    if o + 4 <= slice.len() {
                        out.push(u32::from_le_bytes([
                            slice[o],
                            slice[o + 1],
                            slice[o + 2],
                            slice[o + 3],
                        ]));
                    }
                }
            }
            _ => {}
        }
        out
    };

    let mut materials = Vec::new();
    if let Some(mats) = root.get("materials").and_then(|v| v.as_arr()) {
        for m in mats {
            let mut opt = OpticalMaterial::default();
            if let Some(pbr) = m.get("pbrMetallicRoughness") {
                if let Some(col) = pbr.get("baseColorFactor").and_then(|v| v.as_arr()) {
                    if col.len() >= 3 {
                        opt.base_color = Vec3::new(
                            col[0].as_f64().unwrap_or(1.0) as f32,
                            col[1].as_f64().unwrap_or(1.0) as f32,
                            col[2].as_f64().unwrap_or(1.0) as f32,
                        );
                    }
                }
                if let Some(met) = pbr.get("metallicFactor").and_then(|v| v.as_f64()) {
                    opt.metallic = met as f32;
                }
                if let Some(r) = pbr.get("roughnessFactor").and_then(|v| v.as_f64()) {
                    opt.roughness = r as f32;
                }
            }
            if let Some(em) = m.get("emissiveFactor").and_then(|v| v.as_arr()) {
                if em.len() >= 3 {
                    let c = Vec3::new(
                        em[0].as_f64().unwrap_or(0.0) as f32,
                        em[1].as_f64().unwrap_or(0.0) as f32,
                        em[2].as_f64().unwrap_or(0.0) as f32,
                    );
                    let s = c.max_element();
                    if s > 1e-4 {
                        opt.emission_color = c / s;
                        opt.emission_strength = s;
                    }
                }
            }
            if let Some(ext) = m.get("extensions") {
                if let Some(tr) = ext
                    .get("KHR_materials_transmission")
                    .and_then(|v| v.get("transmissionFactor"))
                    .and_then(|v| v.as_f64())
                {
                    opt.transmission = tr as f32;
                }
                if let Some(ior) = ext
                    .get("KHR_materials_ior")
                    .and_then(|v| v.get("ior"))
                    .and_then(|v| v.as_f64())
                {
                    opt.ior = ior as f32;
                }
                if let Some(cc) = ext.get("KHR_materials_clearcoat") {
                    if let Some(w) = cc.get("clearcoatFactor").and_then(|v| v.as_f64()) {
                        opt.clearcoat_weight = w as f32;
                    }
                    if let Some(r) = cc.get("clearcoatRoughnessFactor").and_then(|v| v.as_f64()) {
                        opt.clearcoat_roughness = r as f32;
                    }
                }
            }
            materials.push(Material3D {
                optical: opt,
                ..Default::default()
            });
        }
    }
    if materials.is_empty() {
        materials.push(Material3D::default());
    }

    let mut meshes = Vec::new();
    if let Some(mesh_list) = root.get("meshes").and_then(|v| v.as_arr()) {
        for m in mesh_list {
            let Some(prims) = m.get("primitives").and_then(|v| v.as_arr()) else {
                continue;
            };
            let Some(prim) = prims.first() else { continue };
            let Some(attrs) = prim.get("attributes") else { continue };
            let pos = attrs
                .get("POSITION")
                .and_then(|v| v.as_usize())
                .map(read_vec3)
                .unwrap_or_default();
            let norms = attrs
                .get("NORMAL")
                .and_then(|v| v.as_usize())
                .map(read_vec3)
                .unwrap_or_default();
            let uvs = attrs
                .get("TEXCOORD_0")
                .and_then(|v| v.as_usize())
                .map(read_vec2)
                .unwrap_or_default();
            let indices = prim
                .get("indices")
                .and_then(|v| v.as_usize())
                .map(read_indices)
                .unwrap_or_else(|| (0..pos.len() as u32).collect());
            let mut vertices = Vec::with_capacity(pos.len());
            for i in 0..pos.len() {
                let n = norms.get(i).copied().unwrap_or(Vec3::ZERO);
                let uv = uvs.get(i).copied().unwrap_or(Vec2::ZERO);
                vertices.push(Vertex3D::new(pos[i], n, uv));
            }
            let mut mesh = Mesh3D::from_raw(vertices, indices);
            if norms.is_empty() {
                mesh.recompute_normals();
                mesh.recompute_tangents();
            }
            let mat_idx = prim.get("material").and_then(|v| v.as_usize()).unwrap_or(0);
            meshes.push((mesh, mat_idx));
        }
    }

    let mut nodes = Vec::new();
    if let Some(node_list) = root.get("nodes").and_then(|v| v.as_arr()) {
        for n in node_list {
            let name = n
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut tr = Transform3D::IDENTITY;
            if let Some(t) = n.get("translation").and_then(|v| v.as_arr()) {
                if t.len() >= 3 {
                    tr.position = DVec3::new(
                        t[0].as_f64().unwrap_or(0.0),
                        t[1].as_f64().unwrap_or(0.0),
                        t[2].as_f64().unwrap_or(0.0),
                    );
                }
            }
            if let Some(r) = n.get("rotation").and_then(|v| v.as_arr()) {
                if r.len() >= 4 {
                    tr.rotation = DQuat::from_xyzw(
                        r[0].as_f64().unwrap_or(0.0),
                        r[1].as_f64().unwrap_or(0.0),
                        r[2].as_f64().unwrap_or(0.0),
                        r[3].as_f64().unwrap_or(1.0),
                    )
                    .normalize();
                }
            }
            if let Some(s) = n.get("scale").and_then(|v| v.as_arr()) {
                if s.len() >= 3 {
                    tr.scale = DVec3::new(
                        s[0].as_f64().unwrap_or(1.0),
                        s[1].as_f64().unwrap_or(1.0),
                        s[2].as_f64().unwrap_or(1.0),
                    );
                }
            }
            let children = n
                .get("children")
                .and_then(|v| v.as_arr())
                .map(|a| a.iter().filter_map(|x| x.as_usize()).collect())
                .unwrap_or_default();
            nodes.push(GltfNode {
                name,
                transform: tr,
                mesh_index: n.get("mesh").and_then(|v| v.as_usize()),
                children,
                skin_index: n.get("skin").and_then(|v| v.as_usize()),
            });
        }
    }

    let roots = root
        .get("scenes")
        .and_then(|v| v.as_arr())
        .and_then(|a| a.first())
        .and_then(|s| s.get("nodes"))
        .and_then(|v| v.as_arr())
        .map(|a| a.iter().filter_map(|x| x.as_usize()).collect())
        .unwrap_or_else(|| (0..nodes.len()).collect());

    let mut skins = Vec::new();
    if let Some(skin_list) = root.get("skins").and_then(|v| v.as_arr()) {
        for s in skin_list {
            let joints: Vec<usize> = s
                .get("joints")
                .and_then(|v| v.as_arr())
                .map(|a| a.iter().filter_map(|x| x.as_usize()).collect())
                .unwrap_or_default();
            let mut ibm = vec![Mat4::IDENTITY; joints.len()];
            if let Some(acc_idx) = s.get("inverseBindMatrices").and_then(|v| v.as_usize()) {
                if let Some((slice, count, _, _)) = read_accessor_bytes(acc_idx) {
                    for i in 0..count.min(ibm.len()) {
                        let o = i * 64;
                        if o + 64 <= slice.len() {
                            let mut cols = [[0.0f32; 4]; 4];
                            for c in 0..4 {
                                for r in 0..4 {
                                    let k = o + (c * 4 + r) * 4;
                                    cols[c][r] = f32::from_le_bytes([
                                        slice[k],
                                        slice[k + 1],
                                        slice[k + 2],
                                        slice[k + 3],
                                    ]);
                                }
                            }
                            ibm[i] = Mat4 { cols };
                        }
                    }
                }
            }
            skins.push(GltfSkin {
                joints,
                inverse_bind_matrices: ibm,
            });
        }
    }

    let mut animations = Vec::new();
    if let Some(anim_list) = root.get("animations").and_then(|v| v.as_arr()) {
        for a in anim_list {
            let name = a
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("anim")
                .to_string();
            let samplers = a.get("samplers").and_then(|v| v.as_arr()).unwrap_or(&[]);
            let mut channels = Vec::new();
            let mut duration = 0.0f32;
            if let Some(ch_list) = a.get("channels").and_then(|v| v.as_arr()) {
                for ch in ch_list {
                    let Some(s_idx) = ch.get("sampler").and_then(|v| v.as_usize()) else {
                        continue;
                    };
                    let Some(samp) = samplers.get(s_idx) else { continue };
                    let Some(tgt) = ch.get("target") else { continue };
                    let Some(node) = tgt.get("node").and_then(|v| v.as_usize()) else {
                        continue;
                    };
                    let target = match tgt.get("path").and_then(|v| v.as_str()) {
                        Some("translation") => GltfChannelTarget::Translation,
                        Some("rotation") => GltfChannelTarget::Rotation,
                        Some("scale") => GltfChannelTarget::Scale,
                        _ => continue,
                    };
                    let times = samp
                        .get("input")
                        .and_then(|v| v.as_usize())
                        .and_then(read_accessor_bytes)
                        .map(|(sl, cnt, _, _)| {
                            (0..cnt)
                                .filter_map(|i| {
                                    let o = i * 4;
                                    (o + 4 <= sl.len()).then(|| {
                                        f32::from_le_bytes([sl[o], sl[o + 1], sl[o + 2], sl[o + 3]])
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    if let Some(&last) = times.last() {
                        duration = duration.max(last);
                    }
                    let comps = matches!(target, GltfChannelTarget::Rotation).then_some(4).unwrap_or(3);
                    let values = samp
                        .get("output")
                        .and_then(|v| v.as_usize())
                        .and_then(read_accessor_bytes)
                        .map(|(sl, cnt, _, _)| {
                            let step = comps * 4;
                            (0..cnt)
                                .filter_map(|i| {
                                    let o = i * step;
                                    if o + step > sl.len() {
                                        return None;
                                    }
                                    let mut arr = [0.0f32; 4];
                                    for c in 0..comps {
                                        let k = o + c * 4;
                                        arr[c] = f32::from_le_bytes([
                                            sl[k],
                                            sl[k + 1],
                                            sl[k + 2],
                                            sl[k + 3],
                                        ]);
                                    }
                                    Some(arr)
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    channels.push(GltfAnimChannel {
                        node,
                        target,
                        times,
                        values,
                    });
                }
            }
            animations.push(GltfAnimation {
                name,
                duration,
                channels,
            });
        }
    }

    Ok(GltfAsset {
        meshes,
        materials,
        nodes,
        roots,
        skins,
        animations,
    })
}
