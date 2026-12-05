use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermTheme {
    pub bg: (u8, u8, u8),
    pub fg: (u8, u8, u8),
    pub cursor: (u8, u8, u8),
    pub ansi: [(u8, u8, u8); 16],
}

impl TermTheme {
    /// Moonlit Jade Pond (月影碧池) terminal palette.
    pub fn moonlit_jade() -> Self {
        Self {
            bg: (22, 34, 37),        // #162225
            fg: (234, 226, 207),     // #eae2cf
            cursor: (130, 196, 186), // #82c4ba
            ansi: [
                (22, 34, 37),
                (238, 110, 102),
                (142, 200, 140),
                (226, 178, 92),
                (130, 196, 186),
                (224, 150, 170),
                (128, 198, 184),
                (214, 206, 186),
                (96, 122, 124),
                (245, 134, 126),
                (166, 214, 152),
                (238, 194, 112),
                (152, 212, 204),
                (234, 170, 188),
                (154, 214, 200),
                (244, 234, 208),
            ],
        }
    }

    /// Midnight Indigo Courtyard (夜岚幽潭) terminal palette.
    pub fn midnight_indigo() -> Self {
        Self {
            bg: (21, 27, 39),        // #151b27
            fg: (230, 225, 214),     // #e6e1d6
            cursor: (131, 176, 224), // #83b0e0
            ansi: [
                (21, 27, 39),
                (240, 111, 104),
                (136, 196, 152),
                (229, 181, 98),
                (131, 176, 224),
                (227, 153, 176),
                (128, 194, 198),
                (210, 206, 196),
                (97, 112, 138),
                (246, 136, 130),
                (158, 212, 170),
                (240, 196, 118),
                (156, 196, 236),
                (236, 174, 194),
                (152, 210, 214),
                (245, 237, 217),
            ],
        }
    }

    /// Suzhou Bamboo Lagoon (竹影青沼) terminal palette.
    pub fn bamboo_lagoon() -> Self {
        Self {
            bg: (22, 33, 28),        // #16211c
            fg: (233, 224, 203),     // #e9e0cb
            cursor: (132, 191, 168), // #84bfa8
            ansi: [
                (22, 33, 28),
                (236, 109, 100),
                (147, 203, 134),
                (223, 176, 91),
                (132, 191, 168),
                (223, 149, 168),
                (134, 196, 156),
                (212, 204, 184),
                (100, 120, 107),
                (244, 132, 124),
                (170, 216, 152),
                (236, 192, 112),
                (156, 208, 188),
                (232, 170, 186),
                (158, 210, 176),
                (243, 232, 203),
            ],
        }
    }

    /// Gruvbox Soft Dark ("Inkstone") terminal palette.
    pub fn gruvbox_dark() -> Self {
        Self {
            bg: (38, 36, 34),        // #262422
            fg: (235, 219, 178),     // #ebdbb2
            cursor: (125, 174, 163), // #7daea3
            ansi: [
                (38, 36, 34),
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
