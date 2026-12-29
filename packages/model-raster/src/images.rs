//! Pictures on surfaces: decoding, and filtered lookups like a GPU's.

use std::io::Cursor;

use base64::{engine::general_purpose::STANDARD, Engine};
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

use crate::shading::{linear_to_srgb, srgb_to_linear};

const MOST_TAPS: f32 = 16.;

#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    /// Carries on with the outermost pixels.
    Stretch,
    /// Starts over.
    Repeat,
}

struct Level {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

pub struct Picture {
    /// From full size down to one pixel.
    levels: Vec<Level>,
    /// Stored byte to value, for colors and for alpha.
    values: [Vec<f32>; 2],
    edge: Edge,
}

/// How far a surface moves across a picture, from 0 to 1, for one pixel right and one down.
#[derive(Clone, Copy, Default)]
pub struct Spread {
    pub right: [f32; 2],
    pub down: [f32; 2],
}

impl Picture {
    /// Reads base64, with or without a data URL in front. `is_color` marks sRGB pictures, which
    /// are looked up as linear light.
    pub fn from_base64(text: &str, is_color: bool, edge: Edge) -> Result<Picture, String> {
        let text = text.strip_prefix("data:").and_then(|data| data.split_once(',')).map_or(text, |(_, body)| body);
        let bytes = STANDARD.decode(text.trim()).map_err(|error| format!("Invalid image: {error}"))?;
        let (width, height, pixels) = decode(&bytes)?;
        let plain: Vec<f32> = (0..=255).map(|byte| byte as f32 / 255.).collect();
        let colors = if is_color { plain.iter().map(|value| srgb_to_linear([*value; 3])[0]).collect() } else { plain.clone() };
        let mut picture = Picture { levels: vec![Level { width, height, pixels }], values: [colors, plain], edge };
        while let Some(smaller) = picture.halved(is_color) {
            picture.levels.push(smaller);
        }
        Ok(picture)
    }

    fn halved(&self, is_color: bool) -> Option<Level> {
        let from = self.levels.last()?;
        if from.width == 1 && from.height == 1 {
            return None;
        }
        // Encoding by table keeps large pictures quick.
        const STEPS: usize = 4096;
        let encoded: Vec<u8> = (0..=STEPS)
            .map(|step| {
                let value = step as f32 / STEPS as f32;
                ((if is_color { linear_to_srgb([value; 3])[0] } else { value }) * 255. + 0.5) as u8
            })
            .collect();
        let (width, height) = ((from.width / 2).max(1), (from.height / 2).max(1));
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let around = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
                    from.pixels[(y * 2 + dy).min(from.height - 1) * from.width + (x * 2 + dx).min(from.width - 1)]
                });
                pixels.push(std::array::from_fn(|k| {
                    if k == 3 {
                        return ((around.iter().map(|pixel| u32::from(pixel[3])).sum::<u32>() + 2) / 4) as u8;
                    }
                    let mean = around.iter().map(|pixel| self.values[0][usize::from(pixel[k])]).sum::<f32>() / 4.;
                    encoded[(mean * STEPS as f32 + 0.5) as usize]
                }));
            }
        }
        Some(Level { width, height, pixels })
    }

    /// The picture at `[across, up]` from its lower left corner, averaged over a screen pixel.
    pub fn sample(&self, at: [f32; 2], spread: &Spread) -> [f32; 4] {
        let size = [self.levels[0].width as f32, self.levels[0].height as f32];
        let length = |step: [f32; 2]| ((step[0] * size[0]).powi(2) + (step[1] * size[1]).powi(2)).sqrt();
        let (right, down) = (length(spread.right), length(spread.down));
        let (long, short, along) = if right > down { (right, down, spread.right) } else { (down, right, spread.down) };
        // Surfaces seen at a slant cover a long strip of the picture, so walk along it.
        let taps = if long <= 1. { 1. } else { (long / short.max(1e-6)).ceil().clamp(1., MOST_TAPS) };
        let blur = (long / taps).max(1.).log2().min((self.levels.len() - 1) as f32);
        let mut total = [0.; 4];
        for tap in 0..taps as usize {
            let step = (tap as f32 + 0.5) / taps - 0.5;
            let color = self.blended([at[0] + along[0] * step, at[1] + along[1] * step], blur);
            (0..4).for_each(|k| total[k] += color[k] / taps);
        }
        total
    }

    fn blended(&self, at: [f32; 2], blur: f32) -> [f32; 4] {
        let (level, rest) = (blur as usize, blur.fract());
        let sharp = self.bilinear(&self.levels[level], at);
        if rest < 1e-3 {
            return sharp;
        }
        let soft = self.bilinear(&self.levels[level + 1], at);
        std::array::from_fn(|k| sharp[k] * (1. - rest) + soft[k] * rest)
    }

    fn bilinear(&self, level: &Level, [u, v]: [f32; 2]) -> [f32; 4] {
        let place = |at: f32, side: usize| {
            let at = if self.edge == Edge::Repeat { at - at.floor() } else { at.clamp(0., 1.) };
            let at = at * side as f32 - 0.5;
            let first = at.floor();
            let index = |i: f32| match self.edge {
                Edge::Repeat => (i as isize).rem_euclid(side as isize) as usize,
                Edge::Stretch => i.clamp(0., side as f32 - 1.) as usize,
            };
            (index(first), index(first + 1.), at - first)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (place(u, level.width), place(1. - v, level.height));
        let pixel = |x: usize, y: usize| level.pixels[y * level.width + x];
        let (a, b, c, d) = (pixel(x0, y0), pixel(x1, y0), pixel(x0, y1), pixel(x1, y1));
        std::array::from_fn(|k| {
            let values = &self.values[k / 3];
            let value = |pixel: [u8; 4]| values[usize::from(pixel[k])];
            (value(a) * (1. - fx) + value(b) * fx) * (1. - fy) + (value(c) * (1. - fx) + value(d) * fx) * fy
        })
    }
}

fn decode(bytes: &[u8]) -> Result<(usize, usize, Vec<[u8; 4]>), String> {
    let (width, height, data) = match bytes {
        [0x89, b'P', b'N', b'G', ..] => decode_png(bytes)?,
        [0xff, 0xd8, ..] => decode_jpeg(bytes)?,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => decode_webp(bytes)?,
        _ => return Err("Only PNG, JPEG and WebP images are supported".into()),
    };
    let channels = data.len() / (width * height).max(1);
    let pixels: Vec<[u8; 4]> = match channels {
        1 => data.iter().map(|v| [*v, *v, *v, 255]).collect(),
        2 => data.chunks_exact(2).map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        3 => data.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255]).collect(),
        4 => data.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect(),
        _ => Vec::new(),
    };
    if pixels.is_empty() || pixels.len() != width * height {
        return Err("The image is incomplete".into());
    }
    Ok((width, height, pixels))
}

type Decoded = Result<(usize, usize, Vec<u8>), String>;

fn decode_png(bytes: &[u8]) -> Decoded {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|error| format!("Invalid PNG: {error}"))?;
    let mut data = vec![0; reader.output_buffer_size().ok_or("The PNG is too large")?];
    let frame = reader.next_frame(&mut data).map_err(|error| format!("Invalid PNG: {error}"))?;
    data.truncate(frame.buffer_size());
    Ok((frame.width as usize, frame.height as usize, data))
}

fn decode_jpeg(bytes: &[u8]) -> Decoded {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let data = decoder.decode().map_err(|error| format!("Invalid JPEG: {error}"))?;
    let info = decoder.info().ok_or("Invalid JPEG")?;
    Ok((usize::from(info.width), usize::from(info.height), data))
}

fn decode_webp(bytes: &[u8]) -> Decoded {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(|error| format!("Invalid WebP: {error}"))?;
    let mut data = vec![0; decoder.output_buffer_size().ok_or("The WebP is too large")?];
    decoder.read_image(&mut data).map_err(|error| format!("Invalid WebP: {error}"))?;
    let (width, height) = decoder.dimensions();
    Ok((width as usize, height as usize, data))
}
