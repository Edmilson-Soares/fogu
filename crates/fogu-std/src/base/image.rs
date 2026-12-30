//! `fogu:image`: pixels, four bytes each (red, green, blue, alpha), that belong to the program; here they are decoded,
//! changed, drawn on and encoded. SVG is drawn by `resvg`, and the letters come from the fonts of the system.

use super::tree::{give, Token};
use crate::per_thread;
use crate::runtime::bytes::{self, view, view_mut};
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, FILES};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::imageops::{self, FilterType};
use image::{AnimationDecoder, Delay, DynamicImage, Frame, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use resvg::tiny_skia::{self, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
use resvg::usvg;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

type Done<T> = Result<T, String>;

/// Pixels of one image: 1 GiB.
const MOST: u64 = 1 << 28;

per_thread! {
    static MADE: Option<RgbaImage> = None;
    static DATA: Vec<u8> = Vec::new();
    static POINTS: Vec<(f32, f32)> = Vec::new();
    static FRAMES: Vec<(RgbaImage, i64)> = Vec::new();
}

unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

fn size(w: i64, h: i64) -> Done<(u32, u32)> {
    match (u32::try_from(w), u32::try_from(h)) {
        (Ok(w @ 1..=65535), Ok(h @ 1..=65535)) if u64::from(w) * u64::from(h) <= MOST => Ok((w, h)),
        _ => Err(format!("an image of {w}x{h} is not possible: each side goes from 1 to 65535, and there are at most {MOST} pixels")),
    }
}

/// The program can change the fields of an image: they have to agree.
fn agrees(data: &[u8], w: i64, h: i64) -> Done<(u32, u32)> {
    let (w, h) = size(w, h)?;
    if data.len() as u64 == u64::from(w) * u64::from(h) * 4 {
        Ok((w, h))
    } else {
        Err(format!("an image of {w}x{h} has {} bytes, and not {}", u64::from(w) * u64::from(h) * 4, data.len()))
    }
}

unsafe fn of(data: i64, w: i64, h: i64) -> Done<RgbaImage> {
    let data = view(data);
    let (w, h) = agrees(data, w, h)?;
    RgbaImage::from_raw(w, h, data.to_vec()).ok_or_else(|| "the pixels do not agree with the size".into())
}

// ---- colours ----

const NAMED: &[(&str, [u8; 4])] = &[
    ("transparent", [0, 0, 0, 0]), ("black", [0, 0, 0, 255]), ("white", [255, 255, 255, 255]),
    ("red", [255, 0, 0, 255]), ("green", [0, 128, 0, 255]), ("lime", [0, 255, 0, 255]),
    ("blue", [0, 0, 255, 255]), ("yellow", [255, 255, 0, 255]), ("cyan", [0, 255, 255, 255]),
    ("magenta", [255, 0, 255, 255]), ("gray", [128, 128, 128, 255]), ("grey", [128, 128, 128, 255]),
    ("silver", [192, 192, 192, 255]), ("orange", [255, 165, 0, 255]), ("purple", [128, 0, 128, 255]),
    ("pink", [255, 192, 203, 255]), ("brown", [165, 42, 42, 255]), ("navy", [0, 0, 128, 255]),
    ("teal", [0, 128, 128, 255]), ("olive", [128, 128, 0, 255]), ("maroon", [128, 0, 0, 255]),
    ("gold", [255, 215, 0, 255]), ("indigo", [75, 0, 130, 255]), ("violet", [238, 130, 238, 255]),
];

fn color(s: &str) -> Done<Rgba<u8>> {
    let bad = || format!("'{s}' is not a color");
    let s = s.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let h = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).map_err(|_| bad());
        let x = |i: usize| h(i, 1).map(|d| d * 17);
        return Ok(Rgba(match hex.len() {
            3 => [x(0)?, x(1)?, x(2)?, 255],
            4 => [x(0)?, x(1)?, x(2)?, x(3)?],
            6 => [h(0, 2)?, h(2, 2)?, h(4, 2)?, 255],
            8 => [h(0, 2)?, h(2, 2)?, h(4, 2)?, h(6, 2)?],
            _ => return Err(bad()),
        }));
    }
    if let Some(inner) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")).and_then(|r| r.strip_suffix(')')) {
        let parts: Vec<f32> = inner.split(',').map(|p| p.trim().parse::<f32>()).collect::<Result<_, _>>().map_err(|_| bad())?;
        if parts.iter().any(|p| !p.is_finite()) {
            return Err(bad());
        }
        let c = |f: f32| f.clamp(0.0, 255.0).round() as u8;
        return match parts[..] {
            [r, g, b] => Ok(Rgba([c(r), c(g), c(b), 255])),
            // the last one from 0 to 1, as in CSS
            [r, g, b, a] => Ok(Rgba([c(r), c(g), c(b), c(a * 255.0)])),
            _ => Err(bad()),
        };
    }
    NAMED.iter().find(|(n, _)| *n == s).map(|(_, c)| Rgba(*c)).ok_or_else(bad)
}

/// "" is no color.
fn maybe(s: &str) -> Done<Option<Rgba<u8>>> {
    if s.is_empty() { Ok(None) } else { color(s).map(Some) }
}

// ---- drawing: `tiny_skia` has the colors already multiplied by the alpha ----

fn to_pixmap(data: &[u8], w: u32, h: u32) -> Done<Pixmap> {
    let mut pm = Pixmap::new(w, h).ok_or("the image is too large")?;
    for (dst, src) in pm.pixels_mut().iter_mut().zip(data.chunks_exact(4)) {
        *dst = tiny_skia::ColorU8::from_rgba(src[0], src[1], src[2], src[3]).premultiply();
    }
    Ok(pm)
}

fn from_pixmap(pm: &Pixmap, data: &mut [u8]) {
    for (dst, src) in data.chunks_exact_mut(4).zip(pm.pixels()) {
        let c = src.demultiply();
        dst.copy_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
}

fn image_of(pm: &Pixmap) -> RgbaImage {
    let mut img = RgbaImage::new(pm.width(), pm.height());
    from_pixmap(pm, &mut img);
    img
}

fn paint(c: Rgba<u8>) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.0[0], c.0[1], c.0[2], c.0[3]);
    p.anti_alias = true;
    p
}

fn sky(c: Rgba<u8>) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.0[0], c.0[1], c.0[2], c.0[3])
}

/// `points`: of a rectangle or an ellipse, a corner and the size.
fn outline(shape: &str, points: &[(f32, f32)], radius: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    match (shape, points) {
        ("rect", &[(x, y), (w, h)]) => {
            let r = radius.min(w / 2.0).min(h / 2.0);
            if r > 0.0 {
                pb.move_to(x + r, y);
                pb.line_to(x + w - r, y);
                pb.quad_to(x + w, y, x + w, y + r);
                pb.line_to(x + w, y + h - r);
                pb.quad_to(x + w, y + h, x + w - r, y + h);
                pb.line_to(x + r, y + h);
                pb.quad_to(x, y + h, x, y + h - r);
                pb.line_to(x, y + r);
                pb.quad_to(x, y, x + r, y);
                pb.close();
            } else {
                pb.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
            }
        }
        ("ellipse", &[(x, y), (w, h)]) => pb.push_oval(tiny_skia::Rect::from_xywh(x, y, w, h)?),
        _ => {
            for (i, &(x, y)) in points.iter().enumerate() {
                if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            if shape == "polygon" {
                pb.close();
            }
        }
    }
    pb.finish()
}

fn draw(data: &mut [u8], (w, h): (u32, u32), path: &Path, fill: Option<Rgba<u8>>, stroke: Option<Rgba<u8>>, width: f32) -> Done<()> {
    let mut pm = to_pixmap(data, w, h)?;
    if let Some(c) = fill {
        pm.fill_path(path, &paint(c), tiny_skia::FillRule::Winding, Transform::identity(), None);
    }
    if let Some(c) = stroke {
        let s = Stroke { width, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Stroke::default() };
        pm.stroke_path(path, &paint(c), &s, Transform::identity(), None);
    }
    from_pixmap(&pm, data);
    Ok(())
}

// ---- fonts and SVG ----

/// The fonts of the system, read once.
fn fontdb() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let load = || {
    let mut d = usvg::fontdb::Database::new();
    d.load_system_fonts();
    // the generic families default to Arial/Times/Courier: use what is installed
    let has = |d: &usvg::fontdb::Database, name: &str| d.faces().any(|f| f.families.iter().any(|(n, _)| n == name));
    let pick = |d: &usvg::fontdb::Database, names: &[&str]| names.iter().find(|n| has(d, n)).map(|n| n.to_string());
    if let Some(n) = pick(&d, &["Arial", "Helvetica", "Segoe UI", "DejaVu Sans", "Liberation Sans", "Noto Sans", "Ubuntu", "Cantarell"]) {
        d.set_sans_serif_family(n);
    }
    if let Some(n) = pick(&d, &["Times New Roman", "Times", "DejaVu Serif", "Liberation Serif", "Noto Serif"]) {
        d.set_serif_family(n);
    }
    if let Some(n) = pick(&d, &["Courier New", "Consolas", "Menlo", "DejaVu Sans Mono", "Liberation Mono", "Ubuntu Mono", "Noto Sans Mono"]) {
        d.set_monospace_family(n);
    }
        Arc::new(d)
    };
    FONTS.get_or_init(load).clone()
}

/// The file of a font (.ttf, .otf), or a family: "sans-serif", "serif", "monospace" or its name.
fn font(spec: &str, bold: bool) -> Done<FontArc> {
    static LOADED: Mutex<Option<HashMap<(String, bool), FontArc>>> = Mutex::new(None);
    let key = (spec.to_string(), bold);
    if let Some(f) = LOADED.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().get(&key) {
        return Ok(f.clone());
    }
    let file = std::path::PathBuf::from(crate::system::name(spec.as_bytes()));
    let f = if file.is_file() {
        let data = std::fs::read(file).map_err(|e| format!("{spec}: {}", crate::system::reason(&e)))?;
        FontArc::try_from_vec(data).map_err(|_| format!("{spec}: it is not a font"))?
    } else {
        use usvg::fontdb::{Family, Query, Weight};
        let db = fontdb();
        let family = match spec {
            "serif" => Family::Serif,
            "monospace" => Family::Monospace,
            "sans-serif" => Family::SansSerif,
            name => Family::Name(name),
        };
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let query = |family| db.query(&Query { families: &[family], weight, ..Query::default() });
        // any font is better than none for a general family; one that was asked for by its name is that one
        let general = !matches!(family, Family::Name(_));
        let id = query(family).or_else(|| if general { db.faces().next().map(|f| f.id) } else { None });
        let id = id.ok_or_else(|| if general { "this system has no fonts: `font` can be the file of one".into() } else { format!("there is no font '{spec}', nor a file with that name") })?;
        let read = db.with_face_data(id, |data, index| ab_glyph::FontVec::try_from_vec_and_index(data.to_vec(), index).ok());
        read.flatten().map(FontArc::new).ok_or_else(|| format!("the font '{spec}' cannot be read"))?
    };
    LOADED.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().insert(key, f.clone());
    Ok(f)
}

fn svg(source: &str, w: i64, h: i64, scale: f32, background: &str) -> Done<RgbaImage> {
    let mut options = usvg::Options { fontdb: fontdb(), ..usvg::Options::default() };
    // an SVG that comes from outside does not read the files of this machine; the images that are in it are drawn
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_str(source, &options).map_err(|e| format!("it is not an SVG ({e})"))?;
    let (sw, sh) = (tree.size().width(), tree.size().height());
    let (tw, th) = match (w, h) {
        (0, 0) => (sw * scale, sh * scale),
        (w, 0) => (w as f32, sh * w as f32 / sw),
        (0, h) => (sw * h as f32 / sh, h as f32),
        (w, h) => (w as f32, h as f32),
    };
    let (w, h) = size(tw.round().max(1.0) as i64, th.round().max(1.0) as i64)?;
    let mut pm = Pixmap::new(w, h).ok_or("the image is too large")?;
    if let Some(c) = maybe(background)? {
        pm.fill(sky(c));
    }
    resvg::render(&tree, Transform::from_scale(w as f32 / sw, h as f32 / sh), &mut pm.as_mut());
    Ok(image_of(&pm))
}

fn line_width<F: Font, S: ScaleFont<F>>(sf: &S, line: &str) -> f32 {
    let mut w = 0.0;
    let mut before = None;
    for ch in line.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = before {
            w += sf.kern(p, id);
        }
        w += sf.h_advance(id);
        before = Some(id);
    }
    w
}

/// `c`, that covers a part of the pixel, over what is there.
fn blend(dst: &mut [u8], c: Rgba<u8>, cover: f32) {
    let sa = (f32::from(c.0[3]) / 255.0) * cover.clamp(0.0, 1.0);
    let da = f32::from(dst[3]) / 255.0;
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return;
    }
    for i in 0..3 {
        let v = (f32::from(c.0[i]) * sa + f32::from(dst[i]) * da * (1.0 - sa)) / oa;
        dst[i] = v.round() as u8;
    }
    dst[3] = (oa * 255.0).round() as u8;
}

struct Letters<'a> {
    size: f32,
    font: &'a str,
    bold: bool,
}

impl Letters<'_> {
    fn load(&self) -> Done<FontArc> {
        if !(self.size > 0.0 && self.size <= 10000.0) {
            return Err(format!("letters of {} pixels are not possible", self.size));
        }
        font(self.font, self.bold)
    }

    /// (x, y): the top of the lines, at the left, the center or the right.
    fn write(&self, data: &mut [u8], (w, h): (u32, u32), words: &str, (x, y): (f32, f32), c: Rgba<u8>, align: &str) -> Done<()> {
        let part = match align {
            "left" => 0.0,
            "center" => 0.5,
            "right" => 1.0,
            _ => return Err(format!("`align` is left, center or right, and not '{align}'")),
        };
        let f = self.load()?;
        let sf = f.as_scaled(PxScale::from(self.size));
        for (i, line) in words.split('\n').enumerate() {
            let mut caret = x - line_width(&sf, line) * part;
            let base = y + sf.ascent() + i as f32 * (sf.height() + sf.line_gap());
            let mut before = None;
            for ch in line.chars() {
                let id = sf.glyph_id(ch);
                if let Some(p) = before {
                    caret += sf.kern(p, id);
                }
                let g = id.with_scale_and_position(sf.scale(), ab_glyph::point(caret, base));
                caret += sf.h_advance(id);
                before = Some(id);
                let Some(og) = f.outline_glyph(g) else { continue };
                let from = og.px_bounds().min;
                og.draw(|gx, gy, cover| {
                    let (px, py) = (from.x as i64 + i64::from(gx), from.y as i64 + i64::from(gy));
                    if px >= 0 && py >= 0 && px < i64::from(w) && py < i64::from(h) {
                        let at = (py as usize * w as usize + px as usize) * 4;
                        blend(&mut data[at..at + 4], c, cover);
                    }
                });
            }
        }
        Ok(())
    }

    fn measure(&self, words: &str) -> Done<(i64, i64)> {
        let f = self.load()?;
        let sf = f.as_scaled(PxScale::from(self.size));
        let n = words.split('\n').count() as f32;
        let w = words.split('\n').map(|l| line_width(&sf, l)).fold(0.0, f32::max);
        Ok((w.ceil() as i64, (sf.height() * n + sf.line_gap() * (n - 1.0)).ceil() as i64))
    }
}

// ---- encoding ----

fn format(name: &str) -> Done<ImageFormat> {
    let ext = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
    let known = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tif", "tiff"].contains(&ext.as_str());
    ImageFormat::from_extension(&ext).filter(|_| known).ok_or_else(|| format!("'{name}' is not a format (png, jpg, webp, gif, bmp, ico, tiff)"))
}

fn encode(img: RgbaImage, format: ImageFormat, quality: u8, background: Rgba<u8>) -> Done<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    let done = if format == ImageFormat::Jpeg {
        // it has no alpha
        let flat = image::RgbImage::from_fn(img.width(), img.height(), |x, y| {
            let p = img.get_pixel(x, y).0;
            let a = u32::from(p[3]);
            let mix = |i: usize| ((u32::from(p[i]) * a + u32::from(background.0[i]) * (255 - a)) / 255) as u8;
            image::Rgb([mix(0), mix(1), mix(2)])
        });
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(&flat)
    } else {
        DynamicImage::ImageRgba8(img).write_to(&mut out, format)
    };
    done.map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn limits() -> Limits {
    let mut l = Limits::default();
    l.max_alloc = Some(MOST * 4);
    l.max_image_width = Some(65535);
    l.max_image_height = Some(65535);
    l
}

fn reader(data: &[u8]) -> Done<ImageReader<Cursor<&[u8]>>> {
    let mut r = ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    if r.format().is_none() {
        return Err("it is not an image of a known format".into());
    }
    r.limits(limits());
    Ok(r)
}

fn decode(data: &[u8]) -> Done<RgbaImage> {
    let img = reader(data)?.decode().map_err(|e| e.to_string())?;
    size(img.width().into(), img.height().into())?;
    Ok(img.into_rgba8())
}

fn adjust(img: &mut RgbaImage, f: impl Fn(f32) -> f32) {
    for p in img.pixels_mut() {
        for i in 0..3 {
            p.0[i] = f(p.0[i].into()).clamp(0.0, 255.0).round() as u8;
        }
    }
}

/// What gives another image.
fn change(mut img: RgbaImage, what: &str, n: [f64; 4], word: &str) -> Done<RgbaImage> {
    if n.iter().any(|n| !n.is_finite()) {
        return Err(format!("{what}: a number that is not finite"));
    }
    let a = n[0] as f32;
    let (w, h) = img.dimensions();
    Ok(match what {
        "resize" => {
            let (mut tw, mut th) = (n[0] as i64, n[1] as i64);
            if tw == 0 && th == 0 {
                return Err("resize: a width, a height or both".into());
            }
            if tw == 0 {
                tw = ((f64::from(w) * n[1] / f64::from(h)).round() as i64).max(1);
            }
            if th == 0 {
                th = ((f64::from(h) * n[0] / f64::from(w)).round() as i64).max(1);
            }
            let (tw, th) = size(tw, th)?;
            let (fit, filter) = word.split_once(' ').unwrap_or((word, ""));
            let filter = match filter {
                "lanczos" => FilterType::Lanczos3,
                "nearest" => FilterType::Nearest,
                "linear" => FilterType::Triangle,
                "cubic" => FilterType::CatmullRom,
                "gaussian" => FilterType::Gaussian,
                other => return Err(format!("resize: there is no filter '{other}' (nearest, linear, cubic, gaussian, lanczos)")),
            };
            match fit {
                "fill" => imageops::resize(&img, tw, th, filter),
                "contain" => DynamicImage::ImageRgba8(img).resize(tw, th, filter).into_rgba8(),
                "cover" => DynamicImage::ImageRgba8(img).resize_to_fill(tw, th, filter).into_rgba8(),
                other => return Err(format!("resize: there is no fit '{other}' (fill, contain, cover)")),
            }
        }
        "crop" => {
            let [x, y, cw, ch] = n.map(|n| n as i64);
            if x < 0 || y < 0 || cw < 1 || ch < 1 || x >= i64::from(w) || y >= i64::from(h) {
                return Err(format!("crop: {cw}x{ch} at ({x}, {y}) is outside of an image of {w}x{h}"));
            }
            let (x, y) = (x as u32, y as u32);
            imageops::crop_imm(&img, x, y, cw.min((w - x).into()) as u32, ch.min((h - y).into()) as u32).to_image()
        }
        "rotate" => match a.rem_euclid(360.0) {
            0.0 => img,
            90.0 => imageops::rotate90(&img),
            180.0 => imageops::rotate180(&img),
            270.0 => imageops::rotate270(&img),
            d => {
                let (s, c) = (d.to_radians().sin().abs(), d.to_radians().cos().abs());
                let (fw, fh) = (w as f32, h as f32);
                let (nw, nh) = size((fw * c + fh * s).ceil() as i64, (fw * s + fh * c).ceil() as i64)?;
                let mut pm = Pixmap::new(nw, nh).ok_or("the image is too large")?;
                if let Some(c) = maybe(word)? {
                    pm.fill(sky(c));
                }
                let t = Transform::from_translate(nw as f32 / 2.0, nh as f32 / 2.0).pre_rotate(d).pre_translate(-fw / 2.0, -fh / 2.0);
                let how = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
                pm.draw_pixmap(0, 0, to_pixmap(&img, w, h)?.as_ref(), &how, t, None);
                image_of(&pm)
            }
        },
        "flipH" => imageops::flip_horizontal(&img),
        "flipV" => imageops::flip_vertical(&img),
        "grayscale" => DynamicImage::ImageRgba8(img).grayscale().into_rgba8(),
        "invert" => {
            imageops::invert(&mut img);
            img
        }
        "blur" if a > 0.0 && a <= 1000.0 => imageops::fast_blur(&img, a.max(0.1)),
        "sharpen" if a > 0.0 && a <= 100.0 => imageops::unsharpen(&img, a, n[1] as i32),
        "blur" | "sharpen" => return Err(format!("{what}: {a} pixels are not possible")),
        "brightness" => {
            adjust(&mut img, |v| v + a);
            img
        }
        "contrast" => {
            let f = ((100.0 + a.clamp(-100.0, 100.0)) / 100.0).powi(2);
            adjust(&mut img, |v| ((v / 255.0 - 0.5) * f + 0.5) * 255.0);
            img
        }
        "hue" => imageops::huerotate(&img, a as i32),
        "saturate" => {
            for p in img.pixels_mut() {
                let [r, g, b] = [0, 1, 2].map(|i| f32::from(p.0[i]));
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                for i in 0..3 {
                    p.0[i] = (l + (f32::from(p.0[i]) - l) * a).clamp(0.0, 255.0).round() as u8;
                }
            }
            img
        }
        "opacity" => {
            img.pixels_mut().for_each(|p| p.0[3] = (f32::from(p.0[3]) * a.clamp(0.0, 1.0)).round() as u8);
            img
        }
        other => return Err(format!("there is no change '{other}'")),
    })
}

fn gif(frames: Vec<(RgbaImage, i64)>, loops: i64) -> Done<Vec<u8>> {
    let first = frames.first().ok_or("a GIF has one image or more")?.0.dimensions();
    let bad = |e: image::ImageError| e.to_string();
    let mut out = Vec::new();
    let mut enc = GifEncoder::new_with_speed(&mut out, 10);
    enc.set_repeat(if loops == 0 { Repeat::Infinite } else { Repeat::Finite(loops.clamp(0, 65535) as u16) }).map_err(bad)?;
    for (img, delay) in frames {
        // all of them have the size of the first one
        let img = if img.dimensions() == first { img } else { imageops::resize(&img, first.0, first.1, FilterType::Triangle) };
        enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(delay.clamp(0, 655350) as u32, 1))).map_err(bad)?;
    }
    drop(enc);
    Ok(out)
}

fn frames(data: &[u8]) -> Done<Vec<(RgbaImage, i64)>> {
    use image::ImageDecoder;
    let bad = |e: image::ImageError| e.to_string();
    let mut d = GifDecoder::new(Cursor::new(data)).map_err(bad)?;
    d.set_limits(limits()).map_err(bad)?;
    let mut out: Vec<(RgbaImage, i64)> = Vec::new();
    let mut all = 0;
    for f in d.into_frames() {
        let f = f.map_err(bad)?;
        let (n, d) = f.delay().numer_denom_ms();
        let img = f.into_buffer();
        // of all the images together: a small file can have thousands of large ones
        all += u64::from(img.width()) * u64::from(img.height());
        if all > MOST {
            return Err(format!("its images have more than {MOST} pixels"));
        }
        out.push((img, i64::from(n / d.max(1))));
    }
    Ok(out)
}

// ---- for the module ----

/// To `fogu_image_width`, `fogu_image_height` and `fogu_image_pixels`.
unsafe fn keep(done: Done<RgbaImage>) -> i64 {
    give(done.map_err(|e| format!("image: {e}")).map(|img| {
        *MADE.get() = Some(img);
        vec![Token::Null]
    }))
}
unsafe fn keep_data(done: Done<Vec<u8>>) -> i64 {
    give(done.map_err(|e| format!("image: {e}")).map(|data| {
        *DATA.get() = data;
        vec![Token::Null]
    }))
}
unsafe fn tell(done: Done<()>) -> i64 {
    give(done.map_err(|e| format!("image: {e}")).map(|()| vec![Token::Null]))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_image_width() -> i64 {
    MADE.get().as_ref().map_or(0, |i| i.width().into())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_height() -> i64 {
    MADE.get().as_ref().map_or(0, |i| i.height().into())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_pixels() -> i64 {
    bytes::new(&MADE.get().take().map(RgbaImage::into_raw).unwrap_or_default())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_data() -> i64 {
    bytes::new(&std::mem::take(DATA.get()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_image_create(w: i64, h: i64, background: Str) -> i64 {
    keep(size(w, h).and_then(|(w, h)| Ok(RgbaImage::from_pixel(w, h, color(&text(background))?))))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_decode(data: i64) -> i64 {
    let data = view(data).to_vec();
    keep(FILES.call(Effect::Reads, move || decode(&data)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_svg(source: Str, w: i64, h: i64, scale: f64, background: Str) -> i64 {
    let (source, background) = (text(source), text(background));
    keep(FILES.call(Effect::Reads, move || svg(&source, w, h, scale as f32, &background)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_info(data: i64) -> i64 {
    let read = |data| {
        let r = reader(data)?;
        let format = r.format().map_or("", |f| f.extensions_str()[0]);
        let (w, h) = r.into_dimensions().map_err(|e| e.to_string())?;
        Ok(vec![Token::List, Token::Int(w.into()), Token::Int(h.into()), Token::Text(format.into()), Token::End])
    };
    give(read(view(data)).map_err(|e: String| format!("image: {e}")))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_color(name: Str) -> i64 {
    let one = |c: Rgba<u8>| {
        let mut all = vec![Token::List];
        all.extend(c.0.iter().map(|v| Token::Int((*v).into())));
        all.push(Token::End);
        all
    };
    give(color(&text(name)).map(one).map_err(|e| format!("image: {e}")))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_change(data: i64, w: i64, h: i64, what: Str, a: f64, b: f64, c: f64, d: f64, word: Str) -> i64 {
    let (what, word) = (text(what), text(word));
    keep(of(data, w, h).and_then(|img| FILES.call(Effect::Reads, move || change(img, &what, [a, b, c, d], &word))))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_encode(data: i64, w: i64, h: i64, name: Str, quality: i64, background: Str) -> i64 {
    let (name, background) = (text(name), text(background));
    let read = || {
        let quality = u8::try_from(quality).ok().filter(|q| (1..=100).contains(q)).ok_or("the quality goes from 1 to 100")?;
        Ok((of(data, w, h)?, format(&name)?, quality, color(&background)?))
    };
    keep_data(read().and_then(|(img, format, quality, background)| FILES.call(Effect::Reads, move || encode(img, format, quality, background))))
}

// ---- drawing on the pixels of the program ----

#[no_mangle]
pub unsafe extern "C" fn fogu_image_point(x: f64, y: f64) {
    POINTS.get().push((x as f32, y as f32));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_draw(data: i64, w: i64, h: i64, shape: Str, fill: Str, stroke: Str, width: f64, radius: f64) -> i64 {
    let points = std::mem::take(POINTS.get());
    let (shape, fill, stroke) = (text(shape), text(fill), text(stroke));
    let done = || {
        let data = view_mut(data);
        let size = agrees(data, w, h)?;
        if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) || !(width >= 0.0 && width.is_finite()) || radius.is_nan() {
            return Err(format!("{shape}: a number that is not possible"));
        }
        let (fill, stroke) = (maybe(&fill)?, maybe(&stroke)?);
        // a shape with nothing in it draws nothing
        match outline(&shape, &points, radius as f32) {
            Some(path) => draw(data, size, &path, fill, stroke, width as f32),
            None => Ok(()),
        }
    };
    tell(done())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_text(data: i64, w: i64, h: i64, words: Str, x: f64, y: f64, size: f64, paint: Str, font: Str, bold: i64, align: Str) -> i64 {
    let done = || {
        let data = view_mut(data);
        let area = agrees(data, w, h)?;
        let (font, c) = (text(font), color(&text(paint))?);
        Letters { size: size as f32, font: &font, bold: bold != 0 }.write(data, area, &text(words), (x as f32, y as f32), c, &text(align))
    };
    tell(done())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_measure(words: Str, size: f64, font: Str, bold: i64) -> i64 {
    let font = text(font);
    let done = Letters { size: size as f32, font: &font, bold: bold != 0 }.measure(&text(words));
    give(done.map(|(w, h)| vec![Token::List, Token::Int(w), Token::Int(h), Token::End]).map_err(|e| format!("image: {e}")))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_paste(data: i64, w: i64, h: i64, top: i64, tw: i64, th: i64, x: i64, y: i64, opacity: f64) -> i64 {
    let done = || {
        // a copy of both: they can be the same one
        let (mut under, mut top) = (of(data, w, h)?, of(top, tw, th)?);
        if opacity < 1.0 {
            top = change(top, "opacity", [opacity, 0.0, 0.0, 0.0], "")?;
        }
        imageops::overlay(&mut under, &top, x, y);
        view_mut(data).copy_from_slice(&under);
        Ok(())
    };
    tell(done())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_clear(data: i64, w: i64, h: i64, paint: Str) -> i64 {
    let done = || {
        let data = view_mut(data);
        agrees(data, w, h)?;
        let c = color(&text(paint))?;
        data.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&c.0));
        Ok(())
    };
    tell(done())
}

// ---- GIF ----

#[no_mangle]
pub unsafe extern "C" fn fogu_image_frame(data: i64, w: i64, h: i64, delay: i64) -> i64 {
    tell(of(data, w, h).map(|img| FRAMES.get().push((img, delay))))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_image_gif(loops: i64) -> i64 {
    let all = std::mem::take(FRAMES.get());
    keep_data(FILES.call(Effect::Reads, move || gif(all, loops)))
}
/// How many images it has, or -1 and the problem: `fogu_image_next` takes each one.
#[no_mangle]
pub unsafe extern "C" fn fogu_image_frames(data: i64) -> i64 {
    let data = view(data).to_vec();
    let done = FILES.call(Effect::Reads, move || frames(&data));
    give(done.map_err(|e| format!("image: {e}")).map(|mut all| {
        let n = all.len() as i64;
        all.reverse();
        *FRAMES.get() = all;
        vec![Token::Int(n)]
    }))
}
/// The next image, to `fogu_image_width` and the others: how long it stays.
#[no_mangle]
pub unsafe extern "C" fn fogu_image_next() -> i64 {
    let Some((img, delay)) = FRAMES.get().pop() else { return 0 };
    *MADE.get() = Some(img);
    delay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        for (s, c) in [("#abc", [170, 187, 204, 255]), ("#11223380", [17, 34, 51, 128]), (" Orange ", [255, 165, 0, 255]), ("rgba(1, 2, 300, 0.5)", [1, 2, 255, 128])] {
            assert_eq!(color(s).unwrap().0, c, "{s}");
        }
        for s in ["", "#12", "#é", "rgb(1,2)", "rgb(nan,1,1)", "nope"] {
            assert!(color(s).is_err(), "{s}");
        }
    }

    #[test]
    fn an_svg_does_not_read_files() {
        let red = std::env::temp_dir().join(format!("fogu-image-{}.png", std::process::id()));
        std::fs::write(&red, encode(RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 255])), ImageFormat::Png, 90, Rgba([0; 4])).unwrap()).unwrap();
        let source = format!("<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><image href='{}' width='4' height='4'/></svg>", red.display());
        let img = svg(&source, 0, 0, 1.0, "").unwrap();
        let _ = std::fs::remove_file(&red);
        assert_eq!(img.get_pixel(2, 2).0, [0, 0, 0, 0]);
    }

    #[test]
    fn sizes() {
        assert!(size(0, 1).is_err() && size(65536, 1).is_err() && size(65535, 65535).is_err() && size(16384, 16384).is_ok());
    }
}
