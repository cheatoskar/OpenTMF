//! Keyboard bindings of the original game's profile (`Profiles\<login>.Profile.Gbx`), read only.
//!
//! The profile holds `CInputBindingsConfig` (chunk 0x13006000): after the chunk id
//! comes the config name (`Race`), a record count and the records `[object][device][u32][kind][action name]`.
//! A device is an `MwId`: the first use is `0x80000000` followed by a string (the system keyboard GUID), later uses
//! are a reference. The keyboard object number is the index into the original's key table (144 entries sorted by
//! DirectInput name, verified against the default
//! bindings: Horn 82 = NUMPAD0, Accelerate 127/111 = UP/RSHIFT, Respawn 108/107 = RETURN/RCONTROL, F1..F10 = 37..46).
//! A profile can hold several `Race` configs; the last is the player's own (the reference screen of the original shows
//! its Brake `SHIFT, DOWN` and Save replay `X`, which only that one has).

#[cfg(test)]
use std::collections::BTreeMap;
use std::path::Path;

use tmf_ui::settings::{BindDevice, Binding, Controls, GameAction, INPUT_ACTIONS, KEYS_MARKER_OWN, Settings};

pub(crate) use tmf_ui::settings::KEY_TABLE;

/// DirectInput key name to the `Debug` name of the winit `KeyCode` (`tmf_ui::settings::key_name`).
pub(crate) fn winit_name(dik: &str) -> Option<String> {
    tmf_ui::settings::dik_to_winit(dik)
}

#[cfg(test)]
/// Action name of the record to the client's action; only the actions the client has.
fn action_of(name: &str) -> Option<GameAction> {
    Some(match name {
        "Accelerate" => GameAction::Accelerate,
        "Brake" => GameAction::Brake,
        "Steer left" => GameAction::SteerLeft,
        "Steer right" => GameAction::SteerRight,
        "Respawn" => GameAction::Respawn,
        "Give up" => GameAction::Restart,
        "Horn" => GameAction::Horn,
        _ => return None,
    })
}

struct Reader<'a>(&'a [u8], usize);

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let v = u32::from_le_bytes(self.0.get(self.1..self.1 + 4)?.try_into().ok()?);
        self.1 += 4;
        Some(v)
    }

    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        let s = self.0.get(self.1..self.1.checked_add(n)?).filter(|_| n < 256)?;
        self.1 += n;
        Some(String::from_utf8_lossy(s).into_owned())
    }
}

pub(crate) struct Record {
    pub object: u32,
    pub device: u32,
    pub name: String,
}

/// Records of the config that starts at the count field `at`; the first use of a device (inline string) gets
/// id 0, which no reference uses.
fn read_records(body: &[u8], at: usize) -> Option<Vec<Record>> {
    let mut r = Reader(body, at);
    let count = r.u32()? as usize;
    if count > 4096 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let object = r.u32()?;
        let mut device = r.u32()?;
        if device & 0x3fff_ffff == 0 {
            r.string()?;
            device = 0;
        }
        let (_, _kind) = (r.u32()?, r.u32()?);
        let name = r.string()?;
        out.push(Record { object, device, name });
    }
    Some(out)
}

/// Records of the last `Race` config of a profile body (the player's own), all devices.
pub(crate) fn last_race_records(body: &[u8]) -> Option<Vec<Record>> {
    let id = 0x1300_6000u32.to_le_bytes();
    let mut configs = Vec::new();
    for i in 0..body.len().saturating_sub(12) {
        if body[i..i + 4] == id && body[i + 4..i + 8] == id {
            let mut r = Reader(body, i + 8);
            if r.string().as_deref() == Some("Race") {
                configs.push(r.1);
            }
        }
    }
    configs.iter().rev().find_map(|&at| read_records(body, at))
}

/// Device id of the keyboard in `records`: Chat is bound for keyboards only.
pub(crate) fn keyboard_device(records: &[Record]) -> Option<u32> {
    records.iter().find(|r| r.name == "Chat").map(|r| r.device)
}

#[cfg(test)]
/// Keys of the keyboard per action name from the last `Race` config of a profile body.
pub fn keyboard_bindings(body: &[u8]) -> Option<BTreeMap<String, Vec<String>>> {
    let records = last_race_records(body)?;
    // Chat is bound for keyboards only: its device is the keyboard.
    let keyboard = keyboard_device(&records)?;
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in records.iter().filter(|r| r.device == keyboard) {
        if let Some(key) = KEY_TABLE.get(r.object as usize).and_then(|d| winit_name(d)) {
            out.entry(r.name.clone()).or_default().push(key);
        }
    }
    Some(out)
}

#[cfg(test)]
/// The client's keyboard table from a profile body: only actions the profile binds, at most two keys each.
pub fn controls_from(body: &[u8]) -> Option<BTreeMap<GameAction, Vec<String>>> {
    let all = keyboard_bindings(body)?;
    let mut out = BTreeMap::new();
    for (name, keys) in all {
        if let Some(a) = action_of(&name) {
            let mut keys = keys;
            keys.truncate(2);
            out.insert(a, keys);
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
fn key_text(dik: &str) -> String {
    tmf_ui::settings::dik_label(dik)
}

#[cfg(test)]
/// Pad objects of a record: buttons are `n + 5` (reference: Accelerate `Taste 0` is object 5), the
/// axes 0..4 (measured: steer is object 1 = X axis).
fn pad_text(object: u32) -> String {
    match object {
        0 => "Y-Achse (Pad 1)".into(),
        1 => "X-Achse (Pad 1)".into(),
        2 => "Z-Achse (Pad 1)".into(),
        3 => "X-Rotation (Pad 1)".into(),
        4 => "Y-Rotation (Pad 1)".into(),
        n => format!("Taste {} (Pad 1)", n - 5),
    }
}

#[cfg(test)]
/// Rows of the inputs page from a profile body: per action of the page (`tmf_ui::settings::page_actions`) the inputs of the last `Race`
/// config, ordered as the original does (`tmf_ui::settings::sort_by_device_kind`: keyboard 0, the connected pad 2, other
/// pads 3 and left out). The connected pad (`Pad 1`) is taken to be the pad device with the highest id (the reference
/// profile keeps one config per pad ever connected).
pub fn key_rows(body: Option<&[u8]>) -> Vec<(String, Vec<String>)> {
    let records = body.and_then(last_race_records).unwrap_or_default();
    let keyboard = keyboard_device(&records);
    let pad = records.iter().filter(|r| Some(r.device) != keyboard).map(|r| r.device).max();
    tmf_ui::settings::page_actions()
        .map(|(name, _)| {
            let mut v: Vec<(&Record, u8)> = records
                .iter()
                .filter(|r| r.name == name)
                .map(|r| (r, if Some(r.device) == keyboard { 0 } else if Some(r.device) == pad { 2 } else { 3 }))
                .collect();
            tmf_ui::settings::sort_by_device_kind(&mut v);
            let keys = v
                .into_iter()
                .filter_map(|(r, kind)| match kind {
                    0 => KEY_TABLE.get(r.object as usize).map(|d| key_text(d)),
                    2 => Some(pad_text(r.object)),
                    _ => None,
                })
                .collect();
            (name.to_string(), keys)
        })
        .collect()
}

/// First line of the marker written by the logic of 09.12. The first version (06.12.) wrote a marker even when it
/// had taken nothing over, so a marker without this line proves nothing and must not block the import.
const MARKER_V2: &str = "keys-adopted v2";
/// Since the inputs page keeps the whole binding list: `v3 adopted` (the profile's list was taken over) or
/// `v3 own` (the player changed the bindings in our client).
const MARKER_V3: &str = "keys-adopted v3";

/// If nothing of our own is bound (the table equals the default) and the original profile has a keyboard config, take
/// its keys over. Returns true when `settings` changed (the caller saves). A marker file in our data folder records
/// whether the keys came from the profile (`adopted`: they follow the profile on every start, so a binding changed in
/// the original later, e.g. the free camera keys, arrives too) or the player changed them in our client or the
/// launcher (`own`: the profile never overwrites them again). A `v2 adopted` marker (before the page kept the whole
/// list) takes the keys of the other actions over once more; the client's own driving keys stay as they are.
pub fn adopt(settings: &mut Settings, packs: &Path) -> bool {
    let Some(marker) = tmf_ui::settings::keys_marker_path() else { return false };
    let marker_text = std::fs::read_to_string(&marker).ok();
    let Some(state) = marker_state(marker_text.as_deref()) else { return false };
    let user_dirs = tmf_paths::user_dirs_for(Some(packs));
    let Some(profile) = crate::player::newest_profile(&user_dirs) else { return false };
    let body = std::fs::read(&profile).ok().and_then(|b| tmf_replay::gbx::Container::parse(&b).ok()).map(|c| c.body);
    adopt_from(settings, body.as_deref(), &marker, state)
}

/// What the marker allows; `None` = the import is done for good (`v3 …` or `v2 own`).
fn marker_state(text: Option<&str>) -> Option<Adopt> {
    match text {
        Some(t) if t.starts_with(MARKER_V3) && t.trim_end().ends_with("adopted") => Some(Adopt::Follow),
        Some(t) if t.starts_with(MARKER_V3) || t.starts_with(MARKER_V2) && !t.trim_end().ends_with("adopted") => None,
        Some(t) if t.starts_with(MARKER_V2) => Some(Adopt::ListOnly),
        Some(_) => Some(Adopt::Legacy),
        None => Some(Adopt::Fresh),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Adopt {
    Fresh,
    /// An old-style marker exists; its table state is unreliable, so the profile wins once.
    Legacy,
    /// `v2 adopted`: the driving keys came from the profile already, the rest of the list not yet.
    ListOnly,
    /// `v3 adopted`: the list is the profile's; taken again when the profile's list changed.
    Follow,
}

/// Nothing of the player's own: the driving table is a default (also the earlier one with Brake on the left Shift and
/// the client's camera key C) and every other binding of the list is the default one, so an edit made only in the
/// launcher (e.g. a camera key) also counts as own.
fn untouched(c: &Controls) -> bool {
    let def = Controls::default();
    let driving = |a: &str| GameAction::ALL.iter().any(|g| g.original_name() == Some(a));
    let rest = |v: &[Binding]| {
        let mut r: Vec<(String, BindDevice, String)> =
            v.iter().filter(|b| !driving(&b.action)).map(|b| (b.action.clone(), b.device, b.input.clone())).collect();
        r.sort_by(|x, y| (&x.0, x.1 as u8, &x.2).cmp(&(&y.0, y.1 as u8, &y.2)));
        r
    };
    let mut keyboard = c.keyboard.clone();
    if keyboard.get(&GameAction::CameraNext).is_some_and(|k| k == &["KeyC"]) {
        keyboard.insert(GameAction::CameraNext, Vec::new());
    }
    let mut old = def.keyboard.clone();
    old.insert(GameAction::Brake, vec!["ArrowDown".into(), "ShiftLeft".into()]);
    (keyboard == def.keyboard || keyboard == old) && rest(&c.bindings) == rest(&def.bindings)
}

fn adopt_from(settings: &mut Settings, body: Option<&[u8]>, marker: &Path, state: Adopt) -> bool {
    let c = &mut settings.controls;
    if state == Adopt::Fresh && !untouched(c) {
        let _ = std::fs::write(marker, KEYS_MARKER_OWN);
        return false;
    }
    let Some(list) = body.and_then(keyboard_list) else { return false };
    let mut next = c.clone();
    let maps = next.keyboard.clone();
    next.bindings.retain(|b| b.device != BindDevice::Keyboard);
    next.bindings.splice(0..0, list);
    if state == Adopt::ListOnly {
        next.keyboard = maps;
        next.sync_list();
    } else {
        next.sync_maps();
        for v in next.keyboard.values_mut() {
            v.truncate(2);
        }
        next.sync_list();
    }
    if state == Adopt::Follow && next == *c {
        return false;
    }
    *c = next;
    let _ = std::fs::write(marker, format!("{MARKER_V3} adopted\n"));
    true
}

/// The keyboard part of the binding list from the last `Race` config of a profile body, in record order; actions
/// and keys our table does not know are left out.
pub fn keyboard_list(body: &[u8]) -> Option<Vec<Binding>> {
    let records = last_race_records(body)?;
    let keyboard = keyboard_device(&records)?;
    let list: Vec<Binding> = records
        .iter()
        .filter(|r| r.device == keyboard && INPUT_ACTIONS.iter().any(|(n, _)| *n == r.name))
        .filter_map(|r| {
            let input = KEY_TABLE.get(r.object as usize).and_then(|d| winit_name(d))?;
            Some(Binding { action: r.name.clone(), device: BindDevice::Keyboard, input })
        })
        .collect();
    (!list.is_empty()).then_some(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lp(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u32).to_le_bytes().to_vec();
        v.extend(s.as_bytes());
        v
    }

    fn config(name: &str, records: &[(u32, u32, u32, &str)]) -> Vec<u8> {
        let mut v = 0x1300_6000u32.to_le_bytes().to_vec();
        v.extend(0x1300_6000u32.to_le_bytes());
        v.extend(lp(name));
        v.extend((records.len() as u32).to_le_bytes());
        for (obj, dev, kind, name) in records {
            v.extend(obj.to_le_bytes());
            v.extend(dev.to_le_bytes());
            if *dev == 0x8000_0000 {
                v.extend(lp("6f1d2b61-d5a0-11cf-bfc7-444553540000"));
            }
            v.extend(0u32.to_le_bytes());
            v.extend(kind.to_le_bytes());
            v.extend(lp(name));
        }
        v
    }

    fn index(dik: &str) -> u32 {
        KEY_TABLE.iter().position(|n| *n == dik).unwrap() as u32
    }

    #[test]
    fn marker_states() {
        assert_eq!(marker_state(Some("keys-adopted v2 own\n")), None);
        assert_eq!(marker_state(Some("keys-adopted v3 own\n")), None);
        assert_eq!(marker_state(Some("keys-adopted v3 adopted\n")), Some(Adopt::Follow));
        assert_eq!(marker_state(Some("keys-adopted v2 adopted\n")), Some(Adopt::ListOnly));
        assert_eq!(marker_state(Some("profile keys looked at\n")), Some(Adopt::Legacy));
        assert_eq!(marker_state(None), Some(Adopt::Fresh));
    }

    #[test]
    fn table_matches_the_default_objects_of_the_exe() {
        assert_eq!(KEY_TABLE.len(), 144);
        assert_eq!((index("NUMPAD0"), index("UP"), index("RSHIFT"), index("RETURN"), index("F1"), index("F10")), (82, 127, 111, 108, 37, 46));
    }

    #[test]
    fn last_race_config_keyboard_keys_are_taken() {
        const KB: u32 = 0x8000_000c;
        let mut body = vec![1, 2, 3];
        body.extend(config("Race", &[(index("ESCAPE"), 0x8000_0000, 0, "Menu"), (index("UP"), KB, 1, "Accelerate")]));
        body.extend([9, 9]);
        body.extend(config(
            "Race",
            &[
                (index("ESCAPE"), KB, 0, "Menu"),
                (index("RSHIFT"), KB, 1, "Accelerate"),
                (index("UP"), KB, 1, "Accelerate"),
                (index("DOWN"), KB, 1, "Brake"),
                (index("LSHIFT"), KB, 1, "Brake"),
                (index("DELETE"), KB, 0, "Give up"),
                (5, 0x8000_000d, 1, "Accelerate"),
                (index("SPACE"), KB, 0, "Chat"),
                (index("W"), KB, 1, "Camera Key 8"),
            ],
        ));
        let c = controls_from(&body).unwrap();
        assert_eq!(c[&GameAction::Accelerate], ["ShiftRight", "ArrowUp"]);
        assert_eq!(c[&GameAction::Brake], ["ArrowDown", "ShiftLeft"]);
        assert_eq!(c[&GameAction::Restart], ["Delete"]);
        assert!(!c.contains_key(&GameAction::Horn));
    }

    #[test]
    fn page_rows_sort_like_the_exe_and_show_one_pad() {
        const KB: u32 = 0x8000_000c;
        let body = config(
            "Race",
            &[
                (5, 0x8000_000e, 1, "Accelerate"),
                (11, 0x8000_000e, 1, "Accelerate"),
                (6, 0x8000_000d, 1, "Accelerate"),
                (index("RSHIFT"), KB, 1, "Accelerate"),
                (index("UP"), KB, 1, "Accelerate"),
                (index("SPACE"), KB, 0, "Chat"),
                (1, 0x8000_000e, 1, "Steer (analog)"),
            ],
        );
        let rows = key_rows(Some(&body));
        let row = |n: &str| rows.iter().find(|(a, _)| a == n).unwrap().1.clone();
        // Kinds 2, 2, 3, 0, 0 come out as UP, RSHIFT, then the pad's two in swapped order.
        assert_eq!(row("Accelerate"), ["UP", "RIGHT SHIFT", "Taste 6 (Pad 1)", "Taste 0 (Pad 1)"]);
        assert_eq!(row("Steer (analog)"), ["X-Achse (Pad 1)"]);
        assert!(row("Horn").is_empty());
        assert_eq!(rows.len(), tmf_ui::settings::page_actions().count());
    }

    #[test]
    #[ignore]
    fn print_pad_devices_of_the_newest_profile() {
        let dirs = tmf_paths::user_dirs_for(None);
        let p = crate::player::newest_profile(&dirs).unwrap();
        let body = tmf_replay::gbx::Container::parse(&std::fs::read(p).unwrap()).unwrap().body;
        let recs = last_race_records(&body).unwrap();
        let kb = keyboard_device(&recs);
        println!("keyboard {kb:x?}");
        for r in recs.iter().filter(|r| Some(r.device) != kb && ["Menu", "Steer (analog)", "Accelerate", "Brake"].contains(&r.name.as_str())) {
            println!("{:x} obj {} {}", r.device, r.object, r.name);
        }
    }

    fn profile_body() -> Vec<u8> {
        const KB: u32 = 0x8000_000c;
        config("Race", &[(index("SPACE"), KB, 0, "Chat"), (index("W"), KB, 1, "Accelerate"), (index("S"), KB, 1, "Brake")])
    }

    fn temp_marker(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-keys-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let m = d.join(tmf_ui::settings::KEYS_MARKER_FILE);
        let _ = std::fs::remove_file(&m);
        m
    }

    #[test]
    fn untouched_table_adopts_and_marks() {
        let m = temp_marker("fresh");
        let mut s = Settings::default();
        assert!(adopt_from(&mut s, Some(&profile_body()), &m, Adopt::Fresh));
        assert_eq!(s.controls.keyboard[&GameAction::Accelerate], ["KeyW"]);
        assert!(std::fs::read_to_string(&m).unwrap().starts_with(MARKER_V3));
    }

    #[test]
    fn own_changes_block_and_mark_own() {
        let m = temp_marker("own");
        let mut s = Settings::default();
        s.controls.keyboard.insert(GameAction::Brake, vec!["KeyB".into()]);
        assert!(!adopt_from(&mut s, Some(&profile_body()), &m, Adopt::Fresh));
        assert_eq!(s.controls.keyboard[&GameAction::Brake], ["KeyB"]);
        assert!(std::fs::read_to_string(&m).unwrap().contains("own"));
    }

    #[test]
    fn a_launcher_edit_outside_the_driving_keys_counts_as_own() {
        let m = temp_marker("launcher");
        let mut s = Settings::default();
        s.controls.assign("Camera Key 8", BindDevice::Keyboard, "KeyW");
        assert!(!adopt_from(&mut s, Some(&profile_body()), &m, Adopt::Fresh));
        assert_eq!(s.controls.inputs("Camera Key 8", BindDevice::Keyboard), ["KeyW", "Digit8"]);
        assert!(std::fs::read_to_string(&m).unwrap().contains("own"));
        let mut old = Settings::default();
        old.controls.keyboard.insert(GameAction::CameraNext, vec!["KeyC".into()]);
        assert!(untouched(&old.controls), "the earlier camera key C is still a default");
    }

    #[test]
    fn adopted_keys_follow_a_changed_profile_and_own_keys_stay() {
        const KB: u32 = 0x8000_000c;
        let m = temp_marker("follow");
        let mut s = Settings::default();
        let old = config("Race", &[(index("SPACE"), KB, 0, "Chat"), (index("S"), KB, 0, "Save replay"), (index("DOWN"), KB, 1, "Brake")]);
        assert!(adopt_from(&mut s, Some(&old), &m, Adopt::Fresh));
        assert!(!adopt_from(&mut s, Some(&old), &m, Adopt::Follow), "same list: nothing to save");
        // The player moved Save replay to X and put the free camera's Camera Key 5 on S in the original.
        let new = config(
            "Race",
            &[(index("SPACE"), KB, 0, "Chat"), (index("X"), KB, 0, "Save replay"), (index("S"), KB, 0, "Camera Key 5"), (index("DOWN"), KB, 1, "Brake")],
        );
        assert_eq!(marker_state(std::fs::read_to_string(&m).ok().as_deref()), Some(Adopt::Follow));
        assert!(adopt_from(&mut s, Some(&new), &m, Adopt::Follow));
        assert_eq!(s.controls.inputs("Camera Key 5", BindDevice::Keyboard), ["KeyS"]);
        assert_eq!(s.controls.inputs("Save replay", BindDevice::Keyboard), ["KeyX"]);
        std::fs::write(&m, KEYS_MARKER_OWN).unwrap();
        assert_eq!(marker_state(std::fs::read_to_string(&m).ok().as_deref()), None, "own bindings never follow");
    }

    #[test]
    fn nothing_taken_writes_no_marker() {
        let m = temp_marker("none");
        let mut s = Settings::default();
        assert!(!adopt_from(&mut s, None, &m, Adopt::Fresh));
        assert!(!adopt_from(&mut s, Some(&[0u8; 64]), &m, Adopt::Legacy));
        assert!(!m.exists());
    }

    #[test]
    fn legacy_marker_does_not_block_even_with_a_changed_table() {
        let m = temp_marker("legacy");
        std::fs::write(&m, b"profile keys looked at\n").unwrap();
        let mut s = Settings::default();
        s.controls.keyboard.insert(GameAction::Brake, vec!["ArrowDown".into()]);
        assert!(adopt_from(&mut s, Some(&profile_body()), &m, Adopt::Legacy));
        assert_eq!(s.controls.keyboard[&GameAction::Brake], ["KeyS"]);
        assert!(std::fs::read_to_string(&m).unwrap().starts_with(MARKER_V3));
    }

    #[test]
    fn v2_adopted_takes_the_other_actions_and_keeps_the_driving_keys() {
        let m = temp_marker("v2");
        std::fs::write(&m, format!("{MARKER_V2} adopted\n")).unwrap();
        let mut s = Settings::default();
        s.controls.keyboard.insert(GameAction::Brake, vec!["KeyB".into()]);
        s.controls.sync_list();
        const KB: u32 = 0x8000_000c;
        let body = config("Race", &[(index("SPACE"), KB, 0, "Chat"), (index("S"), KB, 1, "Brake"), (index("X"), KB, 0, "Save replay")]);
        assert!(adopt_from(&mut s, Some(&body), &m, Adopt::ListOnly));
        assert_eq!(s.controls.keyboard[&GameAction::Brake], ["KeyB"]);
        assert_eq!(s.controls.inputs("Brake", BindDevice::Keyboard), ["KeyB"]);
        assert_eq!(s.controls.inputs("Save replay", BindDevice::Keyboard), ["KeyX"]);
        assert_eq!(s.controls.inputs("Accelerate", BindDevice::Keyboard), ["ArrowUp", "ShiftRight"]);
        assert!(s.controls.inputs("Show/hide ghost", BindDevice::Keyboard).is_empty());
        assert_eq!(s.controls.inputs("Accelerate", BindDevice::Pad), ["RightTrigger2", "South"]);
        assert!(std::fs::read_to_string(&m).unwrap().starts_with(MARKER_V3));
    }

    #[test]
    fn without_a_keyboard_config_nothing_is_imported() {
        assert!(controls_from(&[0u8; 64]).is_none());
        let body = config("Race", &[(5, 0x8000_000d, 1, "Accelerate")]);
        assert!(controls_from(&body).is_none());
    }

    #[test]
    fn every_table_name_has_a_known_mapping_or_is_a_key_we_do_not_bind() {
        for n in ["ESCAPE", "0", "A", "NUMPAD3", "F12", "LMENU", "OEM_102"] {
            assert!(winit_name(n).is_some(), "{n}");
        }
        assert!(winit_name("WEBSTOP").is_none());
    }

    /// Needs the copy of a profile (`TMF_TEST_PROFILE`, never the live file).
    #[test]
    #[ignore]
    fn reference_profile_copy() {
        let path = std::env::var("TMF_TEST_PROFILE").expect("TMF_TEST_PROFILE");
        let body = tmf_replay::gbx::Container::parse(&std::fs::read(path).unwrap()).unwrap().body;
        let all = keyboard_bindings(&body).unwrap();
        eprintln!("{all:#?}");
        let c = controls_from(&body).unwrap();
        assert_eq!(c[&GameAction::Brake], ["ArrowDown", "ShiftLeft"]);
        assert_eq!(c[&GameAction::Accelerate], ["ShiftRight", "ArrowUp"]);
        assert_eq!(all["Camera Key 8"], ["KeyW"]);
        assert_eq!(all["Save replay"], ["KeyX"]);
    }

    /// Page 1 of the reference shot (`steuerung-tastenbelegung-1.png`) from the profile copy in the original's key
    /// order (`TMF_TEST_PROFILE`, never the live file).
    #[test]
    #[ignore]
    fn reference_profile_copy_page_one_matches_the_reference() {
        let path = std::env::var("TMF_TEST_PROFILE").expect("TMF_TEST_PROFILE");
        let body = tmf_replay::gbx::Container::parse(&std::fs::read(path).unwrap()).unwrap().body;
        let rows = key_rows(Some(&body));
        let want: [&[&str]; 16] = [
            &["ESC", "Taste 9 (Pad 1)"],
            &["BACKSPACE", "DELETE", "Taste 5 (Pad 1)"],
            &["Right Ctrl", "ENTER", "Taste 2 (Pad 1)"],
            &["UP", "RIGHT SHIFT", "Taste 0 (Pad 1)", "Taste 6 (Pad 1)"],
            &["SHIFT", "DOWN", "Taste 1 (Pad 1)"],
            &[],
            &["LEFT"],
            &["RIGHT"],
            &["X-Achse (Pad 1)"],
            &["NUM 0", "Taste 7 (Pad 1)"],
            &["SPACE"],
            &["F10"],
            &["X"],
            &["C"],
            &["G"],
            &["O"],
        ];
        for ((name, keys), want) in rows.iter().zip(want) {
            assert_eq!(keys, want, "{name}");
        }
    }
}
