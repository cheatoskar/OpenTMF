//! What a track has to stand before it is given to anybody: a drive to the finish, falls that lead back to it, ways around
//! its idea that fail, medals people can reach, and an editor that changes nothing.

use tmf_editor::catalog::BlockCatalog;
use tmf_editor::challenge::{Challenge, challenge_bytes};
use tmf_editor::map::{BASE_GROUND_Y, Map};

/// Bronze, silver, gold, author (ms).
pub type Medals = [i32; 4];

/// The rules of the portal campaigns: the author time is the driven one, the others leave room for people.
pub fn medals(driven: i32) -> Medals {
    let up = |v: f64, step: f64| ((v / step).ceil() * step) as i32;
    let ms = f64::from(driven);
    let author = up(ms, 100.0);
    let gold = up(ms * 1.35, 500.0);
    let silver = up(f64::from(gold) * 1.25, 500.0);
    [up(f64::from(silver) * 1.35, 500.0), silver, gold, author]
}

/// What is wrong with the medals of a track that was driven in `ms`.
pub fn wrong_medals([bronze, silver, gold, author]: Medals, ms: i32) -> Vec<String> {
    let (bronze, silver, gold, author, ms) = (i64::from(bronze), i64::from(silver), i64::from(gold), i64::from(author), i64::from(ms));
    let mut out = Vec::new();
    if !(ms..ms + 500).contains(&author) {
        out.push(format!("the author time {author} is not the driven one, {ms} to {}", ms + 499));
    }
    if gold * 10 < ms * 13 {
        out.push(format!("gold {gold} leaves people less than 30 % over the driven time"));
    }
    if silver * 10 < gold * 12 {
        out.push(format!("silver {silver} is less than 20 % over gold"));
    }
    if bronze * 10 < silver * 13 {
        out.push(format!("bronze {bronze} is less than 30 % over silver"));
    }
    out
}

fn read(file: &[u8]) -> Result<Challenge, String> {
    challenge_bytes(file).and_then(|b| Challenge::parse(&b)).map_err(|e| e.to_string())
}

pub fn medals_of(file: &[u8]) -> Result<Medals, String> {
    let p = read(file)?.parameters;
    Ok([p.bronze, p.silver, p.gold, p.author_time])
}

pub fn uid_of(file: &[u8]) -> Result<String, String> {
    Ok(read(file)?.uid().to_string())
}

/// Whether two files are the same track but for medals.
pub fn same_track(a: &[u8], b: &[u8]) -> Result<bool, String> {
    let text = |f: &[u8]| tmf_editor::mode_chunk::read(f).map_err(|e| e.to_string());
    let own = |f: &[u8]| tmf_editor::pieces_chunk::read(f).map_err(|e| e.to_string());
    Ok(read(a)?.blocks == read(b)?.blocks && text(a)? == text(b)? && own(a)? == own(b)?)
}

/// Opened and saved in the editor: the steps of `map_bytes` in tmf-editor-app `state.rs`. `Err`: what it would change.
pub fn editor_keeps(file: &[u8], cat: &BlockCatalog) -> Result<usize, String> {
    let mut map = Map::from_challenge(read(file)?);
    let count = map.blocks().len();
    let (came, went) = tmf_editor::clips::sync(&mut map, cat, BASE_GROUND_Y - 1);
    if (came, went) != (0, 0) {
        return Err(format!("the editor adds {came} end pieces of open sides and takes {went} away"));
    }
    map.prepare_save(cat);
    let saved = map.to_bytes().map_err(|e| format!("the editor cannot save it: {e}"))?;
    if same_track(file, &saved)? { Ok(count) } else { Err("the editor saves other blocks, objects or own blocks".into()) }
}

/// The recipe with these medals and this uid, all other lines as they were.
pub fn with_medals(recipe: &str, medals: Medals, uid: &str) -> String {
    let word = |l: &str| l.split('#').next().unwrap_or("").split_whitespace().next().unwrap_or("").to_string();
    let line = format!("medals {} {} {} {}", medals[0], medals[1], medals[2], medals[3]);
    let mut out: Vec<String> = Vec::new();
    let mut done = false;
    for l in recipe.lines() {
        if word(l) != "medals" {
            out.push(l.into());
        } else if !std::mem::replace(&mut done, true) {
            out.push(line.clone());
        }
    }
    let after = out.iter().position(|l| word(l) == "name").map_or(0, |i| i + 1);
    if !done {
        out.insert(after, line);
    }
    if !out.iter().any(|l| word(l) == "uid") {
        out.insert(after, format!("uid {uid}"));
    }
    out.join("\n") + "\n"
}

/// One way around the idea of a track after an empty line each.
pub fn cheats(text: &str) -> Vec<String> {
    let says = |p: &str| p.lines().any(|l| !l.split('#').next().unwrap_or("").trim().is_empty());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.split(|l| l.is_empty()).map(|p| p.join("\n")).filter(|p| says(p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computed_medals_keep_the_rules() {
        for ms in [1, 999, 12_340, 34_321, 181_430, 600_000] {
            assert!(wrong_medals(medals(ms), ms).is_empty(), "{ms}: {:?}", medals(ms));
        }
        assert_eq!(wrong_medals([1000, 1000, 1000, 1000], 2000).len(), 4);
        assert_eq!(wrong_medals([0; 4], 2000).len(), 2, "nothing over nothing is enough room");
    }

    #[test]
    fn medals_go_into_the_recipe() {
        let new = with_medals("# a track\nname A B\nblock X 1 1 1 N\n", [4, 3, 2, 1], "Abc");
        assert_eq!(new, "# a track\nname A B\nuid Abc\nmedals 4 3 2 1\nblock X 1 1 1 N\n");
        assert_eq!(with_medals("name A\nmedals 9 9 9 9 # old\nuid Q\nmedals 1 1 1 1", [4, 3, 2, 1], "Abc"), "name A\nmedals 4 3 2 1\nuid Q\n");
        assert_eq!(with_medals("", [4, 3, 2, 1], "Abc"), "uid Abc\nmedals 4 3 2 1\n");
    }

    #[test]
    fn cheats_are_parted_by_empty_lines() {
        assert_eq!(cheats("# one\r\ngas 1\r\n\r\n\r\n# only words\r\n\r\nto 1 2\r\ntry\r\ngas 1\r\n"), ["# one\ngas 1", "to 1 2\ntry\ngas 1"]);
        assert!(cheats("\n\n").is_empty());
    }
}
