//! Draws the graphics of stories, the same for the page a member approves
//! them on and for the finished video: as SVG from their words and numbers,
//! turned into pictures with a font of its own.

mod layout;

use campaigen_worker_api::graphics::Graphic;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Font, FontData, FontKey, FontResolver, Options, Resolvers, Tree};
use skrifa::{FontRef, MetadataProvider};

/// How long a graphic moves before it stands still, in milliseconds.
pub const MOVING_MS: u32 = 1_500;

/// The shape of the picture a graphic fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// 1080 by 1920.
    Upright,
    /// 1920 by 1080.
    Wide,
}

impl Shape {
    #[must_use]
    pub fn size(self) -> (u32, u32) {
        match self {
            Self::Upright => (1080, 1920),
            Self::Wide => (1920, 1080),
        }
    }
}

/// The one font graphics are written in, regular and bold.
struct Inter;

const REGULAR: FontKey = FontKey(0);
const BOLD: FontKey = FontKey(1);

const REGULAR_FILE: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
const BOLD_FILE: &[u8] = include_bytes!("../fonts/Inter-SemiBold.ttf");

/// The first letter in a graphic that its font does not have, such as an
/// emoji or one of a script it does not cover. Both weights have the same.
///
/// # Panics
///
/// Never: the font is part of the program.
#[must_use]
pub fn unwritable(graphic: &Graphic) -> Option<char> {
    let letters = FontRef::new(REGULAR_FILE)
        .expect("the font is a font")
        .charmap();
    graphic
        .texts()
        .flat_map(str::chars)
        .find(|letter| !letter.is_whitespace() && letters.map(*letter).is_none())
}

impl FontResolver for Inter {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        Some(if font.weight() < 600 { REGULAR } else { BOLD })
    }

    fn select_fallback(&self, _: char, _: &Font, _: &[FontKey]) -> Option<FontKey> {
        None
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        Some(FontData::new(
            if key == BOLD { BOLD_FILE } else { REGULAR_FILE },
            0,
        ))
    }
}

/// Reads an SVG that was drawn here.
fn read(svg: &str) -> Tree {
    let resolvers = Resolvers {
        font: &Inter,
        ..Resolvers::default()
    };
    Tree::from_str(svg, &Options::default(), &resolvers).expect("the SVG drawn here is valid")
}

/// The graphic as it looks `at_ms` after it appeared, scaled so that it is
/// `width` wide.
///
/// # Panics
///
/// When `width` is zero.
#[must_use]
pub fn paint(graphic: &Graphic, shape: Shape, at_ms: u32, width: u32) -> Picture {
    let tree = read(&layout::svg(graphic, shape, at_ms));
    let (whole, height) = shape.size();
    let mut pixels = Pixmap::new(width, width * height / whole).expect("a picture has a width");
    #[expect(
        clippy::cast_precision_loss,
        reason = "pictures are thousands of pixels wide"
    )]
    let scale = width as f32 / whole as f32;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Picture(pixels)
}

/// How wide a text is, in letters of size 100.
fn text_width(text: &str, weight: u32) -> f32 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text font-size="100" font-weight="{weight}">{}</text></svg>"#,
        layout::escaped(text)
    );
    read(&svg)
        .root()
        .abs_bounding_box()
        .map_or(0.0, |around| around.width())
}

/// A graphic at one moment. It is opaque.
pub struct Picture(Pixmap);

impl Picture {
    /// Its pixels, row by row, in red, green, blue and opacity.
    #[must_use]
    pub fn rgba(&self) -> &[u8] {
        self.0.data()
    }

    /// The picture as a PNG file.
    ///
    /// # Panics
    ///
    /// Never: encoding into memory does not fail.
    #[must_use]
    pub fn png(&self) -> Vec<u8> {
        self.0
            .encode_png()
            .expect("encoding into memory does not fail")
    }
}
