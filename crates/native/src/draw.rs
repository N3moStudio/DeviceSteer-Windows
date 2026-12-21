//! Rasterize the controls only when the layout or UI state changes.
use crate::layout::Box2;
use ab_glyph::{Font, FontRef, ScaleFont, VariableFont, point};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

pub const MINT: u32 = 0x73ead3;
pub const WHITE: u32 = 0xf2f6fc;
pub const DIM: u32 = 0xa5a5ae;
pub const LINE: u32 = 0x303035;
pub const BASE: u32 = 0x101013;
pub const SIDE: u32 = 0x19191d;
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0., 1.);
    let c = |k: u32| {
        ((((a >> k) & 255) as f32 * (1. - t) + ((b >> k) & 255) as f32 * t).round() as u32) << k
    };
    c(16) | c(8) | c(0)
}
// Apply theme colors at the point of drawing the app chrome. The decoder,
// device content, app logo and exported media never go through this palette.
thread_local! {static LIGHT:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};}
pub fn set_light(on: bool) {
    LIGHT.set(on);
}
pub fn light() -> bool {
    LIGHT.get()
}
thread_local! {static STYLE:std::cell::Cell<(u8,bool)>=const {std::cell::Cell::new((0,false))};}
pub fn set_accent(index: u8, black: bool) {
    STYLE.set((index.min(4), black));
}
pub fn swatch(index: u8) -> u32 {
    // Separate these values from semantic UI colors so swatches keep their own hue.
    let colors = if light() {
        [0x006b60, 0x145f95, 0x6140ad, 0x9e335d, 0x875100]
    } else {
        [0x73ead2, 0x82caff, 0xc1a4ff, 0xff9fc4, 0xffcf78]
    };
    colors[index.min(4) as usize]
}
fn palette(c: u32) -> u32 {
    let (index, black) = STYLE.get();
    if black && !light() {
        match c {
            BASE => return 0,
            SIDE | 0x17171b => return 0x0c0c0f,
            _ => {}
        }
    }
    if index != 0 {
        let accent = swatch(index);
        let base = if light() { 0xffffff } else { BASE };
        match c {
            MINT => return accent,
            0x9ff5de | 0x89f3df => return mix(accent, if light() { 0 } else { 0xffffff }, 0.16),
            0x193c37 | 0x163b39 | 0x183438 | 0x1a3c36 | 0x172f32 | 0x203634 | 0x203d38
            | 0x203d39 | 0x20403f | 0x24433e | 0x233f3c | 0x152e2c => {
                return mix(base, accent, 0.17);
            }
            0x265249 | 0x254a45 | 0x2d615e | 0x466d65 => return mix(base, accent, 0.3),
            _ => {}
        }
    }
    if !light() {
        return c;
    }
    match c {
        BASE => 0xf4f6fa,
        SIDE | 0x17171b | 0x1b1b20 | 0x1c1c22 => 0xffffff,
        LINE | 0x41424a | 0x424248 => 0xd5dbe5,
        WHITE => 0x142036,
        DIM => 0x526176,
        MINT => 0x006b60,
        0x06221e | 0x101d1b => 0xffffff,
        0x29292f | 0x26262c | 0x27272e | 0x303037 | 0x35353e | 0x2b2b33 => 0xe6ebf2,
        0x193c37 | 0x163b39 | 0x183438 | 0x1a3c36 | 0x172f32 | 0x203634 | 0x203d38 | 0x203d39
        | 0x20403f | 0x24433e | 0x233f3c | 0x152e2c => 0xd3f2ec,
        0x265249 | 0x254a45 | 0x2d615e => 0xb6e4dc,
        0x466d65 | 0x44444e => 0xb1bdc9,
        0x686871 | 0x74747d | 0x8d8d99 | 0x93939c => 0x708094,
        0x352129 | 0x3b232c | 0x542733 | 0x572633 => 0xffe5e9,
        0xff676f | 0xff858b | 0xff858c | 0xff969e | 0xff868d => 0xb41a3c,
        0xffca89 => 0x925200,
        0xada9ff => 0x594cbb,
        0x82bcff => 0x235fa4,
        0x1b232e | 0x24313c | 0x283646 => 0xe0edf9,
        0x9ff5de | 0x89f3df => 0x005b4e,
        0xc8c8d0 | 0xb1cecc => 0x3d5064,
        // Interpolated dark badges should also have a pale background.
        _ if (c >> 16) < 55 && ((c >> 8) & 255) < 65 && (c & 255) < 76 && c != 0x030304 => 0xe3edf1,
        _ => c,
    }
}
fn color(c: u32) -> Color {
    let c = palette(c);
    Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)
}
pub struct Canvas {
    pub p: Pixmap,
    pub s: f32,
    // Physical offset into the host window for a small control repaint.
    origin: [f32; 2],
    fonts: [FontRef<'static>; 2],
}
impl Canvas {
    pub fn new(width: u32, height: u32, s: f32) -> Self {
        let mut normal = FontRef::try_from_slice(include_bytes!("../assets/Inter.ttf")).unwrap();
        normal.set_variation(b"wght", 465.);
        let mut bold = normal.clone();
        bold.set_variation(b"wght", 655.);
        let mut p = Pixmap::new(width, height).unwrap();
        p.fill(color(BASE));
        Self {
            p,
            s,
            origin: [0.; 2],
            fonts: [normal, bold],
        }
    }
    // GDI reads synchronously. Reuse the backing bytes only for the duration
    // of an interactive resize, clearing every pixel before drawing again.
    #[cfg(any(windows, test))]
    pub fn resized(mut self, width: u32, height: u32, s: f32) -> Self {
        let mut bytes = self.p.take();
        bytes.resize(width as usize * height as usize * 4, 0);
        self.p =
            Pixmap::from_vec(bytes, tiny_skia::IntSize::from_wh(width, height).unwrap()).unwrap();
        self.p.fill(color(BASE));
        self.s = s;
        self
    }
    #[cfg(any(windows, test))]
    pub fn offset(&mut self, x: i32, y: i32) {
        self.origin = [x as f32, y as f32];
    }
    fn render(&mut self, path: &Path, c: u32, line: f32) {
        let [x, y] = self.origin;
        let b = path.bounds();
        if (b.bottom() + line) * self.s < y
            || (b.right() + line) * self.s < x
            || (b.top() - line) * self.s > y + self.p.height() as f32
            || (b.left() - line) * self.s > x + self.p.width() as f32
        {
            return;
        }
        let mut p = Paint::default();
        p.set_color(color(c));
        let t = Transform::from_row(self.s, 0., 0., self.s, -x, -y);
        if line == 0. {
            self.p.fill_path(path, &p, FillRule::Winding, t, None);
        } else {
            self.p.stroke_path(
                path,
                &p,
                &Stroke {
                    width: line,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                },
                t,
                None,
            );
        }
    }
    pub fn rect(&mut self, Box2(x, y, w, h): Box2, r: f32, c: u32) {
        if w <= 0. || h <= 0. {
            return;
        }
        let r = r.min(w * 0.5).min(h * 0.5);
        let b = r * 0.448;
        let mut p = PathBuilder::new();
        p.move_to(x + r, y);
        p.line_to(x + w - r, y);
        p.cubic_to(x + w - b, y, x + w, y + b, x + w, y + r);
        p.line_to(x + w, y + h - r);
        p.cubic_to(x + w, y + h - b, x + w - b, y + h, x + w - r, y + h);
        p.line_to(x + r, y + h);
        p.cubic_to(x + b, y + h, x, y + h - b, x, y + h - r);
        p.line_to(x, y + r);
        p.cubic_to(x, y + b, x + b, y, x + r, y);
        p.close();
        self.render(&p.finish().unwrap(), c, 0.);
    }
    pub fn circle(&mut self, x: f32, y: f32, r: f32, c: u32, l: f32) {
        if let Some(p) = PathBuilder::from_circle(x, y, r) {
            self.render(&p, c, l)
        }
    }
    pub fn line(&mut self, points: &[(f32, f32)], c: u32, l: f32) {
        let mut p = PathBuilder::new();
        p.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            p.line_to(x, y)
        }
        if let Some(p) = p.finish() {
            self.render(&p, c, l)
        }
    }
    pub fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let f = &self.fonts[bold as usize];
        let scaled = f.as_scaled(size * f.height_unscaled() / f.units_per_em().unwrap());
        text.chars()
            .map(|ch| scaled.h_advance(f.glyph_id(ch)))
            .sum()
    }
    pub fn text(&mut self, x: f32, y: f32, text: &str, size: f32, c: u32, bold: bool) {
        let f = &self.fonts[bold as usize];
        let s = size * self.s * f.height_unscaled() / f.units_per_em().unwrap();
        let scaled = f.as_scaled(s);
        let mut pen = x * self.s - self.origin[0];
        let base = (y * self.s + size * self.s * 0.36).round() - self.origin[1];
        if base + s < 0. || base - s > self.p.height() as f32 || pen - s > self.p.width() as f32 {
            return;
        }
        let width = self.p.width() as i32;
        let height = self.p.height() as i32;
        let pixels = self.p.data_mut();
        let c = palette(c);
        let rgb = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
        for ch in text.chars() {
            let id = f.glyph_id(ch);
            let advance = scaled.h_advance(id);
            if pen - s > width as f32 {
                break;
            }
            if pen + advance + s >= 0.
                && let Some(g) = f.outline_glyph(id.with_scale_and_position(s, point(pen, base)))
            {
                let b = g.px_bounds().min;
                g.draw(|dx, dy, a| {
                    let i = b.x as i32 + dx as i32;
                    let j = b.y as i32 + dy as i32;
                    if (0..width).contains(&i) && (0..height).contains(&j) {
                        let k = ((j * width + i) * 4) as usize;
                        for m in 0..3 {
                            pixels[k + m] =
                                (rgb[m] as f32 * a + pixels[k + m] as f32 * (1. - a)).round() as u8;
                        }
                    }
                });
            }
            pen += advance;
        }
    }
    pub fn center(&mut self, x: f32, y: f32, text: &str, size: f32, c: u32, bold: bool) {
        self.text(
            x - self.width(text, size, bold) * 0.5,
            y,
            text,
            size,
            c,
            bold,
        );
    }
    pub fn fit(&mut self, b: Box2, t: &str, size: f32, c: u32, bold: bool) {
        let f = &self.fonts[bold as usize];
        let scaled = f.as_scaled(size * f.height_unscaled() / f.units_per_em().unwrap());
        let ellipsis = scaled.h_advance(f.glyph_id('…'));
        let mut width = 0.;
        let mut last = 0;
        for (i, (at, ch)) in t.char_indices().enumerate() {
            width += scaled.h_advance(f.glyph_id(ch));
            if width > b.2 || i == 140 {
                if ellipsis <= b.2 {
                    self.text(b.0, b.1, &format!("{}…", &t[..last]), size, c, bold);
                }
                return;
            }
            if width + ellipsis <= b.2 {
                last = at + ch.len_utf8();
            }
        }
        self.text(b.0, b.1, t, size, c, bold);
    }
    pub fn wrap(&mut self, b: Box2, text: &str, size: f32, c: u32) {
        let mut y = b.1;
        let mut buf = String::new();
        for word in text.split_whitespace() {
            if self.width(&buf, size, false) + self.width(word, size, false) > b.2
                && !buf.is_empty()
            {
                self.center(b.0, y, buf.trim(), size, c, false);
                y += size * 1.5;
                buf.clear();
            }
            if y > b.1 + b.3 {
                return;
            }
            for ch in word.chars().take(750) {
                buf.push(ch);
                if self.width(&buf, size, false) > b.2 {
                    buf.pop();
                    self.center(b.0, y, &buf, size, c, false);
                    buf.clear();
                    buf.push(ch);
                    y += size * 1.5;
                    if y > b.1 + b.3 {
                        return;
                    }
                }
            }
            buf.push(' ');
        }
        self.center(b.0, y, buf.trim(), size, c, false);
    }
    pub fn brand(&mut self, x: f32, y: f32, width: f32) {
        static BRAND: std::sync::OnceLock<Pixmap> = std::sync::OnceLock::new();
        let img = BRAND
            .get_or_init(|| Pixmap::decode_png(include_bytes!("../assets/icon-64.png")).unwrap());
        let scale = width * self.s / img.width() as f32;
        let paint = tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        self.p.draw_pixmap(
            0,
            0,
            img.as_ref(),
            &paint,
            Transform::from_row(
                scale,
                0.,
                0.,
                scale,
                x * self.s - self.origin[0],
                y * self.s - self.origin[1],
            ),
            None,
        );
    }
    // The same 148-point patch is used for the initial paint and timer ticks.
    pub fn clear(&mut self) {
        self.p.fill(color(BASE));
    }
    pub fn discovery(&mut self, x: f32, y: f32, phase: f32) {
        use std::f32::consts::TAU;
        for i in [0., 0.5] {
            let t = (phase + i).fract();
            self.circle(
                x,
                y,
                36. + t * 35.,
                mix(BASE, MINT, (1. - t).powi(2) * 0.36),
                1.4,
            );
        }
        self.circle(x, y, 36., 0x152e2c, 0.);
        self.circle(x, y, 36., 0x254a45, 1.3);
        let point = |r: f32, theta: f32| (x + r * theta.cos(), y + r * theta.sin());
        for j in 0..24 {
            let q = j as f32 / 24.;
            let a = (phase + q * 0.24 - 0.28) * TAU;
            self.line(
                &[point(36., a), point(36., a + 0.066)],
                mix(0x254a45, MINT, q),
                2.,
            );
        }
        let (dx, dy) = point(36., (phase - 0.04) * TAU);
        self.circle(dx, dy, 2.5, MINT, 0.);
        for (j, r) in [10., 17., 24.].into_iter().enumerate() {
            let mut path = [(0., 0.); 17];
            for (k, p) in path.iter_mut().enumerate() {
                *p = point(r, (0.633 + 0.234 * k as f32 / 16.) * TAU);
                p.1 += 9.;
            }
            let light = 0.72 + 0.28 * (TAU * phase - j as f32 * 0.85).cos();
            self.line(&path, mix(0x35726b, MINT, light), 2.7);
        }
        self.circle(x, y + 9., 2.2, MINT, 0.);
    }

    pub fn icon(&mut self, x: f32, y: f32, n: &str, c: u32) {
        if n == "settings" {
            let mut ring = Vec::with_capacity(49);
            for i in 0..=48 {
                let a = (i as f32 - 1.) * std::f32::consts::TAU / 48.;
                let r = if i % 6 < 3 { 10. } else { 7.6 };
                ring.push((x + r * a.cos(), y + r * a.sin()));
            }
            self.line(&ring, c, 1.7);
            self.circle(x, y, 3.25, c, 1.7);
            return;
        }
        let lines: &[&[(i8, i8)]] = match n {
            "study" => &[
                &[
                    (-10, -7),
                    (-5, -7),
                    (0, -5),
                    (5, -7),
                    (10, -7),
                    (10, 6),
                    (5, 6),
                    (0, 8),
                    (-5, 6),
                    (-10, 6),
                    (-10, -7),
                ],
                &[(0, -5), (0, 8)],
            ],
            "share" => &[
                &[(-5, -2), (-9, -2), (-9, 9), (9, 9), (9, -2), (5, -2)],
                &[(0, 3), (0, -10)],
                &[(-4, -6), (0, -10), (4, -6)],
            ],
            "edit" => &[
                &[(-8, 8), (-7, 3), (5, -9), (9, -5), (-3, 7), (-8, 8)],
                &[(2, -6), (6, -2)],
                &[(2, 8), (9, 8)],
            ],
            "pin" => &[
                &[
                    (-3, -7),
                    (1, -11),
                    (10, -2),
                    (6, 2),
                    (5, 1),
                    (0, 6),
                    (0, 9),
                    (-9, 0),
                    (-6, 0),
                    (-1, -5),
                    (-3, -7),
                ],
                &[(-4, 4), (-10, 10)],
            ],
            "sidebars" => &[
                &[(-4, -9), (4, -9), (4, 9), (-4, 9), (-4, -9)],
                &[(-9, -6), (-9, 6)],
                &[(9, -6), (9, 6)],
            ],
            "pane" => &[
                &[(-9, -7), (9, -7), (9, 7), (-9, 7), (-9, -7)],
                &[(-3, -7), (-3, 7)],
            ],
            "next" => &[&[(-2, -4), (2, 0), (-2, 4)]],
            "back" => &[&[(3, -7), (-4, 0), (3, 7)]],
            "fit" => &[
                &[(-9, -8), (-9, 8)],
                &[(9, -8), (9, 8)],
                &[(-2, -4), (-6, 0), (-2, 4)],
                &[(2, -4), (6, 0), (2, 4)],
            ],
            "phone-keys" => &[
                &[(-6, -9), (6, -9), (6, 9), (-6, 9), (-6, -9)],
                &[(-2, 6), (2, 6)],
            ],
            "minimize" => &[&[(-8, 0), (8, 0)]],
            "expand" => &[
                &[(-3, -8), (-8, -8), (-8, -3)],
                &[(3, -8), (8, -8), (8, -3)],
                &[(-3, 8), (-8, 8), (-8, 3)],
                &[(3, 8), (8, 8), (8, 3)],
                &[(-8, -8), (-3, -3)],
                &[(8, 8), (3, 3)],
            ],
            "switcher" => &[
                &[(-4, -5), (9, -5), (9, 8), (-4, 8), (-4, -5)],
                &[(-9, 4), (-9, -9), (5, -9)],
            ],
            "float" => &[
                &[(8, -1), (8, -8), (-9, -8), (-9, 6), (-3, 6)],
                &[(-1, 0), (10, 0), (10, 8), (-1, 8), (-1, 0)],
            ],
            "power" => &[
                &[(0, -10), (0, -1)],
                &[
                    (-5, -7),
                    (-8, -4),
                    (-9, 0),
                    (-8, 4),
                    (-5, 7),
                    (-2, 8),
                    (2, 8),
                    (5, 7),
                    (8, 4),
                    (9, 0),
                    (8, -4),
                    (5, -7),
                ],
            ],
            "home" => &[
                &[(-9, -1), (0, -9), (9, -1)],
                &[
                    (-7, -2),
                    (-7, 7),
                    (-2, 7),
                    (-2, 2),
                    (2, 2),
                    (2, 7),
                    (7, 7),
                    (7, -2),
                ],
            ],
            "lock" => &[
                &[(-7, -1), (7, -1), (7, 8), (-7, 8), (-7, -1)],
                &[(-4, -1), (-4, -6), (-2, -8), (2, -8), (4, -6), (4, -1)],
                &[(0, 3), (0, 4)],
            ],
            "speaker" | "vol-" | "vol+" => &[&[
                (-9, -3),
                (-5, -3),
                (0, -7),
                (0, 7),
                (-5, 3),
                (-9, 3),
                (-9, -3),
            ]],
            "keyboard" => &[
                &[(-10, -7), (10, -7), (10, 7), (-10, 7), (-10, -7)],
                &[(-4, 4), (4, 4)],
            ],
            "dock" => &[
                &[(-8, -8), (8, -8), (8, 8), (-8, 8), (-8, -8)],
                &[(3, -8), (3, 8)],
            ],
            "usb" => &[
                &[(0, 9), (0, 4), (-5, -1), (-5, -4)],
                &[(0, 4), (0, -9)],
                &[(-2, -7), (0, -9), (2, -7)],
                &[(0, 1), (5, -3), (5, -5)],
            ],
            "wifi" => &[
                &[(-9, -3), (-6, -5), (-3, -6), (3, -6), (6, -5), (9, -3)],
                &[(-6, 1), (-3, -1), (3, -1), (6, 1)],
                &[(-3, 4), (0, 3), (3, 4)],
            ],
            "refresh" => &[
                &[
                    (7, -2),
                    (5, -6),
                    (1, -8),
                    (-4, -7),
                    (-7, -4),
                    (-8, 0),
                    (-6, 5),
                    (-2, 8),
                    (3, 7),
                    (6, 5),
                ],
                &[(8, -7), (8, -1), (2, -1)],
            ],
            "start" => &[
                &[(-8, 4), (-8, -6), (8, -6), (8, 4)],
                &[(-4, 7), (0, 3), (4, 7), (-4, 7)],
            ],
            "leaf" => &[
                &[
                    (-6, 5),
                    (-7, 1),
                    (-6, -3),
                    (-3, -5),
                    (3, -6),
                    (8, -9),
                    (8, -2),
                    (6, 4),
                    (2, 7),
                    (-3, 7),
                    (-6, 5),
                ],
                &[(-9, 9), (3, -2)],
            ],
            _ => &[],
        };
        for line in lines {
            let mut p = PathBuilder::new();
            for (i, (dx, dy)) in line.iter().enumerate() {
                let (a, b) = (x + *dx as f32, y + *dy as f32);
                if i == 0 {
                    p.move_to(a, b)
                } else {
                    p.line_to(a, b)
                }
            }
            self.render(&p.finish().unwrap(), c, 1.65);
        }
        match n {
            "keyboard" => {
                for i in -2..=2 {
                    for j in [-3, 0] {
                        self.circle(x + i as f32 * 3.4, y + j as f32, 0.75, c, 0.)
                    }
                }
            }
            "vol+" | "vol-" => {
                self.line(&[(x + 4., y), (x + 10., y)], c, 1.65);
                if n == "vol+" {
                    self.line(&[(x + 7., y - 3.), (x + 7., y + 3.)], c, 1.65);
                }
            }
            "speaker" => {
                for (dx, r) in [(4., 3.6), (7., 6.6)] {
                    let mut wave = PathBuilder::new();
                    wave.move_to(x + dx, y - r);
                    wave.quad_to(x + dx + r * 0.85, y, x + dx, y + r);
                    self.render(&wave.finish().unwrap(), c, 1.65);
                }
            }
            "usb" => {
                self.circle(x - 5., y - 4., 1.5, c, 0.);
                self.rect(Box2(x + 3.5, y - 6., 3., 3.), 0.3, c);
                self.circle(x, y + 8., 2., c, 0.)
            }
            "wifi" => self.circle(x, y + 7., 1.2, c, 0.),
            "control-center" => {
                for (dy, offset) in [(-5., -4.), (5., 4.)] {
                    self.line(&[(x - 9., y + dy), (x + offset - 3., y + dy)], c, 1.7);
                    self.line(&[(x + offset + 3., y + dy), (x + 9., y + dy)], c, 1.7);
                    self.circle(x + offset, y + dy, 3., c, 1.7);
                }
            }
            "alerts" => {
                self.line(
                    &[
                        (x - 8., y + 5.),
                        (x - 6., y + 1.),
                        (x - 6., y - 3.),
                        (x - 5., y - 6.),
                        (x - 2., y - 8.),
                        (x + 2., y - 8.),
                        (x + 5., y - 6.),
                        (x + 6., y - 3.),
                        (x + 6., y + 1.),
                        (x + 8., y + 5.),
                        (x - 8., y + 5.),
                    ],
                    c,
                    1.65,
                );
                self.line(
                    &[
                        (x - 2., y + 8.),
                        (x - 1., y + 9.),
                        (x + 1., y + 9.),
                        (x + 2., y + 8.),
                    ],
                    c,
                    1.65,
                );
            }
            "view" => {
                let mut p = PathBuilder::new();
                p.move_to(x - 10., y);
                p.cubic_to(x - 4., y - 9., x + 4., y - 9., x + 10., y);
                p.cubic_to(x + 4., y + 9., x - 4., y + 9., x - 10., y);
                self.render(&p.finish().unwrap(), c, 1.6);
                self.circle(x, y, 3., c, 1.6);
            }
            "record" | "finish" => {
                self.circle(x, y, 9., c, 1.6);
                if n == "record" {
                    self.circle(x, y, 5., c, 0.);
                } else {
                    self.rect(Box2(x - 4., y - 4., 8., 8.), 1.5, c);
                }
            }
            "tools" => {
                for dx in [-6., 0., 6.] {
                    self.circle(x + dx, y, 1.7, c, 0.)
                }
            }
            "camera" => {
                self.line(
                    &[
                        (x - 9., y - 5.),
                        (x - 4., y - 5.),
                        (x - 2.5, y - 8.),
                        (x + 2.5, y - 8.),
                        (x + 4., y - 5.),
                        (x + 9., y - 5.),
                        (x + 9., y + 7.),
                        (x - 9., y + 7.),
                        (x - 9., y - 5.),
                    ],
                    c,
                    1.55,
                );
                self.circle(x, y + 1., 3.5, c, 1.45);
            }
            "stop" => self.rect(Box2(x - 5., y - 5., 10., 10.), 2., c),
            _ => {}
        }
    }
    // An original layered glass wallpaper for the offline device illustration.
    pub fn phone(&mut self, Box2(x, y, w, h): Box2) {
        let r = w * 0.193;
        for (t, c) in [
            (0.044, 0x546775),
            (0.037, 0xb7cbd6),
            (0.031, 0x3a444c),
            (0.026, 0x03070a),
        ] {
            let d = w * t;
            self.rect(Box2(x - d, y - d, w + d * 2., h + d * 2.), r + d, c);
        }
        let s = self.s;
        let stride = self.p.width();
        let height = self.p.height();
        let pixels = self.p.data_mut();
        for j in (y * s).max(0.) as u32..(((y + h) * s).ceil() as u32).min(height) {
            let v = ((j as f32 + 0.5) / s - y) / h;
            for i in (x * s).max(0.) as u32..(((x + w) * s).ceil() as u32).min(stride) {
                let u = ((i as f32 + 0.5) / s - x) / w;
                let rx = ((u - 0.5).abs() * w - w * 0.5 + r).max(0.);
                let ry = ((v - 0.5).abs() * h - h * 0.5 + r).max(0.);
                if rx * rx + ry * ry > r * r {
                    continue;
                }
                let mut col = mix(0x21477d, 0x071236, v * 2. + u * 0.3);
                for (a, k, shift, hi, mid, low) in [
                    (0.07, 0.36, 0.8, 0x4fa8ff, 0x1964b3, 0x061c3a),
                    (0.21, 0.47, 0.91, 0x94ffec, 0x18cdbc, 0x0c375b),
                    (0.39, 0.38, 1.06, 0xd3fff6, 0x33e6e2, 0x145598),
                    (0.55, 0.43, 0.14, 0x7398ff, 0x4347a1, 0x121332),
                    (0.66, 0.36, 0.04, 0xcdabff, 0x7e6bda, 0x232570),
                    (0.78, 0.36, -0.05, 0xa1cbff, 0x3957bb, 0x081339),
                ] {
                    let d =
                        v - a - k * (u - shift) * (u - shift) + 0.043 * (u * 5. + a * 10.).sin();
                    if d > 0. {
                        let grad = mix(hi, mid, (d * 24.).sqrt());
                        col = mix(
                            grad,
                            low,
                            (d * 4. + 0.26 * (u * 4. + v * 3.).sin()).clamp(0., 1.),
                        );
                    }
                }
                let off = ((j * stride + i) * 4) as usize;
                pixels[off..off + 3].copy_from_slice(&[
                    (col >> 16) as u8,
                    (col >> 8) as u8,
                    col as u8,
                ]);
            }
        }
        if w > 70. {
            self.rect(
                Box2(x + w * 0.355, y + w * 0.038, w * 0.29, w * 0.079),
                w * 0.05,
                0x03050a,
            );
            self.circle(x + w * 0.6, y + w * 0.076, w * 0.019, 0x142138, 0.);
            self.rect(
                Box2(x + w * 0.33, y + h - w * 0.05, w * 0.34, w * 0.012),
                2.,
                WHITE,
            );
        }
    }
}
