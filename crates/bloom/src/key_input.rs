//! Checking a disc key the user typed or pasted, before it goes into a
//! `KEYDB.cfg` (Open Disc → Add Key).
//!
//! Accepted, after trimming:
//! - a Volume Unique Key: 32 hex digits, with or without `0x`, spaces or
//!   colons between them, or in KEYDB form (`| V | 0x…`);
//! - unit keys in KEYDB form: `1-0x…`, optionally `| U | 1-0x… | 2-0x…`;
//! - a whole KEYDB.cfg entry line (or several lines, of which the one for
//!   this disc is used): its VUK and unit keys are taken, and it must be for
//!   this disc.
//!
//! Only the checked hex values are kept; the entry Bloom writes is built
//! from them, never from the pasted text.

use rust_i18n::t;

/// Longer than any real input (a full entry with several unit keys is a few
/// hundred characters); refuse anything bigger without looking at it.
pub const MAX_INPUT: usize = 8 * 1024;

/// Bytes in a VUK or unit key.
const KEY_DIGITS: usize = 32;
/// Hex digits in an AACS Disc ID (SHA-1).
const DISC_ID_DIGITS: usize = 40;
/// Unit key numbers run from 1; discs have a handful.
const MAX_UNIT_KEY: u32 = 999;
/// Longest disc title written to the entry.
const MAX_TITLE_CHARS: usize = 80;

/// A checked key for one disc: its VUK, its unit keys, or both. Hex values
/// are 32 upper-case digits without `0x`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscKey {
    pub vuk: Option<String>,
    /// `(unit number, key)`, in the order given.
    pub unit_keys: Vec<(u32, String)>,
}

/// Why a key was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyInputError {
    Empty,
    TooLong,
    /// Hex digits, but not 32 of them (how many there were).
    WrongLength(usize),
    /// Characters a key can't contain.
    NotHex,
    /// All zeros: a placeholder, not a key.
    Zero,
    /// A KEYDB entry for a different disc (or several, none for this one).
    OtherDisc,
    /// A KEYDB entry with no VUK or unit keys in it.
    NoKey,
    /// Unit keys numbered badly (0, too high, or repeated).
    BadUnitNumber,
    /// The disc's own ID isn't a Disc ID (a bug, not the user's input).
    BadDiscId,
}

impl KeyInputError {
    /// What to tell the user.
    pub fn message(&self) -> String {
        match self {
            Self::Empty => t!("add_key.err.empty"),
            Self::TooLong => t!("add_key.err.too_long"),
            Self::WrongLength(n) => t!("add_key.err.wrong_length", count = n),
            Self::NotHex => t!("add_key.err.not_hex"),
            Self::Zero => t!("add_key.err.zero"),
            Self::OtherDisc => t!("add_key.err.other_disc"),
            Self::NoKey => t!("add_key.err.no_key"),
            Self::BadUnitNumber => t!("add_key.err.unit_number"),
            Self::BadDiscId => t!("add_key.err.disc_id"),
        }
        .into_owned()
    }
}

/// Check `input` as a key for the disc whose ID is `disc_id` (`0x` and 40
/// hex digits, as [`crate::disc_probe`] gives it).
pub fn parse(input: &str, disc_id: &str) -> Result<DiscKey, KeyInputError> {
    if input.len() > MAX_INPUT {
        return Err(KeyInputError::TooLong);
    }
    let disc_id = normalise_disc_id(disc_id).ok_or(KeyInputError::BadDiscId)?;
    let cleaned = clean(input);

    // Meaningful lines: comments, blank lines and trailing comments dropped.
    let lines: Vec<&str> = cleaned
        .lines()
        .map(|l| l.split(';').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Err(KeyInputError::Empty);
    }

    // Whole KEYDB entries: use the one for this disc.
    let entries: Vec<(String, &str)> = lines.iter().filter_map(|l| split_entry(l)).collect();
    if !entries.is_empty() {
        let (_, fields) = entries
            .into_iter()
            .find(|(id, _)| *id == disc_id)
            .ok_or(KeyInputError::OtherDisc)?;
        return parse_fields(fields);
    }
    match lines.as_slice() {
        [line] => parse_bare(line),
        // Several lines, none of them an entry: not something we know.
        _ => Err(KeyInputError::NotHex),
    }
}

/// The KEYDB.cfg line for `key` on disc `disc_id`, titled `title`.
pub fn entry_line(disc_id: &str, title: &str, key: &DiscKey) -> Option<String> {
    let id = normalise_disc_id(disc_id)?;
    let mut line = format!("0x{id} = {}", clean_title(title));
    if let Some(vuk) = &key.vuk {
        line.push_str(&format!(" | V | 0x{vuk}"));
    }
    if !key.unit_keys.is_empty() {
        line.push_str(" | U");
        for (n, k) in &key.unit_keys {
            line.push_str(&format!(" | {n}-0x{k}"));
        }
    }
    Some(line)
}

/// `0x` + 40 hex digits → the 40 digits in upper case.
pub fn normalise_disc_id(id: &str) -> Option<String> {
    let hex = strip_0x(id.trim());
    (hex.len() == DISC_ID_DIGITS && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hex.to_ascii_uppercase())
}

/// Drop what copying from web pages and chats adds: surrounding quotes and
/// backticks, zero-width characters, and Windows line ends.
fn clean(input: &str) -> String {
    let without_invisible: String = input
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
            )
        })
        .map(|c| if c == '\r' { '\n' } else { c })
        .collect();
    without_invisible
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '“' | '”' | '‘' | '’'))
        .trim()
        .to_owned()
}

/// `0x<disc id> = rest` → (disc id, rest), for a line that is an entry.
fn split_entry(line: &str) -> Option<(String, &str)> {
    let (id, rest) = line.split_once('=')?;
    let id = id.trim();
    if !(id.starts_with("0x") || id.starts_with("0X")) {
        return None;
    }
    Some((normalise_disc_id(id)?, rest))
}

/// The fields after an entry's `=`: `title | D | … | V | 0x… | U | 1-0x…`.
fn parse_fields(fields: &str) -> Result<DiscKey, KeyInputError> {
    let tokens: Vec<&str> = fields.split('|').map(str::trim).collect();
    let mut key = DiscKey {
        vuk: None,
        unit_keys: Vec::new(),
    };
    // tokens[0] is the title.
    let mut i = 1;
    while i < tokens.len() {
        match tokens[i] {
            "V" | "v" => {
                let value = tokens.get(i + 1).copied().unwrap_or("");
                key.vuk = Some(parse_hex_key(value)?);
                i += 2;
            }
            "U" | "u" => {
                i += 1;
                while let Some(t) = tokens.get(i).filter(|t| looks_like_unit_key(t)) {
                    key.unit_keys.push(parse_unit_key(t)?);
                    i += 1;
                }
            }
            _ => i += 1, // other fields (date, media key, …) aren't needed
        }
    }
    check_unit_numbers(&key.unit_keys)?;
    if key.vuk.is_none() && key.unit_keys.is_empty() {
        return Err(KeyInputError::NoKey);
    }
    Ok(key)
}

/// One line that isn't an entry: a VUK, or unit keys.
fn parse_bare(line: &str) -> Result<DiscKey, KeyInputError> {
    let tokens: Vec<&str> = line
        .split('|')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    let units: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| !matches!(*t, "U" | "u"))
        .collect();
    if !units.is_empty() && units.iter().all(|t| looks_like_unit_key(t)) {
        let unit_keys = units
            .iter()
            .map(|t| parse_unit_key(t))
            .collect::<Result<Vec<_>, _>>()?;
        check_unit_numbers(&unit_keys)?;
        return Ok(DiscKey {
            vuk: None,
            unit_keys,
        });
    }
    let value = match tokens.as_slice() {
        ["V" | "v", value] => value,
        [value] => value,
        // Several values, not all unit keys.
        _ => return Err(KeyInputError::NotHex),
    };
    Ok(DiscKey {
        vuk: Some(parse_hex_key(value)?),
        unit_keys: Vec::new(),
    })
}

/// `n-0x…` (the hex is checked by [`parse_unit_key`]).
fn looks_like_unit_key(token: &str) -> bool {
    token.split_once('-').is_some_and(|(n, k)| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !k.is_empty()
    })
}

fn parse_unit_key(token: &str) -> Result<(u32, String), KeyInputError> {
    let (n, k) = token.split_once('-').ok_or(KeyInputError::NotHex)?;
    let n: u32 = n.trim().parse().map_err(|_| KeyInputError::BadUnitNumber)?;
    if n == 0 || n > MAX_UNIT_KEY {
        return Err(KeyInputError::BadUnitNumber);
    }
    Ok((n, parse_hex_key(k)?))
}

fn check_unit_numbers(units: &[(u32, String)]) -> Result<(), KeyInputError> {
    let mut seen = std::collections::HashSet::new();
    if units.iter().all(|(n, _)| seen.insert(*n)) {
        Ok(())
    } else {
        Err(KeyInputError::BadUnitNumber)
    }
}

/// A 128-bit key: optional `0x`, then 32 hex digits, which may be grouped
/// with spaces or colons. Upper case, without `0x`.
fn parse_hex_key(value: &str) -> Result<String, KeyInputError> {
    let value = strip_0x(value.trim());
    let digits: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect();
    if digits.is_empty() {
        return Err(KeyInputError::Empty);
    }
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(KeyInputError::NotHex);
    }
    if digits.len() != KEY_DIGITS {
        return Err(KeyInputError::WrongLength(digits.len()));
    }
    if digits.bytes().all(|b| b == b'0') {
        return Err(KeyInputError::Zero);
    }
    Ok(digits.to_ascii_uppercase())
}

fn strip_0x(s: &str) -> &str {
    s.strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s)
}

/// A disc title that can't break the entry: no field separators, comment
/// or `=` characters, no control characters, single spaces, at most
/// [`MAX_TITLE_CHARS`].
pub fn clean_title(title: &str) -> String {
    let replaced: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '|' | ';' | '#' | '=') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let single: Vec<&str> = replaced.split_whitespace().collect();
    let title: String = single.join(" ").chars().take(MAX_TITLE_CHARS).collect();
    let title = title.trim();
    if title.is_empty() {
        "Untitled".to_owned()
    } else {
        title.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up values; not real keys or discs.
    const ID: &str = "0x0123456789ABCDEF0123456789ABCDEF01234567";
    const OTHER_ID: &str = "0xFEDCBA9876543210FEDCBA9876543210FEDCBA98";
    const KEY: &str = "00112233445566778899AABBCCDDEEFF";
    const KEY2: &str = "FFEEDDCCBBAA99887766554433221100";

    fn vuk(k: &str) -> DiscKey {
        DiscKey {
            vuk: Some(k.to_owned()),
            unit_keys: Vec::new(),
        }
    }

    #[test]
    fn bare_vuk_in_many_spellings() {
        for input in [
            KEY,
            "00112233445566778899aabbccddeeff",
            "0x00112233445566778899AABBCCDDEEFF",
            "  0X00112233445566778899aabbccddeeff \n",
            "00 11 22 33 44 55 66 77 88 99 AA BB CC DD EE FF",
            "00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff",
            "\"0x00112233445566778899AABBCCDDEEFF\"",
            "`00112233445566778899AABBCCDDEEFF`",
            "\u{FEFF}00112233445566778899\u{200B}AABBCCDDEEFF",
            "| V | 0x00112233445566778899AABBCCDDEEFF",
            "V | 0x00112233445566778899AABBCCDDEEFF ; my note",
        ] {
            assert_eq!(parse(input, ID), Ok(vuk(KEY)), "{input:?}");
        }
    }

    #[test]
    fn rejects_bad_vuks() {
        assert_eq!(parse("", ID), Err(KeyInputError::Empty));
        assert_eq!(
            parse("   \n ; just a comment\n", ID),
            Err(KeyInputError::Empty)
        );
        assert_eq!(parse("0x", ID), Err(KeyInputError::Empty));
        assert_eq!(parse("0011", ID), Err(KeyInputError::WrongLength(4)));
        assert_eq!(
            parse(&format!("{KEY}00"), ID),
            Err(KeyInputError::WrongLength(34))
        );
        assert_eq!(
            parse("00112233445566778899AABBCCDDEEFG", ID),
            Err(KeyInputError::NotHex)
        );
        assert_eq!(parse("hello there", ID), Err(KeyInputError::NotHex));
        assert_eq!(parse(&"0".repeat(32), ID), Err(KeyInputError::Zero));
        assert_eq!(
            parse(&"A".repeat(MAX_INPUT + 1), ID),
            Err(KeyInputError::TooLong)
        );
        assert_eq!(
            parse(&format!("{KEY} {KEY2}"), ID),
            Err(KeyInputError::WrongLength(64))
        );
    }

    #[test]
    fn unit_keys() {
        let expected = DiscKey {
            vuk: None,
            unit_keys: vec![(1, KEY.to_owned()), (2, KEY2.to_owned())],
        };
        for input in [
            format!("1-0x{KEY} | 2-0x{KEY2}"),
            format!("| U | 1-0x{KEY} | 2-0x{}", KEY2.to_lowercase()),
        ] {
            assert_eq!(parse(&input, ID), Ok(expected.clone()), "{input:?}");
        }
        assert_eq!(
            parse(&format!("0-0x{KEY}"), ID),
            Err(KeyInputError::BadUnitNumber)
        );
        assert_eq!(
            parse(&format!("1-0x{KEY} | 1-0x{KEY2}"), ID),
            Err(KeyInputError::BadUnitNumber)
        );
        assert_eq!(parse("1-0x1234", ID), Err(KeyInputError::WrongLength(4)));
    }

    #[test]
    fn whole_entries() {
        let line = format!(
            "{ID} = SOME DISC (2000) | D | 2000-01-01 | V | 0x{KEY} | U | 1-0x{KEY2} ; note"
        );
        assert_eq!(
            parse(&line, ID),
            Ok(DiscKey {
                vuk: Some(KEY.to_owned()),
                unit_keys: vec![(1, KEY2.to_owned())],
            })
        );
        // Lower-case ID, no spaces round "=".
        let lower = format!("{}=Title|V|0x{KEY}", ID.to_lowercase());
        assert_eq!(parse(&lower, ID), Ok(vuk(KEY)));
        // For another disc.
        let other = format!("{OTHER_ID} = Other | V | 0x{KEY}");
        assert_eq!(parse(&other, ID), Err(KeyInputError::OtherDisc));
        // Several lines: the one for this disc is used.
        let many = format!("; keys\n{other}\r\n{ID} = Mine | V | 0x{KEY2}\n");
        assert_eq!(parse(&many, ID), Ok(vuk(KEY2)));
        // An entry without keys, and one with a broken key.
        let none = format!("{ID} = Title | D | 2000-01-01 | M | 0x{KEY}");
        assert_eq!(parse(&none, ID), Err(KeyInputError::NoKey));
        let broken = format!("{ID} = Title | V | 0x1234");
        assert_eq!(parse(&broken, ID), Err(KeyInputError::WrongLength(4)));
        // The disc's ID must itself be valid.
        assert_eq!(parse(KEY, "0x1234"), Err(KeyInputError::BadDiscId));
    }

    #[test]
    fn builds_clean_entries() {
        let key = DiscKey {
            vuk: Some(KEY.to_owned()),
            unit_keys: vec![(1, KEY2.to_owned())],
        };
        assert_eq!(
            entry_line(&ID.to_lowercase(), "  Buffy | Disc 1 ; = #x\n", &key).unwrap(),
            format!("{ID} = Buffy Disc 1 x | V | 0x{KEY} | U | 1-0x{KEY2}")
        );
        assert_eq!(clean_title("\t\n"), "Untitled");
        assert_eq!(
            clean_title(&"x".repeat(200)).chars().count(),
            MAX_TITLE_CHARS
        );
        assert!(entry_line("nope", "t", &key).is_none());
    }
}
