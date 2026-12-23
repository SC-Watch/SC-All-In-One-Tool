//! `user.cfg`: console variables the game sets when it starts, one per line.
//!
//! The Telemetry API's variables (`server.game.telemetry.*`: the passphrase,
//! and the switches for the service, its game actions and its debug
//! information) can be set here too. Like the matching settings in
//! `attributes.xml`, a profile never holds them and a restore never changes
//! them: see [`crate::attributes::is_telemetry`].
//!
//! `g_language` chooses the language whose text the game reads, from
//! `Data/Localization/<language>/global.ini` beside it when that file is
//! there. Text packs such as StarStrings need it set: see
//! [`set_language`].

use serde::{Deserialize, Serialize};

const BOM: &[u8] = b"\xef\xbb\xbf";
const TELEMETRY: &[u8] = b"server.game.telemetry";
const LANGUAGE: &str = "g_language";

/// Whether a line sets one of the Telemetry API's variables, or mentions one
/// in a comment (a commented-out passphrase is still a passphrase).
pub fn is_telemetry_line(line: &[u8]) -> bool {
    line.to_ascii_lowercase().windows(TELEMETRY.len()).any(|w| w == TELEMETRY)
}

/// `text` without its telemetry lines, or `None` if it has none. Every other
/// line is kept byte for byte.
pub fn without_telemetry(text: &[u8]) -> Option<Vec<u8>> {
    let (bom, body) = split_bom(text);
    if !lines(body).any(is_telemetry_line) {
        return None;
    }
    let mut out = bom.to_vec();
    out.extend(lines(body).filter(|l| !is_telemetry_line(l)).flatten());
    Some(out)
}

/// The `user.cfg` to write back when restoring `saved`: the profile's lines
/// without telemetry, then the telemetry lines of the `live` file (if there
/// is one) as they are, so the passphrase and the service's switches stay
/// as they are now.
pub fn restore(live: Option<&[u8]>, saved: &[u8]) -> Vec<u8> {
    let (bom, body) = split_bom(saved);
    let mut out = bom.to_vec();
    out.extend(lines(body).filter(|l| !is_telemetry_line(l)).flatten());
    let keep: Vec<&[u8]> = match live {
        Some(live) => lines(split_bom(live).1).filter(|l| is_telemetry_line(l)).collect(),
        None => Vec::new(),
    };
    if keep.is_empty() {
        return out;
    }
    if out.len() > bom.len() && !out.ends_with(b"\n") {
        let crlf = body.windows(2).any(|w| w == b"\r\n");
        out.extend_from_slice(if crlf { b"\r\n" } else { b"\n" });
    }
    for line in keep {
        out.extend_from_slice(line);
    }
    out
}

/// What [`set_language`] found, so it can be undone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "was", rename_all = "snake_case")]
pub enum LanguageChange {
    /// It chose that language already.
    Already,
    /// It chose `previous`; that line now chooses the new language.
    Replaced { previous: String },
    /// It chose none, so a line was added.
    Added,
    /// There was no `user.cfg`, so one was put there.
    Created,
}

/// The setting a line sets and its value, unless it is blank or a comment.
/// `name = value` and `name value` are both read.
fn setting(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let line = line.trim_ascii();
    if line.is_empty() || [&b"--"[..], b";", b"//", b"#"].iter().any(|c| line.starts_with(c)) {
        return None;
    }
    let end = line.iter().position(|b| *b == b'=' || b.is_ascii_whitespace()).unwrap_or(line.len());
    let (name, rest) = line.split_at(end);
    let rest = rest.trim_ascii_start();
    let rest = rest.strip_prefix(b"=").unwrap_or(rest).trim_ascii_start();
    let value = &rest[..rest.iter().position(|b| b.is_ascii_whitespace()).unwrap_or(rest.len())];
    let value = value.strip_prefix(b"\"").and_then(|v| v.strip_suffix(b"\"")).unwrap_or(value);
    Some((name, value))
}

/// The language a line chooses, if it is an enabled `g_language` line.
fn language_line(line: &[u8]) -> Option<&[u8]> {
    setting(line).filter(|(name, _)| name.eq_ignore_ascii_case(LANGUAGE.as_bytes())).map(|(_, v)| v)
}

/// The language `user.cfg` chooses: what its last enabled `g_language`
/// line says. `None` when no line chooses one.
pub fn language(text: &[u8]) -> Option<String> {
    lines(split_bom(text).1)
        .filter_map(language_line)
        .last()
        .filter(|v| !v.is_empty())
        .map(|v| String::from_utf8_lossy(v).into_owned())
}

/// `text` made to choose `language`, and what it chose before. Every enabled
/// `g_language` line that chooses another language is changed to this one;
/// if no line chooses one, a line is added at the end. Every other line is
/// kept byte for byte. A file without a `user.cfg` at all is the caller's
/// to make.
pub fn set_language(text: &[u8], language: &str) -> (Vec<u8>, LanguageChange) {
    let (bom, body) = split_bom(text);
    let previous = self::language(body);
    let mut out = bom.to_vec();
    let mut found = false;
    let mut changed = false;
    for line in lines(body) {
        match language_line(line) {
            Some(v) => {
                found = true;
                if v.eq_ignore_ascii_case(language.as_bytes()) {
                    out.extend_from_slice(line);
                } else {
                    changed = true;
                    let indent = &line[..line.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0)];
                    out.extend_from_slice(indent);
                    out.extend_from_slice(format!("{LANGUAGE} = {language}").as_bytes());
                    out.extend_from_slice(line_break(line));
                }
            }
            None => out.extend_from_slice(line),
        }
    }
    let change = match previous {
        _ if !found => {
            let nl = if body.contains(&b'\n') && !body.windows(2).any(|w| w == b"\r\n") {
                &b"\n"[..]
            } else {
                b"\r\n"
            };
            if !body.is_empty() && !body.ends_with(b"\n") {
                out.extend_from_slice(nl);
            }
            out.extend_from_slice(format!("{LANGUAGE} = {language}").as_bytes());
            out.extend_from_slice(nl);
            LanguageChange::Added
        }
        _ if !changed => LanguageChange::Already,
        Some(previous) if !previous.eq_ignore_ascii_case(language) => LanguageChange::Replaced { previous },
        // Only lines that were not the last one changed, or the last one
        // chose nothing.
        _ => LanguageChange::Added,
    };
    (out, change)
}

/// Undo [`set_language`]: `text` as it was before `change` chose
/// `language`, or `None` to leave it as it is. Nothing changes if it chooses
/// another language now, since someone chose that since.
pub fn undo_language(text: &[u8], language: &str, change: &LanguageChange) -> Option<Vec<u8>> {
    if !self::language(text).is_some_and(|l| l.eq_ignore_ascii_case(language)) {
        return None;
    }
    match change {
        LanguageChange::Already => None,
        LanguageChange::Replaced { previous } => Some(set_language(text, previous).0),
        LanguageChange::Added | LanguageChange::Created => {
            let (bom, body) = split_bom(text);
            let mut out = bom.to_vec();
            out.extend(
                lines(body)
                    .filter(|l| {
                        !language_line(l).is_some_and(|v| v.eq_ignore_ascii_case(language.as_bytes()))
                    })
                    .flatten(),
            );
            Some(out)
        }
    }
}

/// Whether a `user.cfg` sets nothing: only blank lines and comments.
pub fn is_empty(text: &[u8]) -> bool {
    lines(split_bom(text).1).all(|l| setting(l).is_none())
}

/// A line's line break: `\r\n`, `\n` or none.
fn line_break(line: &[u8]) -> &[u8] {
    if line.ends_with(b"\r\n") {
        &line[line.len() - 2..]
    } else if line.ends_with(b"\n") {
        &line[line.len() - 1..]
    } else {
        &[]
    }
}

/// Lines with their line breaks.
fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split_inclusive(|b| *b == b'\n')
}

fn split_bom(text: &[u8]) -> (&[u8], &[u8]) {
    match text.strip_prefix(BOM) {
        Some(rest) => (BOM, rest),
        None => (&[], text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: &[u8] =
        b"Con_Restricted = 0\r\nserver.game.telemetry.passphrase = OldSecret\r\ng_language = english\r\n";

    #[test]
    fn finds_telemetry_lines() {
        assert!(is_telemetry_line(b"server.game.telemetry.enabled = 1\n"));
        assert!(is_telemetry_line(b"  Server.Game.Telemetry.Passphrase=x"));
        assert!(is_telemetry_line(b"-- server.game.telemetry.passphrase = x"));
        assert!(!is_telemetry_line(b"r_DisplayInfo = 1"));
    }

    #[test]
    fn leaves_telemetry_out() {
        let out = without_telemetry(SAVED).unwrap();
        assert_eq!(out, b"Con_Restricted = 0\r\ng_language = english\r\n");
        assert_eq!(without_telemetry(&out), None, "nothing left to remove");
        let with_bom = [BOM, b"server.game.telemetry.enabled = 1\nr_x = 1"].concat();
        assert_eq!(without_telemetry(&with_bom).unwrap(), [BOM, b"r_x = 1"].concat());
    }

    fn set(text: &str) -> (String, LanguageChange) {
        let (out, change) = set_language(text.as_bytes(), "english");
        (String::from_utf8(out).unwrap(), change)
    }

    #[test]
    fn another_language_line_is_changed() {
        let (out, change) = set(
            "r_DisplayInfo = 0\r\ng_language = german\r\ng_languageAudio = german\r\nsys_maxfps = 120\r\n",
        );
        assert_eq!(
            out,
            "r_DisplayInfo = 0\r\ng_language = english\r\ng_languageAudio = german\r\nsys_maxfps = 120\r\n"
        );
        assert_eq!(change, LanguageChange::Replaced { previous: "german".into() });
        // Other spellings, indented, without a final line break.
        let (out, change) = set("a = 1\n  G_Language=french_(france)");
        assert_eq!(out, "a = 1\n  g_language = english");
        assert_eq!(change, LanguageChange::Replaced { previous: "french_(france)".into() });
        assert_eq!(set("g_language german\n").0, "g_language = english\n");
    }

    #[test]
    fn the_language_already_chosen_is_left_alone() {
        let text = "g_language = English  -- the default\r\nr_x = 1";
        assert_eq!(set(text), (text.to_string(), LanguageChange::Already));
        assert_eq!(language(text.as_bytes()).as_deref(), Some("English"));
    }

    #[test]
    fn a_line_is_added_when_none_chooses_a_language() {
        // Commented out or a different setting: not a language line.
        let (out, change) = set("-- g_language = german\r\ng_languageAudio = german");
        assert_eq!(out, "-- g_language = german\r\ng_languageAudio = german\r\ng_language = english\r\n");
        assert_eq!(change, LanguageChange::Added);
        assert_eq!(set("a = 1\n").0, "a = 1\ng_language = english\n", "its own line breaks");
        assert_eq!(set("").0, "g_language = english\r\n");
        let with_bom = [BOM, b"a = 1\r\n"].concat();
        assert_eq!(
            set_language(&with_bom, "english").0,
            [BOM, b"a = 1\r\ng_language = english\r\n"].concat()
        );
        // The telemetry passphrase and everything else stay as they are.
        let (out, _) = set("server.game.telemetry.passphrase = Secret\r\n");
        assert!(out.starts_with("server.game.telemetry.passphrase = Secret\r\n"));
    }

    #[test]
    fn a_language_change_is_undone() {
        let undo = |text: &str, change: LanguageChange| {
            undo_language(text.as_bytes(), "english", &change).map(|t| String::from_utf8(t).unwrap())
        };
        let before = "a = 1\r\ng_language = german\r\n";
        let (after, change) = set(before);
        assert_eq!(undo(&after, change).as_deref(), Some(before));
        let before = "a = 1\r\n";
        let (after, change) = set(before);
        assert_eq!(undo(&after, change).as_deref(), Some(before));
        assert_eq!(undo("g_language = english", LanguageChange::Already), None);
        // Chosen again by hand since: left alone.
        assert_eq!(undo("g_language = french\r\n", LanguageChange::Added), None);
        let made = undo("g_language = english", LanguageChange::Created).unwrap();
        assert!(is_empty(made.as_bytes()));
        assert!(is_empty(b"\r\n-- note\r\n"));
        assert!(!is_empty(b"a = 1"));
    }

    #[test]
    fn restore_keeps_the_live_telemetry_lines() {
        let live = b"g_language = german\nserver.game.telemetry.passphrase = NewSecret\nserver.game.telemetry.enabled = 1";
        assert_eq!(
            restore(Some(live), SAVED),
            b"Con_Restricted = 0\r\ng_language = english\r\nserver.game.telemetry.passphrase = NewSecret\nserver.game.telemetry.enabled = 1"
        );
        // No live passphrase: none is written.
        assert_eq!(restore(Some(b"g_language = german\n"), SAVED), without_telemetry(SAVED).unwrap());
        assert_eq!(restore(None, SAVED), without_telemetry(SAVED).unwrap());
        // A profile without a final line break gets one in its own style.
        assert_eq!(restore(Some(live), b"a = 1\r\nb = 2"), b"a = 1\r\nb = 2\r\nserver.game.telemetry.passphrase = NewSecret\nserver.game.telemetry.enabled = 1");
    }
}
