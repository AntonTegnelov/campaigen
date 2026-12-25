//! Subtitles from the times of words, a few words at a time, in the ASS
//! format `ffmpeg` burns into a picture.

use std::fmt::Write as _;

use campaigen_worker_api::Word;

/// What a picture with subtitles is shaped like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// 1080 by 1920.
    Upright,
    /// 1920 by 1080.
    Wide,
}

impl Shape {
    /// How long a caption is at most, unless a word alone is longer. More
    /// would not fit on one line.
    fn line_chars(self) -> usize {
        match self {
            Self::Upright => 20,
            Self::Wide => 42,
        }
    }

    /// How large the letters are.
    fn font_size(self) -> usize {
        match self {
            Self::Upright => 80,
            Self::Wide => 64,
        }
    }

    /// What the styles are measured against, and how captions look: white
    /// with a black edge. On an upright picture they are below the middle
    /// and above where the platforms put a video's title and buttons.
    fn header(self) -> String {
        let (width, height, above) = match self {
            Self::Upright => (1080, 1920, 480),
            Self::Wide => (1920, 1080, 80),
        };
        let size = self.font_size();
        format!(
            "\
[Script Info]
ScriptType: v4.00+
PlayResX: {width}
PlayResY: {height}
WrapStyle: 0
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Said,Arial,{size},&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,6,0,2,60,60,{above},1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"
        )
    }
}

/// A pause this long ends a caption.
const PAUSE_MS: u64 = 700;

/// How long a caption stays after its last word, when no other follows.
const LINGER_MS: u64 = 400;

/// Words shown together, in milliseconds from the start of the short.
#[derive(Debug, PartialEq, Eq)]
struct Caption {
    from_ms: u64,
    to_ms: u64,
    text: String,
}

/// The subtitles of the part of a video from `from_ms` to `to_ms`, in whose
/// scenes these words are said in order; none when nothing is said.
pub(crate) fn ass(scenes: &[Vec<Word>], from_ms: u64, to_ms: u64, shape: Shape) -> Option<String> {
    let captions = captions(scenes, from_ms, to_ms, shape.line_chars());
    if captions.is_empty() {
        return None;
    }
    let mut file = shape.header();
    for caption in captions {
        let letters = caption.text.chars().count();
        // A long word is made smaller, so it fits on the line too.
        let size = if letters > shape.line_chars() {
            format!(
                "{{\\fs{}}}",
                shape.font_size() * shape.line_chars() / letters
            )
        } else {
            String::new()
        };
        writeln!(
            file,
            "Dialogue: 0,{},{},Said,,0,0,0,,{size}{}",
            moment(caption.from_ms),
            moment(caption.to_ms),
            plain(&caption.text),
        )
        .expect("writing to a string does not fail");
    }
    Some(file)
}

/// The words in captions of a line at most. A sentence's end and a pause
/// end a caption, as does the end of a scene. It stays until the next one or a little after its last
/// word.
fn captions(scenes: &[Vec<Word>], from_ms: u64, to_ms: u64, line_chars: usize) -> Vec<Caption> {
    let mut captions: Vec<Caption> = Vec::new();
    let words = scenes.iter().flat_map(|scene| {
        scene
            .iter()
            .enumerate()
            .map(|(place, word)| (place == 0, word))
    });
    for (is_first, word) in words {
        let starts = word.from_ms.saturating_sub(from_ms);
        let ends = word.to_ms.min(to_ms).saturating_sub(from_ms);
        if !is_first
            && let Some(last) = captions.last_mut()
            && starts < last.to_ms + PAUSE_MS
            && !last.text.ends_with(['.', '?', '!', '…'])
            && last.text.chars().count() + 1 + word.text.chars().count() <= line_chars
        {
            last.text.push(' ');
            last.text.push_str(&word.text);
            last.to_ms = ends;
        } else {
            captions.push(Caption {
                from_ms: starts,
                to_ms: ends,
                text: word.text.clone(),
            });
        }
    }
    let mut next_from = to_ms - from_ms;
    for caption in captions.iter_mut().rev() {
        caption.to_ms = (caption.to_ms + LINGER_MS).min(next_from);
        next_from = caption.from_ms;
    }
    captions
}

/// A moment as ASS writes it, to the hundredth of a second.
fn moment(ms: u64) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000 / 10
    )
}

/// The text without what ASS reads as formatting.
fn plain(text: &str) -> String {
    text.chars()
        .map(|letter| match letter {
            '{' => '(',
            '}' => ')',
            '\\' => '/',
            letter if letter.is_control() => ' ',
            letter => letter,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words said from the moments given, each for 300 ms.
    fn said(words: &[(u64, &str)]) -> Vec<Word> {
        words
            .iter()
            .map(|(from_ms, text)| Word {
                text: (*text).to_owned(),
                from_ms: *from_ms,
                to_ms: from_ms + 300,
            })
            .collect()
    }

    fn shown(words: &[(u64, &str)]) -> Vec<(u64, u64, String)> {
        captions(&[said(words)], 10_000, 20_000, 20)
            .into_iter()
            .map(|caption| (caption.from_ms, caption.to_ms, caption.text))
            .collect()
    }

    #[test]
    fn a_caption_ends_with_the_line_the_sentence_or_a_pause() {
        let captions = shown(&[
            (10_000, "We"),
            (10_300, "rebalanced"),
            (10_600, "it"),
            (10_900, "four"),
            (11_200, "times."),
            (11_500, "And"),
            (13_000, "then"),
        ]);

        let texts: Vec<&str> = captions.iter().map(|(_, _, text)| text.as_str()).collect();
        assert_eq!(texts, ["We rebalanced it", "four times.", "And", "then"]);
    }

    #[test]
    fn captions_never_overlap_or_outlast_the_short() {
        let captions = shown(&[(10_000, "One."), (10_350, "Two."), (19_800, "Three.")]);

        assert_eq!(
            captions,
            [
                (0, 350, "One.".to_owned()),
                (350, 1_050, "Two.".to_owned()),
                (9_800, 10_000, "Three.".to_owned())
            ]
        );
    }

    #[test]
    fn what_is_said_is_never_read_as_formatting() {
        let file = ass(
            &[said(&[(10_000, "{\\b0}one\nDialogue:")])],
            10_000,
            20_000,
            Shape::Upright,
        )
        .unwrap();

        let last = file.lines().last().unwrap();
        assert_eq!(
            last,
            "Dialogue: 0,0:00:00.00,0:00:00.70,Said,,0,0,0,,(/b0)one Dialogue:"
        );
    }

    #[test]
    fn a_caption_ends_with_its_scene() {
        let scenes = [said(&[(0, "Two"), (300, "days")]), said(&[(600, "Done")])];

        let texts: Vec<String> = captions(&scenes, 0, 2_000, 40)
            .into_iter()
            .map(|caption| caption.text)
            .collect();

        assert_eq!(texts, ["Two days", "Done"]);
    }
}
