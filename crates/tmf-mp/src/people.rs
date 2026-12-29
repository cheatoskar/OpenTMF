//! Whom a server knows: roles, bans, friends, and which key a name belongs to.

use crate::admin::{MAX_PEOPLE, Person, Role};
use crate::name::{self, MAX_NAME_CHARS};
use crate::secure::Id;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    id: Id,
    name: String,
    role: Role,
    friend: bool,
}

impl Entry {
    /// More than a name.
    fn matters(&self) -> bool {
        self.role != Role::Player || self.friend
    }
}

/// Oldest first; those with nothing but a name make room when it is full.
#[derive(Clone, Debug, Default)]
pub struct People {
    list: Vec<Entry>,
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl People {
    /// Entries that cannot be read are left out.
    pub fn load(saved: &[Person]) -> People {
        let mut p = People::default();
        for s in saved.iter().take(MAX_PEOPLE) {
            let Some(id) = Id::parse(&s.id).filter(|id| p.get(id).is_none()) else { continue };
            let name = name::clean(&s.name).filter(|n| p.owner_of(n).is_none()).unwrap_or_default();
            p.list.push(Entry { id, name, role: s.role, friend: s.friend });
        }
        p
    }

    pub fn save(&self) -> Vec<Person> {
        let row = |e: &Entry| Person { id: e.id.text(), short_id: e.id.short(), name: e.name.clone(), role: e.role, friend: e.friend };
        self.list.iter().map(row).collect()
    }

    fn get(&self, id: &Id) -> Option<&Entry> {
        self.list.iter().find(|e| e.id == *id)
    }

    fn owner_of(&self, name: &str) -> Option<Id> {
        self.list.iter().find(|e| !e.name.is_empty() && same_name(&e.name, name)).map(|e| e.id)
    }

    pub fn knows(&self, id: &Id) -> bool {
        self.get(id).is_some()
    }

    pub fn role(&self, id: &Id) -> Role {
        self.get(id).map_or(Role::Player, |e| e.role)
    }

    /// On the list of friends, or trusted anyway.
    pub fn is_invited(&self, id: &Id) -> bool {
        self.get(id).is_some_and(|e| e.friend || e.role >= Role::Admin)
    }

    pub fn has_owner(&self) -> bool {
        self.list.iter().any(|e| e.role == Role::Owner)
    }

    fn entry(&mut self, id: Id) -> Option<&mut Entry> {
        if let Some(i) = self.list.iter().position(|e| e.id == id) {
            return self.list.get_mut(i);
        }
        if self.list.len() >= MAX_PEOPLE {
            let old = self.list.iter().position(|e| !e.matters())?;
            self.list.remove(old);
        }
        self.list.push(Entry { id, name: String::new(), role: Role::Player, friend: false });
        self.list.last_mut()
    }

    /// `Err`: the last owner stays.
    pub fn set_role(&mut self, id: Id, role: Role) -> Result<(), &'static str> {
        let owners = self.list.iter().filter(|e| e.role == Role::Owner).count();
        if self.role(&id) == Role::Owner && role != Role::Owner && owners < 2 {
            return Err("the last owner cannot be removed");
        }
        self.entry(id).ok_or("the list is full")?.role = role;
        Ok(())
    }

    pub fn set_friend(&mut self, id: Id, friend: bool) -> Result<(), &'static str> {
        self.entry(id).ok_or("the list is full")?.friend = friend;
        Ok(())
    }

    /// Everything known of `from` becomes that of `to`, for somebody who lost the key; `from` is a stranger again.
    /// Returns the name.
    pub fn transfer(&mut self, from: Id, to: Id) -> Result<String, &'static str> {
        if from == to {
            return Err("these are the same key");
        }
        let old = self.get(&from).ok_or("the old key is not known here")?.clone();
        if old.role == Role::Banned || self.role(&to) == Role::Banned {
            return Err("one of the keys is banned");
        }
        self.list.retain(|e| e.id != from);
        let e = self.entry(to).ok_or("the list is full")?;
        if !old.name.is_empty() {
            e.name = old.name;
        }
        e.role = e.role.max(old.role);
        e.friend |= old.friend;
        Ok(e.name.clone())
    }

    /// The name this key plays under. The first key to use a name owns it; anybody else gets a mark behind it that shows
    /// they are not the one. A key owns one name, its latest.
    pub fn name_for(&mut self, id: Id, wanted: &str) -> String {
        // The mark cannot be typed.
        let name = name::clean(&wanted.replace('#', " ")).unwrap_or_else(|| "Player".into());
        if self.owner_of(&name).is_none_or(|o| o == id) {
            if let Some(e) = self.entry(id) {
                e.name = name.clone();
            }
            return name;
        }
        let mark = format!("#{}", &id.text()[..4]);
        let head: String = name.chars().take(MAX_NAME_CHARS - mark.len()).collect();
        format!("{}{mark}", head.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> Id {
        Id([n; 32])
    }

    #[test]
    fn a_name_belongs_to_the_first_key() {
        let mut p = People::default();
        assert_eq!(p.name_for(id(1), "Ada"), "Ada");
        let other = p.name_for(id(2), "ADA");
        assert!(other.starts_with("ADA#") && other != p.name_for(id(3), "ADA"));
        assert_eq!(p.name_for(id(2), &other), format!("ADA {}", &id(2).text()[..4]), "the mark cannot be claimed");
        assert_eq!(p.name_for(id(1), "Ada Two"), "Ada Two");
        assert_eq!(p.name_for(id(3), "Ada"), "Ada", "given up");
        assert!(p.name_for(id(4), &"x".repeat(99)).chars().count() <= MAX_NAME_CHARS);
        let p = People::load(&p.save());
        assert_eq!(p.clone().name_for(id(3), "Ada"), "Ada");
        assert_ne!(p.clone().name_for(id(5), "Ada"), "Ada");
    }

    #[test]
    fn roles() {
        let mut p = People::default();
        assert_eq!((p.role(&id(1)), p.has_owner()), (Role::Player, false));
        p.set_role(id(1), Role::Owner).unwrap();
        assert!(p.set_role(id(1), Role::Player).is_err());
        p.set_role(id(2), Role::Owner).unwrap();
        p.set_role(id(1), Role::Banned).unwrap();
        assert!(!p.is_invited(&id(1)) && p.is_invited(&id(2)) && !p.is_invited(&id(3)));
        p.set_friend(id(3), true).unwrap();
        assert!(p.is_invited(&id(3)));
        assert!(Role::Banned < Role::Player && Role::Admin < Role::Owner);
    }

    #[test]
    fn a_lost_key_hands_over_what_it_had() {
        let mut p = People::default();
        p.name_for(id(1), "Ada");
        p.set_role(id(1), Role::Owner).unwrap();
        p.set_friend(id(1), true).unwrap();
        assert!(p.transfer(id(3), id(1)).is_err() && p.transfer(id(1), id(1)).is_err());
        assert!(p.name_for(id(2), "Ada").starts_with("Ada#"));
        assert_eq!(p.transfer(id(1), id(2)).unwrap(), "Ada");
        assert_eq!((p.role(&id(2)), p.role(&id(1)), p.is_invited(&id(2))), (Role::Owner, Role::Player, true));
        assert_eq!(p.name_for(id(2), "Ada"), "Ada");
        assert!(p.name_for(id(1), "Ada").starts_with("Ada#"), "the old key has lost the name");
        p.set_role(id(3), Role::Banned).unwrap();
        assert!(p.transfer(id(3), id(1)).is_err() && p.transfer(id(1), id(3)).is_err(), "no way around a ban");
    }

    #[test]
    fn a_full_list_forgets_mere_names_only() {
        let mut p = People::default();
        let nth = |n: usize| {
            let mut k = [0; 32];
            k[..8].copy_from_slice(&(n as u64).to_le_bytes());
            Id(k)
        };
        p.set_role(nth(0), Role::Banned).unwrap();
        (1..MAX_PEOPLE + 50).for_each(|n| drop(p.name_for(nth(n), &format!("P{n}"))));
        assert_eq!((p.list.len(), p.role(&nth(0))), (MAX_PEOPLE, Role::Banned));
    }
}
