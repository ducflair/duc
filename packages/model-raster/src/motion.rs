//! The exploded view a model describes itself: tracks that move or turn named parts over time.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::math::Transform;
use crate::payload::{Node, Tree};

/// Explode strength at which tracks have run to their end.
const FULL: f32 = 3.;

type Quaternion = [f64; 4];

#[derive(Clone)]
struct Track {
    turns: bool,
    times: Vec<f64>,
    /// Offsets, with an unused last number, or rotations.
    values: Vec<[f64; 4]>,
}

pub struct Motion {
    tracks: HashMap<String, Vec<Track>>,
    time: f64,
}

impl Motion {
    /// `None` when `source` holds no usable track. `amount` goes from 0 to 3.
    pub fn read(source: &Value, root: &Node, is_ifc: bool, amount: f32) -> Option<Motion> {
        let listed = source.get("tracks").filter(|tracks| !tracks.is_null()).unwrap_or(source);
        let mut found: Vec<(String, Track)> = listed.as_array().into_iter().flatten().filter_map(track).collect();
        found.extend(directions(source.get("directions")));
        if found.is_empty() {
            return None;
        }
        let mut names = Names { ids: HashSet::new(), products: HashMap::new() };
        names.visit(root, is_ifc);
        let mut motion = Motion { tracks: HashMap::new(), time: 0. };
        for (path, track) in found {
            // One IFC product can be split into a part for each of its materials.
            let targets = names.products.get(&path).cloned().unwrap_or_else(|| vec![path]);
            for target in targets.into_iter().filter(|target| names.ids.contains(target)) {
                motion.time = motion.time.max(*track.times.last().unwrap());
                motion.tracks.entry(target).or_default().push(track.clone());
            }
        }
        motion.time *= f64::from(amount / FULL);
        Some(motion)
    }

    /// Where a part ends up, given its own location.
    pub fn place(&self, id: Option<&str>, mut position: [f64; 3], mut rotation: Quaternion) -> Transform {
        let tracks = id.and_then(|id| self.tracks.get(id));
        let blended = |turns: bool| {
            let mut poses = tracks.into_iter().flatten().filter(|track| track.turns == turns).map(|track| track.at(self.time));
            let first = poses.next()?;
            // Tracks for the same thing share it evenly.
            Some(poses.zip(2..).fold(first, |mean, (pose, count)| blend(turns, mean, pose, 1. / f64::from(count))))
        };
        if let Some(offset) = blended(false) {
            position = std::array::from_fn(|k| position[k] + offset[k]);
        }
        if let Some(turn) = blended(true) {
            rotation = multiply(rotation, turn);
        }
        Transform::from_location(position, rotation)
    }
}

impl Track {
    fn at(&self, time: f64) -> [f64; 4] {
        let next = self.times.partition_point(|key| *key <= time);
        if next == 0 || next == self.times.len() {
            return self.values[next.saturating_sub(1)];
        }
        let (from, to) = (self.times[next - 1], self.times[next]);
        blend(self.turns, self.values[next - 1], self.values[next], (time - from) / (to - from))
    }
}

struct Names {
    ids: HashSet<String>,
    products: HashMap<String, Vec<String>>,
}

impl Names {
    fn visit(&mut self, node: &Node, is_ifc: bool) {
        if let Some(id) = node.id.as_ref().and_then(Value::as_str) {
            self.ids.insert(id.into());
            if let Some(product) = node.ifc.as_ref().filter(|_| is_ifc) {
                let mut keys: Vec<String> = ["globalId", "expressID"].iter().filter_map(|key| text(product.get(key)?)).collect();
                keys.dedup();
                keys.into_iter().for_each(|key| self.products.entry(key).or_default().push(id.into()));
            }
        }
        for inner in [&node.shapes, &node.parts].into_iter().flatten() {
            self.visit_tree(inner, is_ifc);
        }
    }

    fn visit_tree(&mut self, tree: &Tree, is_ifc: bool) {
        match tree {
            Tree::Empty => {}
            Tree::List(nodes) => nodes.iter().for_each(|node| self.visit_tree(node, is_ifc)),
            Tree::Node(node) => self.visit(node, is_ifc),
        }
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn numbers<const N: usize>(value: &Value) -> Option<[f64; N]> {
    value.as_array()?.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()?.try_into().ok()
}

/// Reads `[path, action, times, values]` or the same as an object.
fn track(raw: &Value) -> Option<(String, Track)> {
    let field = |index: usize, name: &str| if raw.is_array() { raw.get(index) } else { raw.get(name) };
    let path = field(0, "path").filter(|path| !path.is_null()).or_else(|| raw.get("selector"))?.as_str()?;
    let times = field(2, "times")?.as_array()?.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()?;
    let values = field(3, "values")?.as_array()?;
    if times.len() < 2 || times.len() != values.len() || times[0] < 0. || times.windows(2).any(|pair| pair[1] <= pair[0]) {
        return None;
    }
    let action = field(1, "action")?.as_str()?;
    let axis = |name: &str| ["x", "y", "z"].iter().position(|axis| *axis == name);
    let value = |value: &Value| -> Option<[f64; 4]> {
        let mut pose = [0.; 4];
        match action.split_at_checked(1)? {
            ("q", "") => pose = numbers::<4>(value)?,
            // Tracks give a third of the distance reached at the end.
            ("t", "") => pose[..3].copy_from_slice(&numbers::<3>(value)?.map(|v| v * f64::from(FULL))),
            ("t", name) => pose[axis(name)?] = value.as_f64()? * f64::from(FULL),
            ("r", name) => {
                let (sin, cos) = (value.as_f64()?.to_radians() / 2.).sin_cos();
                (pose[axis(name)?], pose[3]) = (sin, cos);
            }
            _ => return None,
        }
        Some(pose)
    };
    let values = values.iter().map(value).collect::<Option<Vec<_>>>()?;
    Some((path.into(), Track { turns: !action.starts_with('t'), times, values }))
}

/// Reads straight moves, given as a direction for each path or as a list of entries.
fn directions(source: Option<&Value>) -> Vec<(String, Track)> {
    let straight = |path: &str, direction: &Value, distance: f64| {
        let [x, y, z] = numbers::<3>(direction)?.map(|v| v * distance * f64::from(FULL));
        Some((path.to_string(), Track { turns: false, times: vec![0., 1.], values: vec![[0.; 4], [x, y, z, 0.]] }))
    };
    match source {
        Some(Value::Object(paths)) => paths.iter().filter_map(|(path, direction)| straight(path, direction, 1.)).collect(),
        Some(Value::Array(entries)) => entries
            .iter()
            .filter_map(|entry| {
                let distance = entry.get("distance").filter(|distance| !distance.is_null()).map_or(Some(1.), Value::as_f64)?;
                straight(entry.get("path")?.as_str()?, entry.get("direction")?, distance)
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn multiply([ax, ay, az, aw]: Quaternion, [bx, by, bz, bw]: Quaternion) -> Quaternion {
    [
        ax * bw + aw * bx + ay * bz - az * by,
        ay * bw + aw * by + az * bx - ax * bz,
        az * bw + aw * bz + ax * by - ay * bx,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// Goes from one pose to another, along the shorter arc for rotations.
fn blend(turns: bool, from: [f64; 4], mut to: [f64; 4], t: f64) -> [f64; 4] {
    let (mut keep, mut take) = (1. - t, t);
    if turns {
        let mut cosine: f64 = (0..4).map(|k| from[k] * to[k]).sum();
        if cosine < 0. {
            to = to.map(|v| -v);
            cosine = -cosine;
        }
        if cosine < 0.9995 {
            let angle = cosine.acos();
            (keep, take) = ((keep * angle).sin() / angle.sin(), (take * angle).sin() / angle.sin());
        }
    }
    let pose: [f64; 4] = std::array::from_fn(|k| from[k] * keep + to[k] * take);
    let length = if turns { pose.iter().map(|v| v * v).sum::<f64>().sqrt() } else { 1. };
    pose.map(|v| v / length)
}
