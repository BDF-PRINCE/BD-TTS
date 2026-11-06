//! The Kokoro v1.0 phoneme vocabulary, copied from the model's `config.json`.
//!
//! Token 0 is the padding token used by the exported graph; every other entry
//! maps one IPA symbol (or punctuation mark) to its id.

use std::collections::HashMap;
use std::sync::OnceLock;

/// `(symbol, id)` pairs exactly as shipped inside `kokoro_onnx/config.json`.
pub const VOCAB: &[(&str, i64)] = &[
    (";", 1),
    (":", 2),
    (",", 3),
    (".", 4),
    ("!", 5),
    ("?", 6),
    ("—", 9),
    ("…", 10),
    ("\"", 11),
    ("(", 12),
    (")", 13),
    ("“", 14),
    ("”", 15),
    (" ", 16),
    ("\u{0303}", 17),
    ("ʣ", 18),
    ("ʥ", 19),
    ("ʦ", 20),
    ("ʨ", 21),
    ("ᵝ", 22),
    ("\u{AB67}", 23),
    ("A", 24),
    ("I", 25),
    ("O", 31),
    ("Q", 33),
    ("S", 35),
    ("T", 36),
    ("W", 39),
    ("Y", 41),
    ("ᵊ", 42),
    ("a", 43),
    ("b", 44),
    ("c", 45),
    ("d", 46),
    ("e", 47),
    ("f", 48),
    ("h", 50),
    ("i", 51),
    ("j", 52),
    ("k", 53),
    ("l", 54),
    ("m", 55),
    ("n", 56),
    ("o", 57),
    ("p", 58),
    ("q", 59),
    ("r", 60),
    ("s", 61),
    ("t", 62),
    ("u", 63),
    ("v", 64),
    ("w", 65),
    ("x", 66),
    ("y", 67),
    ("z", 68),
    ("ɑ", 69),
    ("ɐ", 70),
    ("ɒ", 71),
    ("æ", 72),
    ("β", 75),
    ("ɔ", 76),
    ("ɕ", 77),
    ("ç", 78),
    ("ɖ", 80),
    ("ð", 81),
    ("ʤ", 82),
    ("ə", 83),
    ("ɚ", 85),
    ("ɛ", 86),
    ("ɜ", 87),
    ("ɟ", 90),
    ("ɡ", 92),
    ("ɥ", 99),
    ("ɨ", 101),
    ("ɪ", 102),
    ("ʝ", 103),
    ("ɯ", 110),
    ("ɰ", 111),
    ("ŋ", 112),
    ("ɳ", 113),
    ("ɲ", 114),
    ("ɴ", 115),
    ("ø", 116),
    ("ɸ", 118),
    ("θ", 119),
    ("œ", 120),
    ("ɹ", 123),
    ("ɾ", 125),
    ("ɻ", 126),
    ("ʁ", 128),
    ("ɽ", 129),
    ("ʂ", 130),
    ("ʃ", 131),
    ("ʈ", 132),
    ("ʧ", 133),
    ("ʊ", 135),
    ("ʋ", 136),
    ("ʌ", 138),
    ("ɣ", 139),
    ("ɤ", 140),
    ("χ", 142),
    ("ʎ", 143),
    ("ʒ", 147),
    ("ʔ", 148),
    ("ˈ", 156),
    ("ˌ", 157),
    ("ː", 158),
    ("ʰ", 162),
    ("ʲ", 164),
    ("↓", 169),
    ("→", 171),
    ("↗", 172),
    ("↘", 173),
    ("ᵻ", 177),
];

static MAP: OnceLock<HashMap<char, i64>> = OnceLock::new();

/// Symbol -> token id.
pub fn map() -> &'static HashMap<char, i64> {
    MAP.get_or_init(|| {
        let mut map = HashMap::with_capacity(VOCAB.len());
        for (symbol, id) in VOCAB {
            if let Some(ch) = symbol.chars().next() {
                map.insert(ch, *id);
            }
        }
        map
    })
}

/// Drops symbols the model does not know, mirroring the Python tokenizer.
pub fn phonemes_to_tokens(phonemes: &str) -> Vec<i64> {
    let map = map();
    phonemes
        .chars()
        .filter_map(|c| map.get(&c).copied())
        .collect()
}

/// Keeps only the symbols that survive tokenisation, one to one with the ids.
pub fn known_phonemes(phonemes: &str) -> String {
    let map = map();
    phonemes.chars().filter(|c| map.contains_key(c)).collect()
}

pub const MAX_TOKENS: usize = 510;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocab_is_unique_and_well_formed() {
        for window in VOCAB.windows(2) {
            assert!(window[0].1 < window[1].1, "ids must ascend: {:?}", window);
        }
        let map = map();
        assert_eq!(map.len(), VOCAB.len());
        assert_eq!(map.get(&' '), Some(&16));
        assert_eq!(map.get(&'.'), Some(&4));
        assert_eq!(map.get(&'ə'), Some(&83));
    }

    #[test]
    fn tokenisation_drops_unknown_symbols() {
        let tokens = phonemes_to_tokens("həlˈoʊ wˈɜːld.");
        assert_eq!(tokens.first(), Some(&50));
        assert_eq!(tokens.last(), Some(&4));
        assert_eq!(phonemes_to_tokens("🙂☃").len(), 0);
        assert_eq!(known_phonemes("a🙂b"), "ab");
    }
}
