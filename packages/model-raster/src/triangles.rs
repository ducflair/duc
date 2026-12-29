//! Placing mesh triangles in front of a camera.

use crate::camera::Camera;
use crate::canvas::Corner;
use crate::math::{lerp, norm, rotate, transform, V3};
use crate::scene::Mesh;

#[derive(Clone, Copy)]
pub struct Vertex {
    pub screen: Corner,
    pub world: V3,
    pub normal: V3,
    pub uv: [f32; 2],
}

/// Fills `vertices` with the mesh, moved by the row-major 3x4 matrix `m`.
pub fn place_vertices(mesh: &Mesh, m: &[f32; 12], camera: &Camera, vertices: &mut Vec<Vertex>) {
    vertices.clear();
    vertices.extend(mesh.vertices.iter().zip(&mesh.normals).enumerate().map(|(index, (position, normal))| {
        let world = transform(m, *position);
        Vertex { screen: camera.project(world), world, normal: norm(rotate(m, *normal)), uv: mesh.uvs.get(index).copied().unwrap_or_default() }
    }));
}

/// Positive for triangles facing the camera, negative for those facing away.
pub fn winding([a, b, c]: [Corner; 3]) -> f32 {
    // Pixels count downwards, so triangles facing the camera wind the other way on screen.
    (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1])
}

/// Cuts a triangle at the near plane and far outside the picture, then hands on what is left.
pub fn clip_triangle(camera: &Camera, corners: [Vertex; 3], mut emit: impl FnMut([Vertex; 3])) {
    const LIMIT: f32 = 60_000.;
    if corners.iter().all(|v| v.screen[3] > 0. && v.screen[2] >= 0. && v.screen[0].abs() <= LIMIT && v.screen[1].abs() <= LIMIT) {
        return emit(corners);
    }
    let mut polygon: Vec<(Vertex, [f64; 5])> = corners.map(|v| (v, camera.guard_distances(v.world))).to_vec();
    for plane in 0..5 {
        let mut kept = Vec::with_capacity(polygon.len() + 1);
        for i in 0..polygon.len() {
            let ((a, from), (b, to)) = (&polygon[i], &polygon[(i + 1) % polygon.len()]);
            if from[plane] >= 0. {
                kept.push((*a, *from));
            }
            if (from[plane] >= 0.) != (to[plane] >= 0.) {
                let t = (from[plane] / (from[plane] - to[plane])) as f32;
                let world = lerp(a.world, b.world, t);
                let mut distances = camera.guard_distances(world);
                distances[plane] = 0.;
                let uv = [0, 1].map(|k| a.uv[k] + (b.uv[k] - a.uv[k]) * t);
                kept.push((Vertex { screen: camera.project(world), world, normal: lerp(a.normal, b.normal, t), uv }, distances));
            }
        }
        polygon = kept;
    }
    for i in 1..polygon.len().saturating_sub(1) {
        emit([polygon[0].0, polygon[i].0, polygon[i + 1].0]);
    }
}
