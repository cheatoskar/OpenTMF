//! The table of a cup: a line for each player, a column for each race, the sum at the end. The same for a network cup and
//! for split screen. An addition; drawn over the race with the menu's font.

use tmf_menu::draw::Quad;
use tmf_menu::scene::{self, Align, Assets};
use tmf_mp::cup::{Placed, Table};

/// Where the table stands. Sizes are parts of the window's height, so the shape of the window does not matter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Area {
    /// Between two races.
    #[default]
    Middle,
    /// Under the podium.
    Below,
    /// In the result dialog, in place of its list (`LabelRanking`, measured on `nacht-2212/hs-21`).
    Board,
}

impl Area {
    fn rect(self, w: f32, h: f32) -> [f32; 4] {
        let (half, top, bottom) = match self {
            Area::Middle => (0.5, 0.17, 0.74),
            Area::Below => (0.5, 0.56, 0.92),
            Area::Board => (0.4, 0.42, 0.66),
        };
        let half = (half * h).min(w * 0.48);
        [w * 0.5 - half, top * h, w * 0.5 + half, bottom * h]
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    place: usize,
    name: String,
    own: bool,
    races: Vec<Option<Placed>>,
    total: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// Word over the sums.
    total: String,
    rows: Vec<Row>,
    races: usize,
    area: Area,
    /// Heads and lines of a table that is no cup, without the places.
    plain: Vec<Vec<String>>,
}

/// Text size, parts of the window's height: never larger, and small enough to give up columns or lines instead.
const LARGEST: f32 = 0.034;
const SMALLEST: f32 = 0.018;
/// In text sizes: a line, the gap between two columns, the edge around everything.
const LINE: f32 = 1.5;
const GAP: f32 = 0.7;
const EDGE: f32 = 0.6;

const BACK: [f32; 4] = [0.04, 0.05, 0.08, 0.82];
const HEAD: [f32; 4] = [1.0, 1.0, 1.0, 0.1];
const OWN: [f32; 4] = [1.0, 1.0, 1.0, 0.22];
const WHITE: [f32; 4] = [1.0; 4];
const GREY: [f32; 4] = [0.72, 0.76, 0.82, 1.0];

#[derive(Clone, Debug, PartialEq)]
struct Text {
    text: String,
    /// Left, middle or right end (`h` = 0, 1, 2) and the middle of the line.
    at: [f32; 2],
    h: u32,
    size: f32,
    color: [f32; 4],
}

/// Points of a race; a dash for who did not finish, nothing for who was not there.
fn points(r: Option<&Placed>) -> String {
    r.map_or_else(String::new, |r| if r.place.is_some() { r.points.to_string() } else { "-".into() })
}

impl Sheet {
    /// `order`: players, the best first. `None` before the first result.
    pub fn new(table: &Table, order: &[u8], own: impl Fn(u8) -> bool, name: impl Fn(u8) -> String, total: String, area: Area) -> Option<Sheet> {
        // Who only watched so far has no line.
        let there = order.iter().copied().filter(|p| table.row(*p).iter().any(Option::is_some));
        let rows: Vec<Row> = there.enumerate().map(|(i, p)| Row { place: i + 1, name: name(p), own: own(p), races: table.row(p).to_vec(), total: table.total(p) }).collect();
        (!rows.is_empty()).then(|| Sheet { total, rows, races: table.races(), area, plain: Vec::new() })
    }

    /// A table with columns of its own. `heads`: over the names and over each column; `lines`: name, whether it is the own one,
    /// and the columns, the best first.
    pub fn plain(heads: Vec<String>, lines: Vec<(String, bool, Vec<String>)>, area: Area) -> Option<Sheet> {
        let rows: Vec<Row> = lines.iter().enumerate().map(|(i, (name, own, _))| Row { place: i + 1, name: name.clone(), own: *own, races: Vec::new(), total: 0 }).collect();
        let mut plain = vec![heads];
        plain.extend(lines.into_iter().map(|(name, _, cells)| std::iter::once(name).chain(cells).collect()));
        (!rows.is_empty()).then(|| Sheet { total: String::new(), rows, races: 0, area, plain })
    }

    /// Column heads and the lines, with the first `folded` races as one sum.
    fn cells(&self, folded: usize) -> Vec<Vec<String>> {
        if !self.plain.is_empty() {
            let place = |i: usize| if i == 0 { String::new() } else { format!("{i}.") };
            return self.plain.iter().enumerate().map(|(i, l)| std::iter::once(place(i)).chain(l.iter().cloned()).collect()).collect();
        }
        let mut head = vec![String::new(), String::new()];
        head.extend((folded > 0).then(|| format!("1-{folded}")));
        head.extend((folded..self.races).map(|n| (n + 1).to_string()));
        head.push(self.total.clone());
        let lines = self.rows.iter().map(|r| {
            let mut c = vec![format!("{}.", r.place), r.name.clone()];
            c.extend((folded > 0).then(|| r.races.iter().take(folded).flatten().map(|p| u32::from(p.points)).sum::<u32>().to_string()));
            c.extend((folded..self.races).map(|n| points(r.races.get(n).and_then(Option::as_ref))));
            c.push(r.total.to_string());
            c
        });
        std::iter::once(head).chain(lines).collect()
    }

    /// Which lines there is room for: the first ones, and always the own.
    fn shown(&self, room: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.rows.len().min(room.max(1))).collect();
        if let Some(own) = self.rows.iter().position(|r| r.own).filter(|i| !v.contains(i))
            && let Some(last) = v.last_mut()
        {
            *last = own;
        }
        v
    }

    /// `width`: of a text at a size, in pixels.
    fn layout(&self, w: f32, h: f32, width: impl Fn(&str, f32) -> f32) -> (Vec<([f32; 4], [f32; 4])>, Vec<Text>) {
        let area = self.area.rect(w, h);
        let (room_w, room_h) = (area[2] - area[0], area[3] - area[1]);
        // Text grows evenly, so one measurement at the largest size is enough.
        let base = LARGEST * h;
        let columns = |cells: &[Vec<String>]| -> Vec<f32> { (0..cells[0].len()).map(|c| cells.iter().map(|l| width(&l[c], base)).fold(0.0, f32::max)).collect() };
        let across = |cols: &[f32]| cols.iter().sum::<f32>() + base * (GAP * (cols.len() - 1) as f32 + 2.0 * EDGE);
        let smallest = SMALLEST / LARGEST;

        let mut folded = 0;
        let (mut cells, mut cols) = (self.cells(0), Vec::new());
        loop {
            cols.clear();
            cols.extend(columns(&cells));
            if across(&cols) * smallest <= room_w || folded + 1 >= self.races {
                break;
            }
            // One race alone gains nothing as a sum.
            folded = (folded + 1).max(2);
            cells = self.cells(folded);
        }
        let most = ((room_h / (base * smallest) - 2.0 * EDGE) / LINE) as usize;
        let shown = self.shown(most.saturating_sub(1));
        let high = base * (LINE * (shown.len() + 1) as f32 + 2.0 * EDGE);
        let scale = (room_w / across(&cols)).min(room_h / high).min(1.0);

        let size = base * scale;
        let (wide, high) = (across(&cols) * scale, high * scale);
        let left = (area[0] + area[2] - wide) * 0.5;
        let top = if self.area == Area::Board { area[1] } else { (area[1] + area[3] - high) * 0.5 };
        let line = |n: usize| top + size * (EDGE + LINE * n as f32);
        let mut bars = Vec::new();
        if self.area != Area::Board {
            bars.push(([left, top, left + wide, top + high], BACK));
        }
        bars.push(([left, line(0), left + wide, line(1)], HEAD));
        let mut texts = Vec::new();
        for (n, k) in std::iter::once(None).chain(shown.into_iter().map(Some)).enumerate() {
            if k.is_some_and(|k| self.rows[k].own) {
                bars.push(([left, line(n), left + wide, line(n + 1)], OWN));
            }
            let mut x = left + size * EDGE;
            let row = &cells[k.map_or(0, |k| k + 1)];
            for (c, (text, col)) in row.iter().zip(&cols).enumerate() {
                let end = x + col * scale;
                let (h, at) = if c == 1 { (0, x) } else { (2, end) };
                let strong = k.is_some() && (c < 2 || c + 1 == row.len());
                if !text.is_empty() {
                    texts.push(Text { text: text.clone(), at: [at, (line(n) + line(n + 1)) * 0.5], h, size, color: if strong { WHITE } else { GREY } });
                }
                x = end + size * GAP;
            }
        }
        (bars, texts)
    }

    pub fn quads(&self, assets: &Assets, w: u32, h: u32) -> Vec<Quad> {
        // Only a table with columns of its own has colours in its texts.
        let coded = !self.plain.is_empty();
        let width = if coded { scene::coded_width_px } else { scene::text_width_px };
        let (bars, texts) = self.layout(w as f32, h as f32, |t, size| width(assets, w, h, t, size));
        let mut q: Vec<Quad> = bars.into_iter().map(|(rect, color)| Quad::new(rect, [0.0; 4], color, None)).collect();
        for t in texts {
            let align = Align { h: t.h, v: 4 };
            q.extend(match coded {
                true => scene::coded_quads(assets, w, h, &t.text, t.at, t.size, align, t.color, w as f32),
                false => scene::text_quads(assets, w, h, &t.text, t.at, t.size, align, t.color),
            });
        }
        q
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mp::cup::default_points;

    fn sheet(players: u8, races: usize, area: Area) -> Sheet {
        let mut t = Table::default();
        for race in 0..races {
            let times: Vec<(u8, Option<u32>)> = (0..players).map(|p| (p, (p != 1 || race != 0).then_some(60_000 + u32::from(p) * 10))).collect();
            t.race(&times, &default_points());
        }
        // Somebody who came later and has not driven yet.
        t.join(99);
        let mut order = t.standings();
        order.retain(|p| *p != 99);
        order.push(99);
        Sheet::new(&t, &order, |p| p == players - 1, |p| format!("Somebody with 24 chars {p}"), "Total".into(), area).unwrap()
    }

    fn width(t: &str, size: f32) -> f32 {
        t.chars().count() as f32 * size * 0.55
    }

    fn left_right(t: &Text) -> [f32; 2] {
        let w = width(&t.text, t.size);
        [t.at[0] - if t.h == 2 { w } else { 0.0 }, t.at[0] + if t.h == 0 { w } else { 0.0 }]
    }

    #[test]
    fn everything_stays_inside_and_nothing_overlaps() {
        for (w, h) in [(1280.0, 720.0), (2560.0, 1440.0), (1024.0, 768.0), (3440.0, 1440.0)] {
            for area in [Area::Middle, Area::Below, Area::Board] {
                for (players, races) in [(1, 1), (2, 4), (4, 8), (8, 8), (16, 32)] {
                    let s = sheet(players, races, area);
                    let (bars, texts) = s.layout(w, h, width);
                    let r = area.rect(w, h);
                    assert!(bars.iter().all(|(b, _)| b[0] >= r[0] - 0.1 && b[2] <= r[2] + 0.1 && b[1] >= r[1] - 0.1 && b[3] <= r[3] + 0.1), "{area:?} {players} {races}");
                    for t in &texts {
                        let [a, b] = left_right(t);
                        assert!(a >= r[0] - 0.1 && b <= r[2] + 0.1, "{}", t.text);
                        assert!(texts.iter().filter(|o| *o != t && o.at[1] == t.at[1]).all(|o| left_right(o)[1] <= a + 0.1 || left_right(o)[0] >= b - 0.1), "{}", t.text);
                    }
                }
            }
        }
    }

    #[test]
    fn a_table_with_its_own_columns_stays_inside() {
        let heads = ["Blue 10 : 10 Orange", "Goals", "Assists", "Saves", "Shots", "Points"].map(String::from).to_vec();
        let line = |k: usize| (format!("Somebody with 24 chars {k}"), k == 6, vec!["12".to_string(); 5]);
        for (players, area) in [(1, Area::Middle), (4, Area::Board), (8, Area::Middle)] {
            let s = Sheet::plain(heads.clone(), (0..players).map(line).collect(), area).unwrap();
            for (w, h) in [(1280.0, 720.0), (1024.0, 768.0), (1920.0, 1080.0)] {
                let (_, texts) = s.layout(w, h, width);
                let r = area.rect(w, h);
                assert_eq!(texts.len(), 6 + players * 7);
                assert!(texts.iter().all(|t| left_right(t)[0] >= r[0] - 0.1 && left_right(t)[1] <= r[2] + 0.1 && t.size >= SMALLEST * h - 0.1), "{players} {w}");
            }
        }
        assert!(Sheet::plain(heads, Vec::new(), Area::Middle).is_none());
    }

    #[test]
    fn eight_players_and_eight_races_are_all_there_and_readable() {
        for (area, players) in [(Area::Middle, 8), (Area::Below, 8), (Area::Board, 4)] {
            let (_, texts) = sheet(players, 8, area).layout(1920.0, 1080.0, width);
            // Heads: eight races and the sum; a line: place, name, eight races, sum.
            assert_eq!(texts.len(), 9 + usize::from(players) * 11, "{area:?}");
            assert!(texts[0].size >= SMALLEST * 1080.0 - 0.1);
        }
    }

    #[test]
    fn what_does_not_fit_becomes_a_sum_and_the_own_line_stays() {
        let s = sheet(16, 32, Area::Board);
        let (_, texts) = s.layout(1024.0, 768.0, width);
        assert!(texts.iter().any(|t| t.text.starts_with("1-")), "the first races together");
        assert!(texts.iter().any(|t| t.text == "16."), "own line");
        assert!(texts.iter().all(|t| t.size >= SMALLEST * 768.0 - 0.1));
        let all = s.cells(0);
        let folded = s.cells(20);
        assert_eq!(all[0].len() - folded[0].len(), 19);
        for (r, line) in s.rows.iter().zip(&folded[1..]) {
            let sum: u32 = line[2..line.len() - 1].iter().filter_map(|t| t.parse::<u32>().ok()).sum();
            assert_eq!(sum, r.total);
        }
    }

    #[test]
    fn a_race_not_finished_and_one_not_driven_look_different() {
        let s = sheet(3, 2, Area::Middle);
        assert_eq!(s.rows.len(), 3, "who only watched has no line");
        let line = s.cells(0).into_iter().find(|l| l[1].ends_with(" 1")).unwrap();
        assert_eq!(line[2], "-");
        assert!(points(None).is_empty());
    }
}
