//! Campaign progress (medals per group and campaign) from the player's best medal per track.
//!
//! No unlock rule: the campaign files only list groups and track UIDs; which tracks the original unlocks is
//! program logic (unlocking of challenges and of campaign types) that no data
//! file or finding documents yet. Every track counts as open.

use crate::medal::Medal;

/// One group of a campaign (Nations: White … Black; United: A … E), tracks in campaign order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CampaignGroup {
    pub name: String,
    pub uids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Campaign {
    pub id: String,
    pub groups: Vec<CampaignGroup>,
}

/// Tracks whose best medal is exactly this one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MedalCounts {
    pub bronze: u32,
    pub silver: u32,
    pub gold: u32,
    pub author: u32,
}

impl MedalCounts {
    fn add(&mut self, m: Medal) {
        match m {
            Medal::None => {}
            Medal::Bronze => self.bronze += 1,
            Medal::Silver => self.silver += 1,
            Medal::Gold => self.gold += 1,
            Medal::Author => self.author += 1,
        }
    }

    pub fn total(&self) -> u32 {
        self.bronze + self.silver + self.gold + self.author
    }

    /// Tracks with this medal or a better one.
    pub fn at_least(&self, m: Medal) -> u32 {
        [(Medal::Bronze, self.bronze), (Medal::Silver, self.silver), (Medal::Gold, self.gold), (Medal::Author, self.author)]
            .iter()
            .filter(|(k, _)| *k >= m && m > Medal::None)
            .map(|(_, n)| n)
            .sum()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupProgress {
    pub name: String,
    pub tracks: u32,
    pub medals: MedalCounts,
    /// Worst medal over all tracks of the group (`None` until every track has one).
    pub medal: Medal,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CampaignProgress {
    pub groups: Vec<GroupProgress>,
    pub tracks: u32,
    pub medals: MedalCounts,
}

/// `medal_of(uid)`: best medal the player holds on that track.
pub fn campaign_progress(campaign: &Campaign, medal_of: impl Fn(&str) -> Medal) -> CampaignProgress {
    let mut out = CampaignProgress::default();
    for g in &campaign.groups {
        let mut p = GroupProgress { name: g.name.clone(), ..Default::default() };
        let mut worst = Medal::Author;
        for uid in &g.uids {
            let m = medal_of(uid);
            p.tracks += 1;
            p.medals.add(m);
            out.medals.add(m);
            worst = worst.min(m);
        }
        p.medal = if g.uids.is_empty() { Medal::None } else { worst };
        out.tracks += p.tracks;
        out.groups.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_medals_per_group_and_campaign() {
        let group = |name: &str, uids: &[&str]| CampaignGroup { name: name.into(), uids: uids.iter().map(|u| u.to_string()).collect() };
        let c = Campaign { id: "Nations".into(), groups: vec![group("White", &["a", "b"]), group("Green", &["c", "d", "e"]), group("Empty", &[])] };
        let medal_of = |uid: &str| match uid {
            "a" => Medal::Gold,
            "b" => Medal::Author,
            "c" => Medal::Bronze,
            "d" => Medal::Gold,
            _ => Medal::None,
        };
        let p = campaign_progress(&c, medal_of);
        assert_eq!(p.tracks, 5);
        assert_eq!(p.medals, MedalCounts { bronze: 1, silver: 0, gold: 2, author: 1 });
        assert_eq!((p.medals.total(), p.medals.at_least(Medal::Gold), p.medals.at_least(Medal::None)), (4, 3, 0));
        assert_eq!((p.groups[0].medal, p.groups[0].tracks), (Medal::Gold, 2));
        assert_eq!(p.groups[1].medal, Medal::None, "one track without a medal");
        assert_eq!(p.groups[1].medals.at_least(Medal::Bronze), 2);
        assert_eq!((p.groups[2].medal, p.groups[2].tracks), (Medal::None, 0));
    }
}
