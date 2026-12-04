use gpui::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ColorRgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ColorRgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }

    #[inline]
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * t).round() as u8,
            g: (self.g as f32 * inv + other.g as f32 * t).round() as u8,
            b: (self.b as f32 * inv + other.b as f32 * t).round() as u8,
        }
    }

    #[inline]
    pub fn to_rgba(self) -> Rgba {
        Rgba {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Cell {
    pub ch: char,
    pub fg: ColorRgb,
    pub bg: Option<ColorRgb>,
    pub bold: bool,
    pub z: f32,
}

impl Cell {
    pub const fn empty() -> Self {
        Self {
            ch: ' ',
            fg: ColorRgb::new(200, 210, 220),
            bg: None,
            bold: false,
            z: f32::NEG_INFINITY,
        }
    }
}

/// Clickable region in cell coordinates mapped to a `herdr-core` terminal address.
#[derive(Debug, Clone)]
pub struct HitTarget {
    pub address: String,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub priority: f32,
}

impl HitTarget {
    pub fn contains(&self, col: f32, row: f32) -> bool {
        col >= self.x0 && col <= self.x1 && row >= self.y0 && row <= self.y1
    }
}

/// Pre-allocated, zero-churn 2D ASCII character buffer with z-ordering.
pub struct AsciiGrid {
    pub cols: usize,
    pub rows: usize,
    pub bg_color: ColorRgb,
    cells: Vec<Cell>,
}

impl AsciiGrid {
    pub fn new(cols: usize, rows: usize, bg_color: ColorRgb) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            cols,
            rows,
            bg_color,
            cells: vec![Cell::empty(); cols * rows],
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if self.cols == cols && self.rows == rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.cells.resize(cols * rows, Cell::empty());
    }

    pub fn clear(&mut self, bg_color: ColorRgb) {
        self.bg_color = bg_color;
        for c in &mut self.cells {
            *c = Cell::empty();
        }
    }

    #[inline]
    pub fn put(
        &mut self,
        x: f32,
        y: f32,
        z: f32,
        ch: char,
        fg: ColorRgb,
        bg: Option<ColorRgb>,
        bold: bool,
    ) {
        let xi = x.floor() as isize;
        let yi = y.floor() as isize;
        if xi < 0 || yi < 0 || xi >= self.cols as isize || yi >= self.rows as isize {
            return;
        }
        let idx = yi as usize * self.cols + xi as usize;
        if self.cells[idx].z <= z {
            self.cells[idx] = Cell {
                ch,
                fg,
                bg,
                bold,
                z,
            };
        }
    }

    pub fn put_text(
        &mut self,
        x: isize,
        y: isize,
        z: f32,
        text: &str,
        fg: ColorRgb,
        bg: Option<ColorRgb>,
        bold: bool,
    ) {
        if y < 0 || y >= self.rows as isize {
            return;
        }
        let mut cx = x;
        for ch in text.chars() {
            if cx >= self.cols as isize {
                break;
            }
            if cx >= 0 {
                let idx = y as usize * self.cols + cx as usize;
                if self.cells[idx].z <= z {
                    self.cells[idx] = Cell {
                        ch,
                        fg,
                        bg,
                        bold,
                        z,
                    };
                }
            }
            cx += 1;
        }
    }

    #[inline]
    pub fn row_slice(&self, row: usize) -> &[Cell] {
        let start = row * self.cols;
        &self.cells[start..start + self.cols]
    }
}

/// Deterministic fast hash in `[0.0, 1.0)`.
#[inline]
pub fn hash01(mut a: u32, b: u32) -> f32 {
    a ^= b.wrapping_mul(0x9e37_79b9);
    a = a.wrapping_mul(0x85eb_ca6b);
    a ^= a >> 13;
    a = a.wrapping_mul(0xc2b2_ae35);
    a ^= a >> 16;
    (a % 10_000) as f32 / 10_000.0
}

pub fn str_seed(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}
