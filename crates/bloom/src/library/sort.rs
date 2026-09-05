//! Alphabetical order for artist and album names, as people expect it:
//! without a leading article ("The Strokes" under S), ignoring case,
//! accents and leading punctuation ("…And You Will Know Us…" under A).

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Leading words left out when sorting (English, as most players do: in
/// other languages they're too often part of a name).
const ARTICLES: &[&str] = &["the", "a", "an"];

/// The key `name` sorts by. A name that's nothing but an article keeps it
/// ("The", "A"), and only one is dropped, so "The The" sorts as "the".
pub fn sort_key(name: &str) -> String {
    let folded: String = name
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    // Leading punctuation and spaces don't count ("'Til Tuesday", "...").
    let trimmed = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
    let trimmed = if trimmed.is_empty() {
        folded.trim()
    } else {
        trimmed
    };
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let rest = match words.as_slice() {
        [first, rest @ ..] if !rest.is_empty() && ARTICLES.contains(first) => rest,
        all => all,
    };
    // And none straight after the article ("The '59 Sound").
    let key = rest.join(" ");
    match key.trim_start_matches(|c: char| !c.is_alphanumeric()) {
        "" => key,
        trimmed => trimmed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(names: &[&str]) -> Vec<String> {
        let mut v: Vec<&str> = names.to_vec();
        v.sort_by_key(|n| sort_key(n));
        v.into_iter().map(String::from).collect()
    }

    #[test]
    fn leaves_out_a_leading_article() {
        assert_eq!(sort_key("The Strokes"), "strokes");
        assert_eq!(sort_key("The Hives"), "hives");
        assert_eq!(sort_key("A Tribe Called Quest"), "tribe called quest");
        assert_eq!(sort_key("An Horse"), "horse");
        // Only one, and never the whole name.
        assert_eq!(sort_key("The The"), "the");
        assert_eq!(sort_key("The"), "the");
        assert_eq!(sort_key("A"), "a");
        // Not an article: part of a word.
        assert_eq!(sort_key("Theory of a Deadman"), "theory of a deadman");
        assert_eq!(sort_key("Anathema"), "anathema");
    }

    #[test]
    fn ignores_case_accents_and_leading_punctuation() {
        assert_eq!(sort_key("Ólafur Arnalds"), "olafur arnalds");
        assert_eq!(sort_key("Björk"), "bjork");
        assert_eq!(sort_key("...And You Will Know Us"), "and you will know us");
        assert_eq!(sort_key("'Til Tuesday"), "til tuesday");
        assert_eq!(sort_key("The '59 Sound"), "59 sound");
        assert_eq!(sort_key("!!!"), "!!!", "all punctuation is kept as it is");
    }

    #[test]
    fn sorts_like_a_record_shop() {
        assert_eq!(
            sorted(&[
                "The Strokes",
                "Sigur Rós",
                "The The",
                "Talking Heads",
                "The Hives",
                "Hot Chip"
            ]),
            [
                "The Hives",
                "Hot Chip",
                "Sigur Rós",
                "The Strokes",
                "Talking Heads",
                "The The"
            ]
        );
    }
}
