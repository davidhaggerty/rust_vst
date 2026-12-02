//! Draw a box's editor offscreen and encode it as a PNG.
//!
//! The editor draw code is egui-only — [`pedal_shared::editor`] hands every
//! pedal a `&mut egui::Ui` plus a `ParamSetter` — so a window is not needed to
//! paint it. This module supplies the two things `nice-plug-egui` normally
//! contributes:
//!
//! 1. A [`GuiContextInner`] that accepts and ignores parameter writes
//!    ([`HeadlessGui`]). `ParamSetter::new` takes a bare
//!    `&dyn GuiContextInner`, so this is the same type the host hands a real
//!    editor, only with no host behind it.
//! 2. A rasterizer for the tessellated `ClippedPrimitive` output
//!    ([`Canvas`]). egui bakes anti-aliasing into the geometry (feathered
//!    triangles with alpha ramps), so plain triangle rasterization with
//!    premultiplied-alpha blending reproduces what a GPU backend draws —
//!    without a GPU, a window, or a display server.
//!
//! Neither half needs Screen Recording, which is why screenshots stay
//! reproducible in CI and after every rebuild.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use nice_plug::context::gui::{GuiContextInner, ParamSetter};
use nice_plug::context::PluginApi;
use nice_plug::params::internals::ParamPtr;
use nice_plug::plugin::PluginState;
use pedal_shared::editor::egui;
use pedal_shared::editor::egui::epaint::textures::TexturesDelta;
use pedal_shared::editor::egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, TextureId};

/// A GUI context with no host behind it: parameter writes are accepted and
/// dropped, which is exactly right for a screenshot (nothing is being dragged).
pub struct HeadlessGui;

impl GuiContextInner for HeadlessGui {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Standalone
    }

    // Safety: each `raw_*_set_parameter` hook takes a `ParamPtr` that a real
    // host would use to write into its own parameter store. There is no store
    // here, so the pointer is never dereferenced and nothing is written — which
    // is why these bodies are empty rather than forwarding anywhere.
    unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}

    unsafe fn raw_set_parameter_normalized(&self, _param: ParamPtr, _normalized: f32) {}

    unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}

    fn get_state(&self) -> PluginState {
        PluginState {
            version: String::new(),
            params: Default::default(),
            fields: Default::default(),
        }
    }

    fn set_state(&self, _state: PluginState) {}

    fn request_restart(&self) {}
}

/// The draw closure shape every box exposes: an egui `Ui` plus a setter.
pub type DrawFn = Box<dyn FnMut(&mut egui::Ui, &ParamSetter)>;

/// One box to render: its name (also the output file stem) and how to draw it.
pub struct Shot {
    /// Crate name, e.g. `dirtbox` → `assets/dirtbox.png`.
    pub name: &'static str,
    /// Editor size in logical points, as declared by the box's
    /// `EditorState::new(width, height)`.
    pub logical_width: u32,
    pub logical_height: u32,
    /// Builds the draw closure, capturing the default parameter set.
    pub make: fn() -> DrawFn,
}

/// Render `shot` at `pixels_per_point` and return RGBA8 pixels, top row first.
pub fn render(shot: &Shot, pixels_per_point: f32) -> Vec<u8> {
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(pixels_per_point);

    let screen = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(shot.logical_width as f32, shot.logical_height as f32),
    );
    let raw_input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };

    let gui = HeadlessGui;
    let setter = ParamSetter::new(&gui);
    let mut draw = (shot.make)();
    let mut textures = Textures::default();

    // A few passes: the first builds the font atlas and settles sizes, and the
    // texture deltas from every pass accumulate into `textures`. Only the last
    // pass's primitives are rasterized. `run_ui` hands the draw code the same
    // root `Ui` shape a live editor receives.
    let mut last = None;
    for _ in 0..3 {
        let output = ctx.run_ui(raw_input.clone(), |ui| draw(ui, &setter));
        textures.apply(&output.textures_delta);
        last = Some(output);
    }
    let output = last.expect("the loop always runs at least once");

    let ppp = output.pixels_per_point;
    let primitives = ctx.tessellate(output.shapes, ppp);
    let width = (shot.logical_width as f32 * ppp).round() as usize;
    let height = (shot.logical_height as f32 * ppp).round() as usize;

    let mut canvas = Canvas::new(width, height);
    canvas.draw(ppp, &primitives, &textures);
    canvas.to_rgba8()
}

/// Render `shot` straight to `out`. Returns the pixel size written.
pub fn render_to_png(shot: &Shot, out: &Path, pixels_per_point: f32) -> io::Result<(usize, usize)> {
    let rgba = render(shot, pixels_per_point);
    let width = (shot.logical_width as f32 * pixels_per_point).round() as usize;
    let height = (shot.logical_height as f32 * pixels_per_point).round() as usize;
    png::write(out, width as u32, height as u32, &rgba)?;
    Ok((width, height))
}

// ---------------------------------------------------------------------------
// Textures
// ---------------------------------------------------------------------------

struct Texture {
    width: usize,
    height: usize,
    /// Premultiplied sRGB, 0..1.
    pixels: Vec<[f32; 4]>,
}

/// Uploaded textures, fed by each pass's [`TexturesDelta`] — the font atlas,
/// in practice.
#[derive(Default)]
pub struct Textures {
    map: HashMap<TextureId, Texture>,
}

impl Textures {
    fn apply(&mut self, delta: &TexturesDelta) {
        for (id, deltas) in &delta.set {
            for image_delta in deltas {
                let (width, height, pixels) = decode(&image_delta.image);

                match image_delta.pos {
                    // A full upload replaces whatever was there.
                    None => {
                        self.map.insert(*id, Texture { width, height, pixels });
                    }
                    // A partial upload writes a sub-rect in place.
                    Some([x0, y0]) => {
                        let Some(texture) = self.map.get_mut(id) else {
                            continue;
                        };
                        for y in 0..height {
                            for x in 0..width {
                                let (tx, ty) = (x0 + x, y0 + y);
                                if tx < texture.width && ty < texture.height {
                                    texture.pixels[ty * texture.width + tx] = pixels[y * width + x];
                                }
                            }
                        }
                    }
                }
            }
        }

        for id in &delta.free {
            self.map.remove(id);
        }
    }

    /// Bilinear sample. A texture egui references but never uploaded samples as
    /// opaque white, matching what the GPU backends do for a managed texture id
    /// they have no upload for.
    fn sample(&self, id: TextureId, uv: egui::Pos2) -> [f32; 4] {
        let Some(texture) = self.map.get(&id) else {
            return [1.0, 1.0, 1.0, 1.0];
        };
        if texture.width == 0 || texture.height == 0 {
            return [1.0, 1.0, 1.0, 1.0];
        }

        let fx = uv.x * texture.width as f32 - 0.5;
        let fy = uv.y * texture.height as f32 - 0.5;
        let x0 = fx.floor() as isize;
        let y0 = fy.floor() as isize;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let at = |x: isize, y: isize| {
            let x = x.clamp(0, texture.width as isize - 1) as usize;
            let y = y.clamp(0, texture.height as isize - 1) as usize;
            texture.pixels[y * texture.width + x]
        };
        let corners = [at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1)];

        let mut out = [0.0f32; 4];
        for (channel, value) in out.iter_mut().enumerate() {
            let top = corners[0][channel] * (1.0 - tx) + corners[1][channel] * tx;
            let bottom = corners[2][channel] * (1.0 - tx) + corners[3][channel] * tx;
            *value = top * (1.0 - ty) + bottom * ty;
        }
        out
    }
}

fn decode(image: &ImageData) -> (usize, usize, Vec<[f32; 4]>) {
    // egui 0.37 rasterizes glyphs into `ColorImage`s too, so this is the only
    // variant there is to handle.
    let ImageData::Color(color) = image;
    let width = color.size[0];
    let height = color.size[1];

    (width, height, color.pixels.iter().copied().map(to_premultiplied).collect())
}

/// `Color32` is already premultiplied sRGB; just normalize.
fn to_premultiplied(color: egui::Color32) -> [f32; 4] {
    let [r, g, b, a] = color.to_array();
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0]
}

// ---------------------------------------------------------------------------
// Rasterizer
// ---------------------------------------------------------------------------

/// An RGBA framebuffer painted with premultiplied-alpha triangle rasterization.
pub struct Canvas {
    width: usize,
    height: usize,
    /// Premultiplied sRGB, `[0,0,0,1]` (opaque black) to start: every box paints
    /// its own full-bleed background over it.
    pixels: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self { width, height, pixels: vec![[0.0, 0.0, 0.0, 1.0]; width * height] }
    }

    fn draw(
        &mut self,
        pixels_per_point: f32,
        primitives: &[ClippedPrimitive],
        textures: &Textures,
    ) {
        for primitive in primitives {
            // Callbacks would need the host's renderer; nothing in these
            // editors registers one.
            let Primitive::Mesh(mesh) = &primitive.primitive else {
                continue;
            };

            // egui hands back clip rects and vertices in points.
            let clip = primitive.clip_rect;
            let clip = [
                (clip.min.x * pixels_per_point).round() as isize,
                (clip.min.y * pixels_per_point).round() as isize,
                (clip.max.x * pixels_per_point).round() as isize,
                (clip.max.y * pixels_per_point).round() as isize,
            ];

            self.raster_mesh(pixels_per_point, mesh, clip, textures);
        }
    }

    fn raster_mesh(
        &mut self,
        pixels_per_point: f32,
        mesh: &Mesh,
        clip: [isize; 4],
        textures: &Textures,
    ) {
        let clip = [
            clip[0].max(0),
            clip[1].max(0),
            clip[2].min(self.width as isize),
            clip[3].min(self.height as isize),
        ];
        if clip[2] <= clip[0] || clip[3] <= clip[1] {
            return;
        }

        let (triangles, _remainder) = mesh.indices.as_chunks::<3>();
        for triangle in triangles {
            let vertex = [
                mesh.vertices[triangle[0] as usize],
                mesh.vertices[triangle[1] as usize],
                mesh.vertices[triangle[2] as usize],
            ];

            let mut position =
                vertex.map(|v| [v.pos.x * pixels_per_point, v.pos.y * pixels_per_point]);
            let mut color = vertex.map(|v| to_premultiplied(v.color));
            let mut uv = vertex.map(|v| v.uv);

            // Normalize winding so every edge function can be tested positive.
            let mut area = edge(position[0], position[1], position[2]);
            if area < 0.0 {
                position.swap(1, 2);
                color.swap(1, 2);
                uv.swap(1, 2);
                area = -area;
            }
            if area == 0.0 {
                continue;
            }

            let min_x = position
                .iter()
                .map(|p| p[0])
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(clip[0] as f32) as isize;
            let max_x = position
                .iter()
                .map(|p| p[0])
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .min(clip[2] as f32) as isize;
            let min_y = position
                .iter()
                .map(|p| p[1])
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(clip[1] as f32) as isize;
            let max_y = position
                .iter()
                .map(|p| p[1])
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .min(clip[3] as f32) as isize;

            let inverse = 1.0 / area;
            for y in min_y..max_y {
                for x in min_x..max_x {
                    let sample = [x as f32 + 0.5, y as f32 + 0.5];

                    // Slightly permissive test so pixels sitting exactly on a
                    // shared edge are covered by both triangles rather than
                    // neither: a one-pixel hole is far more visible than a
                    // double-blended edge, and for opaque fills (the common
                    // case) double blending is a no-op.
                    let a = edge(position[1], position[2], sample);
                    let b = edge(position[2], position[0], sample);
                    let c = edge(position[0], position[1], sample);
                    const EPSILON: f32 = 1e-4;
                    if a < -EPSILON || b < -EPSILON || c < -EPSILON {
                        continue;
                    }

                    let weights = [a * inverse, b * inverse, c * inverse];

                    let mut src = [0.0f32; 4];
                    for (channel, value) in src.iter_mut().enumerate() {
                        *value = weights[0] * color[0][channel]
                            + weights[1] * color[1][channel]
                            + weights[2] * color[2][channel];
                    }

                    let sample_uv = egui::pos2(
                        weights[0] * uv[0].x + weights[1] * uv[1].x + weights[2] * uv[2].x,
                        weights[0] * uv[0].y + weights[1] * uv[1].y + weights[2] * uv[2].y,
                    );
                    let texel = textures.sample(mesh.texture_id, sample_uv);
                    for (channel, value) in src.iter_mut().enumerate() {
                        *value = (*value * texel[channel]).clamp(0.0, 1.0);
                    }

                    if src[3] <= 0.0 {
                        continue;
                    }
                    self.blend(x as usize, y as usize, src);
                }
            }
        }
    }

    fn blend(&mut self, x: usize, y: usize, src: [f32; 4]) {
        let destination = &mut self.pixels[y * self.width + x];
        let inverse_alpha = 1.0 - src[3];
        destination[0] = src[0] + destination[0] * inverse_alpha;
        destination[1] = src[1] + destination[1] * inverse_alpha;
        destination[2] = src[2] + destination[2] * inverse_alpha;
        destination[3] = src[3] + destination[3] * inverse_alpha;
    }

    fn to_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for pixel in &self.pixels {
            for channel in pixel {
                out.push((channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        out
    }
}

/// Twice the signed area of the triangle `a`, `b`, `p`.
fn edge(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

// ---------------------------------------------------------------------------
// PNG encoding
// ---------------------------------------------------------------------------

mod png {
    use std::fs;
    use std::io;
    use std::path::Path;

    /// Write 8-bit RGBA as a PNG: one filter byte per row, zlib-deflated.
    pub fn write(path: &Path, width: u32, height: u32, rgba: &[u8]) -> io::Result<()> {
        assert_eq!(
            rgba.len(),
            width as usize * height as usize * 4,
            "pixel buffer does not match {width}x{height}"
        );

        let stride = width as usize * 4;
        let mut filtered = Vec::with_capacity(height as usize * (stride + 1));
        for row in rgba.chunks_exact(stride) {
            filtered.push(0u8); // filter type 0: none
            filtered.extend_from_slice(row);
        }

        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&filtered, 6);

        let mut out = Vec::with_capacity(compressed.len() + 64);
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

        let mut header = Vec::with_capacity(13);
        header.extend_from_slice(&width.to_be_bytes());
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit, RGBA, deflate, no interlace
        chunk(&mut out, b"IHDR", &header);
        chunk(&mut out, b"IDAT", &compressed);
        chunk(&mut out, b"IEND", &[]);

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, out)
    }

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = Crc32::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(&crc.finish().to_be_bytes());
    }

    /// CRC-32/ISO-HDLC, the checksum PNG chunks carry.
    struct Crc32(u32);

    impl Crc32 {
        fn new() -> Self {
            Self(0xFFFF_FFFF)
        }

        fn update(&mut self, bytes: &[u8]) {
            for byte in bytes {
                let index = ((self.0 ^ *byte as u32) & 0xFF) as usize;
                self.0 = (self.0 >> 8) ^ TABLE[index];
            }
        }

        fn finish(&self) -> u32 {
            self.0 ^ 0xFFFF_FFFF
        }
    }

    static TABLE: [u32; 256] = build_table();

    const fn build_table() -> [u32; 256] {
        let mut table = [0u32; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    }
}
