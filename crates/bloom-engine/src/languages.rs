//! Language codes as discs, files and settings write them: ISO 639-1
//! (`"fr"`), 639-2/T (`"fra"`) or 639-2/B (`"fre"`), any case.

/// The ISO 639-2 bibliographic codes that differ from the terminology
/// ones (`"fre"` for `"fra"`), which files and some discs use.
const BIBLIOGRAPHIC: [(&str, &str); 20] = [
    ("alb", "sqi"),
    ("arm", "hye"),
    ("baq", "eus"),
    ("bur", "mya"),
    ("chi", "zho"),
    ("cze", "ces"),
    ("dut", "nld"),
    ("fre", "fra"),
    ("geo", "kat"),
    ("ger", "deu"),
    ("gre", "ell"),
    ("ice", "isl"),
    ("mac", "mkd"),
    ("mao", "mri"),
    ("may", "msa"),
    ("per", "fas"),
    ("rum", "ron"),
    ("slo", "slk"),
    ("tib", "bod"),
    ("wel", "cym"),
];

/// `code` as an ISO 639-3 (= 639-2/T) code, if it's a language's code.
pub fn normalise(code: &str) -> Option<&'static str> {
    let code = code.trim().to_ascii_lowercase();
    let code = BIBLIOGRAPHIC
        .iter()
        .find(|(b, _)| *b == code)
        .map_or(code.as_str(), |(_, t)| t);
    match code.len() {
        2 => isolang::Language::from_639_1(code),
        3 => isolang::Language::from_639_3(code),
        _ => None,
    }
    .map(|l| l.to_639_3())
}

/// `a` and `b` name the same language (`"fre"`, `"fra"` and `"FR"` do).
pub fn same(a: &str, b: &str) -> bool {
    match (normalise(a), normalise(b)) {
        (Some(a), Some(b)) => a == b,
        _ => !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim()),
    }
}

/// Where `language` comes in `preferred` (most wanted first), if it does.
pub fn rank(preferred: &[String], language: &str) -> Option<usize> {
    preferred.iter().position(|p| same(p, language))
}

/// The language of the desktop session (`LANGUAGE`, `LC_ALL`,
/// `LC_MESSAGES`, `LANG`) as an ISO 639-3 code; English if it can't be
/// told.
pub fn system() -> &'static str {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        // LANGUAGE is a list ("en_GB:en"): its first entry.
        .filter_map(|v| v.split(':').next().map(str::to_string))
        .find_map(|locale| of_locale(&locale))
        .unwrap_or("eng")
}

/// `"de_DE.UTF-8"` → `"deu"`; `None` for `"C"` and `"POSIX"`.
fn of_locale(locale: &str) -> Option<&'static str> {
    let language = locale.split(['_', '.', '@', '-']).next()?;
    normalise(language).filter(|_| language.len() >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_of_one_language_match() {
        assert!(same("fre", "fra"));
        assert!(same("FR", "fre"));
        assert!(same("eng", "en"));
        assert!(same("ger", "deu"));
        assert!(!same("eng", "fra"));
        assert!(!same("", ""));
        // Unknown codes match only themselves.
        assert!(same("qaa", "QAA"));
    }

    #[test]
    fn ranks_by_preference() {
        let preferred = ["fra".to_string(), "eng".to_string()];
        assert_eq!(rank(&preferred, "en"), Some(1));
        assert_eq!(rank(&preferred, "fre"), Some(0));
        assert_eq!(rank(&preferred, "deu"), None);
    }

    #[test]
    fn locales() {
        assert_eq!(of_locale("de_DE.UTF-8"), Some("deu"));
        assert_eq!(of_locale("en"), Some("eng"));
        assert_eq!(of_locale("pt-BR"), Some("por"));
        assert_eq!(of_locale("C"), None);
        assert_eq!(of_locale("POSIX"), None);
    }
}
