//! Deterministic text normalization, identifiers, and title-similarity primitives.
//!
//! The routines in this module deliberately perform no I/O. Accent folding and
//! tokenization mirror the Python intelligence layer so persisted IDs and story
//! clusters remain compatible across both implementations.

use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::LazyLock,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Replace every `<[^>]+>` match with one space without panicking on malformed HTML.
fn replace_html_tags(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(open) = remaining.find('<') {
        output.push_str(&remaining[..open]);
        let after_open = &remaining[open + 1..];
        if let Some(close) = after_open.find('>')
            && close > 0
        {
            output.push(' ');
            remaining = &after_open[close + 1..];
            continue;
        }
        output.push('<');
        remaining = after_open;
    }
    output.push_str(remaining);
    output
}

const STOPWORDS: &[&str] = &[
    "a", "ao", "aos", "as", "com", "como", "da", "das", "de", "do", "dos", "e", "ela", "ele", "em",
    "entre", "essa", "esse", "esta", "este", "eu", "foi", "ha", "isso", "isto", "ja", "lhe",
    "mais", "mas", "me", "mesmo", "meu", "minha", "muito", "na", "nao", "nas", "nem", "no", "nos",
    "nossa", "nosso", "num", "numa", "o", "os", "ou", "para", "pela", "pelo", "por", "qual",
    "quando", "que", "quem", "se", "sem", "ser", "seu", "seus", "so", "sob", "sobre", "sua",
    "suas", "tambem", "te", "tem", "um", "uma", "vai", "voce", "vez", "the", "and", "of", "about",
    "after", "all", "also", "an", "any", "are", "at", "be", "been", "before", "being", "but", "by",
    "can", "could", "did", "does", "for", "from", "had", "has", "have", "he", "her", "here", "his",
    "how", "if", "in", "into", "is", "it", "its", "may", "more", "most", "new", "not", "on", "or",
    "our", "out", "over", "said", "says", "she", "some", "such", "than", "that", "their", "them",
    "then", "there", "these", "they", "this", "those", "to", "up", "us", "use", "was", "we",
    "were", "what", "when", "where", "which", "while", "who", "will", "with", "would", "you",
    "your", "vs", "via",
];

static STOPWORD_SET: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| STOPWORDS.iter().copied().collect());

const SUFFIXES: &[&str] = &[
    "amente", "mente", "acoes", "amento", "encias", "ancia", "encia", "icao", "coes", "cao",
    "adora", "ador", "ario", "aria", "indo", "ando", "endo", "adas", "ados", "idas", "idos", "iva",
    "ivo",
];

/// Lowercase text, replace HTML tags with spaces, remove diacritics, and collapse
/// whitespace. For example, `"SELIC"` and `"inflação"` become `"selic"` and
/// `"inflacao"`.
#[must_use]
pub fn normalize(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    replace_html_tags(text)
        .nfkd()
        .filter(|character| !is_combining_mark(*character))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Remove HTML tags and collapse whitespace without changing letter case or accents.
#[must_use]
pub fn strip_html(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    replace_html_tags(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_boundary_character(character: char, unicode_words: bool) -> bool {
    if unicode_words {
        character.is_alphanumeric() || character == '_'
    } else {
        character.is_ascii_alphanumeric()
    }
}

/// Test a byte span against Python-style word boundaries. `unicode_words` selects
/// `\w` semantics; otherwise the relevance gate's `[a-z0-9]` semantics are used.
pub(crate) fn has_word_boundaries(
    text: &str,
    start: usize,
    end: usize,
    unicode_words: bool,
) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(|character| is_boundary_character(character, unicode_words))
        && !after.is_some_and(|character| is_boundary_character(character, unicode_words))
}

/// Find the next whole-word phrase at or after `from`, returning byte offsets.
pub(crate) fn find_word_span(
    text: &str,
    phrase: &str,
    from: usize,
    unicode_words: bool,
) -> Option<(usize, usize)> {
    if phrase.is_empty() {
        return None;
    }
    text.match_indices(phrase)
        .filter(|(start, _)| *start >= from)
        .map(|(start, _)| (start, start + phrase.len()))
        .find(|(start, end)| has_word_boundaries(text, *start, *end, unicode_words))
}

/// Case-insensitive, accent-insensitive whole-word matching on normalized text.
/// ASCII letters and digits are considered word characters, matching the market
/// relevance gate (`juros` therefore does not match `conjuros`).
#[must_use]
pub fn contains_word(text: &str, phrase: &str) -> bool {
    let normalized_text = normalize(text);
    let normalized_phrase = normalize(phrase);
    contains_normalized_word(&normalized_text, &normalized_phrase)
}

/// Whole-word matching for text that has already been passed through [`normalize`].
#[must_use]
pub fn contains_normalized_word(text: &str, phrase: &str) -> bool {
    find_word_span(text, phrase, 0, false).is_some()
}

/// Alias for [`contains_word`] that makes the boundary behavior explicit at call sites.
#[must_use]
pub fn word_boundary_match(text: &str, phrase: &str) -> bool {
    contains_word(text, phrase)
}

/// Return the first 16 hexadecimal SHA-256 characters of the normalized URL.
/// Normalization is exactly `trim -> remove trailing slashes -> lowercase`.
#[must_use]
pub fn article_id(url: &str) -> String {
    let normalized_url = url.trim().trim_end_matches('/').to_lowercase();
    sha256_prefix(&normalized_url, 16)
}

/// Return the stable 12-character story ID derived from the lead title and URL.
#[must_use]
pub fn cluster_id(title: &str, url: &str) -> String {
    sha256_prefix(&format!("{title}|{url}"), 12)
}

fn sha256_prefix(value: &str, length: usize) -> String {
    let digest = Sha256::digest(value.as_bytes());
    format!("{digest:x}")[..length].to_owned()
}

/// Apply the conservative Portuguese/English suffix stripping used by title IDF.
#[must_use]
pub fn stem(token: &str) -> String {
    let length = token.chars().count();
    if length <= 4 {
        return token.to_owned();
    }
    if token.ends_with("oes") && length >= 5 {
        return format!("{}ao", &token[..token.len() - 3]);
    }
    for suffix in SUFFIXES {
        if token.ends_with(suffix) && length - suffix.chars().count() >= 4 {
            return token[..token.len() - suffix.len()].to_owned();
        }
    }
    if token.ends_with("ies") && length > 5 {
        return format!("{}y", &token[..token.len() - 3]);
    }
    if token.ends_with("es") && length > 5 {
        return token[..token.len() - 2].to_owned();
    }
    if token.ends_with('s') && length > 4 && !token.ends_with("ss") {
        return token[..token.len() - 1].to_owned();
    }
    token.to_owned()
}

/// Normalize, split on non-ASCII-alphanumerics, remove stopwords/numbers, and stem.
#[must_use]
pub fn tokenize(text: &str) -> Vec<String> {
    normalize(text)
        .split(|character: char| !(character.is_ascii_lowercase() || character.is_ascii_digit()))
        .filter(|token| {
            token.chars().count() >= 3
                && !token.bytes().all(|byte| byte.is_ascii_digit())
                && !STOPWORD_SET.contains(token)
        })
        .map(stem)
        .collect()
}

/// Smoothed inverse document frequency over a corpus of token lists.
#[must_use]
pub fn build_idf(documents: &[Vec<String>]) -> BTreeMap<String, f64> {
    let total = documents.len().max(1) as f64;
    let mut document_frequency: BTreeMap<String, usize> = BTreeMap::new();
    for document in documents {
        let unique: BTreeSet<_> = document.iter().collect();
        for term in unique {
            *document_frequency.entry(term.clone()).or_default() += 1;
        }
    }
    document_frequency
        .into_iter()
        .map(|(term, count)| {
            let weight = ((total + 1.0) / (count as f64 + 0.5)).ln() + 1.0;
            (term, weight)
        })
        .collect()
}

/// Sub-linear term frequency multiplied by IDF.
#[must_use]
pub fn weighted_vector(tokens: &[String], idf: &BTreeMap<String, f64>) -> BTreeMap<String, f64> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for token in tokens {
        *counts.entry(token).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(term, count)| {
            let weight = (1.0 + (count as f64).ln()) * idf.get(term).copied().unwrap_or(1.0);
            (term.to_owned(), weight)
        })
        .collect()
}

/// Cosine similarity between two weighted sparse vectors.
#[must_use]
pub fn cosine(a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (smaller, larger) = if a.len() > b.len() { (b, a) } else { (a, b) };
    let dot: f64 = smaller
        .iter()
        .map(|(term, weight)| weight * larger.get(term).copied().unwrap_or(0.0))
        .sum();
    if dot <= 0.0 {
        return 0.0;
    }
    let norm_a = a.values().map(|weight| weight * weight).sum::<f64>().sqrt();
    let norm_b = b.values().map(|weight| weight * weight).sum::<f64>().sqrt();
    if norm_a <= 0.0 || norm_b <= 0.0 {
        0.0
    } else {
        dot / (norm_a * norm_b)
    }
}

/// Jaccard similarity of two token sets.
#[must_use]
pub fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let intersection = a.intersection(b).count();
    if intersection == 0 {
        return 0.0;
    }
    intersection as f64 / a.union(b).count() as f64
}

/// Take at most `length` Unicode scalar values, rather than slicing UTF-8 bytes.
#[must_use]
pub fn take_chars(text: &str, length: usize) -> String {
    text.chars().take(length).collect()
}

/// Cut at a word boundary and append an ellipsis when text exceeds `max_len`.
#[must_use]
pub fn smart_truncate(text: &str, max_len: usize, ellipsis: &str) -> String {
    let text = text.trim();
    let characters: Vec<char> = text.chars().collect();
    if characters.len() <= max_len {
        return text.to_owned();
    }
    let mut cut: String = characters.iter().take(max_len).collect();
    if let Some(space) = cut.rfind(' ')
        && cut[..space].chars().count() as f64 > max_len as f64 * 0.6
    {
        cut.truncate(space);
    }
    format!(
        "{}{}",
        cut.trim_end_matches([' ', ',', ';', ':', '-', '—']),
        ellipsis
    )
}

/// Return the first complete sentence, or a word-safe truncation.
#[must_use]
pub fn first_sentence(text: &str, max_len: usize) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    for (index, character) in text.char_indices() {
        if !matches!(character, '.' | '!' | '?') {
            continue;
        }
        let punctuation_end = index + character.len_utf8();
        let following = text[punctuation_end..].chars().next();
        if following.is_some_and(|next| !next.is_whitespace()) {
            continue;
        }
        let match_end = punctuation_end
            + following
                .filter(|next| next.is_whitespace())
                .map_or(0, char::len_utf8);
        if text[..match_end].chars().count() <= max_len {
            return text[..match_end].trim().to_owned();
        }
        break;
    }
    smart_truncate(text, max_len, "…")
}

/// Round to a fixed number of decimal places for stable JSON and score parity.
pub(crate) fn round_to(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

/// Estimated reading minutes at 200 words per minute, with a minimum of one.
#[must_use]
pub fn read_minutes(title: &str, summary: &str) -> i64 {
    let words = title.split_whitespace().count() + summary.split_whitespace().count();
    words.saturating_add(199).saturating_div(200).max(1) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_strips_portuguese_accents_html_and_case() {
        assert_eq!(
            normalize("  <p>SELIC, inflação e orçamento</p>\nESTÁVEL  "),
            "selic, inflacao e orcamento estavel"
        );
        assert_eq!(strip_html("<b>Inflação</b>\n Alta"), "Inflação Alta");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn matching_is_case_insensitive_and_respects_word_boundaries() {
        assert!(contains_word("Copom mantém os JUROS", "juros"));
        assert!(contains_word("A SELIC permanece alta", "selic"));
        assert!(!contains_word("Os conjuros foram publicados", "juros"));
        assert!(!contains_word("selicidade", "selic"));
        assert!(contains_word("Petrobras anuncia resultado", "PETROBRAS"));
    }

    #[test]
    fn deterministic_ids_match_python_url_and_cluster_hashing() {
        assert_eq!(
            article_id(" HTTPS://Example.COM/News/PETR4/// "),
            "840f78383252dfa2"
        );
        assert_eq!(
            cluster_id("Copom mantém Selic", "https://example.com/a"),
            "f5197d8190cf"
        );
        assert_eq!(
            article_id("https://example.com/a"),
            article_id("HTTPS://EXAMPLE.COM/a/")
        );
    }

    #[test]
    fn tokenization_stemming_and_cosine_are_deterministic() {
        assert_eq!(
            tokenize("As ações e os lucros de 2026"),
            vec!["acao", "lucro"]
        );
        let documents = vec![
            tokenize("Selic cai e Ibovespa sobe"),
            tokenize("Selic sobe"),
        ];
        let idf = build_idf(&documents);
        let first = weighted_vector(&documents[0], &idf);
        let second = weighted_vector(&documents[1], &idf);
        assert!(cosine(&first, &second) > 0.0);
        assert_eq!(cosine(&first, &BTreeMap::new()), 0.0);
    }

    #[test]
    fn reading_time_and_sentence_helpers_handle_unicode() {
        assert_eq!(read_minutes("Selic", ""), 1);
        assert_eq!(read_minutes("", &"palavra ".repeat(401)), 3);
        assert_eq!(
            first_sentence("Inflação cai. Selic também cai.", 190),
            "Inflação cai."
        );
        assert_eq!(take_chars("inflação", 5), "infla");
        assert!(smart_truncate(&"mercado ".repeat(40), 30, "…").ends_with('…'));
    }
}
