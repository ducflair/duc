//! Encoded raster XObjects reused across the documents one canvas session compiles.
//!
//! Embedding a raster decodes it, splits alpha into a soft mask and deflates both
//! streams, which dominates region compiles that contain model thumbnails. Object
//! ids are local to each PDF, so entries keep their own numbering and are
//! renumbered into every document that receives them.
use hipdf::images::{Image, ImageFormat, ImageManager};
use hipdf::lopdf::{Document, Object, ObjectId};
use miniz_oxide::deflate;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::hash::Hasher;
use std::rc::Rc;

pub type SharedImageCache = Rc<RefCell<EncodedImageCache>>;

/// WASM linear memory never shrinks, so retained encodings stay well below the
/// compiler worker's own footprint.
pub const SESSION_IMAGE_CACHE_BYTES: usize = 32 * 1024 * 1024;

/// hipdf deflates at level 9. Session PDFs are transient, and level 1 encodes
/// thumbnails about 20× faster for streams roughly 15% larger.
const SESSION_DEFLATE_LEVEL: u8 = 1;

const OBJECT_OVERHEAD_BYTES: usize = 128;

#[derive(Debug)]
pub enum ImageEmbedError {
    Decode(Box<dyn Error>),
    Embed(Box<dyn Error>),
}

impl fmt::Display for ImageEmbedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(error) | Self::Embed(error) => error.fmt(f),
        }
    }
}

struct Entry {
    objects: Vec<(ObjectId, Object)>,
    root: ObjectId,
    bytes: usize,
    used: u64,
}

pub struct EncodedImageCache {
    entries: HashMap<(usize, u64), Entry>,
    limit: usize,
    retained: usize,
    clock: u64,
}

impl EncodedImageCache {
    pub fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            limit,
            retained: 0,
            clock: 0,
        }
    }

    pub fn shared(limit: usize) -> SharedImageCache {
        Rc::new(RefCell::new(Self::new(limit)))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    fn embed(
        &mut self,
        document: &mut Document,
        bytes: &[u8],
        source: Option<String>,
    ) -> Result<ObjectId, ImageEmbedError> {
        let mut hasher = DefaultHasher::new();
        hasher.write(bytes);
        let key = (bytes.len(), hasher.finish());
        self.clock += 1;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = self.clock;
            return Ok(copy_objects(document, &entry.objects, entry.root));
        }

        let (mut scratch, root) = encode(bytes, source)?;
        let objects: Vec<_> = std::mem::take(&mut scratch.objects).into_iter().collect();
        let id = copy_objects(document, &objects, root);

        let size = objects
            .iter()
            .map(|(_, object)| object_bytes(object))
            .sum::<usize>();
        // A single oversized raster would otherwise flush every thumbnail.
        if size <= self.limit / 2 {
            self.retained += size;
            self.entries.insert(
                key,
                Entry {
                    objects,
                    root,
                    bytes: size,
                    used: self.clock,
                },
            );
            while self.retained > self.limit {
                let Some(oldest) = self
                    .entries
                    .iter()
                    .filter(|(candidate, _)| **candidate != key)
                    .min_by_key(|(_, entry)| entry.used)
                    .map(|(candidate, _)| *candidate)
                else {
                    break;
                };
                if let Some(entry) = self.entries.remove(&oldest) {
                    self.retained -= entry.bytes;
                }
            }
        }
        Ok(id)
    }
}

/// Embed encoded raster bytes, reusing an identical earlier encoding when a session cache is present.
pub fn embed_image_bytes(
    cache: Option<&SharedImageCache>,
    document: &mut Document,
    image_manager: &mut ImageManager,
    bytes: &[u8],
    source: Option<String>,
) -> Result<ObjectId, ImageEmbedError> {
    if let Some(cache) = cache {
        return cache.borrow_mut().embed(document, bytes, source);
    }
    let image = Image::from_bytes(bytes.to_vec(), source).map_err(ImageEmbedError::Decode)?;
    image_manager
        .embed_image(document, image)
        .map_err(ImageEmbedError::Embed)
}

/// hipdf builds the XObject dictionaries from empty pixel buffers, then the
/// pixels are deflated at the session level. Unexpected layouts use hipdf as-is.
fn encode(bytes: &[u8], source: Option<String>) -> Result<(Document, ObjectId), ImageEmbedError> {
    let mut image =
        Image::from_bytes(bytes.to_vec(), source.clone()).map_err(ImageEmbedError::Decode)?;
    if image.metadata.format != ImageFormat::JPEG {
        let pixels = std::mem::take(&mut image.data);
        let alpha = image.alpha_data.as_mut().map(std::mem::take);
        let mut scratch = Document::with_version("1.7");
        let root = ImageManager::new()
            .embed_image(&mut scratch, image)
            .map_err(ImageEmbedError::Embed)?;
        let mask = match scratch.get_object(root) {
            Ok(Object::Stream(stream)) => stream
                .dict
                .get(b"SMask")
                .and_then(Object::as_reference)
                .ok(),
            _ => None,
        };
        let deflated = deflate_stream(&mut scratch, root, &pixels).is_some()
            && match (&alpha, mask) {
                (Some(alpha), Some(mask)) => deflate_stream(&mut scratch, mask, alpha).is_some(),
                (None, None) => true,
                _ => false,
            };
        if deflated {
            return Ok((scratch, root));
        }
        image = Image::from_bytes(bytes.to_vec(), source).map_err(ImageEmbedError::Decode)?;
    }
    let mut scratch = Document::with_version("1.7");
    let root = ImageManager::new()
        .embed_image(&mut scratch, image)
        .map_err(ImageEmbedError::Embed)?;
    Ok((scratch, root))
}

fn deflate_stream(document: &mut Document, id: ObjectId, raw: &[u8]) -> Option<()> {
    let Some(Object::Stream(stream)) = document.objects.get_mut(&id) else {
        return None;
    };
    if stream.dict.get(b"Filter").and_then(Object::as_name).ok()? != b"FlateDecode" {
        return None;
    }
    stream.set_content(deflate::compress_to_vec_zlib(raw, SESSION_DEFLATE_LEVEL));
    Some(())
}

fn object_bytes(object: &Object) -> usize {
    OBJECT_OVERHEAD_BYTES
        + match object {
            Object::Stream(stream) => stream.content.len(),
            _ => 0,
        }
}

fn copy_objects(
    document: &mut Document,
    objects: &[(ObjectId, Object)],
    root: ObjectId,
) -> ObjectId {
    let mut ids = HashMap::with_capacity(objects.len());
    for (id, _) in objects {
        ids.insert(*id, document.new_object_id());
    }
    for (id, object) in objects {
        let mut object = object.clone();
        renumber(&mut object, &ids);
        document.set_object(ids[id], object);
    }
    ids[&root]
}

fn renumber(object: &mut Object, ids: &HashMap<ObjectId, ObjectId>) {
    match object {
        Object::Reference(id) => {
            if let Some(next) = ids.get(id) {
                *id = *next;
            }
        }
        Object::Array(items) => items.iter_mut().for_each(|item| renumber(item, ids)),
        Object::Dictionary(dict) => dict.iter_mut().for_each(|(_, value)| renumber(value, ids)),
        Object::Stream(stream) => stream
            .dict
            .iter_mut()
            .for_each(|(_, value)| renumber(value, ids)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One-row RGBA PNG with a stored (uncompressed) deflate block.
    fn rgba_png(pixels: &[[u8; 4]]) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in bytes {
                crc ^= byte as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        0xedb8_8320 ^ (crc >> 1)
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        let mut raw = vec![0u8];
        pixels.iter().for_each(|pixel| raw.extend_from_slice(pixel));
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in &raw {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        let mut zlib = vec![0x78, 0x01, 0x01];
        zlib.extend_from_slice(&(raw.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
        let mut header = Vec::new();
        header.extend_from_slice(&(pixels.len() as u32).to_be_bytes());
        header.extend_from_slice(&1u32.to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        chunk(&mut out, b"IHDR", &header);
        chunk(&mut out, b"IDAT", &zlib);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// Decoded streams reachable from `root`. References and lengths are blanked
    /// since ids differ per document and session streams use a faster deflate level.
    fn image_graph(document: &Document, root: ObjectId) -> Vec<(Vec<(Vec<u8>, String)>, Vec<u8>)> {
        let mut out = Vec::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            let Object::Stream(stream) = document.get_object(id).unwrap() else {
                panic!("image objects are streams");
            };
            let mut dict = Vec::new();
            for (key, value) in stream.dict.iter() {
                if key == b"Length" {
                    continue;
                }
                if let Object::Reference(next) = value {
                    pending.push(*next);
                    dict.push((key.clone(), "ref".to_string()));
                } else {
                    dict.push((key.clone(), format!("{value:?}")));
                }
            }
            out.push((
                dict,
                miniz_oxide::inflate::decompress_to_vec_zlib(&stream.content).unwrap(),
            ));
        }
        out
    }

    fn embed(cache: Option<&SharedImageCache>, document: &mut Document, bytes: &[u8]) -> ObjectId {
        embed_image_bytes(cache, document, &mut ImageManager::new(), bytes, None).unwrap()
    }

    #[test]
    fn reused_encodings_match_a_fresh_embed_in_every_document() {
        let pixels: Vec<_> = (0..512u32)
            .map(|i| {
                [
                    (i * 7) as u8,
                    (i % 13) as u8,
                    (i / 3) as u8,
                    (i % 5 * 60) as u8,
                ]
            })
            .collect();
        let bytes = rgba_png(&pixels);
        let mut direct = Document::with_version("1.7");
        let direct_root = embed(None, &mut direct, &bytes);
        let expected = image_graph(&direct, direct_root);
        assert_eq!(expected.len(), 2, "image and soft mask");
        let Object::Stream(hipdf_image) = direct.get_object(direct_root).unwrap() else {
            panic!("image stream");
        };
        assert_ne!(
            hipdf_image.content,
            deflate::compress_to_vec_zlib(&expected[0].1, SESSION_DEFLATE_LEVEL),
            "the fixture distinguishes deflate levels"
        );

        let cache = EncodedImageCache::shared(SESSION_IMAGE_CACHE_BYTES);
        for preexisting in [1, 5] {
            let mut document = Document::with_version("1.7");
            for _ in 0..preexisting {
                document.add_object(Object::Null);
            }
            let root = embed(Some(&cache), &mut document, &bytes);
            assert!(root.0 > preexisting);
            assert_eq!(document.objects.len() as u32, preexisting + 2);
            assert_eq!(image_graph(&document, root), expected);
            let Object::Stream(image) = document.get_object(root).unwrap() else {
                panic!("image stream");
            };
            assert_eq!(
                image.content,
                deflate::compress_to_vec_zlib(&expected[0].1, SESSION_DEFLATE_LEVEL),
                "pixels use the session deflate level rather than hipdf's"
            );
        }
        assert_eq!(cache.borrow().len(), 1);
    }

    #[test]
    fn retained_encodings_stay_within_the_byte_limit() {
        let images: Vec<_> = (0..3u8)
            .map(|i| rgba_png(&[[i, 0, 0, 255], [0, i, 0, 64]]))
            .collect();
        let single = {
            let cache = EncodedImageCache::shared(usize::MAX);
            embed(Some(&cache), &mut Document::with_version("1.7"), &images[0]);
            let bytes = cache.borrow().retained_bytes();
            bytes
        };

        let limit = single * 2 + single / 2;
        let cache = EncodedImageCache::shared(limit);
        let mut document = Document::with_version("1.7");
        for bytes in &images {
            embed(Some(&cache), &mut document, bytes);
        }
        assert_eq!(cache.borrow().len(), 2);
        assert!(cache.borrow().retained_bytes() <= limit);

        let tight = EncodedImageCache::shared(single);
        embed(Some(&tight), &mut document, &images[0]);
        assert!(
            tight.borrow().is_empty(),
            "entries above half the limit are not retained"
        );
    }
}
