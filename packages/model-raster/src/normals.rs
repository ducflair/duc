//! Normals for meshes that arrive without any, such as IFC geometry whose shared corners cancelled out.

use std::collections::HashMap;

use crate::math::{add, cross, dot, norm, sub, V3};

/// Faces meeting at less than about 35 degrees shade as one smooth surface.
const SMOOTH_COSINE: f32 = 0.82;

/// Splits the mesh into separate triangle corners and gives each the area-weighted normal of the
/// faces that meet there smoothly, so flat walls keep crisp corners and pipes stay round.
pub fn rebuild(vertices: &mut Vec<V3>, normals: &mut Vec<V3>, triangles: &mut [[u32; 3]]) {
    let faces: Vec<V3> = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| vertices[i as usize]);
            cross(sub(b, a), sub(c, a))
        })
        .collect();
    let mut around: HashMap<[u32; 3], Vec<u32>> = HashMap::with_capacity(vertices.len());
    for (face, t) in triangles.iter().enumerate() {
        for i in t {
            around.entry(vertices[*i as usize].map(|v| (v + 0.0).to_bits())).or_default().push(face as u32);
        }
    }
    let mut corners = Vec::with_capacity(triangles.len() * 3);
    let mut corner_normals = Vec::with_capacity(triangles.len() * 3);
    for (face, t) in triangles.iter_mut().enumerate() {
        let own = norm(faces[face]);
        for i in t.iter_mut() {
            let position = vertices[*i as usize];
            let sum = around[&position.map(|v| (v + 0.0).to_bits())]
                .iter()
                .map(|other| faces[*other as usize])
                .filter(|other| dot(norm(*other), own) >= SMOOTH_COSINE)
                .fold([0.0; 3], add);
            *i = corners.len() as u32;
            corners.push(position);
            corner_normals.push(if sum == [0.0; 3] { own } else { norm(sum) });
        }
    }
    *vertices = corners;
    *normals = corner_normals;
}
