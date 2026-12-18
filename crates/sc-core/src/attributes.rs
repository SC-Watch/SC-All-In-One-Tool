//! `attributes.xml`: graphics, display, audio and gameplay settings.
//!
//! The file mixes things you would want in a profile (graphics quality,
//! resolution, FOV) with things you would not want overwritten (the ship
//! selected in Arena Commander, the microphone). So settings are sorted into
//! groups by name, and a restore only replaces the groups asked for.
//!
//! The settings of the game's Telemetry API (Star Citizen 5.0.0 and later)
//! are in no group: a profile never holds them and a restore never changes
//! them. See [`is_telemetry`].

use anyhow::{Context, Result};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, Writer};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Group {
    Graphics,
    Display,
    Audio,
    HeadTracking,
    Gameplay,
    Other,
}

impl Group {
    pub const ALL: [Group; 6] =
        [Group::Graphics, Group::Display, Group::Audio, Group::HeadTracking, Group::Gameplay, Group::Other];

    /// What a restore replaces when not told otherwise.
    pub const DEFAULT: [Group; 2] = [Group::Graphics, Group::Display];

    pub fn label(self) -> &'static str {
        match self {
            Group::Graphics => "Graphics",
            Group::Display => "Display & FOV",
            Group::Audio => "Audio",
            Group::HeadTracking => "Head tracking & VR",
            Group::Gameplay => "Flight, HUD & gameplay",
            Group::Other => "Other",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Group::Graphics => "Quality levels, upscaling, motion blur, film grain, HDR",
            Group::Display => "Resolution, window mode, field of view",
            Group::Audio => "Volumes and the ship computer voice",
            Group::HeadTracking => "TrackIR, Tobii, webcam tracking and headset settings",
            Group::Gameplay => "Look-ahead, flight HUD, crosshair, sensitivity and the rest",
            Group::Other => "Selected ships, region, microphone and anything unrecognised",
        }
    }

    /// The name used on the command line.
    pub fn cli_name(self) -> &'static str {
        match self {
            Group::Graphics => "graphics",
            Group::Display => "display",
            Group::Audio => "audio",
            Group::HeadTracking => "head-tracking",
            Group::Gameplay => "gameplay",
            Group::Other => "other",
        }
    }

    pub fn from_cli_name(s: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.cli_name() == s)
    }
}

/// Which group a setting belongs to.
pub fn group_of(name: &str) -> Group {
    let lower = name.to_ascii_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| lower.starts_with(p));
    if starts(&["sysspec", "upscaling"])
        || matches!(
            lower.as_str(),
            "chromaticaberration" | "filmgrain" | "motionblur" | "gamma" | "autodetect" | "vsync"
        )
        || lower.starts_with("hdr")
    {
        Group::Graphics
    } else if matches!(
        lower.as_str(),
        "width" | "height" | "resolution" | "windowmode" | "fov" | "aspectmodifier"
    ) || lower.starts_with("overscan")
    {
        Group::Display
    } else if lower.starts_with("audio") || lower == "videovolume" {
        Group::Audio
    } else if starts(&["headtracking", "tobii", "hmd", "trackir", "facetracking"]) {
        Group::HeadTracking
    } else if starts(&["selectedship", "preferred", "preset", "qrcode"]) {
        Group::Other
    } else {
        Group::Gameplay
    }
}

/// Whether a setting belongs to the game's Telemetry API: the passphrase
/// that applications on this computer must send (`GameTelemetryPassphrase`)
/// and the options Game Telemetry, Game Telemetry Actions, Game Telemetry
/// Debug Info and Local Services Access.
///
/// A profile must not keep the passphrase in clear text, and writing an old
/// one back would lock out the applications that use the current one. Only
/// the passphrase's name is published, so the others are matched by name:
/// anything with "telemetry" in it, and anything starting "LocalServices".
pub fn is_telemetry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("telemetry") || lower.starts_with("localservices")
}

/// The settings in file order.
pub fn read(xml: &str) -> Result<Vec<(String, String)>> {
    let doc = roxmltree::Document::parse(xml).context("attributes.xml is not valid XML")?;
    Ok(doc
        .descendants()
        .filter(|n| n.has_tag_name("Attr"))
        .filter_map(|n| Some((n.attribute("name")?.to_string(), n.attribute("value")?.to_string())))
        .collect())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MergeStats {
    pub changed: usize,
    pub added: usize,
}

/// Copy the settings in `groups` from `saved` into `live`. Settings in other
/// groups, telemetry settings (which a profile saved by an older version
/// may still hold), and anything `saved` does not mention, are left alone.
/// Formatting of untouched lines is kept exactly.
pub fn merge(live: &str, saved: &str, groups: &BTreeSet<Group>) -> Result<(String, MergeStats)> {
    let wanted: BTreeMap<String, String> = read(saved)?
        .into_iter()
        .filter(|(name, _)| !is_telemetry(name) && groups.contains(&group_of(name)))
        .collect();
    let mut remaining = wanted.clone();
    let newline = if live.contains("\r\n") { "\r\n" } else { "\n" };

    let mut reader = Reader::from_str(live);
    let mut writer = Writer::new(Vec::with_capacity(live.len()));
    let mut stats = MergeStats::default();
    loop {
        match reader.read_event().context("attributes.xml is not valid XML")? {
            Event::Eof => break,
            Event::Empty(tag) if tag.local_name().as_ref() == "Attr" => {
                let tag = set_value(tag, &wanted, &mut remaining, &mut stats)?;
                writer.write_event(Event::Empty(tag))?;
            }
            Event::End(end) if end.local_name().as_ref() == "Attributes" => {
                for (name, value) in std::mem::take(&mut remaining) {
                    writer.get_mut().extend_from_slice(
                        format!(" <Attr name=\"{}\" value=\"{}\"/>{newline}", esc(&name), esc(&value))
                            .as_bytes(),
                    );
                    stats.added += 1;
                }
                writer.write_event(Event::End(end))?;
            }
            other => writer.write_event(other)?,
        }
    }
    Ok((String::from_utf8(writer.into_inner())?, stats))
}

fn set_value<'a>(
    tag: BytesStart<'a>,
    wanted: &BTreeMap<String, String>,
    remaining: &mut BTreeMap<String, String>,
    stats: &mut MergeStats,
) -> Result<BytesStart<'a>> {
    let mut name = None;
    let mut raw_value = None;
    for attr in tag.attributes() {
        let attr = attr?;
        let raw = attr.value.to_string();
        let value = quick_xml::escape::unescape(&raw).map(|v| v.into_owned()).unwrap_or_else(|_| raw.clone());
        match attr.key.as_ref() {
            "name" => name = Some(value),
            "value" => raw_value = Some((raw, value)),
            _ => {}
        }
    }
    let (Some(name), Some((raw, current))) = (name, raw_value) else {
        return Ok(tag);
    };
    let Some(new) = wanted.get(&name) else {
        return Ok(tag);
    };
    remaining.remove(&name);
    if *new == current {
        return Ok(tag);
    }
    let old = format!("value=\"{raw}\"");
    let text: String = (*tag).to_string();
    let Some(pos) = text.find(&old) else {
        return Ok(tag);
    };
    let mut text = text;
    text.replace_range(pos..pos + old.len(), &format!("value=\"{}\"", esc(new)));
    stats.changed += 1;
    let name_len = tag.name().as_ref().len();
    Ok(BytesStart::from_content(text, name_len))
}

/// `xml` without its telemetry settings, or `None` if it has none. Each
/// one's line goes, if it is alone on it; every other byte stays as it was.
pub fn without_telemetry(xml: &str) -> Result<Option<String>> {
    let mut reader = Reader::from_str(xml);
    let mut cuts: Vec<Range<usize>> = Vec::new();
    // Where an `<Attr>` that has an end tag started, if it is a telemetry one.
    let mut open: Option<usize> = None;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().context("attributes.xml is not valid XML")?;
        let end = reader.buffer_position() as usize;
        match event {
            Event::Eof => break,
            Event::Empty(tag) if tag.local_name().as_ref() == "Attr" && names_telemetry(&tag)? => {
                cuts.push(whole_line(xml, start..end));
            }
            Event::Start(tag) if tag.local_name().as_ref() == "Attr" && names_telemetry(&tag)? => {
                open = Some(start);
            }
            Event::End(tag) if tag.local_name().as_ref() == "Attr" => {
                if let Some(start) = open.take() {
                    cuts.push(whole_line(xml, start..end));
                }
            }
            _ => {}
        }
    }
    if cuts.is_empty() {
        return Ok(None);
    }
    let mut out = String::with_capacity(xml.len());
    let mut from = 0;
    for cut in cuts {
        let element = xml[cut.clone()].trim_start();
        anyhow::ensure!(
            element.starts_with("<Attr") && cut.start >= from,
            "could not find a telemetry setting's place in attributes.xml"
        );
        out.push_str(&xml[from..cut.start]);
        from = cut.end;
    }
    out.push_str(&xml[from..]);
    // Never hand back a file that still holds one, whatever its layout.
    anyhow::ensure!(
        !read(&out)?.iter().any(|(name, _)| is_telemetry(name)),
        "could not remove the telemetry settings from attributes.xml"
    );
    Ok(Some(out))
}

fn names_telemetry(tag: &BytesStart) -> Result<bool> {
    for attr in tag.attributes() {
        let attr = attr?;
        if attr.key.as_ref() == "name" {
            let name = quick_xml::escape::unescape(&attr.value)
                .map(|v| v.into_owned())
                .unwrap_or_else(|_| attr.value.to_string());
            return Ok(is_telemetry(&name));
        }
    }
    Ok(false)
}

/// `span`, widened to its whole line (indent and line break included) if
/// nothing else is on that line.
fn whole_line(text: &str, span: Range<usize>) -> Range<usize> {
    let bytes = text.as_bytes();
    let blank = |b: &u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let line_start = bytes[..span.start].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let line_end =
        bytes[span.end..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| span.end + i + 1);
    if bytes[line_start..span.start].iter().all(blank) && bytes[span.end..line_end].iter().all(blank) {
        line_start..line_end
    } else {
        span
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        assert_eq!(group_of("SysSpec_ShadowMaps"), Group::Graphics);
        assert_eq!(group_of("MotionBlur"), Group::Graphics);
        assert_eq!(group_of("HDRMaxBrightness"), Group::Graphics);
        assert_eq!(group_of("FOV"), Group::Display);
        assert_eq!(group_of("WindowMode"), Group::Display);
        assert_eq!(group_of("AudioMusicVolume"), Group::Audio);
        assert_eq!(group_of("HeadtrackingSource"), Group::HeadTracking);
        assert_eq!(group_of("HeadTrackingFaceWareDeadzoneRotationRoll"), Group::HeadTracking);
        assert_eq!(group_of("TobiiHeadPositionScale"), Group::HeadTracking);
        assert_eq!(group_of("LookAheadStrengthRoll"), Group::Gameplay);
        assert_eq!(group_of("selectedShipURN_EA_Duel"), Group::Other);
        assert_eq!(group_of("PreferredAudioInputDeviceHash"), Group::Other);
    }

    #[test]
    fn telemetry_lines_are_cut_whole() {
        let xml = "<Attributes Version=\"35\">\r\n <Attr name=\"FOV\" value=\"70\"/>\r\n \
                   <Attr name=\"GameTelemetryPassphrase\" value=\"a&amp;b\"/>\r\n</Attributes>\r\n";
        assert_eq!(
            without_telemetry(xml).unwrap().unwrap(),
            "<Attributes Version=\"35\">\r\n <Attr name=\"FOV\" value=\"70\"/>\r\n</Attributes>\r\n"
        );
        assert_eq!(
            without_telemetry("<Attributes>\n <Attr name=\"FOV\" value=\"70\"/>\n</Attributes>").unwrap(),
            None
        );
    }

    #[test]
    fn telemetry_is_cut_from_any_layout() {
        // All on one line, as some tools write it.
        let one_line = "<Attributes><Attr name=\"GameTelemetry\" value=\"1\"/><Attr name=\"FOV\" value=\"70\"/>\
                        <Attr name=\"GameTelemetryPassphrase\" value=\"x\"/></Attributes>";
        assert_eq!(
            without_telemetry(one_line).unwrap().unwrap(),
            "<Attributes><Attr name=\"FOV\" value=\"70\"/></Attributes>"
        );
        // With an end tag.
        let open =
            "<Attributes>\n <Attr name=\"GameTelemetryPassphrase\" value=\"x\"></Attr>\n</Attributes>\n";
        assert_eq!(without_telemetry(open).unwrap().unwrap(), "<Attributes>\n</Attributes>\n");
    }

    #[test]
    fn cli_names_round_trip() {
        for g in Group::ALL {
            assert_eq!(Group::from_cli_name(g.cli_name()), Some(g));
        }
    }
}
