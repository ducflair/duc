//! Reads the viewer's geometry JSON straight from bytes. Numeric arrays, plain or base64, decode
//! directly into typed vectors, so a large model is never held as a generic JSON tree.

use std::fmt;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

/// A node, a list of nodes, or nothing. Payloads use all three where a node is expected.
#[derive(Default)]
pub enum Tree {
    #[default]
    Empty,
    List(Vec<Tree>),
    Node(Box<Node>),
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Node {
    pub id: Option<Value>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub subtype: Option<String>,
    pub format: Option<String>,
    pub color: Option<Value>,
    pub alpha: Option<f32>,
    pub renderback: Option<bool>,
    pub state: Option<Value>,
    pub loc: Option<(Vec<f64>, Vec<f64>)>,
    pub width: Option<f32>,
    pub size: Option<f32>,
    pub texture: Option<Texture>,
    pub material: Option<Value>,
    /// Render materials by name.
    pub materials: Option<Value>,
    pub shape: Option<Shape>,
    pub parts: Option<Tree>,
    pub shapes: Option<Tree>,
    pub instances: Option<Vec<Shape>>,
    pub metadata: Option<Value>,
    pub explode: Option<Value>,
    pub ifc: Option<Value>,
}

/// A picture covering a flat face, centered on the part's origin.
#[derive(Deserialize)]
pub struct Texture {
    #[serde(default)]
    pub image: Option<Value>,
    pub width: f32,
    pub height: f32,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Shape {
    #[serde(rename = "ref")]
    pub reference: Option<usize>,
    pub vertices: Numbers<f32>,
    pub normals: Numbers<f32>,
    pub triangles: Numbers<u32>,
    pub edges: Numbers<f32>,
    pub obj_vertices: Numbers<f32>,
    pub uvs: Numbers<f32>,
}

impl<'de> Deserialize<'de> for Tree {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TreeVisitor;
        impl<'de> Visitor<'de> for TreeVisitor {
            type Value = Tree;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a model node or a list of model nodes")
            }
            fn visit_unit<E>(self) -> Result<Tree, E> {
                Ok(Tree::Empty)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Tree, A::Error> {
                let mut nodes = Vec::new();
                while let Some(node) = seq.next_element()? {
                    nodes.push(node);
                }
                Ok(Tree::List(nodes))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Tree, A::Error> {
                Node::deserialize(de::value::MapAccessDeserializer::new(map)).map(|node| Tree::Node(Box::new(node)))
            }
        }
        deserializer.deserialize_any(TreeVisitor)
    }
}

pub trait Element: Copy {
    fn from_number(value: f64) -> Self;
}

impl Element for f32 {
    fn from_number(value: f64) -> Self {
        value as f32
    }
}

impl Element for u32 {
    fn from_number(value: f64) -> Self {
        value as u32
    }
}

/// A flat numeric array, whatever nesting or encoding it arrived with.
pub struct Numbers<T>(pub Vec<T>);

impl<T> Default for Numbers<T> {
    fn default() -> Self {
        Numbers(Vec::new())
    }
}

impl<'de, T: Element> Deserialize<'de> for Numbers<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut out = Vec::new();
        Append(&mut out).deserialize(deserializer)?;
        Ok(Numbers(out))
    }
}

struct Append<'a, T>(&'a mut Vec<T>);

impl<'de, T: Element> DeserializeSeed<'de> for Append<'_, T> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de, T: Element> Visitor<'de> for Append<'_, T> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("numbers, nested number lists or an encoded buffer")
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<(), E> {
        self.0.push(T::from_number(value));
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<(), E> {
        self.visit_f64(value as f64)
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<(), E> {
        self.visit_f64(value as f64)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(Append(self.0))?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let (mut bytes, mut dtype) = (None, None::<String>);
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "buffer" => bytes = Some(map.next_value::<Base64>()?.0),
                "dtype" => dtype = Some(map.next_value()?),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let (Some(bytes), Some(dtype)) = (bytes, dtype) else {
            return Err(de::Error::custom("an encoded buffer needs `buffer` and `dtype`"));
        };
        self.0.reserve(bytes.len() / 4);
        match dtype.as_str() {
            "float32" => extend(self.0, &bytes, |b| f64::from(f32::from_le_bytes(b))),
            "float64" => extend(self.0, &bytes, f64::from_le_bytes),
            "uint32" => extend(self.0, &bytes, |b| f64::from(u32::from_le_bytes(b))),
            "int32" => extend(self.0, &bytes, |b| f64::from(i32::from_le_bytes(b))),
            "uint64" => extend(self.0, &bytes, |b| u64::from_le_bytes(b) as f64),
            "int64" => extend(self.0, &bytes, |b| i64::from_le_bytes(b) as f64),
            "uint16" => extend(self.0, &bytes, |b| f64::from(u16::from_le_bytes(b))),
            other => return Err(de::Error::custom(format!("unknown buffer type {other}"))),
        }
        Ok(())
    }
}

fn extend<T: Element, const N: usize>(out: &mut Vec<T>, bytes: &[u8], read: impl Fn([u8; N]) -> f64) {
    out.extend(bytes.chunks_exact(N).map(|chunk| T::from_number(read(chunk.try_into().unwrap()))));
}

struct Base64(Vec<u8>);

impl<'de> Deserialize<'de> for Base64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Decode;
        impl Visitor<'_> for Decode {
            type Value = Base64;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("base64 text")
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Base64, E> {
                STANDARD.decode(text).map(Base64).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Decode)
    }
}
