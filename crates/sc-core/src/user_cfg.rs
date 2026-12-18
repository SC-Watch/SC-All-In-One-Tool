//! `user.cfg`: console variables the game sets when it starts, one per line.
//!
//! The Telemetry API's variables (`server.game.telemetry.*`: the passphrase,
//! and the switches for the service, its game actions and its debug
//! information) can be set here too. Like the matching settings in
//! `attributes.xml`, a profile never holds them and a restore never changes
//! them: see [`crate::attributes::is_telemetry`].

const BOM: &[u8] = b"\xef\xbb\xbf";
const TELEMETRY: &[u8] = b"server.game.telemetry";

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
