use crate::{Detail, Proof, SealArt};

/// A picture of a seal and its words, to send, print or show beside a link.
///
/// The browser and the server both draw it from this, so what an author saves
/// matches what people see in a preview.
#[derive(Debug, Clone, Copy)]
pub struct Card<'a> {
    pub proof: Proof,
    /// Where the seal can be found, such as `escrow.example.com`.
    pub site: &'a str,
}

impl Card<'_> {
    pub const WIDTH: u32 = 1200;
    pub const HEIGHT: u32 = 630;

    /// Draws the card as a standalone SVG. Its text is set in Montserrat.
    pub fn to_svg(&self) -> String {
        let (width, height) = (Self::WIDTH, Self::HEIGHT);
        let art = SealArt::new(&self.proof).to_svg(Detail::Full).replacen(
            "<svg ",
            r#"<svg x="80" y="115" width="400" height="400" "#,
            1,
        );
        let words: String = self
            .proof
            .words()
            .as_words()
            .chunks(2)
            .zip([210, 300, 390])
            .map(|(words, y)| {
                format!(
                    r##"<text x="550" y="{y}" font-size="62" fill="#2a0719">{}</text>"##,
                    words.join(" ")
                )
            })
            .collect();
        let site = self.site.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect width="{width}" height="{height}" fill="#fff"/>{art}<g font-family="Montserrat, Helvetica, Arial, sans-serif" font-weight="500">{words}<text x="550" y="500" font-size="28" fill="#74204b">{site}</text></g></svg>"##
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_has_the_art_the_words_and_the_site() {
        let proof = Proof::from_bytes([7; 32]);
        let svg = Card {
            proof,
            site: "a<b&c",
        }
        .to_svg();
        for word in proof.words().as_words() {
            assert!(svg.contains(word), "{word}");
        }
        assert!(svg.contains(r#"width="400" height="400""#));
        assert!(svg.contains("a&lt;b&amp;c"));
    }
}
