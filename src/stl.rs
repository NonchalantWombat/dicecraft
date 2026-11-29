use glam::Vec3;
use std::fmt::Write as _;

use crate::mesh_gen::DiceMesh;

/// Serialize a `DiceMesh` to a standard Binary STL byte buffer (millimeter units).
pub fn to_binary_stl(mesh: &DiceMesh) -> Vec<u8> {
    let tri_count = mesh.indices.len() / 3;
    let mut buf = Vec::with_capacity(84 + tri_count * 50);

    // 80-byte header
    let mut header = [0u8; 80];
    let tag = b"DiceCraft Binary STL (units: mm)";
    header[..tag.len()].copy_from_slice(tag);
    buf.extend_from_slice(&header);

    // Triangle count (u32 LE)
    buf.extend_from_slice(&(tri_count as u32).to_le_bytes());

    for tri in mesh.indices.chunks_exact(3) {
        let p0 = Vec3::from_array(mesh.vertices[tri[0] as usize].position);
        let p1 = Vec3::from_array(mesh.vertices[tri[1] as usize].position);
        let p2 = Vec3::from_array(mesh.vertices[tri[2] as usize].position);
        let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();

        for v in [n, p0, p1, p2] {
            buf.extend_from_slice(&v.x.to_le_bytes());
            buf.extend_from_slice(&v.y.to_le_bytes());
            buf.extend_from_slice(&v.z.to_le_bytes());
        }
        // Attribute byte count (0)
        buf.extend_from_slice(&0u16.to_le_bytes());
    }

    buf
}

/// Serialize a `DiceMesh` to an ASCII STL string (millimeter units).
pub fn to_ascii_stl(mesh: &DiceMesh, solid_name: &str) -> String {
    let mut out = String::with_capacity(mesh.indices.len() * 64);
    let _ = writeln!(out, "solid {solid_name}");

    for tri in mesh.indices.chunks_exact(3) {
        let p0 = Vec3::from_array(mesh.vertices[tri[0] as usize].position);
        let p1 = Vec3::from_array(mesh.vertices[tri[1] as usize].position);
        let p2 = Vec3::from_array(mesh.vertices[tri[2] as usize].position);
        let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();

        let _ = writeln!(out, "  facet normal {:.6} {:.6} {:.6}", n.x, n.y, n.z);
        let _ = writeln!(out, "    outer loop");
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", p0.x, p0.y, p0.z);
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", p1.x, p1.y, p1.z);
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", p2.x, p2.y, p2.z);
        let _ = writeln!(out, "    endloop");
        let _ = writeln!(out, "  endfacet");
    }

    let _ = writeln!(out, "endsolid {solid_name}");
    out
}
