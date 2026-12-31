//! Material textures shared by every mesh: one texture array for colour maps and one for
//! data maps (normals, metallic/roughness), both with full mip chains.
//!
//! The arrays keep the native size of the largest map in the scene (power of two, 64 to 2048),
//! so small pixel-art textures are not stretched through a blurry 1024 resample. Files are
//! decoded on worker threads, so large textures do not stall a frame.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use web_time::Instant;

/// Largest array edge. Bigger files are scaled down with Lanczos.
pub const MAX_TEXTURE_SIZE: u32 = if FIXED { 1024 } else { 2048 };
/// Smallest array edge, so a lone 8x8 icon still has a usable mip chain.
pub const MIN_TEXTURE_SIZE: u32 = if FIXED { 1024 } else { 64 };
/// A web page has no threads to scale every map again when a larger one comes, and little memory:
/// there all arrays have one edge from the start, and the original pictures are not kept.
const FIXED: bool = cfg!(target_arch = "wasm32");
/// Kept for tests and callers that used to assume a fixed 1024 array.
pub const TEXTURE_SIZE: u32 = MAX_TEXTURE_SIZE;
const INITIAL_LAYERS: u32 = 4;
const DECODE_THREADS: usize = 4;
/// How long to wait before trying an unreadable file again.
const RETRY_AFTER: Duration = Duration::from_secs(2);
/// Maps at or below this edge stay crisp with nearest-neighbour sampling.
const PIXEL_ART_EDGE: u32 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureKind {
    /// sRGB colour.
    Color,
    /// Normals, metallic/roughness: values used as they are.
    Data,
}

impl TextureKind {
    fn format(self) -> wgpu::TextureFormat {
        match self {
            Self::Color => wgpu::TextureFormat::Rgba8UnormSrgb,
            Self::Data => wgpu::TextureFormat::Rgba8Unorm,
        }
    }
}

/// A texture file ready for upload.
pub struct DecodedTexture {
    path: String,
    kind: TextureKind,
    content: Content,
}

enum Content {
    Unreadable,
    /// Original pixels, to be scaled to the edge of the array.
    Picture(image::RgbaImage),
    /// Scaled already.
    Layer(Layer),
}

/// A map as the array holds it.
struct Layer {
    mips: Vec<Vec<u8>>,
    fit: [f32; 2],
    pixel_art: bool,
}

impl Layer {
    fn new(image: image::RgbaImage, size: u32, kind: TextureKind) -> Self {
        let pixel_art = image.width().max(image.height()) <= PIXEL_ART_EDGE;
        let (mips, fit) = mip_chain(image, size, kind);
        Self {
            mips,
            fit,
            pixel_art,
        }
    }
}

enum Slot {
    Loading,
    Ready {
        layer: u32,
        pixel_art: bool,
        fit: [f32; 2],
    },
    /// Unreadable, or no layer left (`None`: do not try again).
    Failed(Option<Instant>),
}

struct TextureArray {
    kind: TextureKind,
    size: u32,
    texture: wgpu::Texture,
    slots: HashMap<String, Slot>,
    images: HashMap<String, image::RgbaImage>,
    used: u32,
}

pub struct MaterialTextures {
    color: TextureArray,
    data: TextureArray,
    waiting: VecDeque<(String, TextureKind)>,
    decoding: usize,
    decoded: Vec<DecodedTexture>,
    tx: Sender<DecodedTexture>,
    rx: Receiver<DecodedTexture>,
}

impl MaterialTextures {
    pub fn new(device: &wgpu::Device) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            color: TextureArray::new(device, TextureKind::Color),
            data: TextureArray::new(device, TextureKind::Data),
            waiting: VecDeque::new(),
            decoding: 0,
            decoded: Vec::new(),
            tx,
            rx,
        }
    }

    pub fn view(&self, kind: TextureKind) -> wgpu::TextureView {
        let array = match kind {
            TextureKind::Color => &self.color,
            TextureKind::Data => &self.data,
        };
        array.texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("MaterialTexturesView"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    }

    /// Array layer holding `path`. Returns `None` while the file is still loading and starts
    /// loading it on the first call.
    pub fn layer(&mut self, path: &str, kind: TextureKind) -> Option<u32> {
        let slots = &mut self.array_mut(kind).slots;
        match slots.get(path) {
            Some(Slot::Ready { layer, .. }) => return Some(*layer),
            Some(Slot::Loading | Slot::Failed(None)) => return None,
            Some(Slot::Failed(Some(retry_at))) if Instant::now() < *retry_at => return None,
            _ => {}
        }
        slots.insert(path.to_owned(), Slot::Loading);
        self.waiting.push_back((path.to_owned(), kind));
        None
    }

    /// True when this map should be sampled with nearest-neighbour (pixel art).
    pub fn is_pixel_art(&self, path: &str, kind: TextureKind) -> bool {
        matches!(
            self.array(kind).slots.get(path),
            Some(Slot::Ready { pixel_art: true, .. })
        )
    }

    /// How much of the square GPU layer holds the real picture, 1 = full square.
    pub fn uv_fit(&self, path: &str, kind: TextureKind) -> [f32; 2] {
        match self.array(kind).slots.get(path) {
            Some(Slot::Ready { fit, .. }) => *fit,
            _ => [1.0, 1.0],
        }
    }

    /// Drops a cached file so the next [`Self::layer`] call reads it from disk again.
    pub fn reload(&mut self, path: &str) {
        for array in [&mut self.color, &mut self.data] {
            array.slots.remove(path);
            array.images.remove(path);
        }
        self.waiting.retain(|(waiting, _)| waiting != path);
    }

    /// Hands over textures decoded elsewhere, e.g. together with their mesh.
    pub fn add_decoded(&mut self, textures: Vec<DecodedTexture>) {
        self.decoded.extend(textures);
    }

    /// Uploads everything decoded since the last call. Returns `true` if an array was
    /// reallocated, in which case bind groups using [`Self::view`] must be rebuilt.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        for texture in self.rx.try_iter() {
            self.decoding -= 1;
            self.decoded.push(texture);
        }
        while self.decoding < DECODE_THREADS {
            let Some((path, kind)) = self.waiting.pop_front() else {
                break;
            };
            self.decoding += 1;
            let tx = self.tx.clone();
            ad_core::tasks::later(move || {
                let _ = tx.send(decode(&path, kind));
            });
        }

        let (color, data): (Vec<_>, Vec<_>) = std::mem::take(&mut self.decoded)
            .into_iter()
            .partition(|texture| texture.kind == TextureKind::Color);
        let color_grew = self.color.upload(device, queue, color);
        let data_grew = self.data.upload(device, queue, data);
        color_grew || data_grew
    }

    fn array(&self, kind: TextureKind) -> &TextureArray {
        match kind {
            TextureKind::Color => &self.color,
            TextureKind::Data => &self.data,
        }
    }

    fn array_mut(&mut self, kind: TextureKind) -> &mut TextureArray {
        match kind {
            TextureKind::Color => &mut self.color,
            TextureKind::Data => &mut self.data,
        }
    }
}

impl TextureArray {
    fn new(device: &wgpu::Device, kind: TextureKind) -> Self {
        Self {
            kind,
            size: MIN_TEXTURE_SIZE,
            texture: create_array(device, kind, MIN_TEXTURE_SIZE, INITIAL_LAYERS),
            slots: HashMap::new(),
            images: HashMap::new(),
            used: 0,
        }
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        textures: Vec<DecodedTexture>,
    ) -> bool {
        for texture in &textures {
            if let Content::Picture(image) = &texture.content {
                self.images.insert(texture.path.clone(), image.clone());
            }
        }
        let wanted_size = self
            .images
            .values()
            .map(needed_size)
            .max()
            .unwrap_or(MIN_TEXTURE_SIZE)
            .max(self.size);
        let new_layers = textures
            .iter()
            .filter(|t| !matches!(t.content, Content::Unreadable))
            .count() as u32;
        let grew = self.reserve(device, queue, wanted_size, new_layers);
        for texture in textures {
            if matches!(self.slots.get(&texture.path), Some(Slot::Ready { .. })) && !grew {
                continue;
            }
            let slot = match texture.content {
                Content::Unreadable => Slot::Failed(Some(Instant::now() + RETRY_AFTER)),
                _ if self.used >= self.texture.depth_or_array_layers() && !grew => {
                    log::warn!(
                        "Material texture limit ({}) reached; ignoring {}",
                        self.used,
                        texture.path
                    );
                    Slot::Failed(None)
                }
                content => {
                    let layer = match self.slots.get(&texture.path) {
                        Some(Slot::Ready { layer, .. }) => *layer,
                        _ => {
                            let layer = self.used;
                            self.used += 1;
                            layer
                        }
                    };
                    let map = match content {
                        Content::Layer(map) => map,
                        Content::Picture(image) => Layer::new(image, self.size, self.kind),
                        Content::Unreadable => unreachable!("handled above"),
                    };
                    write_layer(queue, &self.texture, layer, self.size, &map.mips);
                    Slot::Ready {
                        layer,
                        pixel_art: map.pixel_art,
                        fit: map.fit,
                    }
                }
            };
            self.slots.insert(texture.path, slot);
        }
        grew
    }

    fn reupload_all(&mut self, queue: &wgpu::Queue) {
        let ready: Vec<(String, u32)> = self
            .slots
            .iter()
            .filter_map(|(path, slot)| match slot {
                Slot::Ready { layer, .. } => Some((path.clone(), *layer)),
                _ => None,
            })
            .collect();
        for (path, layer) in ready {
            if let Some(image) = self.images.get(&path) {
                let (mips, _) = mip_chain(image.clone(), self.size, self.kind);
                write_layer(queue, &self.texture, layer, self.size, &mips);
            }
        }
    }

    /// Takes over the maps of an array with the same edge.
    fn copy_from(&self, old: &wgpu::Texture, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.used == 0 {
            return;
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        for mip_level in 0..mip_levels(self.size) {
            let edge = self.size >> mip_level;
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level,
                    ..old.as_image_copy()
                },
                wgpu::TexelCopyTextureInfo {
                    mip_level,
                    ..self.texture.as_image_copy()
                },
                wgpu::Extent3d {
                    width: edge,
                    height: edge,
                    depth_or_array_layers: self.used,
                },
            );
        }
        queue.submit([encoder.finish()]);
    }

    /// Makes room for `extra` more layers and a possibly larger edge, keeping uploaded maps.
    fn reserve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        wanted_size: u32,
        extra: u32,
    ) -> bool {
        let capacity = self.texture.depth_or_array_layers();
        let wanted_layers = (self.used + extra)
            .next_power_of_two()
            .min(device.limits().max_texture_array_layers);
        if wanted_size <= self.size && wanted_layers <= capacity {
            return false;
        }
        let size = wanted_size.max(self.size);
        let layers = wanted_layers.max(capacity);
        log::info!("Textures {:?}: {layers} of {size}x{size}", self.kind);
        let bigger = create_array(device, self.kind, size, layers);
        let old = std::mem::replace(&mut self.texture, bigger);
        if size == std::mem::replace(&mut self.size, size) {
            self.copy_from(&old, device, queue);
        } else {
            self.reupload_all(queue);
        }
        true
    }
}

fn needed_size(image: &image::RgbaImage) -> u32 {
    image
        .width()
        .max(image.height())
        .next_power_of_two()
        .clamp(MIN_TEXTURE_SIZE, MAX_TEXTURE_SIZE)
}

fn mip_levels(size: u32) -> u32 {
    size.ilog2() + 1
}

fn create_array(device: &wgpu::Device, kind: TextureKind, size: u32, layers: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(match kind {
            TextureKind::Color => "MaterialColorTextures",
            TextureKind::Data => "MaterialDataTextures",
        }),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: mip_levels(size),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: kind.format(),
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn write_layer(queue: &wgpu::Queue, array: &wgpu::Texture, layer: u32, size: u32, mips: &[Vec<u8>]) {
    for (mip_level, pixels) in (0u32..).zip(mips) {
        let mip_size = size >> mip_level;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: array,
                mip_level,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip_size * 4),
                rows_per_image: Some(mip_size),
            },
            wgpu::Extent3d {
                width: mip_size,
                height: mip_size,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// Decodes several files in parallel. Blocks, so call it from a loading thread.
pub fn decode_all(files: &[(String, TextureKind)]) -> Vec<DecodedTexture> {
    if FIXED {
        // Each of them alone when it is needed: a mesh with all its maps would take too long.
        return Vec::new();
    }
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(files.len()));
    std::thread::scope(|scope| {
        for _ in 0..DECODE_THREADS.min(files.len()) {
            scope.spawn(|| {
                while let Some((path, kind)) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let texture = decode(path, *kind);
                    done.lock().expect("decoder panicked").push(texture);
                }
            });
        }
    });
    done.into_inner().expect("decoder panicked")
}

fn decode(path: &str, kind: TextureKind) -> DecodedTexture {
    let image = ad_core::files::read(path.as_ref())
        .map_err(image::ImageError::IoError)
        .and_then(|bytes| image::load_from_memory(&bytes));
    let content = match image {
        Ok(image) if FIXED => Content::Layer(Layer::new(image.into_rgba8(), MAX_TEXTURE_SIZE, kind)),
        Ok(image) => Content::Picture(image.into_rgba8()),
        Err(error) => {
            log::warn!("Could not read texture {path}: {error}");
            Content::Unreadable
        }
    };
    DecodedTexture {
        path: path.to_owned(),
        kind,
        content,
    }
}

fn mip_chain(image: image::RgbaImage, size: u32, kind: TextureKind) -> (Vec<Vec<u8>>, [f32; 2]) {
    let pixel_art = image.width().max(image.height()) <= PIXEL_ART_EDGE;
    let filter = if pixel_art {
        image::imageops::FilterType::Nearest
    } else if FIXED {
        image::imageops::FilterType::Triangle
    } else {
        image::imageops::FilterType::Lanczos3
    };
    let (full, fit) = fit_square(image, size, filter);
    let mut mips = vec![full.into_raw()];
    for level in 1..mip_levels(size) {
        let mip_size = (size >> level) as usize;
        let smaller = if pixel_art {
            nearest_halve(&mips[level as usize - 1], mip_size)
        } else {
            halve(&mips[level as usize - 1], mip_size, kind)
        };
        mips.push(smaller);
    }
    (mips, fit)
}

/// Scales the picture to fit inside a square and pads the rest, so a wide map is not stretched.
fn fit_square(
    image: image::RgbaImage,
    size: u32,
    filter: image::imageops::FilterType,
) -> (image::RgbaImage, [f32; 2]) {
    if image.dimensions() == (size, size) {
        return (image, [1.0, 1.0]);
    }
    let scale = size as f32 / image.width().max(image.height()) as f32;
    let width = ((image.width() as f32 * scale).round() as u32).clamp(1, size);
    let height = ((image.height() as f32 * scale).round() as u32).clamp(1, size);
    let resized = image::imageops::resize(&image, width, height, filter);
    let mut canvas = image::RgbaImage::from_pixel(size, size, image::Rgba([0, 0, 0, 255]));
    for y in 0..size {
        for x in 0..size {
            let sx = x.min(width - 1);
            let sy = y.min(height - 1);
            canvas.put_pixel(x, y, *resized.get_pixel(sx, sy));
        }
    }
    (
        canvas,
        [width as f32 / size as f32, height as f32 / size as f32],
    )
}

fn nearest_halve(pixels: &[u8], size: usize) -> Vec<u8> {
    let row = size * 2 * 4;
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        let top = &pixels[y * 2 * row..][..row];
        for x in 0..size {
            out.extend_from_slice(&top[x * 8..x * 8 + 4]);
        }
    }
    out
}

/// Averages 2x2 pixel blocks into an image `size` pixels wide. Colour is averaged as light,
/// otherwise distant surfaces would look too dark.
fn halve(pixels: &[u8], size: usize, kind: TextureKind) -> Vec<u8> {
    let row = size * 2 * 4;
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        let top = &pixels[y * 2 * row..][..row];
        let bottom = &pixels[(y * 2 + 1) * row..][..row];
        for (a, b) in top.chunks_exact(8).zip(bottom.chunks_exact(8)) {
            for channel in 0..4 {
                let block = [a[channel], a[channel + 4], b[channel], b[channel + 4]];
                out.push(if kind == TextureKind::Color && channel < 3 {
                    average_srgb(block)
                } else {
                    let sum: u32 = block.iter().map(|&v| u32::from(v)).sum();
                    ((sum + 2) / 4) as u8
                });
            }
        }
    }
    out
}

const LINEAR_STEPS: usize = 4096;

static SRGB_TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let c = i as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
});

static LINEAR_TO_SRGB: LazyLock<Vec<u8>> = LazyLock::new(|| {
    (0..=LINEAR_STEPS)
        .map(|i| {
            let l = i as f32 / LINEAR_STEPS as f32;
            let c = if l <= 0.003_130_8 {
                l * 12.92
            } else {
                1.055 * l.powf(1.0 / 2.4) - 0.055
            };
            (c * 255.0).round() as u8
        })
        .collect()
});

fn average_srgb(block: [u8; 4]) -> u8 {
    let light = block
        .iter()
        .map(|&v| SRGB_TO_LINEAR[usize::from(v)])
        .sum::<f32>()
        / 4.0;
    LINEAR_TO_SRGB[(light * LINEAR_STEPS as f32).round() as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(size: u32, value: u8) -> image::RgbaImage {
        image::RgbaImage::from_pixel(size, size, image::Rgba([value; 4]))
    }

    fn decoded(path: &str, kind: TextureKind, value: u8) -> DecodedTexture {
        DecodedTexture {
            path: path.to_owned(),
            kind,
            content: Content::Picture(solid(MIN_TEXTURE_SIZE, value)),
        }
    }

    #[test]
    fn mips_average_colour_as_light_and_data_as_numbers() {
        let checker = image::RgbaImage::from_fn(512, 512, |x, y| {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            image::Rgba([v, v, v, 255])
        });
        let (color, _) = mip_chain(checker.clone(), 512, TextureKind::Color);
        let (data, _) = mip_chain(checker, 512, TextureKind::Data);
        assert_eq!(color.len(), mip_levels(512) as usize);
        for (level, pixels) in color.iter().enumerate() {
            assert_eq!(pixels.len(), (512usize >> level).pow(2) * 4);
        }
        // Half the light is sRGB 188; half the number is 128.
        assert_eq!(color.last().unwrap(), &[188, 188, 188, 255]);
        assert_eq!(data.last().unwrap(), &[128, 128, 128, 255]);
    }

    #[test]
    fn small_images_stay_sharp_with_nearest_scaling() {
        let mut small = image::RgbaImage::from_pixel(16, 16, image::Rgba([90, 12, 200, 255]));
        small.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let (mips, fit) = mip_chain(small, 64, TextureKind::Color);
        assert_eq!(fit, [1.0, 1.0]);
        assert_eq!(mips[0].len(), (64 * 64 * 4) as usize);
        // Nearest keeps the corner pixel a hard red block, not a blended smear.
        assert_eq!(&mips[0][0..4], &[255, 0, 0, 255]);
        assert_eq!(&mips[0][4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn arrays_grow_and_keep_uploaded_layers() {
        let instance = wgpu::Instance::default();
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("Skipping: no wgpu adapter");
            return;
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();

        let mut textures = MaterialTextures::new(&device);
        textures.add_decoded(vec![decoded("first", TextureKind::Data, 77)]);
        assert!(!textures.upload(&device, &queue), "one layer fits already");
        textures.add_decoded(
            (0..INITIAL_LAYERS)
                .map(|i| decoded(&format!("more{i}"), TextureKind::Data, 10 + i as u8))
                .collect(),
        );
        assert!(textures.upload(&device, &queue), "array must grow");
        assert_eq!(textures.layer("first", TextureKind::Data), Some(0));
        assert_eq!(textures.layer("more3", TextureKind::Data), Some(4));

        let mip_level = mip_levels(textures.data.size) - 1;
        for (layer, expected) in [(0u32, 77u8), (4, 13)] {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    mip_level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    ..textures.data.texture.as_image_copy()
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, |r| r.unwrap());
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            let pixel = buffer.slice(..4).get_mapped_range().unwrap().to_vec();
            assert_eq!(pixel, [expected; 4], "layer {layer}");
        }
    }

    #[test]
    fn missing_files_are_not_decoded_again_every_frame() {
        let instance = wgpu::Instance::default();
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("Skipping: no wgpu adapter");
            return;
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let mut textures = MaterialTextures::new(&device);
        assert_eq!(textures.layer("no/such/file.png", TextureKind::Color), None);
        while textures.decoding > 0 || !textures.waiting.is_empty() {
            textures.upload(&device, &queue);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(textures.layer("no/such/file.png", TextureKind::Color), None);
        assert!(textures.waiting.is_empty(), "must wait before retrying");
    }
}
