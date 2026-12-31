//! Shows the screens of a game's own script in the viewport, and hears mouse and keys for them.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::touch;
use ad_lua::screen::{Align, Draw, Outline, Rgba, ScreenInput, Shape, Text, TouchControls, HEIGHT, WIDTH};
use egui::epaint::{Mesh, Vertex};
use egui::{Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, Vec2};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Rect as Bounds, Shape as _, Stroke};
use vello_cpu::{color::palette::css::WHITE, peniko::Fill, Pixmap, RenderContext, Resources};

/// Longest side of a rasterized shape in pixels.
const MAX_PICTURE: f64 = 4096.0;

/// Where the script's field of 1600 x 900 units lies in the viewport.
#[derive(Clone, Copy)]
struct Field {
    origin: Pos2,
    /// Points per unit.
    unit: f32,
    pixels_per_point: f32,
}

impl Field {
    fn new(viewport: Rect, pixels_per_point: f32) -> Self {
        let unit = (viewport.width() / WIDTH).min(viewport.height() / HEIGHT);
        Self {
            origin: viewport.center() - Vec2::new(WIDTH, HEIGHT) * unit * 0.5,
            unit,
            pixels_per_point,
        }
    }

    fn point(&self, [x, y]: [f32; 2]) -> Pos2 {
        self.origin + Vec2::new(x, y) * self.unit
    }

    fn units(&self, point: Pos2) -> [f32; 2] {
        let from_origin = (point - self.origin) / self.unit;
        [from_origin.x, from_origin.y]
    }

    fn pixels_per_unit(&self) -> f64 {
        f64::from(self.unit * self.pixels_per_point)
    }
}

/// Everything that decides how the pixels of a shape look. Lengths are in 1/16 pixel, scales in
/// 1/1000 pixel per path unit.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: Arc<str>,
    scale: [i32; 2],
    stroke: Option<i32>,
    /// The clip path, its scale and where the shape lies relative to it.
    clip: Option<(Arc<str>, [i32; 2], [i32; 2])>,
}

struct Picture {
    texture: egui::TextureHandle,
    /// From the anchor (the clip's or the shape's position) to the picture's corner, in pixels.
    offset: Vec2,
    last_used: u64,
}

#[derive(Default)]
pub struct ScreenPainter {
    fonts: HashSet<String>,
    pictures: HashMap<Key, Option<Picture>>,
    images: HashMap<String, Option<egui::TextureHandle>>,
    project_root: Option<std::path::PathBuf>,
    frame: u64,
}

impl ScreenPainter {
    /// Makes the fonts in the project's `Content/Fonts` usable from the next frame on.
    pub fn load_fonts(&mut self, ctx: &egui::Context, project: &Path) {
        self.project_root = Some(project.to_path_buf());
        self.images.clear();
        self.fonts.clear();
        let mut definitions = FontDefinitions::default();
        let fallback = definitions.families[&FontFamily::Proportional].clone();
        let mut loaded_names: Vec<String> = Vec::new();
        for path in ad_core::files::list(&project.join("Content/Fonts")) {
            let is_font = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"));
            let (Some(name), true) = (path.file_stem().and_then(|n| n.to_str()), is_font) else {
                continue;
            };
            if let Ok(bytes) = ad_core::files::read(&path) {
                definitions
                    .font_data
                    .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
                loaded_names.push(name.to_string());
                self.fonts.insert(name.to_string());
            }
        }
        for name in &loaded_names {
            let mut family = vec![name.clone()];
            if let Some(stem) = name.strip_suffix("-LatinExt") {
                for suffix in ["-Regular", "-Variable", "-SemiBold", "-Bold"] {
                    let cand = format!("{stem}{suffix}");
                    if self.fonts.contains(&cand) {
                        family.push(cand);
                    }
                }
            }
            // Signs a font lacks come from the usual one, then from the project's own
            // Fallback-*.ttf, then from wherever they are.
            family.extend(fallback.first().cloned());
            for spare in loaded_names.iter().filter(|n| n.starts_with("Fallback-")) {
                if spare != name {
                    family.push(spare.clone());
                }
            }
            family.extend(fallback.iter().skip(1).cloned());
            definitions
                .families
                .insert(FontFamily::Name(name.clone().into()), family);
        }
        ctx.set_fonts(definitions);
    }

    pub fn font_names(&self) -> HashSet<String> {
        self.fonts.clone()
    }

    pub fn paint(&mut self, painter: &egui::Painter, viewport: Rect, draws: &[Draw]) {
        self.frame += 1;
        let base_painter = painter.with_clip_rect(viewport);
        let field = Field::new(viewport, painter.pixels_per_point());
        let mut clip_stack: Vec<Rect> = vec![viewport];
        for draw in draws {
            let active_clip = *clip_stack.last().unwrap_or(&viewport);
            let painter = base_painter.with_clip_rect(active_clip);
            match draw {
                Draw::Rect {
                    position,
                    size,
                    color,
                } => {
                    let corner = field.point(*position);
                    let rect = Rect::from_min_size(corner, Vec2::from(*size) * field.unit);
                    painter.rect_filled(rect, 0.0, paint_color(*color));
                }
                Draw::RoundRect {
                    position,
                    size,
                    radius,
                    color,
                } => {
                    let corner = field.point(*position);
                    let rect = Rect::from_min_size(corner, Vec2::from(*size) * field.unit);
                    painter.rect_filled(rect, radius * field.unit, paint_color(*color));
                }
                Draw::Circle {
                    center,
                    radius,
                    color,
                } => {
                    let center = field.point(*center);
                    painter.circle_filled(center, radius * field.unit, paint_color(*color));
                }
                Draw::Image {
                    path,
                    position,
                    size,
                    color,
                    angle,
                    round,
                    part,
                } => self.paint_image(&painter, field, path, *position, *size, *color, *angle, *round, *part),
                Draw::ClipStart { position, size } => {
                    let corner = field.point(*position);
                    let rect = Rect::from_min_size(corner, Vec2::from(*size) * field.unit);
                    clip_stack.push(active_clip.intersect(rect));
                }
                Draw::ClipEnd => {
                    if clip_stack.len() > 1 {
                        clip_stack.pop();
                    }
                }
                Draw::Line {
                    from,
                    to,
                    width,
                    color,
                } => {
                    let p0 = field.point(*from);
                    let p1 = field.point(*to);
                    painter.line_segment(
                        [p0, p1],
                        egui::Stroke::new((*width * field.unit).max(0.5), paint_color(*color)),
                    );
                }
                Draw::Polygon { points, color } => {
                    paint_polygon(&painter, field, points, paint_color(*color));
                }
                Draw::Shape(shape) => self.paint_shape(&painter, field, shape),
                Draw::Text(text) => paint_text(&painter, field, &self.fonts, text),
            }
        }
        // Moving shapes leave a new picture behind in every frame.
        let now = self.frame;
        self.pictures.retain(|_, picture| {
            picture
                .as_ref()
                .is_none_or(|picture| now - picture.last_used < 3)
        });
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn paint_image(
        &mut self,
        painter: &egui::Painter,
        field: Field,
        rel_path: &str,
        position: [f32; 2],
        size: [f32; 2],
        tint: Rgba,
        angle: f32,
        round: bool,
        part: [f32; 4],
    ) {
        if !self.images.contains_key(rel_path) {
            let loaded = self.project_root.as_ref().and_then(|root| {
                let path = root.join(rel_path.trim_start_matches(['/', '\\']));
                let bytes = ad_core::files::read(&path).ok()?;
                let mut decoded = image::load_from_memory(&bytes).ok()?;
                // A picture the graphics card would refuse is made smaller.
                let most = painter.ctx().input(|i| i.max_texture_side) as u32;
                if decoded.width().max(decoded.height()) > most {
                    decoded = decoded.resize(most, most, image::imageops::FilterType::Triangle);
                }
                let decoded = decoded.to_rgba8();
                let dims = [decoded.width() as usize, decoded.height() as usize];
                let image = ColorImage::from_rgba_unmultiplied(dims, decoded.as_raw());
                Some(painter.ctx().load_texture(
                    format!("screen_img:{rel_path}"),
                    image,
                    egui::TextureOptions::LINEAR,
                ))
            });
            self.images.insert(rel_path.to_string(), loaded);
        }
        let Some(Some(texture)) = self.images.get(rel_path) else {
            return;
        };
        let corner = field.point(position);
        let rect = Rect::from_min_size(corner, Vec2::from(size) * field.unit);
        let color = paint_color(tint);
        let pivot = rect.center();
        let turn = egui::emath::Rot2::from_angle(angle.to_radians());
        let mut mesh = Mesh::with_texture(texture.id());
        let uv_of = |x: f32, y: f32| {
            Pos2::new(part[0] + (part[2] - part[0]) * x, part[1] + (part[3] - part[1]) * y)
        };
        if round {
            const SIDES: u32 = 64;
            mesh.vertices.push(Vertex { pos: pivot, uv: uv_of(0.5, 0.5), color });
            for i in 0..SIDES {
                let way = turn * Vec2::angled(i as f32 / SIDES as f32 * std::f32::consts::TAU);
                let uv = uv_of(0.5 + way.x * 0.5, 0.5 + way.y * 0.5);
                mesh.vertices.push(Vertex { pos: pivot + way * rect.size() * 0.5, uv, color });
                mesh.add_triangle(0, i + 1, (i + 1) % SIDES + 1);
            }
            painter.add(mesh);
            return;
        }
        for (pos, uv) in [
            (rect.left_top(), uv_of(0.0, 0.0)),
            (rect.right_top(), uv_of(1.0, 0.0)),
            (rect.right_bottom(), uv_of(1.0, 1.0)),
            (rect.left_bottom(), uv_of(0.0, 1.0)),
        ] {
            let pos = if angle != 0.0 {
                pivot + turn * (pos - pivot)
            } else {
                pos
            };
            mesh.vertices.push(Vertex { pos, uv, color });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);
    }

    fn paint_shape(&mut self, painter: &egui::Painter, field: Field, shape: &Shape) {
        let anchor = shape.clip.as_ref().unwrap_or(&shape.outline).position;
        let key = key(shape, field.pixels_per_unit());
        let picture = self
            .pictures
            .entry(key)
            .or_insert_with_key(|key| rasterize(painter.ctx(), key));
        let Some(picture) = picture else {
            return;
        };
        picture.last_used = self.frame;

        let mut corner = field.point(anchor) * field.pixels_per_point;
        if shape.angle == 0.0 {
            corner = corner.round();
        }
        let corner = (corner + picture.offset) / field.pixels_per_point;
        let rect = Rect::from_min_size(
            corner,
            picture.texture.resolution_vec2() / field.pixels_per_point,
        );
        let pivot = field.point(shape.pivot);
        let turn = egui::emath::Rot2::from_angle(shape.angle.to_radians());
        let color = paint_color(shape.color);
        let mut mesh = Mesh::with_texture(picture.texture.id());
        for (pos, uv) in [
            (rect.left_top(), Pos2::new(0.0, 0.0)),
            (rect.right_top(), Pos2::new(1.0, 0.0)),
            (rect.right_bottom(), Pos2::new(1.0, 1.0)),
            (rect.left_bottom(), Pos2::new(0.0, 1.0)),
        ] {
            let pos = pivot + turn * (pos - pivot);
            mesh.vertices.push(Vertex { pos, uv, color });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);
    }
}

fn paint_color([r, g, b, a]: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn key(shape: &Shape, pixels_per_unit: f64) -> Key {
    let scale = |outline: &Outline| {
        outline
            .scale
            .map(|s| (f64::from(s) * pixels_per_unit * 1000.0).round() as i32)
    };
    Key {
        path: shape.outline.path.clone(),
        scale: scale(&shape.outline),
        stroke: shape.stroke.map(|width| (width * 1000.0).round() as i32),
        clip: shape.clip.as_ref().map(|clip| {
            let offset = [0, 1].map(|i| {
                let units = f64::from(shape.outline.position[i] - clip.position[i]);
                (units * pixels_per_unit * 16.0).round() as i32
            });
            (clip.path.clone(), scale(clip), offset)
        }),
    }
}

/// Draws the shape in white, to be tinted later. `None` if there is nothing to see.
fn rasterize(ctx: &egui::Context, key: &Key) -> Option<Picture> {
    let placed = |scale: [i32; 2], offset: [i32; 2]| {
        Affine::translate((f64::from(offset[0]) / 16.0, f64::from(offset[1]) / 16.0))
            * Affine::scale_non_uniform(f64::from(scale[0]) / 1000.0, f64::from(scale[1]) / 1000.0)
    };
    let path = parse(&key.path)?;
    let place = placed(key.scale, key.clip.as_ref().map_or([0, 0], |clip| clip.2));
    let line = key.stroke.map(|width| f64::from(width) / 1000.0);
    // Corners of a line can reach further out than half its width.
    let reach = line.map_or(0.0, |width| width * 2.0);
    let mut bounds: Bounds = place.transform_rect_bbox(path.bounding_box().inflate(reach, reach));
    let clip = match &key.clip {
        Some((path, scale, _)) => {
            let (path, place) = (parse(path)?, placed(*scale, [0, 0]));
            bounds = bounds.intersect(place.transform_rect_bbox(path.bounding_box()));
            Some((path, place))
        }
        None => None,
    };
    if bounds.is_zero_area() {
        return None;
    }
    // One empty pixel all around keeps the edges smooth when the picture is turned.
    let bounds = bounds.expand().inflate(1.0, 1.0);
    let (width, height) = (bounds.width(), bounds.height());
    let drawable = 2.0..=MAX_PICTURE;
    if !drawable.contains(&width) || !drawable.contains(&height) {
        return None;
    }

    let to_picture = Affine::translate((-bounds.x0, -bounds.y0));
    let mut canvas = RenderContext::new(width as u16, height as u16);
    if let Some((path, place)) = &clip {
        canvas.set_transform(to_picture * *place);
        canvas.push_clip_path(path);
    }
    canvas.set_transform(to_picture * place);
    canvas.set_paint(WHITE);
    if let Some(width) = line {
        // Ends and corners as in SVG.
        let stroke = Stroke::new(width)
            .with_caps(Cap::Butt)
            .with_join(Join::Miter);
        canvas.set_stroke(stroke);
        canvas.stroke_path(&path);
    } else {
        canvas.set_fill_rule(Fill::EvenOdd);
        canvas.fill_path(&path);
    }
    if clip.is_some() {
        canvas.pop_clip();
    }
    canvas.flush();
    let mut pixels = Pixmap::new(width as u16, height as u16);
    canvas.render(&mut pixels, &mut Resources::new());
    let image = ColorImage::from_rgba_premultiplied(
        [width as usize, height as usize],
        pixels.data_as_u8_slice(),
    );
    Some(Picture {
        texture: ctx.load_texture("game screen shape", image, egui::TextureOptions::LINEAR),
        offset: Vec2::new(bounds.x0 as f32, bounds.y0 as f32),
        last_used: 0,
    })
}

fn parse(path: &str) -> Option<BezPath> {
    BezPath::from_svg(path)
        .map_err(|error| log::warn!("Shape '{path}' cannot be read: {error}"))
        .ok()
}

fn font_id(fonts: &HashSet<String>, name: &str, size: f32) -> FontId {
    let family = if fonts.contains(name) {
        FontFamily::Name(name.into())
    } else {
        FontFamily::Proportional
    };
    FontId::new(size, family)
}

fn paint_polygon(painter: &egui::Painter, field: Field, points: &[[f32; 2]], color: Color32) {
    if points.len() < 3 {
        return;
    }
    let pts: Vec<Pos2> = points.iter().map(|p| field.point(*p)).collect();
    // Ensure consistent winding (positive signed area in screen Y-down coords).
    let mut area2 = 0.0f32;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        area2 += a.x * b.y - b.x * a.y;
    }
    if area2.abs() < 1e-4 {
        return;
    }
    let mut idx: Vec<usize> = if area2 > 0.0 {
        (0..pts.len()).collect()
    } else {
        (0..pts.len()).rev().collect()
    };
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let inside = |p: Pos2, a: Pos2, b: Pos2, c: Pos2| {
        cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
    };
    let mut mesh = Mesh::default();
    for p in &pts {
        mesh.colored_vertex(*p, color);
    }
    let mut guard = pts.len() * pts.len() + 8;
    while idx.len() >= 3 && guard > 0 {
        guard -= 1;
        if idx.len() == 3 {
            mesh.add_triangle(idx[0] as u32, idx[1] as u32, idx[2] as u32);
            break;
        }
        let mut clipped = false;
        let n = idx.len();
        for i in 0..n {
            let i0 = idx[(i + n - 1) % n];
            let i1 = idx[i];
            let i2 = idx[(i + 1) % n];
            let (a, b, c) = (pts[i0], pts[i1], pts[i2]);
            if cross(a, b, c) <= 1e-5 {
                continue;
            }
            let any_in = idx
                .iter()
                .copied()
                .any(|k| k != i0 && k != i1 && k != i2 && inside(pts[k], a, b, c));
            if !any_in {
                mesh.add_triangle(i0 as u32, i1 as u32, i2 as u32);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Fallback fan for degenerate/self-intersecting input.
            for i in 1..idx.len() - 1 {
                mesh.add_triangle(idx[0] as u32, idx[i] as u32, idx[i + 1] as u32);
            }
            break;
        }
    }
    if !mesh.indices.is_empty() {
        painter.add(mesh);
    }
}

fn paint_text(painter: &egui::Painter, field: Field, fonts: &HashSet<String>, text: &Text) {
    let font_id = font_id(fonts, &text.font, text.size * field.unit);
    let draw_galley = |anchor: [f32; 2], color: Color32| {
        let format = egui::TextFormat {
            font_id: font_id.clone(),
            extra_letter_spacing: text.spacing * field.unit,
            color,
            ..Default::default()
        };
        let job = egui::text::LayoutJob::single_section(text.text.clone(), format);
        let galley = painter.layout_job(job);
        let Some(row) = galley.rows.first() else {
            return;
        };
        let baseline = row.pos.y + row.glyphs.first().map_or(0.0, |glyph| glyph.pos.y);
        let left = match text.align {
            Align::Left => 0.0,
            Align::Center => galley.size().x * 0.5,
            Align::Right => galley.size().x,
        };
        let offset = Vec2::new(-left, -baseline);
        if text.angle.abs() > 1e-4 {
            let rad = text.angle.to_radians();
            let turn = egui::emath::Rot2::from_angle(rad);
            let pos = field.point(anchor) + turn * offset;
            painter.add(
                egui::epaint::TextShape::new(pos, galley, Color32::WHITE).with_angle(rad),
            );
        } else {
            let position = field.point(anchor) + offset;
            painter.galley(position, galley, Color32::WHITE);
        }
    };
    if let Some(([sx, sy], scol)) = text.shadow {
        draw_galley([text.position[0] + sx, text.position[1] + sy], paint_color(scol));
    }
    draw_galley(text.position, paint_color(text.color));
}

/// Width of a text in script units, for scripts that have to know.
pub fn measure(
    ctx: &egui::Context,
    fonts: &HashSet<String>,
    text: &str,
    size: f32,
    font: &str,
) -> f32 {
    // Big letters are measured more exactly than small ones, which are fitted to pixels.
    const SIZE: f32 = 100.0;
    let id = font_id(fonts, font, SIZE);
    let galley = ctx.fonts_mut(|f| f.layout_no_wrap(text.to_string(), id, Color32::WHITE));
    galley.size().x * size / SIZE
}

/// What the script hears in this frame. Outside the viewport the mouse belongs to the editor.
pub fn input(ui: &egui::Ui, viewport: Rect, stick: Option<(Vec2, Pos2)>) -> ScreenInput {
    let field = Field::new(viewport, ui.pixels_per_point());
    let [left, top] = field.units(viewport.min);
    let [right, bottom] = field.units(viewport.max);
    let mut input = ScreenInput {
        edges: [left, top, right, bottom],
        mouse: [-1e4, -1e4],
        stick: stick.map(|(push, middle)| ([push.x, push.y], field.units(middle))),
        ..Default::default()
    };
    ui.input(|i| {
        if let Some(point) = i.pointer.latest_pos() {
            // A slider may be pulled past the edge.
            if viewport.contains(point) || i.pointer.primary_down() {
                input.mouse = field.units(point);
            }
            input.mouse_down = i.pointer.primary_down();
            input.clicked = i.pointer.primary_pressed() && viewport.contains(point);
            input.mouse_right = i.pointer.secondary_down();
            input.right_clicked = i.pointer.secondary_pressed() && viewport.contains(point);
            if viewport.contains(point) {
                input.scroll_y = i.smooth_scroll_delta.y;
            }
        }
        input.held = i.keys_down.iter().map(|key| key_name(*key)).collect();
        for event in &i.events {
            match event {
                egui::Event::Text(text) | egui::Event::Paste(text) => input.typed.push_str(text),
                egui::Event::Key {
                    key, pressed: true, ..
                } => input.pressed.push(key_name(*key)),
                _ => {}
            }
        }
    });
    input
}

/// Where on the screen the script wants its buttons and its stick.
pub fn touch_layout(controls: &TouchControls, viewport: Rect, pixels_per_point: f32) -> touch::Layout {
    let field = Field::new(viewport, pixels_per_point);
    match controls {
        TouchControls::None => touch::Layout::None,
        TouchControls::Plain => touch::Layout::Plain,
        TouchControls::Own { buttons, stick } => touch::Layout::Own {
            buttons: buttons
                .iter()
                .filter_map(|(name, at, radius)| {
                    let key = egui::Key::ALL.iter().find(|key| key_name(**key) == *name)?;
                    Some((*key, field.point(*at), radius * field.unit))
                })
                .collect(),
            stick: stick.map(|([left, top, right, bottom], radius)| {
                (Rect::from_min_max(field.point([left, top]), field.point([right, bottom])), radius * field.unit)
            }),
        },
    }
}

/// The names `Input.is_key_down` uses too.
pub fn key_name(key: egui::Key) -> String {
    match key {
        egui::Key::ArrowUp => "UP".into(),
        egui::Key::ArrowDown => "DOWN".into(),
        egui::Key::ArrowLeft => "LEFT".into(),
        egui::Key::ArrowRight => "RIGHT".into(),
        egui::Key::ShiftLeft | egui::Key::ShiftRight => "SHIFT".into(),
        other => other.name().to_ascii_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(path: &str, at: [f32; 2], scale: f32) -> Shape {
        Shape {
            outline: Outline {
                path: path.into(),
                position: at,
                scale: [scale; 2],
            },
            color: [255; 4],
            stroke: None,
            clip: None,
            angle: 0.0,
            pivot: at,
        }
    }

    /// Size in pixels at two pixels per unit, and the offset from the anchor.
    fn picture(shape: &Shape) -> Option<([usize; 2], Vec2)> {
        rasterize(&egui::Context::default(), &key(shape, 2.0))
            .map(|picture| (picture.texture.resolution(), picture.offset))
    }

    #[test]
    fn shapes_are_as_big_as_they_look() {
        let square = shape("M10 0H20V5H10Z", [7.0, 7.0], 3.0);
        // 60 x 30 pixels, 60 to the right, and one more pixel on every side.
        assert_eq!(picture(&square), Some(([62, 32], Vec2::new(59.0, -1.0))));

        let mut clipped = square.clone();
        clipped.clip = Some(Outline {
            path: "M0 0H25V25H0Z".into(),
            position: [20.0, 7.0],
            scale: [1.0; 2],
        });
        // The clip covers 20..45, the square 37..67: only 8 units are left.
        assert_eq!(picture(&clipped), Some(([18, 32], Vec2::new(33.0, -1.0))));
        clipped.clip.as_mut().unwrap().position = [500.0, 500.0];
        assert_eq!(picture(&clipped), None);
        assert_eq!(picture(&shape("not a path", [0.0; 2], 1.0)), None);
    }

    #[test]
    fn the_whole_field_is_visible_in_every_window() {
        for size in [[800.0, 450.0], [1000.0, 450.0], [800.0, 900.0]] {
            let viewport = Rect::from_min_size(Pos2::new(250.0, 40.0), Vec2::from(size));
            let field = Field::new(viewport, 1.25);
            let left_top = field.units(viewport.min);
            let right_bottom = field.units(viewport.max);
            assert!(left_top[0] < 0.01 && left_top[1] < 0.01, "{left_top:?}");
            assert!(right_bottom[0] > 1599.9 && right_bottom[1] > 899.9);
            let back = field.units(field.point([123.0, 456.0]));
            assert!((back[0] - 123.0).abs() < 0.01 && (back[1] - 456.0).abs() < 0.01);
        }
    }
}
