//! The parts to draw, flattened from the viewer's nested payload.

use serde_json::Value;

use crate::images::{Edge, Picture};
use crate::math::{Bounds, Transform, V3};
use crate::motion::Motion;
use crate::normals;
use crate::payload::{Node, Shape, Tree};

/// What the viewer paints parts without a color.
const DEFAULT_COLOR: u32 = 0x2650fe;

pub struct Mesh {
    pub vertices: Vec<V3>,
    pub normals: Vec<V3>,
    pub triangles: Vec<[u32; 3]>,
    pub edges: Vec<[V3; 2]>,
    pub points: Vec<V3>,
    /// Texture coordinates for each vertex, or empty.
    pub uvs: Vec<[f32; 2]>,
    pub face_bounds: Bounds,
    pub edge_bounds: Bounds,
}

pub enum Appearance {
    Faces { solid: bool, show_back: bool, faces: bool, edges: bool, alpha: f32 },
    Edges { width: f32, segment_colors: Vec<u32> },
    Points { size: f32 },
}

pub struct Part {
    pub mesh: usize,
    pub transform: Transform,
    /// Where the model's own exploded view puts the part.
    pub exploded: Transform,
    pub color: u32,
    pub appearance: Appearance,
    pub cover: Option<Cover>,
    /// Name of the render material, which only shows in Studio mode.
    pub material: Option<String>,
}

/// A picture laid over a flat face, which is shown as it is, without light.
pub struct Cover {
    /// `None` when the picture cannot be read, which leaves the face white.
    pub picture: Option<Picture>,
    pub size: [f32; 2],
}

#[derive(Clone, Copy)]
struct Place {
    resting: Transform,
    exploded: Transform,
}

pub struct Scene {
    pub meshes: Vec<Mesh>,
    pub parts: Vec<Part>,
    pub is_ifc: bool,
    motion: Option<Motion>,
    /// Render materials by name.
    pub materials: Option<Value>,
}

impl Scene {
    /// `explode` is how far to explode the model, from 0 to 3, when that is wanted at all.
    pub fn parse(json: &[u8], explode: Option<f32>) -> Result<Scene, String> {
        let tree: Tree = serde_json::from_slice(json).map_err(|error| format!("Invalid model geometry: {error}"))?;
        let mut scene = Scene { meshes: Vec::new(), parts: Vec::new(), is_ifc: false, motion: None, materials: None };
        let tree = match tree {
            Tree::Node(mut root) => {
                scene.read_metadata(&root)?;
                if let Some(Tree::Node(inner)) = &mut root.shapes {
                    scene.materials = inner.materials.take();
                }
                scene.materials = scene.materials.take().or(root.materials.take());
                let inner = match &root.shapes {
                    Some(Tree::Node(inner)) => {
                        scene.read_metadata(inner)?;
                        Some(inner)
                    }
                    _ => None,
                };
                let metadata = root.metadata.as_ref().or_else(|| inner?.metadata.as_ref());
                let source = root.explode.as_ref().or_else(|| metadata?.get("explode")).or_else(|| inner?.explode.as_ref());
                scene.motion = explode.and_then(|amount| Motion::read(source?, &root, scene.is_ifc, amount));
                for instance in root.instances.take().unwrap_or_default() {
                    scene.add_mesh(instance)?;
                }
                match root.shapes.take() {
                    Some(shapes) => shapes,
                    None => Tree::Node(root),
                }
            }
            other => other,
        };
        scene.walk(tree, &Place { resting: Transform::IDENTITY, exploded: Transform::IDENTITY })?;
        Ok(scene)
    }

    /// Whether the model says itself how it explodes.
    pub fn has_own_explode(&self) -> bool {
        self.motion.is_some()
    }

    fn read_metadata(&mut self, node: &Node) -> Result<(), String> {
        let metadata = |key: &str| node.metadata.as_ref().and_then(|value| value.get(key));
        if node.format.as_deref() == Some("GDS") {
            return Err("GDS layouts are not supported".into());
        }
        self.is_ifc |= metadata("source").and_then(Value::as_str) == Some("ifcopenshell")
            || node.id.as_ref().and_then(Value::as_str) == Some("ifc-model");
        Ok(())
    }

    fn walk(&mut self, tree: Tree, parent: &Place) -> Result<(), String> {
        let node = match tree {
            Tree::Empty => return Ok(()),
            Tree::List(nodes) => return nodes.into_iter().try_for_each(|node| self.walk(node, parent)),
            Tree::Node(node) => node,
        };
        let (position, rotation) = match &node.loc {
            Some((position, rotation)) => {
                let (Ok(position), Ok(rotation)) = (position.as_slice().try_into(), rotation.as_slice().try_into()) else {
                    return Err("A part has an invalid location".into());
                };
                (position, rotation)
            }
            None => ([0.; 3], [0., 0., 0., 1.]),
        };
        let resting = parent.resting.then(&Transform::from_location(position, rotation));
        let place = match &self.motion {
            Some(motion) => Place { resting, exploded: parent.exploded.then(&motion.place(node.id.as_ref().and_then(Value::as_str), position, rotation)) },
            None => Place { resting, exploded: resting },
        };
        let mut node = *node;
        if let Some(parts) = node.parts.take() {
            return self.walk(parts, &place);
        }
        let Some(shape) = node.shape.take() else { return Ok(()) };
        let cover = node.texture.take().map(|texture| {
            let data = texture.image.as_ref().and_then(|image| image.get("data")).and_then(Value::as_str);
            Cover {
                picture: data.and_then(|data| Picture::from_base64(data, true, Edge::Stretch).ok()),
                size: [texture.width, texture.height],
            }
        });
        let shown = |index: usize| {
            node.state.as_ref().and_then(|state| state.get(index)).is_none_or(|value| value.as_f64() == Some(1.0))
        };
        let (color, segment_colors) = match &node.color {
            Some(Value::Array(colors)) => (
                colors.first().map_or(Ok(DEFAULT_COLOR), parse_color)?,
                colors.iter().map(parse_color).collect::<Result<Vec<_>, _>>()?,
            ),
            Some(color) => (parse_color(color)?, Vec::new()),
            None if cover.is_some() => (0xffffff, Vec::new()),
            None => (DEFAULT_COLOR, Vec::new()),
        };
        let appearance = match node.kind.as_deref() {
            Some("polygon") => return Err("Polygon layouts are not supported".into()),
            Some("edges") if !shown(1) => return Ok(()),
            Some("edges") => Appearance::Edges { width: node.width.unwrap_or(1.0), segment_colors },
            Some("vertices") if !shown(1) => return Ok(()),
            Some("vertices") => Appearance::Points { size: node.size.unwrap_or(1.0) },
            _ => Appearance::Faces {
                solid: node.subtype.as_deref() == Some("solid"),
                show_back: node.renderback.unwrap_or(false),
                faces: shown(0) || cover.is_some(),
                edges: shown(1),
                alpha: node.alpha.unwrap_or(1.0).clamp(0.0, 1.0),
            },
        };
        let mesh = match shape.reference {
            Some(index) if index < self.meshes.len() => index,
            Some(index) => return Err(format!("Part geometry {index} is missing")),
            None => self.add_mesh(shape)?,
        };
        self.parts.push(Part { mesh, transform: place.resting, exploded: place.exploded, color, appearance, cover, material: node.material.as_ref().and_then(Value::as_str).map(Into::into) });
        Ok(())
    }

    fn add_mesh(&mut self, shape: Shape) -> Result<usize, String> {
        let mut vertices = triples(shape.vertices.0);
        let mut normals = triples(shape.normals.0);
        let mut triangles: Vec<[u32; 3]> = shape.triangles.0.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
        if triangles.iter().flatten().any(|index| *index as usize >= vertices.len()) {
            return Err("A triangle points at a missing vertex".into());
        }
        if !triangles.is_empty() && (normals.len() != vertices.len() || normals.iter().all(|normal| *normal == [0.0; 3])) {
            normals::rebuild(&mut vertices, &mut normals, &mut triangles);
        }
        let edges: Vec<[V3; 2]> = triples(shape.edges.0).chunks_exact(2).map(|e| [e[0], e[1]]).collect();
        let points = triples(shape.obj_vertices.0);
        let mut uvs: Vec<[f32; 2]> = shape.uvs.0.chunks_exact(2).map(|uv| [uv[0], uv[1]]).collect();
        if uvs.len() != vertices.len() {
            uvs.clear();
        }
        self.meshes.push(Mesh {
            face_bounds: Bounds::of(vertices.iter()),
            edge_bounds: Bounds::of(edges.iter().flatten()),
            vertices,
            normals,
            triangles,
            edges,
            points,
            uvs,
        });
        Ok(self.meshes.len() - 1)
    }

    pub fn part_bounds(&self, part: &Part) -> Bounds {
        let mesh = &self.meshes[part.mesh];
        let local = match part.appearance {
            Appearance::Points { .. } => Bounds::of(mesh.points.iter()),
            _ => return mesh.face_bounds.transformed(&part.transform.to_f32()).union(mesh.edge_bounds.transformed(&part.transform.to_f32())),
        };
        local.transformed(&part.transform.to_f32())
    }

    pub fn bounds(&self) -> Bounds {
        self.parts.iter().fold(Bounds::EMPTY, |bounds, part| bounds.union(self.part_bounds(part)))
    }
}

fn triples(flat: Vec<f32>) -> Vec<V3> {
    flat.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect()
}

pub fn parse_color(value: &Value) -> Result<u32, String> {
    let parsed = match value {
        Value::Null => Some(DEFAULT_COLOR),
        Value::Number(number) => number.as_u64().map(|color| color as u32 & 0xffffff),
        Value::String(text) => text.strip_prefix('#').and_then(|hex| match hex.len() {
            3 => u32::from_str_radix(hex, 16).ok().map(|c| (c >> 8 & 15) * 0x110000 + (c >> 4 & 15) * 0x1100 + (c & 15) * 0x11),
            6 => u32::from_str_radix(hex, 16).ok(),
            _ => None,
        }),
        _ => None,
    };
    parsed.ok_or_else(|| format!("Color {value} is not supported"))
}
