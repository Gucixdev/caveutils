//! Typo tolerance (`--typos`): a word looked for as a piece of text with a few mistakes in it. A mistake is a character
//! changed, left out or added, or two neighbours swapped. Where the word comes closest is found with the bit-parallel
//! method of Myers, with Hyyrö's addition for swaps: one step of a few instructions for every character of the line.
//! Which characters of the line matched is worked out afterwards, on the few characters around that place.

/// The longest word that fits the bits.
const LONGEST: usize = 64;

/// How many mistakes a word of so many characters may have. A short word with a mistake would be found anywhere.
pub fn allowed(length: usize) -> usize {
    match length {
        0..=4 => 0,
        5..=8 => 1,
        9..=LONGEST => 2,
        _ => 0,
    }
}

/// A word that may be found with mistakes.
pub struct Loose {
    word: Vec<char>,
    errors: usize,
    /// The places of the word that hold each character, one bit a place: ASCII by its number, the others in a list.
    ascii: [u64; 128],
    others: Vec<(char, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Near {
    pub start: usize,
    pub end: usize,
    pub errors: usize,
}

impl Loose {
    /// None for a word that is not to be found with mistakes.
    pub fn new(word: &[char]) -> Option<Loose> {
        Loose::within(word, allowed(word.len()))
    }

    fn within(word: &[char], errors: usize) -> Option<Loose> {
        if errors == 0 || word.is_empty() || word.len() > LONGEST {
            return None;
        }
        let mut loose = Loose { word: word.to_vec(), errors, ascii: [0; 128], others: Vec::new() };
        for (i, &c) in word.iter().enumerate() {
            match loose.ascii.get_mut(c as usize) {
                Some(places) => *places |= 1 << i,
                None => match loose.others.iter_mut().find(|o| o.0 == c) {
                    Some(other) => other.1 |= 1 << i,
                    None => loose.others.push((c, 1 << i)),
                },
            }
        }
        Some(loose)
    }

    fn places(&self, c: char) -> u64 {
        match self.ascii.get(c as usize) {
            Some(&places) => places,
            None => self.others.iter().find(|o| o.0 == c).map_or(0, |o| o.1),
        }
    }

    /// Where the text comes closest to the word, the first such place: how many mistakes it takes and where it ends.
    /// None when it takes more than are allowed.
    fn closest(&self, text: impl Iterator<Item = char>) -> Option<(usize, usize)> {
        let last = 1u64 << (self.word.len() - 1);
        // the differences between neighbouring cells of one column of the table of distances: +1 and -1
        let (mut up, mut down, mut diagonal, mut before) = (u64::MAX, 0u64, 0u64, 0u64);
        let mut distance = self.word.len();
        let mut best = None;
        for (i, c) in text.enumerate() {
            let here = self.places(c);
            let swapped = ((!diagonal & here) << 1) & before;
            diagonal = (((here & up).wrapping_add(up)) ^ up) | here | down | swapped;
            let right = down | !(diagonal | up);
            let left = diagonal & up;
            if right & last != 0 {
                distance += 1;
            } else if left & last != 0 {
                distance -= 1;
            }
            // nothing is shifted in: the word may start anywhere in the text
            let shifted = right << 1;
            up = (left << 1) | !(diagonal | shifted);
            down = diagonal & shifted;
            before = here;
            if distance <= self.errors && best.is_none_or(|(errors, _)| distance < errors) {
                best = Some((distance, i + 1));
                if distance == 0 {
                    break;
                }
            }
        }
        best
    }

    /// The closest place in a text of `length` characters, `at` giving them as they count (case, accents).
    pub fn find(&self, length: usize, at: impl Fn(usize) -> char) -> Option<Near> {
        let (errors, end) = self.closest((0..length).map(&at))?;
        let start = self.align(end, &at, |_| {});
        Some(Near { start, end, errors })
    }

    /// Walks the closest way back from `end`: returns where it starts and hands the characters of the text that are
    /// characters of the word to `matched`, the last first.
    pub fn align(&self, end: usize, at: &impl Fn(usize) -> char, mut matched: impl FnMut(usize)) -> usize {
        let word = &self.word;
        // a place of the text further back than this would take more mistakes than are allowed
        let from = end.saturating_sub(word.len() + self.errors);
        let wide = end - from + 1;
        let text: Vec<char> = (from..end).map(at).collect();
        let table = distances(word, &text);
        let cell = |i: usize, j: usize| table[i * wide + j] as usize;
        let (mut i, mut j) = (word.len(), wide - 1);
        while i > 0 {
            let here = cell(i, j);
            if j > 0 && word[i - 1] == text[j - 1] && here == cell(i - 1, j - 1) {
                matched(from + j - 1);
                (i, j) = (i - 1, j - 1);
            } else if i > 1 && j > 1 && word[i - 1] == text[j - 2] && word[i - 2] == text[j - 1] && here == cell(i - 2, j - 2) + 1 {
                matched(from + j - 1);
                matched(from + j - 2);
                (i, j) = (i - 2, j - 2);
            } else if j > 0 && here == cell(i - 1, j - 1) + 1 {
                (i, j) = (i - 1, j - 1);
            } else if here == cell(i - 1, j) + 1 {
                i -= 1;
            } else {
                j -= 1;
            }
        }
        from + j
    }
}

/// The table of distances between each start of the word and each piece of the text ending at each place: row by row,
/// `text.len() + 1` cells a row.
fn distances(word: &[char], text: &[char]) -> Vec<u8> {
    let wide = text.len() + 1;
    let mut table = vec![0u8; (word.len() + 1) * wide];
    for i in 1..=word.len() {
        table[i * wide] = i as u8;
        for j in 1..wide {
            let change = table[(i - 1) * wide + j - 1] + u8::from(word[i - 1] != text[j - 1]);
            let mut least = change.min(table[(i - 1) * wide + j] + 1).min(table[i * wide + j - 1] + 1);
            if i > 1 && j > 1 && word[i - 1] == text[j - 2] && word[i - 2] == text[j - 1] {
                least = least.min(table[(i - 2) * wide + j - 2] + 1);
            }
            table[i * wide + j] = least;
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(letters: &[char], longest: usize) -> Vec<Vec<char>> {
        let mut all = vec![Vec::new()];
        let mut from = 0;
        for _ in 0..longest {
            let to = all.len();
            for i in from..to {
                for &c in letters {
                    let mut w: Vec<char> = all[i].clone();
                    w.push(c);
                    all.push(w);
                }
            }
            from = to;
        }
        all
    }

    /// The bits against the table, on every word of up to five and every text of up to six of three letters.
    #[test]
    fn the_bits_find_what_the_table_finds() {
        let letters = ['a', 'b', 'ż'];
        let texts = words(&letters, 6);
        let mut found = 0;
        for word in words(&letters, 5).iter().skip(1) {
            for errors in 1..=2 {
                let loose = Loose::within(word, errors).expect("a word");
                for text in &texts {
                    let wide = text.len() + 1;
                    let table = distances(word, text);
                    let ends = &table[word.len() * wide + 1..];
                    let want = ends.iter().enumerate().min_by_key(|e| (*e.1, e.0)).map(|(i, &d)| (d as usize, i + 1)).filter(|w| w.0 <= errors);
                    assert_eq!(loose.closest(text.iter().copied()), want, "{word:?} in {text:?} with {errors}");
                    found += usize::from(want.is_some());
                }
            }
        }
        assert!(found > 100_000);
    }

    /// The longest word fills all the bits.
    #[test]
    fn sixty_four_characters() {
        let word: Vec<char> = ('a'..='z').cycle().take(64).collect();
        let loose = Loose::new(&word).expect("a word");
        let mut text: Vec<char> = "xx".chars().chain(word.iter().copied()).collect();
        text.swap(40, 41);
        text.remove(10);
        assert_eq!(loose.find(text.len(), |i| text[i]), Some(Near { start: 2, end: 65, errors: 2 }));
        assert!(Loose::new(&['a'; 65]).is_none());
    }

    fn matched(word: &str, text: &str) -> Option<(usize, String)> {
        let word: Vec<char> = word.chars().collect();
        let text: Vec<char> = text.chars().collect();
        let loose = Loose::new(&word)?;
        let near = loose.find(text.len(), |i| text[i])?;
        let mut places = Vec::new();
        assert_eq!(loose.align(near.end, &|i| text[i], |p| places.push(p)), near.start);
        let mut shown: Vec<char> = text.clone();
        for p in places {
            shown[p] = shown[p].to_ascii_uppercase();
        }
        Some((near.errors, shown.into_iter().collect()))
    }

    #[test]
    fn each_kind_of_mistake() {
        let is = |errors, shown: &str| Some((errors, shown.to_string()));
        assert_eq!(matched("laucnher", "src/launcher.rs"), is(1, "src/LAUNCHER.rs"));
        assert_eq!(matched("lanncher", "src/launcher.rs"), is(1, "src/LAuNCHER.rs"));
        assert_eq!(matched("launccher", "src/launcher.rs"), is(1, "src/LAUNCHER.rs"));
        assert_eq!(matched("lanchr", "src/launcher.rs"), None);
        assert_eq!(matched("mneus", "a menus b"), is(1, "a MENUS b"));
        assert_eq!(matched("menux", "a menus b"), is(1, "a MENUs b"));
        assert_eq!(matched("menu", "menu"), None);
        assert_eq!(matched("menus", "m e n u s"), None);
    }
}
