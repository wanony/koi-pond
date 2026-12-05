use crate::scene::SpriteKind;
use gpui::RenderImage;
use image::{Frame, ImageFormat, RgbaImage, imageops};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

const BYTES_PAD_LOTUS: &[u8] = include_bytes!("../assets/sprites/pad_lotus.png");
const BYTES_PAD_DEW: &[u8] = include_bytes!("../assets/sprites/pad_dew.png");
const BYTES_LANTERN: &[u8] = include_bytes!("../assets/sprites/lantern.png");
const BYTES_BAJIE: &[u8] = include_bytes!("../assets/sprites/bajie.png");
const BYTES_WUKONG: &[u8] = include_bytes!("../assets/sprites/wukong.png");
const BYTES_SANZANG: &[u8] = include_bytes!("../assets/sprites/sanzang.png");
const BYTES_WUJING: &[u8] = include_bytes!("../assets/sprites/wujing.png");
const BYTES_HORSE: &[u8] = include_bytes!("../assets/sprites/horse.png");
const BYTES_PETALS: &[u8] = include_bytes!("../assets/sprites/petals.png");

/// Pre-decoded GPU sprite pair (normal & horizontally flipped) with original aspect ratio (`h / w`).
pub struct CachedSprite {
    pub normal: Arc<RenderImage>,
    pub flipped: Arc<RenderImage>,
    pub aspect: f32,
}

/// Global lazy atlas of all embedded Style B pixel-art sprites (~59 KB compressed PNGs,
/// decoded once to BGRA `RenderImage`s for zero-churn 60fps GPUI painting).
pub struct SpriteAtlas {
    sprites: HashMap<SpriteKind, CachedSprite>,
}

impl SpriteAtlas {
    pub fn global() -> &'static Self {
        static ATLAS: OnceLock<SpriteAtlas> = OnceLock::new();
        ATLAS.get_or_init(Self::load)
    }

    pub fn get(&self, kind: SpriteKind) -> Option<&CachedSprite> {
        self.sprites.get(&kind)
    }

    fn load() -> Self {
        let entries: &[(SpriteKind, &[u8], f32)] = &[
            (SpriteKind::PadLotus, BYTES_PAD_LOTUS, 0.90),
            (SpriteKind::PadDew, BYTES_PAD_DEW, 0.90),
            (SpriteKind::Lantern, BYTES_LANTERN, 0.92),
            (SpriteKind::Bajie, BYTES_BAJIE, 0.94),
            (SpriteKind::Wukong, BYTES_WUKONG, 0.95),
            (SpriteKind::Sanzang, BYTES_SANZANG, 0.92),
            (SpriteKind::Wujing, BYTES_WUJING, 0.92),
            (SpriteKind::Horse, BYTES_HORSE, 0.92),
            (SpriteKind::Petals, BYTES_PETALS, 0.88),
        ];

        let mut sprites = HashMap::with_capacity(entries.len());
        for &(kind, bytes, alpha_scale) in entries {
            if let Some(cached) = decode_sprite(bytes, alpha_scale) {
                sprites.insert(kind, cached);
            }
        }
        Self { sprites }
    }
}

fn decode_sprite(bytes: &[u8], alpha_scale: f32) -> Option<CachedSprite> {
    let img = image::load_from_memory_with_format(bytes, ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let w = rgba.width().max(1);
    let h = rgba.height().max(1);
    let aspect = h as f32 / w as f32;

    let flipped_rgba = imageops::flip_horizontal(&rgba);
    let normal = rgba_to_render_image(rgba, alpha_scale);
    let flipped = rgba_to_render_image(flipped_rgba, alpha_scale);

    Some(CachedSprite {
        normal,
        flipped,
        aspect,
    })
}

/// Convert RGBA8 image to GPUI's native BGRA8 `RenderImage` with subtle atmospheric alpha scaling.
fn rgba_to_render_image(mut img: RgbaImage, alpha_scale: f32) -> Arc<RenderImage> {
    for px in img.pixels_mut() {
        let [r, g, b, a] = px.0;
        let scaled_a = ((a as f32) * alpha_scale).round().clamp(0.0, 255.0) as u8;
        // GPUI RenderImage expects BGRA byte ordering in the frame buffer
        px.0 = [b, g, r, scaled_a];
    }
    Arc::new(RenderImage::new(vec![Frame::new(img)]))
}
