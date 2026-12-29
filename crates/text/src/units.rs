//! What can move, light up or sit in a box on its own: the letters, words and lines of a laid-out
//! text.
//!
//! A letter is the smallest piece that must stay together: a character with its marks, a ligature, a
//! Hindi syllable, an emoji built from several. Letters of joined scripts keep the shapes the whole
//! word gave them.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::layout::{Layout, hard_paragraphs};

/// A letter, word or line: its box is as wide as its characters and as high as its line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    /// `[x0, y0, x1, y1]`.
    pub rect: [f32; 4],
    /// Index of its word and line. A word broken over two lines counts as two.
    pub word: usize,
    pub line: usize,
    /// Its letters.
    pub letters: Range<usize>,
    /// First byte in the text.
    pub start: usize,
}

/// The letters, words and lines of a text in reading order, spaces left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Units {
    pub letters: Vec<Unit>,
    pub words: Vec<Unit>,
    pub lines: Vec<Unit>,
    /// Letter each glyph of the layout belongs to (None for spaces).
    pub of_glyph: Vec<Option<usize>>,
    /// Decorations in pieces that go with their letters: `(decoration, letter, rectangle)`.
    pub decorations: Vec<(usize, usize, [f32; 4])>,
}

fn grow(a: &mut [f32; 4], b: [f32; 4]) {
    *a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
}

impl Units {
    pub fn of(text: &str, l: &Layout) -> Units {
        let mut u = Units { of_glyph: vec![None; l.glyphs.len()], ..Default::default() };
        // in vertical text every line of the layout is one character, and a column is the line
        let columns: Vec<usize> = if l.vertical { hard_paragraphs(text).iter().map(|p| p.0).collect() } else { Vec::new() };
        let mut key = None;
        let mut spaced = true;
        let mut of_line: Vec<Range<usize>> = Vec::with_capacity(l.lines.len());
        for (li, line) in l.lines.iter().enumerate() {
            let own = if l.vertical { columns.partition_point(|&p| p <= line.range.start) } else { li };
            let (top, bottom) = (line.baseline - line.ascent, line.baseline + line.descent);
            let first = u.letters.len();
            // a letter ends where both a character and a shaped piece end
            let starts = |b: usize| line.clusters.binary_search_by_key(&b, |c| c.0).is_ok();
            let mut ends: Vec<usize> = text[line.range.clone()].grapheme_indices(true).map(|(b, _)| line.range.start + b).filter(|&b| starts(b)).collect();
            ends.push(line.range.end);
            for w in ends.windows(2) {
                let bytes = w[0]..w[1];
                if text[bytes.clone()].chars().all(char::is_whitespace) {
                    spaced = true;
                    continue;
                }
                let from = line.clusters.partition_point(|c| c.0 < bytes.start);
                let to = line.clusters.partition_point(|c| c.0 < bytes.end);
                let ends = line.clusters[from..to].iter().fold((f32::MAX, f32::MIN), |e, c| (e.0.min(c.1), e.1.max(c.2)));
                let rect = [ends.0, top, ends.1.max(ends.0), bottom];
                let i = u.letters.len();
                if key != Some(own) {
                    (key, spaced) = (Some(own), true);
                    u.lines.push(Unit { rect, line: u.lines.len(), word: u.words.len(), letters: i..i, start: bytes.start });
                }
                let line = u.lines.len() - 1;
                if std::mem::take(&mut spaced) {
                    u.words.push(Unit { rect, line, word: u.words.len(), letters: i..i, start: bytes.start });
                }
                let word = u.words.len() - 1;
                for group in [&mut u.lines[line], &mut u.words[word]] {
                    grow(&mut group.rect, rect);
                    group.letters.end = i + 1;
                }
                u.letters.push(Unit { rect, word, line, letters: i..i + 1, start: bytes.start });
            }
            let letters = first..u.letters.len();
            for g in line.glyphs.clone() {
                let i = u.letters[letters.clone()].partition_point(|x| x.start <= l.glyphs[g].cluster);
                let space = text[l.glyphs[g].cluster..].starts_with(char::is_whitespace);
                u.of_glyph[g] = (i > 0 && !space).then(|| letters.start + i - 1);
            }
            of_line.push(letters);
        }
        u.split_decorations(l, &of_line);
        u
    }

    /// Cut the underlines at the left end of every letter, so the pieces add up to the whole and
    /// the stretch under a space goes with the letter before it.
    fn split_decorations(&mut self, l: &Layout, of_line: &[Range<usize>]) {
        for (d, r) in l.underlines.iter().enumerate() {
            let Some(letters) = l.underline_lines.get(d).and_then(|&li| of_line.get(li)) else { continue };
            let mut order: Vec<usize> = letters.clone().collect();
            order.sort_by(|&a, &b| self.letters[a].rect[0].total_cmp(&self.letters[b].rect[0]));
            for (k, &i) in order.iter().enumerate() {
                let from = if k == 0 { r[0] } else { self.letters[i].rect[0].max(r[0]) };
                let to = order.get(k + 1).map_or(r[2], |&n| self.letters[n].rect[0].min(r[2]));
                if l.vertical || to > from {
                    self.decorations.push((d, i, if l.vertical { *r } else { [from, r[1], to, r[3]] }));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ParagraphStyle, TextStyle};

    fn units(text: &str, st: TextStyle) -> (Units, std::sync::Arc<Layout>) {
        let l = crate::layout(text, &st, &ParagraphStyle::default());
        (Units::of(text, &l), l)
    }

    fn letters<'a>(text: &'a str, u: &Units) -> Vec<&'a str> {
        let ends = u.letters.iter().skip(1).map(|l| l.start).chain([text.len()]);
        u.letters.iter().zip(ends).map(|(l, end)| text[l.start..end].trim_end()).collect()
    }

    #[test]
    fn latin_words_and_lines_leave_spaces_out() {
        let (u, l) = units("one  two\nthree four", TextStyle::default());
        assert_eq!((u.letters.len(), u.words.len(), u.lines.len()), (15, 4, 2));
        assert_eq!(u.words.iter().map(|w| w.letters.clone()).collect::<Vec<_>>(), [0..3, 3..6, 6..11, 11..15]);
        assert_eq!(u.lines[1].letters, 6..15);
        assert_eq!(u.of_glyph.iter().filter(|g| g.is_none()).count(), 3);
        assert!(u.words[0].rect[2] < u.words[1].rect[0] && u.lines[0].rect[3] < l.lines[1].baseline);
    }

    #[test]
    fn ligatures_syllables_joined_letters_and_emoji_stay_whole() {
        let kalam = TextStyle { family: "Kalam".into(), ..Default::default() };
        let text = "नमस्ते क्षत्रिय";
        let (u, l) = units(text, kalam);
        assert_eq!(letters(text, &u), ["न", "म", "स्ते", "क्ष", "त्रि", "य"]);
        assert_eq!((u.words.len(), l.glyphs.iter().filter(|g| g.id == 0).count()), (2, 0));
        let family = "a👨‍👩‍👧b👍🏽";
        assert_eq!(letters(family, &units(family, TextStyle::default()).0), ["a", "👨‍👩‍👧", "b", "👍🏽"]);
        let arabic = "سلام عليكم";
        let (u, _) = units(arabic, TextStyle::default());
        assert!(u.words.len() == 2 && u.letters.len() <= 9);
        let office = "office";
        let (u, l) = units(office, TextStyle { family: "Playfair Display".into(), ..Default::default() });
        assert_eq!(u.letters.len(), l.lines[0].clusters.len(), "a ligature is one letter: {:?}", letters(office, &u));
    }

    #[test]
    fn underline_pieces_add_up_and_follow_the_settings() {
        let st = TextStyle { underline: true, ..Default::default() };
        let (u, l) = units("ab cd", st.clone());
        assert_eq!(u.decorations.len(), 4);
        assert!(u.decorations.windows(2).all(|w| w[0].2[2] == w[1].2[0]));
        assert_eq!((u.decorations[0].2[0], u.decorations[3].2[2]), (l.underlines[0][0], l.underlines[0][2]));
        let (_, thick) = units("ab cd", TextStyle { underline_size: 3.0, underline_offset: 0.1, word_spacing: 500.0, ..st });
        let (a, b) = (l.underlines[0], thick.underlines[0]);
        assert!((b[1] - a[1] - 10.0).abs() < 0.01 && ((b[3] - b[1]) - 3.0 * (a[3] - a[1])).abs() < 0.01);
        assert!((b[2] - a[2] - 50.0).abs() < 0.01, "one space, half an em wider");
        let para = |extra| crate::layout("a\nb", &TextStyle::default(), &ParagraphStyle { paragraph_spacing: extra, ..Default::default() }).lines[1].baseline;
        assert_eq!(para(30.0) - para(0.0), 30.0);
    }
}
