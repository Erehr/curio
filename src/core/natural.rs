//! The order of names as a person expects it: `page 2` before `page 10`, `Łódź` beside `Lodz`, without regard to case.

use std::cmp::Ordering;

use icu_normalizer::DecomposingNormalizerBorrowed;

/// Natural order in which names apart only in case are equal (`NAME_ORDER` in SQL).
/// No index or other part of the schema may use it, as programs without it couldn't open the library.
pub fn collate(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    by_letters(a, b).then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
}

/// Natural order in which only the same text is equal.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    collate(a, b).then_with(|| a.cmp(b))
}

/// Runs of digits compared as numbers, the rest letter by letter without case and accents.
fn by_letters(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    loop {
        if i < x.len() && j < y.len() && x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (m, n) = (number(&x[i..]), number(&y[j..]));
            (i, j) = (i + m.len(), j + n.len());
            let (m, n) = (significant(m), significant(n));
            match m.len().cmp(&n.len()).then_with(|| m.cmp(n)) {
                Ordering::Equal => continue,
                other => return other,
            }
        }
        match (letter(a, &mut i), letter(b, &mut j)) {
            (None, None) => return Ordering::Equal,
            (c, d) if c == d => {}
            (c, d) => return c.cmp(&d),
        }
    }
}

fn number(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|c| !c.is_ascii_digit()).unwrap_or(s.len())]
}

fn significant(digits: &[u8]) -> &[u8] {
    &digits[digits.iter().position(|&c| c != b'0').unwrap_or(digits.len())..]
}

/// The next letter from `at` on, in lower case and without its accent.
fn letter(s: &str, at: &mut usize) -> Option<char> {
    loop {
        let byte = *s.as_bytes().get(*at)?;
        if byte.is_ascii() {
            *at += 1;
            return Some(byte.to_ascii_lowercase() as char);
        }
        let c = s[*at..].chars().next()?;
        *at += c.len_utf8();
        // an accent apart from its letter, as names from a Mac have them
        if !('\u{300}'..='\u{36F}').contains(&c) {
            return Some(plain(c));
        }
    }
}

/// A letter in lower case, a Latin one also without its accent.
fn plain(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'æ' => 'a',
        'đ' | 'ð' => 'd',
        'ħ' => 'h',
        'ı' => 'i',
        'ł' => 'l',
        'ø' | 'œ' => 'o',
        'ß' => 's',
        'ŧ' => 't',
        '\u{C0}'..='\u{24F}' | '\u{1E00}'..='\u{1EFF}' => DecomposingNormalizerBorrowed::new_nfd().normalize_iter([c].into_iter()).next().unwrap_or(c),
        _ => c,
    }
}
