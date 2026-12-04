use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermTheme {
    pub is_light: bool,
    pub bg: (u8, u8, u8),
    pub fg: (u8, u8, u8),
    pub cursor: (u8, u8, u8),
    pub ansi: [(u8, u8, u8); 16],
}

impl TermTheme {
    /// Gruvbox Soft Dark ("Inkstone") terminal palette.
    pub fn gruvbox_dark() -> Self {
        Self {
            is_light: false,
            bg: (40, 38, 36),       // #282624
            fg: (235, 219, 178),    // #ebdbb2
            cursor: (125, 174, 163), // #7daea3
            ansi: [
                (40, 38, 36),
                (234, 105, 98),
                (142, 192, 124),
                (216, 166, 87),
                (125, 174, 163),
                (211, 134, 155),
                (137, 180, 130),
                (213, 196, 161),
                (124, 111, 100),
                (242, 129, 119),
                (169, 182, 101),
                (231, 184, 107),
                (149, 194, 184),
                (221, 154, 175),
                (156, 200, 150),
                (242, 229, 188),
            ],
        }
    }

    /// Gruvbox Soft Light ("Xuan Paper") terminal palette.
    pub fn gruvbox_light() -> Self {
        Self {
            is_light: true,
            bg: (242, 232, 207),    // #f2e8cf
            fg: (60, 56, 54),       // #3c3836
            cursor: (69, 123, 122), // #457b7a
            ansi: [
                (60, 56, 54),
                (188, 63, 47),
                (66, 123, 88),
                (181, 118, 20),
                (69, 123, 122),
                (143, 63, 113),
                (66, 123, 88),
                (124, 111, 100),
                (146, 131, 116),
                (193, 74, 74),
                (108, 120, 46),
                (180, 113, 9),
                (69, 112, 122),
                (148, 94, 128),
                (76, 122, 93),
                (40, 38, 36),
            ],
        }
    }

    pub fn bg_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.bg.0, self.bg.1, self.bg.2)
    }

    pub fn fg_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.fg.0, self.fg.1, self.fg.2)
    }

    pub fn cursor_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.cursor.0, self.cursor.1, self.cursor.2)
    }

    pub fn resolve(&self, color: Color) -> (u8, u8, u8) {
        match color {
            Color::Spec(Rgb { r, g, b }) => (r, g, b),
            Color::Named(named) => self.named(named),
            Color::Indexed(idx) => self.indexed(idx),
        }
    }

    fn named(&self, named: NamedColor) -> (u8, u8, u8) {
        match named {
            NamedColor::Black | NamedColor::DimBlack => self.ansi[0],
            NamedColor::Red | NamedColor::DimRed => self.ansi[1],
            NamedColor::Green | NamedColor::DimGreen => self.ansi[2],
            NamedColor::Yellow | NamedColor::DimYellow => self.ansi[3],
            NamedColor::Blue | NamedColor::DimBlue => self.ansi[4],
            NamedColor::Magenta | NamedColor::DimMagenta => self.ansi[5],
            NamedColor::Cyan | NamedColor::DimCyan => self.ansi[6],
            NamedColor::White | NamedColor::DimWhite => self.ansi[7],
            NamedColor::BrightBlack => self.ansi[8],
            NamedColor::BrightRed => self.ansi[9],
            NamedColor::BrightGreen => self.ansi[10],
            NamedColor::BrightYellow => self.ansi[11],
            NamedColor::BrightBlue => self.ansi[12],
            NamedColor::BrightMagenta => self.ansi[13],
            NamedColor::BrightCyan => self.ansi[14],
            NamedColor::BrightWhite => self.ansi[15],
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                self.fg
            }
            NamedColor::Background => self.bg,
            NamedColor::Cursor => self.cursor,
        }
    }

    fn indexed(&self, idx: u8) -> (u8, u8, u8) {
        match idx {
            0..=15 => self.ansi[idx as usize],
            16..=231 => {
                let n = idx - 16;
                let r = n / 36;
                let g = (n % 36) / 6;
                let b = n % 6;
                let map = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
                (map(r), map(g), map(b))
            }
            232..=255 => {
                let v = 8 + (idx - 232) * 10;
                (v, v, v)
            }
        }
    }
}

#[inline]
pub fn rgb_to_rgba(r: u8, g: u8, b: u8) -> Rgba {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}
