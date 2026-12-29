//! What a `switch` of the track asks for before it turns its channel on ([`Rule`]). Every number is a whole one: times
//! are ticks, speeds km/h, so that a rule reads back from its text exactly as it was written.

use std::fmt;

/// Conditions in one switch; more are made with a second switch whose channel the first one asks for.
pub const MAX_CONDITIONS: usize = 6;
/// An hour.
pub const MAX_TICKS: u32 = 360_000;
/// Shortest half of a beat: a gate or lift needs a moment to move at all.
pub const MIN_BEAT: u32 = 20;
pub const MAX_KMH: u16 = 1000;
pub const MAX_CHECKPOINT: u16 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// The channel is on.
    On(u8),
    /// A car on the area of the switch is that fast (km/h).
    Speed { least: u16, most: u16 },
    /// So many cars are on the area.
    Cars { least: u8, most: u8 },
    /// Race time in ticks.
    After(u32),
    Before(u32),
    /// Over and over from the start of the race: `on` ticks yes, `off` ticks no.
    Beat { on: u32, off: u32 },
    /// Somebody has passed so many checkpoints, lines between laps included.
    Checkpoint(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Condition {
    pub not: bool,
    pub what: What,
}

impl Condition {
    pub const fn is(what: What) -> Condition {
        Condition { not: false, what }
    }
}

/// What a switch does once its conditions no longer hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stay {
    /// Stays on for so many ticks; 0: goes off at once.
    For(u32),
    /// Until everybody starts again.
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// One of the conditions is enough; otherwise all of them have to hold.
    pub any: bool,
    pub stay: Stay,
    list: [Condition; MAX_CONDITIONS],
    len: u8,
}

const NOTHING: Condition = Condition::is(What::On(0));

impl Rule {
    pub fn new(any: bool, stay: Stay, conditions: &[Condition]) -> Result<Rule, String> {
        if conditions.is_empty() || conditions.len() > MAX_CONDITIONS {
            return Err(format!("1 to {MAX_CONDITIONS} conditions"));
        }
        let mut list = [NOTHING; MAX_CONDITIONS];
        list[..conditions.len()].copy_from_slice(conditions);
        let rule = Rule { any, stay, list, len: conditions.len() as u8 };
        rule.check().map(|()| rule)
    }

    pub fn conditions(&self) -> &[Condition] {
        &self.list[..usize::from(self.len)]
    }

    /// Whether the area of the switch matters.
    pub fn uses_area(&self) -> bool {
        self.conditions().iter().any(|c| matches!(c.what, What::Speed { .. } | What::Cars { .. }))
    }

    pub fn check(&self) -> Result<(), String> {
        if matches!(self.stay, Stay::For(t) if t > MAX_TICKS) {
            return Err(TOO_LONG.into());
        }
        self.conditions().iter().try_for_each(|c| match c.what {
            What::On(c) if c > crate::objects::MAX_CHANNEL => Err(format!("channels are 0 to {}", crate::objects::MAX_CHANNEL)),
            What::Speed { least, most } if least > most || most > MAX_KMH => Err(format!("speeds are 0 to {MAX_KMH}, the lower one first")),
            What::Cars { least, most } if least > most || most > crate::objects::MAX_CARS => Err(format!("0 to {} cars, the lower number first", crate::objects::MAX_CARS)),
            What::After(t) | What::Before(t) if t > MAX_TICKS => Err(TOO_LONG.into()),
            What::Beat { on, off } => beat(on, off),
            What::Checkpoint(n) if !(1..=MAX_CHECKPOINT).contains(&n) => Err(format!("checkpoints are 1 to {MAX_CHECKPOINT}")),
            _ => Ok(()),
        })
    }

    /// The words behind the channel of a `switch` line.
    pub fn parse<'a>(words: &mut impl Iterator<Item = &'a str>) -> Result<Rule, String> {
        let any = match words.next() {
            Some("all") => false,
            Some("any") => true,
            _ => return Err("`all` or `any` expected".into()),
        };
        let stay = match words.next() {
            Some("hold") => Stay::For(0),
            Some("latch") => Stay::Always,
            Some(w) => Stay::For(ticks(w)?),
            None => return Err("`hold`, `latch` or seconds expected".into()),
        };
        let mut list = Vec::new();
        while let Some(w) = words.next() {
            if list.len() == MAX_CONDITIONS {
                return Err(format!("more than {MAX_CONDITIONS} conditions"));
            }
            let not = w == "not";
            let w = if not { words.next().unwrap_or("") } else { w };
            let mut next = || words.next().ok_or_else(|| format!("`{w}`: a number is missing"));
            let what = match w {
                "on" => What::On(whole(next()?)?),
                "speed" => What::Speed { least: whole(next()?)?, most: whole(next()?)? },
                "cars" => What::Cars { least: whole(next()?)?, most: whole(next()?)? },
                "after" => What::After(ticks(next()?)?),
                "before" => What::Before(ticks(next()?)?),
                "beat" => What::Beat { on: ticks(next()?)?, off: ticks(next()?)? },
                "checkpoint" => What::Checkpoint(whole(next()?)?),
                w => return Err(format!("`{}` is no condition", w.chars().take(20).collect::<String>())),
            };
            list.push(Condition { not, what });
        }
        Rule::new(any, stay, &list)
    }
}

const TOO_LONG: &str = "times are at most an hour";

/// Whether both halves of a beat are within the limits.
pub fn beat(on: u32, off: u32) -> Result<(), String> {
    let fits = |t: u32| (MIN_BEAT..=MAX_TICKS).contains(&t);
    if fits(on) && fits(off) { Ok(()) } else { Err(format!("both parts of a beat are {} s to an hour", Seconds(MIN_BEAT))) }
}

fn whole<T: std::str::FromStr>(w: &str) -> Result<T, String> {
    w.parse().map_err(|_| format!("`{}` is no such number", w.chars().take(20).collect::<String>()))
}

/// Seconds with up to two decimals, as ticks.
pub fn ticks(w: &str) -> Result<u32, String> {
    let s: f64 = whole(w)?;
    if (0.0..=f64::from(MAX_TICKS) / 100.0).contains(&s) { Ok((s * 100.0).round() as u32) } else { Err(TOO_LONG.into()) }
}

/// Ticks as seconds, the way [`ticks`] reads them.
pub struct Seconds(pub u32);

impl fmt::Display for Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0 / 100)?;
        match self.0 % 100 {
            0 => Ok(()),
            c if c % 10 == 0 => write!(f, ".{}", c / 10),
            c => write!(f, ".{c:02}"),
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.any { "any" } else { "all" })?;
        match self.stay {
            Stay::For(0) => f.write_str(" hold")?,
            Stay::For(t) => write!(f, " {}", Seconds(t))?,
            Stay::Always => f.write_str(" latch")?,
        }
        self.conditions().iter().try_for_each(|c| {
            f.write_str(if c.not { " not " } else { " " })?;
            match c.what {
                What::On(c) => write!(f, "on {c}"),
                What::Speed { least, most } => write!(f, "speed {least} {most}"),
                What::Cars { least, most } => write!(f, "cars {least} {most}"),
                What::After(t) => write!(f, "after {}", Seconds(t)),
                What::Before(t) => write!(f, "before {}", Seconds(t)),
                What::Beat { on, off } => write!(f, "beat {} {}", Seconds(on), Seconds(off)),
                What::Checkpoint(n) => write!(f, "checkpoint {n}"),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Result<Rule, String> {
        Rule::parse(&mut t.split_whitespace())
    }

    #[test]
    fn rules_read_back_as_written() {
        for t in ["all hold on 1", "any latch not on 63 speed 100 300", "all 2.5 cars 0 0 after 30 before 60.05 beat 5 3.1 checkpoint 2", "any 3600 not beat 0.2 3600"] {
            assert_eq!(read(t).unwrap().to_string(), t);
        }
        for t in 0..=2000 {
            assert_eq!(ticks(&Seconds(t).to_string()), Ok(t));
        }
        assert_eq!(ticks(&Seconds(MAX_TICKS).to_string()), Ok(MAX_TICKS));
        assert!(read("all hold speed 1 2").unwrap().uses_area() && !read("all hold on 2").unwrap().uses_area());
    }

    #[test]
    fn numbers_out_of_their_limits_are_refused() {
        for t in [
            "", "all", "all hold", "some hold on 1", "all -1 on 1", "all 3601 on 1", "all nan on 1", "all inf on 1", "all hold on 64", "all hold on -1", "all hold on",
            "all hold not", "all hold not not on 1", "all hold speed 200 100", "all hold speed 0 1001", "all hold speed 1.5 2", "all hold cars 1 17", "all hold cars 2 1",
            "all hold after 1e9", "all hold before -0.1", "all hold beat 0 1", "all hold beat 1 0.1", "all hold checkpoint 0", "all hold checkpoint 1001", "all hold on 1 maybe",
            "all hold on 1 on 2 on 3 on 4 on 5 on 6 on 7",
        ] {
            assert!(read(t).is_err(), "{t}");
        }
        assert!(Rule::new(true, Stay::For(0), &[]).is_err() && Rule::new(true, Stay::For(u32::MAX), &[NOTHING]).is_err());
    }
}
