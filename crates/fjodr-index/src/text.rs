use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn key(s: &[u8]) -> u32 {
    s.iter().take(3).fold(0, |v, &b| v << 8 | b as u32)
}

// Neither sentinel occurs in valid UTF-8. Pad short start keys with NUL.
pub fn start(s: &[u8], word: bool) -> u32 {
    (if word { 0xfe0000 } else { 0xff0000 })
        | (s[0] as u32) << 8
        | s.get(1).copied().unwrap_or(0) as u32
}
pub fn grams(s: &str, mut emit: impl FnMut(u32)) {
    let b = s.as_bytes();
    for i in 0..b.len() {
        for n in 1..=3.min(b.len() - i) {
            emit(key(&b[i..i + n]))
        }
        if i == 0
            || (!b[i - 1].is_ascii_alphanumeric() && b[i - 1] < 128)
            || (b[i - 1] >= 128
                && s.is_char_boundary(i)
                && !s[..i].ends_with(char::is_alphanumeric))
        {
            for n in 1..=2.min(b.len() - i) {
                emit(start(&b[i..i + n], true));
                if i == 0 {
                    emit(start(&b[..n], false))
                }
            }
        }
    }
}
