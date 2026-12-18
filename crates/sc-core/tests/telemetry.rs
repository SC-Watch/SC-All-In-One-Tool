//! The game's Telemetry API settings (Star Citizen 5.0.0 and later) stay out
//! of profiles: a save leaves them out, and a restore of any part leaves the
//! live ones alone, even from a profile saved by an older version.
//!
//! `attributes_telemetry.xml` is `attributes.xml` with the passphrase row the
//! game writes, `GameTelemetryPassphrase`. The other telemetry options'
//! names are not published, so the tests add rows under likely names.

use sc_core::attributes::{self, Group};
use sc_core::data::DataDir;
use sc_core::install::Channel;
use sc_core::profiles::{self, Profile, ProfileMeta};
use sc_core::{ops, user_cfg};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const OLD_ROW: &str = r#"<Attr name="GameTelemetryPassphrase" value="Fixture-Old-Pass&amp;phrase"/>"#;
const NEW_ROW: &str = r#"<Attr name="GameTelemetryPassphrase" value="Fixture-New-Passphrase"/>"#;
const OLD_PASS: &str = "Fixture-Old-Pass";
const NEW_PASS: &str = "Fixture-New-Passphrase";
const CFG_OLD: &str = "server.game.telemetry.passphrase = Fixture-Old-Pass&phrase\r\n";
const CFG_NEW: &str = "server.game.telemetry.passphrase = Fixture-New-Passphrase\r\n";

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    std::fs::read_to_string(path).unwrap()
}

/// The fixture with the passphrase, plus the other options under the names
/// they probably have, switched on.
fn attributes_with(row: &str, on: &str) -> String {
    fixture("attributes_telemetry.xml").replace(OLD_ROW, row).replace(
        r#" <Attr name="Gamma" value="1"/>"#,
        &format!(
            " <Attr name=\"GameTelemetry\" value=\"{on}\"/>\r\n \
             <Attr name=\"GameTelemetryActions\" value=\"{on}\"/>\r\n \
             <Attr name=\"GameTelemetryDebugInfo\" value=\"{on}\"/>\r\n \
             <Attr name=\"LocalServicesAccess\" value=\"{on}\"/>\r\n \
             <Attr name=\"Gamma\" value=\"1\"/>"
        ),
    )
}

/// `user.cfg` with a telemetry line between its own two lines.
fn user_cfg_with(line: &str) -> String {
    fixture("user.cfg").replacen("\r\n", &format!("\r\n{line}"), 1)
}

fn fake_install(tmp: &Path, attributes: &str, cfg: &str) -> Channel {
    let channel = Channel { name: "LIVE".into(), dir: tmp.join("StarCitizen").join("LIVE") };
    std::fs::create_dir_all(channel.profile_dir()).unwrap();
    std::fs::write(channel.actionmaps(), fixture("actionmaps_live.xml")).unwrap();
    std::fs::write(channel.attributes(), attributes).unwrap();
    std::fs::write(channel.user_cfg(), cfg).unwrap();
    channel
}

/// A profile as versions before this change saved it: the files copied whole.
fn old_profile(data: &DataDir, attributes: &str, cfg: &str) -> Profile {
    let dir = data.profiles_dir().join("Old");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(profiles::ATTRIBUTES_FILE), attributes).unwrap();
    std::fs::write(dir.join(profiles::USER_CFG_FILE), cfg).unwrap();
    let meta =
        ProfileMeta { name: "Old".into(), created: "2026-12-01 20:00".into(), from_channel: "LIVE".into() };
    std::fs::write(dir.join("profile.toml"), toml::to_string(&meta).unwrap()).unwrap();
    Profile { meta, dir }
}

fn value(xml: &str, key: &str) -> Option<String> {
    attributes::read(xml).unwrap().into_iter().find(|(n, _)| n == key).map(|(_, v)| v)
}

fn every_option() -> ops::RestoreOptions {
    ops::RestoreOptions { controls: true, user_cfg: true, groups: Group::ALL.into_iter().collect() }
}

#[test]
fn saving_a_profile_leaves_telemetry_out() {
    let tmp = tempfile::tempdir().unwrap();
    let data = DataDir::at(tmp.path().join("data"));
    let ch = fake_install(tmp.path(), &attributes_with(OLD_ROW, "1"), &user_cfg_with(CFG_OLD));

    let saved = profiles::save(&data, "Now", &ch, false).unwrap();

    for entry in std::fs::read_dir(&saved.dir).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(OLD_PASS), "{} holds the passphrase", path.display());
        assert!(!text.to_ascii_lowercase().contains("telemetry"), "{} holds telemetry", path.display());
    }
    // The rest of each file is copied byte for byte.
    let read = |p: PathBuf| std::fs::read(p).unwrap();
    assert_eq!(read(saved.attributes()), fixture("attributes.xml").as_bytes());
    assert_eq!(read(saved.user_cfg()), fixture("user.cfg").as_bytes());
    assert_eq!(read(saved.controls()), read(ch.actionmaps()));
    // The game's own files are not touched.
    assert_eq!(std::fs::read_to_string(ch.attributes()).unwrap(), attributes_with(OLD_ROW, "1"));
}

#[test]
fn restoring_every_part_keeps_the_live_telemetry() {
    let tmp = tempfile::tempdir().unwrap();
    let data = DataDir::at(tmp.path().join("data"));
    let ch = fake_install(tmp.path(), &attributes_with(OLD_ROW, "1"), &user_cfg_with(CFG_OLD));
    profiles::save(&data, "Before", &ch, false).unwrap();

    // Since then: a new passphrase, the service switched off, and graphics changed.
    let live = attributes_with(NEW_ROW, "0")
        .replace(r#""SysSpec_Shading" value="4""#, r#""SysSpec_Shading" value="1""#);
    std::fs::write(ch.attributes(), &live).unwrap();
    std::fs::write(ch.user_cfg(), user_cfg_with(CFG_NEW)).unwrap();

    let profile = profiles::find(&data, "Before").unwrap();
    let out = ops::restore_profile(&data, &profile, &ch, &every_option()).unwrap();
    assert_eq!(out.attributes.unwrap().changed, 1, "only the graphics setting");

    let after = std::fs::read_to_string(ch.attributes()).unwrap();
    assert_eq!(value(&after, "SysSpec_Shading").as_deref(), Some("4"));
    assert_eq!(after, live.replace(r#""SysSpec_Shading" value="1""#, r#""SysSpec_Shading" value="4""#));
    assert_eq!(value(&after, "GameTelemetryPassphrase").as_deref(), Some(NEW_PASS));
    assert_eq!(value(&after, "GameTelemetryActions").as_deref(), Some("0"));
    let cfg = std::fs::read_to_string(ch.user_cfg()).unwrap();
    assert_eq!(cfg, format!("{}{CFG_NEW}", fixture("user.cfg")));
}

#[test]
fn an_old_profile_never_writes_its_passphrase_back() {
    let tmp = tempfile::tempdir().unwrap();
    let data = DataDir::at(tmp.path().join("data"));
    let live = attributes_with(NEW_ROW, "0");
    let ch = fake_install(tmp.path(), &live, &user_cfg_with(CFG_NEW));
    // Built by hand rather than found, so it still holds the old passphrase.
    let old = old_profile(&data, &attributes_with(OLD_ROW, "1"), &user_cfg_with(CFG_OLD));

    for group in Group::ALL {
        let opts = ops::RestoreOptions { controls: false, user_cfg: true, groups: BTreeSet::from([group]) };
        let out = ops::restore_profile(&data, &old, &ch, &opts).unwrap();
        assert_eq!(out.attributes.unwrap().changed, 0, "{group:?}");
        assert_eq!(std::fs::read_to_string(ch.attributes()).unwrap(), live, "{group:?}");
    }
    let cfg = std::fs::read_to_string(ch.user_cfg()).unwrap();
    assert!(cfg.contains(CFG_NEW) && !cfg.contains(OLD_PASS), "{cfg:?}");
}

#[test]
fn an_old_profile_restored_where_there_is_no_attributes_file() {
    // A fresh install or a new game version: the profile's file is copied
    // in, still without its passphrase.
    let tmp = tempfile::tempdir().unwrap();
    let data = DataDir::at(tmp.path().join("data"));
    let ch = fake_install(tmp.path(), "", "");
    std::fs::remove_file(ch.attributes()).unwrap();
    std::fs::remove_file(ch.user_cfg()).unwrap();
    let old = old_profile(&data, &attributes_with(OLD_ROW, "1"), &user_cfg_with(CFG_OLD));

    ops::restore_profile(&data, &old, &ch, &every_option()).unwrap();
    assert_eq!(std::fs::read_to_string(ch.attributes()).unwrap(), fixture("attributes.xml"));
    assert_eq!(std::fs::read_to_string(ch.user_cfg()).unwrap(), fixture("user.cfg"));
}

#[test]
fn listing_cleans_an_old_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let data = DataDir::at(tmp.path().join("data"));
    let bom = format!("\u{feff}{}", attributes_with(OLD_ROW, "1"));
    old_profile(&data, &bom, &user_cfg_with(CFG_OLD));

    let listed = profiles::list(&data).unwrap();
    assert_eq!(listed.len(), 1);
    let p = &listed[0];
    assert_eq!(
        std::fs::read_to_string(p.attributes()).unwrap(),
        format!("\u{feff}{}", fixture("attributes.xml"))
    );
    assert_eq!(std::fs::read_to_string(p.user_cfg()).unwrap(), fixture("user.cfg"));
    assert!(!profiles::remove_telemetry(p).unwrap(), "nothing left to remove");
}

#[test]
fn merge_ignores_telemetry_in_any_group() {
    let live = attributes_with(NEW_ROW, "0");
    let saved = attributes_with(OLD_ROW, "1");
    let groups: BTreeSet<Group> = Group::ALL.into_iter().collect();
    let (merged, stats) = attributes::merge(&live, &saved, &groups).unwrap();
    assert_eq!(merged, live);
    assert_eq!((stats.changed, stats.added), (0, 0));

    // A setting only the profile has is not added either.
    let (merged, stats) = attributes::merge(&fixture("attributes.xml"), &saved, &groups).unwrap();
    assert_eq!(merged, fixture("attributes.xml"));
    assert_eq!(stats.added, 0);
}

#[test]
fn telemetry_names() {
    for name in ["GameTelemetryPassphrase", "GameTelemetry", "GameTelemetryActions", "LocalServicesAccess"] {
        assert!(attributes::is_telemetry(name), "{name}");
    }
    for name in ["Gamma", "FOV", "SysSpec_Shading", "selectedShipURN_EA_Duel"] {
        assert!(!attributes::is_telemetry(name), "{name}");
    }
    assert!(user_cfg::is_telemetry_line(CFG_OLD.as_bytes()));
}
