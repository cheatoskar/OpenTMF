//! Search and order of the track and replay lists, ported from TM Horizon's list search
//! (`src/host/game/browsersearch_core.h`). One line of text, split at spaces into words; an entry matches when every
//! word is found somewhere in its fields. Format codes do not count, nor do case and accents.

use std::path::PathBuf;

use crate::model::{Environment, MapEntry, ReplayEntry};
use crate::{Library, ListOptions};

/// A name without its format codes: `$$` is a `$`, `$` + 1..3 hex digits a colour, `$l` / `$h` / `$p` with an
/// optional `[link]`, any other character after `$` one code. Unlike [`crate::strip_format_codes`] nothing is
/// trimmed and a `$l` without `[` only drops the code letter.
pub fn strip_codes(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let n = c.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < n {
        if c[i] != '$' {
            out.push(c[i]);
            i += 1;
            continue;
        }
        if i + 1 >= n {
            break;
        }
        let d = c[i + 1];
        if d == '$' {
            out.push('$');
            i += 1;
        } else if d.is_ascii_hexdigit() {
            let mut k = 1;
            while k < 3 && i + 1 + k < n && c[i + 1 + k].is_ascii_hexdigit() {
                k += 1;
            }
            i += k;
        } else if matches!(d, 'l' | 'L' | 'h' | 'H' | 'p' | 'P') && i + 2 < n && c[i + 2] == '[' {
            let mut j = i + 3;
            while j < n && c[j] != ']' {
                j += 1;
            }
            i = j.min(n);
        } else {
            i += 1;
        }
        i += 1;
    }
    out
}

/// Pushes `c` in lower case without accents: Latin-1 and Latin Extended-A by table (ß -> ss, æ -> ae, œ -> oe,
/// þ -> th, ĳ -> ij), other letters by their one-letter lower case.
fn push_folded(out: &mut String, c: char) {
    let u = c as u32;
    if u < 0x80 {
        out.push(c.to_ascii_lowercase());
        return;
    }
    if (0xc0..=0xff).contains(&u) {
        // '*' keeps the character (× ÷), '1'/'2'/'3' are two letters
        const LATIN1: &[u8; 64] = b"aaaaaa1ceeeeiiiidnooooo*ouuuuy32aaaaaa1ceeeeiiiidnooooo*ouuuuy3y";
        match LATIN1[(u - 0xc0) as usize] {
            b'*' => out.push(c),
            b'1' => out.push_str("ae"),
            b'2' => out.push_str("ss"),
            b'3' => out.push_str("th"),
            m => out.push(m as char),
        }
        return;
    }
    if (0x100..=0x17f).contains(&u) {
        const EXT_A: &[(u32, u32, &str)] = &[
            (0x100, 0x105, "a"),
            (0x106, 0x10d, "c"),
            (0x10e, 0x111, "d"),
            (0x112, 0x11b, "e"),
            (0x11c, 0x123, "g"),
            (0x124, 0x127, "h"),
            (0x128, 0x131, "i"),
            (0x132, 0x133, "ij"),
            (0x134, 0x135, "j"),
            (0x136, 0x138, "k"),
            (0x139, 0x142, "l"),
            (0x143, 0x14b, "n"),
            (0x14c, 0x151, "o"),
            (0x152, 0x153, "oe"),
            (0x154, 0x159, "r"),
            (0x15a, 0x161, "s"),
            (0x162, 0x167, "t"),
            (0x168, 0x173, "u"),
            (0x174, 0x175, "w"),
            (0x176, 0x178, "y"),
            (0x179, 0x17e, "z"),
            (0x17f, 0x17f, "s"),
        ];
        if let Some((_, _, s)) = EXT_A.iter().find(|(a, b, _)| (*a..=*b).contains(&u)) {
            out.push_str(s);
            return;
        }
    }
    // Windows' CharLowerBuff maps one character to one.
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => out.push(x),
        _ => out.push(c),
    }
}

/// Format codes out, then lower case without accents.
pub fn fold_text(s: &str) -> String {
    let plain = strip_codes(s);
    let mut out = String::with_capacity(plain.len());
    for c in plain.chars() {
        push_folded(&mut out, c);
    }
    out
}

/// A race time as the lists can be searched for it: "0:45.12", "12:03.40"; "" for none.
pub fn time_text(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let (cs, s, m) = ((ms % 1000) / 10, (ms / 1000) % 60, ms / 60000);
    format!("{m}:{s:02}.{cs:02}")
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{3000}' | '\u{a0}')
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// As typed, without spaces at both ends.
    pub text: String,
    /// Folded; all of them must be found.
    pub words: Vec<String>,
}

impl Query {
    pub fn parse(raw: &str) -> Query {
        let text = raw.trim_matches(is_space).to_string();
        let words = fold_text(&text).split(is_space).filter(|w| !w.is_empty()).map(str::to_string).collect();
        Query { text, words }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// `haystack`: folded fields, each after a `'\n'`, so a word never spans two fields.
    pub fn matches_folded(&self, haystack: &str) -> bool {
        self.words.iter().all(|w| haystack.contains(w.as_str()))
    }

    pub fn matches(&self, e: &Entry) -> bool {
        self.matches_folded(&e.haystack())
    }
}

/// What can be searched in one list entry. Tracks: name, file, author (login), environment. Replays: name (the file
/// name), player nickname and login, the track's name and author, the time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub file: String,
    pub author: String,
    pub nickname: String,
    pub login: String,
    pub map: String,
    pub collection: String,
    pub time_ms: Option<u32>,
}

impl Entry {
    pub fn haystack(&self) -> String {
        let mut h = String::new();
        let time = self.time_ms.map_or(String::new(), |t| time_text(i64::from(t)));
        for f in [&self.name, &self.file, &self.author, &self.nickname, &self.login, &self.map, &self.collection, &time] {
            if !f.is_empty() {
                h.push('\n');
                h.push_str(&fold_text(f));
            }
        }
        h
    }

    pub fn of_map(m: &MapEntry) -> Entry {
        Entry {
            name: m.name_raw.clone(),
            file: file_stem(m.file.file_name()).to_string(),
            author: m.author.clone(),
            collection: collection_id(m.environment).to_string(),
            ..Entry::default()
        }
    }

    /// `map_name`: the raw name of the replay's track when the track is in the library.
    pub fn of_replay(r: &ReplayEntry, map_name: Option<&str>) -> Entry {
        // The game's replay name is the file name, so the file field stays empty.
        Entry {
            name: file_stem(r.file.file_name()).to_string(),
            author: r.map_author.clone(),
            nickname: r.player_raw.clone(),
            login: r.login.clone(),
            map: map_name.unwrap_or_default().to_string(),
            time_ms: r.time_ms.filter(|t| *t > 0 && *t < 0x7fff_ffff),
            ..Entry::default()
        }
    }
}

/// A file name without ".Replay.Gbx" / ".Challenge.Gbx" / ".Gbx" (any case).
pub fn file_stem(name: &str) -> &str {
    for ext in [".replay.gbx", ".challenge.gbx", ".gbx"] {
        let n = ext.len();
        if name.len() > n && name.is_char_boundary(name.len() - n) && name[name.len() - n..].eq_ignore_ascii_case(ext) {
            return &name[..name.len() - n];
        }
    }
    name
}

/// The game's collection id of an environment (`CGameCtnChallengeInfo` +0x3c): Desert is "Speed", Snow "Alpine".
pub fn collection_id(e: Environment) -> &'static str {
    match e {
        Environment::Desert => "Speed",
        Environment::Snow => "Alpine",
        Environment::Unknown => "",
        e => e.name(),
    }
}

/// The game's answer for one file entry first (it hides some entries itself), then the search. An empty search
/// leaves the game's answer as it is.
pub fn keep_entry(game_keeps: bool, q: &Query, e: &Entry) -> bool {
    game_keeps && (q.is_empty() || q.matches(e))
}

/// The order of a list. The game sorts by name, folders first. Newest: folders stay first and by name, files by
/// their last write time, the newest first, the same time by name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Name,
    Newest,
}

impl Order {
    pub fn from_setting(v: i32) -> Order {
        if v == 1 { Order::Newest } else { Order::Name }
    }

    pub fn setting(self) -> i32 {
        self as i32
    }
}

/// `name_cmp`: the game's answer for the two entries; times: last write, 0 = not known (such a file goes last).
pub fn compare_entries(o: Order, a_folder: bool, b_folder: bool, name_cmp: std::cmp::Ordering, a_time: u64, b_time: u64) -> std::cmp::Ordering {
    if o == Order::Name || a_folder || b_folder || a_time == b_time {
        return name_cmp;
    }
    b_time.cmp(&a_time)
}

/// Sorts files that are already in the game's name order by `o` (stable: the same time keeps the name order).
pub fn sort_files<T>(files: &mut [T], o: Order, time: impl Fn(&T) -> u64) {
    if o == Order::Newest {
        files.sort_by(|a, b| compare_entries(o, false, false, std::cmp::Ordering::Equal, time(a), time(b)));
    }
}

/// Last write time as the order uses it: 0 when not known.
pub fn write_time(mtime_ns: i64) -> u64 {
    u64::try_from(mtime_ns).unwrap_or(0)
}

/// The track list of a folder with a search and an order, the way the game builds it: a file is kept by the search,
/// a folder only when something below it is kept; then the files in `order`. An empty search with [`Order::Name`]
/// changes nothing.
pub fn apply_to_maps<'a>(lib: &'a Library, q: &Query, order: Order, folders: &mut Vec<(String, PathBuf)>, maps: &mut Vec<(&'a MapEntry, Option<u32>)>) {
    if !q.is_empty() {
        let keep = |m: &MapEntry| q.matches(&Entry::of_map(m));
        maps.retain(|(m, _)| keep(m));
        let below = ListOptions { flat: true, ..Default::default() };
        folders.retain(|(_, p)| lib.list_dir(p, &below).maps.iter().any(|r| keep(r.map)));
    }
    sort_files(maps, order, |(m, _)| write_time(m.file.mtime_ns));
}

/// [`apply_to_maps`] for replays; a replay's track name comes from the library's tracks.
pub fn apply_to_replays<'a>(lib: &'a Library, q: &Query, order: Order, folders: &mut Vec<(String, PathBuf)>, files: &mut Vec<&'a ReplayEntry>) {
    if !q.is_empty() {
        let keep = |r: &ReplayEntry| {
            let map = lib.maps_by_uid(&r.map_uid).first().map(|m| m.name_raw.clone());
            q.matches(&Entry::of_replay(r, map.as_deref()))
        };
        files.retain(|r| keep(r));
        let below = ListOptions { flat: true, ..Default::default() };
        folders.retain(|(_, p)| lib.list_dir(p, &below).replays.iter().any(|r| keep(r)));
    }
    sort_files(files, order, |r| write_time(r.file.mtime_ns));
}

/// Letters a label shows: format codes out, spaces at both ends out.
pub fn visible_letters(s: &str) -> usize {
    strip_codes(s).trim_matches(' ').chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    // Cases of Horizon's tests/unit_tests.cpp (bsearch_test).
    #[test]
    fn text() {
        assert_eq!(strip_codes("$f00Red$oBold $$5 $l[http://x.y]Link$l $123$h[abc]Help"), "RedBold $5 Link Help");
        assert_eq!(strip_codes("$fffA$0g$$$"), "Ag$");
        assert_eq!(strip_codes("$09BC"), "C");
        assert_eq!(fold_text("$i$sÉcole Über Straße"), "ecole uber strasse");
        assert_eq!(fold_text("ÆØÅ æøå Œ Þ ĳ Łódź Šťúř"), "aeoa aeoa oe th ij lodz stur");
        assert_eq!(fold_text("ΑΒΓ Ж"), "αβγ ж");
        assert_eq!(fold_text("×÷"), "×÷");
        assert_eq!(time_text(45120), "0:45.12");
        assert_eq!(time_text(723400), "12:03.40");
        assert!(time_text(0).is_empty() && time_text(-1).is_empty());
    }

    #[test]
    fn query() {
        let q = Query::parse("  A01  $f00Race ");
        assert_eq!(q.text, "A01  $f00Race");
        assert_eq!(q.words, ["a01", "race"]);
        assert!(Query::parse("   ").is_empty());
        assert!(Query::parse("").is_empty());
        let e = Entry {
            name: "$o$0f0Ägypten Run".into(),
            nickname: "$i$f00Spe€dy".into(),
            login: "speedy_tm".into(),
            map: "A01-Race".into(),
            time_ms: Some(23450),
            ..Entry::default()
        };
        let hay = e.haystack();
        assert!(Query::parse("agypten").matches_folded(&hay));
        assert!(Query::parse("ÄGYPTEN run").matches_folded(&hay));
        assert!(Query::parse("a01 speedy").matches_folded(&hay));
        assert!(Query::parse("0:23.45").matches_folded(&hay));
        assert!(Query::parse("spe€dy").matches_folded(&hay));
        assert!(!Query::parse("a01 slow").matches_folded(&hay));
        // "Run" ends one field, "Spe€dy" starts the next
        assert!(!Query::parse("runspe").matches_folded(&hay));
        assert!(Query::parse("$f00$o").is_empty());
        assert!(Query::parse("").matches_folded(&hay));
    }

    #[test]
    fn keep() {
        let e = |name: &str, author: &str, map: &str, nick: &str| Entry {
            name: name.into(),
            author: author.into(),
            map: map.into(),
            nickname: nick.into(),
            ..Entry::default()
        };
        // (game keeps, entry); folders are not filtered (the caller keeps a folder when something in it is kept)
        let items = [
            (true, e("$fffA01-Race", "nadeo", "", "")),
            (true, e("Fun track", "someone", "", "")),
            (false, e("A01 hidden", "", "", "")),
            (true, e("replay_1", "", "A01-Race", "Fast")),
        ];
        let kept = |q: &str| -> Vec<usize> {
            let q = Query::parse(q);
            items.iter().enumerate().filter(|(_, (g, e))| keep_entry(*g, &q, e)).map(|(i, _)| i).collect()
        };
        assert_eq!(kept(""), [0, 1, 3]);
        assert_eq!(kept("a01"), [0, 3]);
        assert_eq!(kept("a01 fast"), [3]);
        assert_eq!(kept("NADEO"), [0]);
        assert!(kept("hidden").is_empty());
    }

    #[test]
    fn order() {
        assert_eq!(compare_entries(Order::Name, false, false, Greater, 500, 100), Greater);
        assert_eq!(compare_entries(Order::Newest, true, false, Less, 0, 900), Less);
        assert_eq!(compare_entries(Order::Newest, false, true, Greater, 900, 0), Greater);
        assert_eq!(compare_entries(Order::Newest, true, true, Less, 100, 900), Less);
        assert_eq!(compare_entries(Order::Newest, false, false, Greater, 900, 100), Less);
        assert_eq!(compare_entries(Order::Newest, false, false, Less, 100, 900), Greater);
        assert_eq!(compare_entries(Order::Newest, false, false, Less, 500, 500), Less);
        assert_eq!(compare_entries(Order::Newest, false, false, Less, 0, 500), Greater);
        assert!(Order::from_setting(1) == Order::Newest && Order::from_setting(0) == Order::Name && Order::from_setting(7) == Order::Name);
        // files already in name order, then by time: newest first, the same time by name, unknown last
        let mut v = [("a.Replay", 100u64), ("b.Replay", 300), ("c.Replay", 300), ("d.Replay", 0)];
        sort_files(&mut v, Order::Newest, |f| f.1);
        assert_eq!(v.map(|f| f.0), ["b.Replay", "c.Replay", "a.Replay", "d.Replay"]);
        let mut w = v;
        sort_files(&mut w, Order::Name, |f| f.1);
        assert_eq!(w.map(|f| f.0), v.map(|f| f.0));
    }

    // The lists of a folder as the menus take them from `Library::list_dir`.
    fn listing<'a>(lib: &'a Library, dir: &std::path::Path) -> (Vec<(String, PathBuf)>, Vec<(&'a MapEntry, Option<u32>)>, Vec<&'a ReplayEntry>) {
        let l = lib.list_dir(dir, &ListOptions::default());
        let folders = l.folders.iter().map(|f| (f.name.clone(), f.path.clone())).collect();
        (folders, l.maps.iter().map(|m| (m.map, m.best_ms)).collect(), l.replays)
    }

    #[test]
    fn lists_with_search_and_order() {
        use crate::gbx::testutil::{map_file, replay_file};
        use std::fs;
        let dir = std::env::temp_dir().join(format!("tmf-library-test-{}-search", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("Tracks");
        fs::create_dir_all(root.join("Sub").join("Deeper")).unwrap();
        fs::create_dir_all(root.join("Other")).unwrap();
        let put = |rel: &str, bytes: &[u8], age_s: u64| {
            let p = root.join(rel);
            fs::write(&p, bytes).unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age_s);
            fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        };
        put("Zebra.Challenge.Gbx", &map_file("UID_Z", "Zebra", "Rally", 41000, None), 50);
        put("Alpha.Challenge.Gbx", &map_file("UID_A", "$f00Älpha Tech", "Stadium", 15000, None), 100);
        put("Mid.Challenge.Gbx", &map_file("UID_M", "mid", "Speed", 20000, None), 200);
        put("Sub/Deeper/Hidden Gem.Challenge.Gbx", &map_file("UID_G", "Gem", "Alpine", 30000, None), 400);
        put("Other/Plain.Challenge.Gbx", &map_file("UID_P", "Plain", "Stadium", 30000, None), 400);
        put("b.Replay.Gbx", &replay_file("UID_A", 15500), 50);
        put("a.Replay.Gbx", &replay_file("UID_Z", 42000), 500);
        put("Sub/c.Replay.Gbx", &replay_file("UID_G", 31000), 10);
        let lib = Library::open(&[root.clone()], &dir.join("cache").join("library.bin"));

        // an empty search in the name order: the lists exactly as the menus had them before
        let (f0, m0, r0) = listing(&lib, &root);
        let (mut f, mut m, mut r) = listing(&lib, &root);
        let (mut f2, empty) = (f.clone(), Query::parse("  "));
        apply_to_maps(&lib, &empty, Order::Name, &mut f, &mut m);
        apply_to_replays(&lib, &empty, Order::Name, &mut f2, &mut r);
        assert_eq!((&f, &f2), (&f0, &f0));
        assert_eq!(m.iter().map(|x| x.0.uid.as_str()).collect::<Vec<_>>(), m0.iter().map(|x| x.0.uid.as_str()).collect::<Vec<_>>());
        assert_eq!(r.iter().map(|x| x.file.file_name()).collect::<Vec<_>>(), r0.iter().map(|x| x.file.file_name()).collect::<Vec<_>>());
        assert_eq!(m.iter().map(|x| x.0.uid.as_str()).collect::<Vec<_>>(), ["UID_A", "UID_M", "UID_Z"]);

        // search: accents, codes and case do not count; folders only with a match below
        let (mut f, mut m, _) = listing(&lib, &root);
        apply_to_maps(&lib, &Query::parse("ALPHA"), Order::Name, &mut f, &mut m);
        assert!(f.is_empty());
        assert_eq!(m.iter().map(|x| x.0.uid.as_str()).collect::<Vec<_>>(), ["UID_A"]);
        let (mut f, mut m, _) = listing(&lib, &root);
        apply_to_maps(&lib, &Query::parse("alpine"), Order::Name, &mut f, &mut m);
        assert_eq!(f.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Sub"]);
        assert!(m.is_empty());
        // the environment by its collection id, the file name
        let (mut f, mut m, _) = listing(&lib, &root);
        apply_to_maps(&lib, &Query::parse("speed mid"), Order::Name, &mut f, &mut m);
        assert!(f.is_empty() && m.len() == 1);

        // replays: by the track's name and the time
        let (mut f, _, mut r) = listing(&lib, &root);
        apply_to_replays(&lib, &Query::parse("alpha 0:15.50"), Order::Name, &mut f, &mut r);
        assert_eq!(r.iter().map(|x| x.file.file_name()).collect::<Vec<_>>(), ["b.Replay.Gbx"]);
        let (mut f, _, mut r) = listing(&lib, &root);
        apply_to_replays(&lib, &Query::parse("gem"), Order::Name, &mut f, &mut r);
        assert_eq!(f.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Sub"]);
        assert!(r.is_empty());

        // newest first: folders keep their place and order
        let (mut f, mut m, mut r) = listing(&lib, &root);
        let mut f2 = f.clone();
        apply_to_maps(&lib, &empty, Order::Newest, &mut f, &mut m);
        apply_to_replays(&lib, &empty, Order::Newest, &mut f2, &mut r);
        assert_eq!(f, f0);
        assert_eq!(m.iter().map(|x| x.0.uid.as_str()).collect::<Vec<_>>(), ["UID_Z", "UID_A", "UID_M"]);
        assert_eq!(r.iter().map(|x| x.file.file_name()).collect::<Vec<_>>(), ["b.Replay.Gbx", "a.Replay.Gbx"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stems_and_letters() {
        assert_eq!(file_stem("A01-Race.Challenge.Gbx"), "A01-Race");
        assert_eq!(file_stem("Speedy_A01-Race.Replay.Gbx"), "Speedy_A01-Race");
        assert_eq!(file_stem("x.gbx"), "x");
        assert_eq!(file_stem(".Gbx"), ".Gbx");
        assert_eq!(visible_letters("$o$fffReplays "), 7);
        assert_eq!(visible_letters("Verfügbare Challenges:"), 22);
        assert_eq!(collection_id(Environment::Desert), "Speed");
        assert_eq!(collection_id(Environment::Snow), "Alpine");
        assert_eq!(collection_id(Environment::Stadium), "Stadium");
    }
}
