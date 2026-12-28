use glam::Vec3;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::mesh_gen::DiceMesh;
use crate::model::DiceConfig;

const TEX_SIZE: u32 = 64;
const MM_TO_M: f32 = 0.001;

const GLTF_TARGET_ARRAY_BUFFER: u32 = 34962;
const GLTF_TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;
const GLTF_COMPONENT_UNSIGNED_INT: u32 = 5125;
const GLTF_COMPONENT_FLOAT: u32 = 5126;

#[derive(Clone, Copy)]
struct MaterialSpec {
    name: &'static str,
    base_color_srgb: [f32; 3],
    roughness: f32,
    roughness_var: f32,
    metallic: f32,
    phase: f32,
}

#[derive(Default)]
struct PrimitiveBucket {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    remap: HashMap<u32, u32>,
    min_pos: [f32; 3],
    max_pos: [f32; 3],
    has_bounds: bool,
}

impl PrimitiveBucket {
    fn push_vertex(
        &mut self,
        orig_idx: u32,
        mesh: &DiceMesh,
        inv_extent: f32,
    ) -> u32 {
        if let Some(&local_idx) = self.remap.get(&orig_idx) {
            return local_idx;
        }
        let v = &mesh.vertices[orig_idx as usize];
        let pos_mm = Vec3::from_array(v.position);
        let pos_m = [pos_mm.x * MM_TO_M, pos_mm.y * MM_TO_M, pos_mm.z * MM_TO_M];

        let raw_n = Vec3::from_array(v.normal).normalize_or_zero();
        let n = if raw_n.length_squared() < 1e-8 {
            Vec3::Y
        } else {
            raw_n
        };

        let uv = compute_uv(pos_mm, n, v.face_index, mesh, inv_extent);

        if !self.has_bounds {
            self.min_pos = pos_m;
            self.max_pos = pos_m;
            self.has_bounds = true;
        } else {
            for axis in 0..3 {
                self.min_pos[axis] = self.min_pos[axis].min(pos_m[axis]);
                self.max_pos[axis] = self.max_pos[axis].max(pos_m[axis]);
            }
        }

        let local_idx = self.positions.len() as u32;
        self.positions.push(pos_m);
        self.normals.push([n.x, n.y, n.z]);
        self.uvs.push(uv);
        self.remap.insert(orig_idx, local_idx);
        local_idx
    }
}

/// Serialize a `DiceMesh` into a binary glTF 2.0 (`.glb`) asset with embedded
/// seamless 64x64 PBR PNG textures (`baseColorTexture` + `metallicRoughnessTexture`).
///
/// Positions are converted from millimeters to glTF standard meters (`* 0.001`).
pub fn to_glb(mesh: &DiceMesh, config: &DiceConfig, part_name: &str) -> Vec<u8> {
    let specs = [
        MaterialSpec {
            name: "DieBody",
            base_color_srgb: config.body_color,
            roughness: 0.22,
            roughness_var: 0.02,
            metallic: 0.0,
            phase: 0.0,
        },
        MaterialSpec {
            name: "DieInk",
            base_color_srgb: config.ink_color,
            roughness: 0.55,
            roughness_var: 0.03,
            metallic: 0.0,
            phase: 1.7,
        },
        MaterialSpec {
            name: "FinSupports",
            base_color_srgb: [0.76, 0.80, 0.86],
            roughness: 0.72,
            roughness_var: 0.03,
            metallic: 0.0,
            phase: 3.1,
        },
    ];

    let extent = compute_mesh_extent_mm(mesh);
    let inv_extent = 1.0 / extent;

    let mut buckets = [
        PrimitiveBucket::default(),
        PrimitiveBucket::default(),
        PrimitiveBucket::default(),
    ];

    for tri in mesh.indices.chunks_exact(3) {
        let i0 = tri[0];
        let i1 = tri[1];
        let i2 = tri[2];
        let ink = mesh.vertices[i0 as usize].is_ink;
        let bucket_idx = if ink < 0.5 {
            0
        } else if ink <= 1.5 {
            1
        } else {
            2
        };

        let bucket = &mut buckets[bucket_idx];
        let l0 = bucket.push_vertex(i0, mesh, inv_extent);
        let l1 = bucket.push_vertex(i1, mesh, inv_extent);
        let l2 = bucket.push_vertex(i2, mesh, inv_extent);
        bucket.indices.push(l0);
        bucket.indices.push(l1);
        bucket.indices.push(l2);
    }

    let mut bin_buf: Vec<u8> = Vec::new();
    let mut buffer_views: Vec<Value> = Vec::new();
    let mut accessors: Vec<Value> = Vec::new();
    let mut images: Vec<Value> = Vec::new();
    let mut textures: Vec<Value> = Vec::new();
    let mut materials: Vec<Value> = Vec::new();
    let mut primitives: Vec<Value> = Vec::new();

    let mut has_any_material = false;

    for (spec, bucket) in specs.iter().zip(buckets.iter()) {
        if bucket.indices.is_empty() || bucket.positions.is_empty() {
            continue;
        }
        has_any_material = true;

        // Vertex POSITION
        let pos_bytes = f32_slice_to_le_bytes_3(&bucket.positions);
        let pos_bv = push_buffer_view(
            &mut bin_buf,
            &mut buffer_views,
            &pos_bytes,
            Some(GLTF_TARGET_ARRAY_BUFFER),
        );
        let pos_acc = accessors.len();
        accessors.push(json!({
            "bufferView": pos_bv,
            "componentType": GLTF_COMPONENT_FLOAT,
            "count": bucket.positions.len(),
            "type": "VEC3",
            "min": bucket.min_pos,
            "max": bucket.max_pos,
        }));

        // Vertex NORMAL
        let norm_bytes = f32_slice_to_le_bytes_3(&bucket.normals);
        let norm_bv = push_buffer_view(
            &mut bin_buf,
            &mut buffer_views,
            &norm_bytes,
            Some(GLTF_TARGET_ARRAY_BUFFER),
        );
        let norm_acc = accessors.len();
        accessors.push(json!({
            "bufferView": norm_bv,
            "componentType": GLTF_COMPONENT_FLOAT,
            "count": bucket.normals.len(),
            "type": "VEC3",
        }));

        // Vertex TEXCOORD_0
        let uv_bytes = f32_slice_to_le_bytes_2(&bucket.uvs);
        let uv_bv = push_buffer_view(
            &mut bin_buf,
            &mut buffer_views,
            &uv_bytes,
            Some(GLTF_TARGET_ARRAY_BUFFER),
        );
        let uv_acc = accessors.len();
        accessors.push(json!({
            "bufferView": uv_bv,
            "componentType": GLTF_COMPONENT_FLOAT,
            "count": bucket.uvs.len(),
            "type": "VEC2",
        }));

        // Triangle indices (UNSIGNED_INT)
        let idx_bytes = u32_slice_to_le_bytes(&bucket.indices);
        let idx_bv = push_buffer_view(
            &mut bin_buf,
            &mut buffer_views,
            &idx_bytes,
            Some(GLTF_TARGET_ELEMENT_ARRAY_BUFFER),
        );
        let idx_acc = accessors.len();
        accessors.push(json!({
            "bufferView": idx_bv,
            "componentType": GLTF_COMPONENT_UNSIGNED_INT,
            "count": bucket.indices.len(),
            "type": "SCALAR",
        }));

        // Embedded seamless baseColor PNG texture (sRGB)
        let base_png = generate_base_color_png(spec.base_color_srgb, spec.phase);
        let base_bv = push_buffer_view(&mut bin_buf, &mut buffer_views, &base_png, None);
        let base_img_idx = images.len();
        images.push(json!({
            "bufferView": base_bv,
            "mimeType": "image/png",
            "name": format!("{}_BaseColor", spec.name),
        }));
        let base_tex_idx = textures.len();
        textures.push(json!({
            "sampler": 0,
            "source": base_img_idx,
        }));

        // Embedded seamless metallicRoughness PNG texture (linear: R=0, G=roughness, B=metallic)
        let mr_png = generate_metallic_roughness_png(
            spec.roughness,
            spec.roughness_var,
            spec.metallic,
            spec.phase,
        );
        let mr_bv = push_buffer_view(&mut bin_buf, &mut buffer_views, &mr_png, None);
        let mr_img_idx = images.len();
        images.push(json!({
            "bufferView": mr_bv,
            "mimeType": "image/png",
            "name": format!("{}_MetallicRoughness", spec.name),
        }));
        let mr_tex_idx = textures.len();
        textures.push(json!({
            "sampler": 0,
            "source": mr_img_idx,
        }));

        let mat_idx = materials.len();
        materials.push(json!({
            "name": spec.name,
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": base_tex_idx },
                "metallicRoughnessTexture": { "index": mr_tex_idx },
                "metallicFactor": 1.0,
                "roughnessFactor": 1.0,
            },
        }));

        primitives.push(json!({
            "attributes": {
                "POSITION": pos_acc,
                "NORMAL": norm_acc,
                "TEXCOORD_0": uv_acc,
            },
            "indices": idx_acc,
            "material": mat_idx,
        }));
    }

    pad_to_4(&mut bin_buf, 0x00);

    let mut gltf = serde_json::Map::new();
    gltf.insert(
        "asset".to_string(),
        json!({
            "version": "2.0",
            "generator": "DiceCraft v1.1",
        }),
    );
    gltf.insert("scene".to_string(), json!(0));
    gltf.insert(
        "scenes".to_string(),
        json!([{
            "name": part_name,
            "nodes": [0],
        }]),
    );
    gltf.insert(
        "nodes".to_string(),
        json!([{
            "name": part_name,
            "mesh": 0,
        }]),
    );
    gltf.insert(
        "meshes".to_string(),
        json!([{
            "name": part_name,
            "primitives": primitives,
        }]),
    );

    if has_any_material {
        gltf.insert("materials".to_string(), Value::Array(materials));
        gltf.insert("textures".to_string(), Value::Array(textures));
        gltf.insert(
            "samplers".to_string(),
            json!([{
                "magFilter": 9729,
                "minFilter": 9987,
                "wrapS": 10497,
                "wrapT": 10497,
            }]),
        );
        gltf.insert("images".to_string(), Value::Array(images));
        gltf.insert("accessors".to_string(), Value::Array(accessors));
        gltf.insert("bufferViews".to_string(), Value::Array(buffer_views));
        gltf.insert(
            "buffers".to_string(),
            json!([{
                "byteLength": bin_buf.len(),
            }]),
        );
    }

    let mut json_bytes = serde_json::to_vec(&Value::Object(gltf))
        .expect("Failed to serialize glTF 2.0 JSON");
    pad_to_4(&mut json_bytes, b' ');

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin_buf.len();
    let mut glb = Vec::with_capacity(total_len);

    // 12-byte GLB header
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());

    // JSON chunk
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes()); // "JSON"
    glb.extend_from_slice(&json_bytes);

    // BIN chunk
    glb.extend_from_slice(&(bin_buf.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes()); // "BIN\0"
    glb.extend_from_slice(&bin_buf);

    glb
}

fn compute_mesh_extent_mm(mesh: &DiceMesh) -> f32 {
    if mesh.vertices.is_empty() {
        return 1.0;
    }
    let mut min_v = Vec3::from_array(mesh.vertices[0].position);
    let mut max_v = min_v;
    for v in &mesh.vertices[1..] {
        let p = Vec3::from_array(v.position);
        min_v = min_v.min(p);
        max_v = max_v.max(p);
    }
    (max_v - min_v).max_element().max(1.0)
}

fn compute_uv(
    pos_mm: Vec3,
    normal: Vec3,
    face_index: f32,
    mesh: &DiceMesh,
    inv_extent: f32,
) -> [f32; 2] {
    if face_index >= 0.0 {
        let idx = face_index as usize;
        if let Some(face) = mesh.faces.get(idx) {
            let d = pos_mm - face.center;
            let scale = (face.inradius * 2.0).max(1.0);
            return [
                d.dot(face.tangent_u) / scale + 0.5,
                0.5 - d.dot(face.tangent_v) / scale,
            ];
        }
    }

    let ax = normal.x.abs();
    let ay = normal.y.abs();
    let az = normal.z.abs();
    if ay >= ax && ay >= az {
        [pos_mm.x * inv_extent + 0.5, pos_mm.z * inv_extent + 0.5]
    } else if ax >= az {
        [pos_mm.z * inv_extent + 0.5, 0.5 - pos_mm.y * inv_extent]
    } else {
        [pos_mm.x * inv_extent + 0.5, 0.5 - pos_mm.y * inv_extent]
    }
}

fn pad_to_4(buf: &mut Vec<u8>, pad_byte: u8) {
    let rem = buf.len() % 4;
    if rem != 0 {
        buf.resize(buf.len() + (4 - rem), pad_byte);
    }
}

fn push_buffer_view(
    bin_buf: &mut Vec<u8>,
    buffer_views: &mut Vec<Value>,
    data: &[u8],
    target: Option<u32>,
) -> usize {
    pad_to_4(bin_buf, 0x00);
    let offset = bin_buf.len();
    bin_buf.extend_from_slice(data);

    let mut view = serde_json::Map::new();
    view.insert("buffer".to_string(), json!(0));
    view.insert("byteOffset".to_string(), json!(offset));
    view.insert("byteLength".to_string(), json!(data.len()));
    if let Some(t) = target {
        view.insert("target".to_string(), json!(t));
    }

    let idx = buffer_views.len();
    buffer_views.push(Value::Object(view));
    idx
}

fn f32_slice_to_le_bytes_3(data: &[[f32; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 12);
    for v in data {
        for &c in v {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out
}

fn f32_slice_to_le_bytes_2(data: &[[f32; 2]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 8);
    for v in data {
        for &c in v {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out
}

fn u32_slice_to_le_bytes(data: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4);
    for &i in data {
        out.extend_from_slice(&i.to_le_bytes());
    }
    out
}

/// Seamless tileable micro-variation in `[-1.0, 1.0]`, strictly periodic modulo `TEX_SIZE`.
fn seamless_micro_noise(x: u32, y: u32, phase: f32) -> f32 {
    let u = (x as f32 / TEX_SIZE as f32) * TAU;
    let v = (y as f32 / TEX_SIZE as f32) * TAU;
    let n1 = (u * 2.0 + phase).sin() * (v * 3.0 - phase * 0.7).cos();
    let n2 = (u * 5.0 - v * 4.0 + phase * 1.3).sin();
    let n3 = (u * 7.0 + v * 6.0 - phase * 0.5).cos();
    (n1 * 0.5 + n2 * 0.3 + n3 * 0.2).clamp(-1.0, 1.0)
}

fn to_u8_clamped(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn generate_base_color_png(base_srgb: [f32; 3], phase: f32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((TEX_SIZE * TEX_SIZE * 3) as usize);
    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let delta = seamless_micro_noise(x, y, phase) * 0.012;
            rgb.push(to_u8_clamped(base_srgb[0] + delta));
            rgb.push(to_u8_clamped(base_srgb[1] + delta));
            rgb.push(to_u8_clamped(base_srgb[2] + delta));
        }
    }
    encode_rgb_png(TEX_SIZE, TEX_SIZE, &rgb)
}

fn generate_metallic_roughness_png(
    roughness: f32,
    roughness_var: f32,
    metallic: f32,
    phase: f32,
) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((TEX_SIZE * TEX_SIZE * 3) as usize);
    let m_u8 = to_u8_clamped(metallic);
    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let r_val = roughness + seamless_micro_noise(x, y, phase + 2.3) * roughness_var;
            // glTF 2.0 metallicRoughnessTexture packing: R unused (0), G = roughness, B = metallic
            rgb.push(0);
            rgb.push(to_u8_clamped(r_val));
            rgb.push(m_u8);
        }
    }
    encode_rgb_png(TEX_SIZE, TEX_SIZE, &rgb)
}

/// Pure-Rust minimal spec-compliant 8-bit RGB PNG encoder using RFC 1951 stored DEFLATE blocks.
fn encode_rgb_png(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let stride = (width as usize) * 3;
    debug_assert_eq!(rgb.len(), stride * (height as usize));

    let mut raw = Vec::with_capacity((stride + 1) * (height as usize));
    for y in 0..(height as usize) {
        raw.push(0x00); // Filter type 0 (None)
        let start = y * stride;
        raw.extend_from_slice(&rgb[start..start + stride]);
    }

    let zlib = zlib_store(&raw);

    let mut png = Vec::with_capacity(8 + 25 + zlib.len() + 12 + 12);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(2); // color type: RGB
    ihdr.push(0); // compression: deflate
    ihdr.push(0); // filter: adaptive (none)
    ihdr.push(0); // interlace: none
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn zlib_store(data: &[u8]) -> Vec<u8> {
    const MAX_BLOCK: usize = 65_535;
    let mut out = Vec::with_capacity(data.len() + 16);
    out.push(0x78); // CMF: DEFLATE, 32K window
    out.push(0x01); // FLG: no dict, fastest compression, (0x7801 % 31 == 0)

    if data.is_empty() {
        out.push(0x01); // BFINAL=1, BTYPE=00
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(!0u16).to_le_bytes());
    } else {
        let mut offset = 0;
        while offset < data.len() {
            let end = (offset + MAX_BLOCK).min(data.len());
            let chunk = &data[offset..end];
            let is_final = end == data.len();
            let len = chunk.len() as u16;
            out.push(if is_final { 0x01 } else { 0x00 });
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
            offset = end;
        }
    }

    let adler = adler32(data);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut crc = 0xFFFF_FFFFu32;
    crc = crc32_update(crc, chunk_type);
    crc = crc32_update(crc, data);
    out.extend_from_slice(&(!crc).to_be_bytes());
}

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}
