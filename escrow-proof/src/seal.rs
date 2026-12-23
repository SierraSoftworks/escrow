use core::fmt::Write;

use sha2::{Digest, Sha256};

use crate::Proof;

const DOMAIN: &[u8] = b"escrow-seal-v1";

/// Name, dark shade and light shade of each base colour.
const BASES: [(&str, &str, &str); 8] = [
    ("plum", "#5b1238", "#94426a"),
    ("blue", "#123f78", "#3f75b5"),
    ("green", "#17492e", "#3f8259"),
    ("rust", "#7a2e0c", "#b5603a"),
    ("teal", "#0a4a4f", "#2f868c"),
    ("violet", "#3d2470", "#7455b0"),
    ("charcoal", "#26282d", "#626772"),
    ("olive", "#4a4510", "#857e35"),
];

const LARGE_SHAPES: [(&str, &str); 8] = [
    ("disc", "M80 8A72 72 0 1 1 79.9 8Z"),
    (
        "ring",
        "M80 6A74 74 0 1 1 79.9 6ZM80 42A38 38 0 1 0 80.1 42Z",
    ),
    ("diamond", "M80 2L158 80L80 158L2 80Z"),
    ("cross", "M54 0H106V54H160V106H106V160H54V106H0V54H54Z"),
    ("slope", "M0 0L160 160H0Z"),
    ("hill", "M0 160V120A80 88 0 0 1 160 120V160Z"),
    ("triangle", "M80 4L160 156H0Z"),
    ("hourglass", "M0 0H160L80 80L160 160H0L80 80Z"),
];

const HIGHLIGHTS: [&str; 4] = ["#ffd23f", "#ffb3cf", "#8fdcff", "#fff8ec"];

/// Disc, ring, square, diamond, triangle, cross, bars, dome.
const QUARTER_SHAPES: [&str; 8] = [
    "M0-18A18 18 0 1 1-.1-18Z",
    "M0-19A19 19 0 1 1-.1-19ZM0-9A9 9 0 1 0 .1-9Z",
    "M-16-16H16V16H-16Z",
    "M0-21L21 0L0 21L-21 0Z",
    "M0-19L20 16H-20Z",
    "M-6-19H6V-6H19V6H6V19H-6V6H-19V-6H-6Z",
    "M-18-16H18V-5H-18ZM-18 5H18V16H-18Z",
    "M-20 10A20 20 0 0 1 20 10Z",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Texture {
    Blocks,
    Dots,
    StripesAcross,
    StripesDown,
    StripesRising,
    StripesFalling,
    Triangles,
    Crosses,
}

const TEXTURES: [Texture; 8] = [
    Texture::Blocks,
    Texture::Dots,
    Texture::StripesAcross,
    Texture::StripesDown,
    Texture::StripesRising,
    Texture::StripesFalling,
    Texture::Triangles,
    Texture::Crosses,
];

/// How much of the artwork to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// Everything, for comparing two seals side by side.
    Full,
    /// Colours and shapes only. At list sizes textures are just noise.
    Small,
}

/// The coloured picture of a proof.
///
/// It is drawn from coarse to fine, so that the more alike two seals are the
/// closer someone has to look to tell them apart: a base colour and large shape,
/// then a coloured shape in each quarter, then a kind of texture, then its
/// detail. Like [`Words`](crate::Words) it helps people notice a difference and
/// never proves that two things are the same.
///
/// The mapping is permanent. Changing it would change the picture of every seal
/// people have already saved, so a new design needs a new domain string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealArt {
    base: u8,
    large_shape: u8,
    quarters: [Quarter; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Quarter {
    shape: u8,
    highlight: u8,
    texture: Texture,
    detail: u16,
}

impl SealArt {
    pub fn new(proof: &Proof) -> Self {
        let hash = Sha256::new()
            .chain_update(DOMAIN)
            .chain_update(proof.as_bytes())
            .finalize();

        Self {
            base: hash[0] & 7,
            large_shape: hash[0] >> 3 & 7,
            quarters: core::array::from_fn(|quarter| {
                let coarse = hash[1 + quarter];
                let fine = 5 + quarter * 3;
                Quarter {
                    shape: coarse & 7,
                    highlight: coarse >> 3 & 3,
                    texture: TEXTURES[usize::from(hash[fine] & 7)],
                    detail: u16::from_be_bytes([hash[fine + 1], hash[fine + 2]]),
                }
            }),
        }
    }

    /// A short description, such as "plum with a large ring", which suits both
    /// screen readers and describing a seal over the phone.
    pub fn describe(&self) -> String {
        let base = BASES[usize::from(self.base)].0;
        let shape = LARGE_SHAPES[usize::from(self.large_shape)].0;
        format!("{base} with a large {shape}")
    }

    /// Draws the seal as a standalone SVG. It contains no text and nothing
    /// supplied by a user, so it is safe to place in a page as it is.
    pub fn to_svg(&self, detail: Detail) -> String {
        let (_, dark, light) = BASES[usize::from(self.base)];
        let shape = LARGE_SHAPES[usize::from(self.large_shape)].1;

        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 160" aria-hidden="true"><path d="M0 0H160V160H0Z" fill="{dark}"/><path d="{shape}" fill="{light}" fill-rule="evenodd"/>"#
        );

        if detail == Detail::Full {
            for (index, quarter) in self.quarters.iter().enumerate() {
                let (x, y) = origin(index);
                svg.push_str(&quarter.draw_texture(f64::from(x), f64::from(y)));
            }
        }

        svg.push_str(r#"<g fill-rule="evenodd">"#);
        for (index, quarter) in self.quarters.iter().enumerate() {
            let (x, y) = origin(index);
            let _ = write!(
                svg,
                r#"<path transform="translate({} {})" d="{}" fill="{}"/>"#,
                x + 40,
                y + 40,
                QUARTER_SHAPES[usize::from(quarter.shape)],
                HIGHLIGHTS[usize::from(quarter.highlight)],
            );
        }
        svg.push_str("</g></svg>");
        svg
    }
}

/// The top left corner of a quarter: left to right, then top to bottom.
fn origin(quarter: usize) -> (u8, u8) {
    (quarter as u8 % 2 * 80, quarter as u8 / 2 * 80)
}

impl Quarter {
    fn bit(&self, index: usize) -> bool {
        self.detail >> index & 1 == 1
    }

    fn draw_texture(&self, x: f64, y: f64) -> String {
        match self.texture {
            Texture::StripesAcross
            | Texture::StripesDown
            | Texture::StripesRising
            | Texture::StripesFalling => self.draw_stripes(x, y),
            _ => self.draw_cells(x, y),
        }
    }

    /// Eight stripes, each dark or light and thin or thick. Diagonals need
    /// fifteen to cover the square, so the pattern repeats after eight.
    fn draw_stripes(&self, x: f64, y: f64) -> String {
        let count = match self.texture {
            Texture::StripesAcross | Texture::StripesDown => 8,
            _ => 15,
        };

        let mut svg = String::new();
        for (light, colour, opacity) in [(false, "#000", "0.17"), (true, "#fff", "0.1")] {
            for (thick, width) in [(false, "2.5"), (true, "6")] {
                let mut path = String::new();
                for stripe in 0..count {
                    if self.bit(stripe % 8) != light || self.bit(stripe % 8 + 8) != thick {
                        continue;
                    }

                    let offset = stripe as f64 * 10.0;
                    let middle = offset + 5.0;
                    let near = (offset - 70.0).max(0.0);
                    let far = (offset + 10.0).min(80.0);
                    let _ = match self.texture {
                        Texture::StripesAcross => write!(path, "M{x} {}h80", y + middle),
                        Texture::StripesDown => write!(path, "M{} {y}v80", x + middle),
                        Texture::StripesRising => {
                            write!(path, "M{} {}L{} {}", x + near, y + far, x + far, y + near)
                        }
                        _ => write!(
                            path,
                            "M{} {}L{} {}",
                            x + near,
                            y + 80.0 - far,
                            x + far,
                            y + 80.0 - near
                        ),
                    };
                }

                if !path.is_empty() {
                    let _ = write!(
                        svg,
                        r#"<path d="{path}" stroke="{colour}" stroke-opacity="{opacity}" stroke-width="{width}" fill="none"/>"#
                    );
                }
            }
        }
        svg
    }

    /// An 8x8 grid of dark and light marks, mirrored both ways so that sixteen
    /// bits read as a pattern rather than as noise.
    fn draw_cells(&self, x: f64, y: f64) -> String {
        let blocks = self.texture == Texture::Blocks;
        let tones = if blocks {
            [(false, "#000", "0.11"), (true, "#fff", "0.065")]
        } else {
            [(false, "#000", "0.17"), (true, "#fff", "0.1")]
        };

        let mut svg = String::new();
        for (light, colour, opacity) in tones {
            let mut path = String::new();
            for row in 0..8usize {
                for column in 0..8usize {
                    if self.bit(row.min(7 - row) * 4 + column.min(7 - column)) != light {
                        continue;
                    }

                    let (left, top) = (x + column as f64 * 10.0, y + row as f64 * 10.0);
                    let _ = match self.texture {
                        Texture::Blocks => write!(path, "M{left} {top}h10v10h-10z"),
                        Texture::Dots => {
                            write!(path, "M{} {}a3.2 3.2 0 1 1-.01 0z", left + 5.0, top + 1.8)
                        }
                        Texture::Triangles => {
                            write!(path, "M{} {}l4 7h-8z", left + 5.0, top + 1.5)
                        }
                        _ => write!(
                            path,
                            "M{} {}h2.4v2.3h2.3v2.4h-2.3v2.3h-2.4v-2.3h-2.3v-2.4h2.3z",
                            left + 3.8,
                            top + 1.5
                        ),
                    };
                }
            }

            if !path.is_empty() {
                let crisp = if blocks {
                    r#" shape-rendering="crispEdges""#
                } else {
                    ""
                };
                let _ = write!(
                    svg,
                    r#"<path d="{path}" fill="{colour}" opacity="{opacity}"{crisp}/>"#
                );
            }
        }
        svg
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    use super::*;

    /// Between them these use every texture. They were drawn by the design
    /// document's own JavaScript, so they also show that the two agree.
    const GOLDEN: [(u8, &str); 4] = [
        (0, include_str!("../tests/golden/seal-0.svg")),
        (1, include_str!("../tests/golden/seal-1.svg")),
        (2, include_str!("../tests/golden/seal-2.svg")),
        (255, include_str!("../tests/golden/seal-3.svg")),
    ];

    #[test]
    fn seals_people_have_saved_never_change() {
        for (byte, expected) in GOLDEN {
            let art = SealArt::new(&Proof::from_bytes([byte; 32]));
            assert_eq!(art.to_svg(Detail::Full), expected.trim_end(), "{byte}");
        }
    }

    #[test]
    fn the_golden_seals_cover_every_texture() {
        let seen: Vec<_> = GOLDEN
            .iter()
            .flat_map(|(byte, _)| SealArt::new(&Proof::from_bytes([*byte; 32])).quarters)
            .map(|quarter| quarter.texture)
            .collect();
        assert!(TEXTURES.iter().all(|texture| seen.contains(texture)));
    }

    #[test]
    fn small_seals_leave_the_textures_out() {
        let art = SealArt::new(&Proof::from_bytes([1; 32]));
        let small = art.to_svg(Detail::Small);
        assert!(!small.contains("opacity"));
        assert_eq!(small.matches("translate(").count(), 4);
    }

    #[test]
    fn a_seal_can_be_described_aloud() {
        let proof = "v1-361403d0e693c7faf2ad743865e6f1fabf63e2025b2398a5ac2e9ec727d2583c";
        let art = SealArt::new(&proof.parse().unwrap());
        assert_eq!(art.describe(), "charcoal with a large hill");
    }

    proptest! {
        #[test]
        fn different_proofs_look_different(a: [u8; 32], b: [u8; 32]) {
            prop_assume!(a != b);
            let (a, b) = (Proof::from_bytes(a), Proof::from_bytes(b));
            prop_assert_ne!(
                SealArt::new(&a).to_svg(Detail::Full),
                SealArt::new(&b).to_svg(Detail::Full)
            );
        }
    }
}
