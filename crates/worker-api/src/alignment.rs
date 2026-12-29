//! Giving written words the times of those a transcriber heard.

use crate::Word;

/// Some words that were heard and those that take their place, as ranges.
struct Change {
    heard: std::ops::Range<usize>,
    wanted: std::ops::Range<usize>,
}

/// The words `wanted` with times from those `heard`, of which there is at
/// least one.
#[must_use]
pub fn corrected(heard: &[Word], wanted: &[&str]) -> Vec<Word> {
    changes(heard, wanted)
        .into_iter()
        .flat_map(|change| shared_time(&heard[change.heard], &wanted[change.wanted]))
        .collect()
}

/// How `heard` becomes `wanted`, in order. Words that stay are a change
/// each. Every change has heard words, since a word that was only added
/// shares the time of one beside it.
fn changes(heard: &[Word], wanted: &[&str]) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    let (mut heard_to, mut wanted_to) = (0, 0);
    let ends = std::iter::once((heard.len(), wanted.len()));
    for (at_heard, at_wanted) in unchanged(heard, wanted).into_iter().chain(ends) {
        let added = wanted_to..at_wanted;
        if heard_to < at_heard {
            changes.push(Change {
                heard: heard_to..at_heard,
                wanted: added,
            });
        } else if !added.is_empty()
            && let Some(before) = changes.last_mut()
        {
            before.wanted.end = at_wanted;
        }
        if at_heard < heard.len() {
            // Words added before the first one share its time.
            let from = if changes.is_empty() { 0 } else { at_wanted };
            changes.push(Change {
                heard: at_heard..at_heard + 1,
                wanted: from..at_wanted + 1,
            });
        }
        (heard_to, wanted_to) = (at_heard + 1, at_wanted + 1);
    }
    changes
}

/// Whether two words sound the same: by their letters and digits, since a
/// transcriber sets its own capitals and commas.
fn is_same(heard: &str, wanted: &str) -> bool {
    let sounded = |word: &str| -> String {
        word.chars()
            .filter(|letter| letter.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let heard_sounds = sounded(heard);
    heard.trim() == wanted || (!heard_sounds.is_empty() && heard_sounds == sounded(wanted))
}

/// The places of the words that stay, in both: a longest common
/// subsequence.
fn unchanged(heard: &[Word], wanted: &[&str]) -> Vec<(usize, usize)> {
    let same = |i: usize, j: usize| is_same(&heard[i].text, wanted[j]);
    // How many words stay from each pair of places on.
    let mut stay = vec![vec![0_usize; wanted.len() + 1]; heard.len() + 1];
    for i in (0..heard.len()).rev() {
        for j in (0..wanted.len()).rev() {
            stay[i][j] = if same(i, j) {
                stay[i + 1][j + 1] + 1
            } else {
                stay[i + 1][j].max(stay[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut places = Vec::new();
    while i < heard.len() && j < wanted.len() {
        if same(i, j) {
            places.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if stay[i + 1][j] >= stay[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    places
}

/// The words in the time of those heard: one for one if they are as many,
/// and otherwise each as long as it has letters.
fn shared_time(heard: &[Word], wanted: &[&str]) -> Vec<Word> {
    if heard.len() == wanted.len() {
        return heard
            .iter()
            .zip(wanted)
            .map(|(word, text)| Word {
                text: (*text).to_owned(),
                ..*word
            })
            .collect();
    }
    let from_ms = heard[0].from_ms;
    let to_ms = heard.iter().map(|word| word.to_ms).max().unwrap_or(from_ms);
    let letters =
        |words: &[&str]| -> u64 { words.iter().map(|word| word.chars().count() as u64).sum() };
    let at =
        |count: usize| from_ms + (to_ms - from_ms) * letters(&wanted[..count]) / letters(wanted);
    wanted
        .iter()
        .enumerate()
        .map(|(place, text)| Word {
            text: (*text).to_owned(),
            from_ms: at(place),
            to_ms: at(place + 1),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "We made area song here", each word a second long.
    fn heard() -> Vec<Word> {
        ["We", "made", "area", "song", "here"]
            .iter()
            .zip(0..)
            .map(|(text, second)| Word {
                text: (*text).to_owned(),
                from_ms: second * 1000,
                to_ms: second * 1000 + 1000,
            })
            .collect()
    }

    fn corrected_to(text: &str) -> Vec<(String, u64, u64)> {
        let wanted: Vec<&str> = text.split(' ').collect();
        corrected(&heard(), &wanted)
            .into_iter()
            .map(|word| (word.text, word.from_ms, word.to_ms))
            .collect()
    }

    fn word(text: &str, from_ms: u64, to_ms: u64) -> (String, u64, u64) {
        (text.to_owned(), from_ms, to_ms)
    }

    #[test]
    fn a_word_that_was_heard_as_two_takes_the_time_of_both() {
        assert_eq!(
            corrected_to("We made Aeriasong here"),
            [
                word("We", 0, 1000),
                word("made", 1000, 2000),
                word("Aeriasong", 2000, 4000),
                word("here", 4000, 5000)
            ]
        );
    }

    #[test]
    fn words_replaced_one_for_one_keep_their_times() {
        assert_eq!(
            corrected_to("We mate Aeria song here")[1..3],
            [word("mate", 1000, 2000), word("Aeria", 2000, 3000)]
        );
    }

    #[test]
    fn an_added_word_shares_the_time_of_one_beside_it() {
        assert_eq!(
            corrected_to("So We made area song here")[..2],
            [word("So", 0, 500), word("We", 500, 1000)]
        );
        assert_eq!(
            corrected_to("We made area song here, now")[4..],
            [word("here,", 4000, 4625), word("now", 4625, 5000)]
        );
        assert_eq!(
            corrected_to("We made made area song here")[1..3],
            [word("made", 1000, 1500), word("made", 1500, 2000)]
        );
    }

    #[test]
    fn a_word_stays_whatever_its_capitals_and_commas() {
        assert_eq!(
            corrected_to("we, MADE it here.")[..2],
            [word("we,", 0, 1000), word("MADE", 1000, 2000)]
        );
        assert_eq!(
            corrected_to("we, MADE it here.")[3],
            word("here.", 4000, 5000)
        );
    }

    #[test]
    fn whatever_is_written_is_kept_in_order_within_the_line() {
        for text in [
            "We",
            "here",
            "song area made We",
            "entirely other words than those that were heard",
            "here We here made here",
            "a We b made c area d song e here f",
        ] {
            let words = corrected_to(text);

            let kept: Vec<&str> = words.iter().map(|(text, _, _)| text.as_str()).collect();
            assert_eq!(kept.join(" "), text);
            assert!(words.iter().all(|(_, from, to)| from <= to && *to <= 5000));
            assert!(
                words.windows(2).all(|pair| pair[0].2 <= pair[1].1),
                "{words:?}"
            );
        }
    }
}
