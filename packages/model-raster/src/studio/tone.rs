//! From linear light to screen colors. The curves are three.js's tone mapping functions
//! (MIT License, Copyright 2010-2026 three.js authors).

use crate::math::V3;
use crate::shading::linear_to_srgb;

const STEPS: usize = 1 << 14;

enum Mapping {
    Neutral,
    Filmic,
    Linear,
}

pub struct Tone {
    mapping: Mapping,
    exposure: f32,
    /// sRGB bytes by linear brightness.
    encoded: Vec<u8>,
}

impl Tone {
    pub fn new(name: &str, exposure: f32) -> Tone {
        Tone {
            mapping: match name {
                "ACES" => Mapping::Filmic,
                "none" => Mapping::Linear,
                _ => Mapping::Neutral,
            },
            exposure: exposure.clamp(0., 2.),
            encoded: (0..=STEPS).map(|i| (linear_to_srgb([i as f32 / STEPS as f32; 3])[0] * 255. + 0.5) as u8).collect(),
        }
    }

    pub fn encode(&self, color: V3) -> [u8; 3] {
        let color = color.map(|channel| channel * self.exposure);
        let mapped = match self.mapping {
            Mapping::Neutral => neutral(color),
            Mapping::Filmic => filmic(color),
            Mapping::Linear => color,
        };
        mapped.map(|channel| self.encoded[(channel.clamp(0., 1.) * STEPS as f32 + 0.5) as usize])
    }
}

fn neutral(color: V3) -> V3 {
    const START: f32 = 0.8 - 0.04;
    const DESATURATION: f32 = 0.15;
    let least = color[0].min(color[1]).min(color[2]);
    let offset = if least < 0.08 { least - 6.25 * least * least } else { 0.04 };
    let color = color.map(|channel| channel - offset);
    let peak = color[0].max(color[1]).max(color[2]);
    if peak < START {
        return color;
    }
    let room = 1. - START;
    let new_peak = 1. - room * room / (peak + room - START);
    let grey = 1. - 1. / (DESATURATION * (peak - new_peak) + 1.);
    color.map(|channel| channel * new_peak / peak * (1. - grey) + new_peak * grey)
}

fn filmic(color: V3) -> V3 {
    let [r, g, b] = color.map(|channel| channel / 0.6);
    let fitted = [
        0.59719 * r + 0.35458 * g + 0.04823 * b,
        0.07600 * r + 0.90834 * g + 0.01566 * b,
        0.02840 * r + 0.13383 * g + 0.83777 * b,
    ]
    .map(|v| (v * (v + 0.0245786) - 0.000090537) / (v * (0.983729 * v + 0.4329510) + 0.238081));
    [
        1.60475 * fitted[0] - 0.53108 * fitted[1] - 0.07367 * fitted[2],
        -0.10208 * fitted[0] + 1.10813 * fitted[1] - 0.00605 * fitted[2],
        -0.00327 * fitted[0] - 0.07276 * fitted[1] + 1.07602 * fitted[2],
    ]
}
