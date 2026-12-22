//! Semantic versions with SemVer 2.0 precedence, for release tags like `v1.2.3` or `1.2.3-rc.1`.

use std::cmp::Ordering;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<Ident>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ident {
    Num(u64),
    Alpha(String),
}

fn numeric(p: &str) -> Option<u64> {
    if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
        return None;
    }
    p.parse().ok()
}

impl Version {
    /// Accepts an optional leading `v`; build metadata (`+…`) is ignored as SemVer requires.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() > 64 {
            return None;
        }
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split_once('+').map_or(s, |(v, _)| v);
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let mut it = core.split('.');
        let major = numeric(it.next()?)?;
        let minor = numeric(it.next()?)?;
        let patch = numeric(it.next()?)?;
        if it.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(p) => p
                .split('.')
                .map(|id| {
                    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                        None
                    } else if id.bytes().all(|b| b.is_ascii_digit()) {
                        numeric(id).map(Ident::Num)
                    } else {
                        Some(Ident::Alpha(id.to_string()))
                    }
                })
                .collect::<Option<Vec<_>>>()?,
        };
        Some(Self { major, minor, patch, pre })
    }

    /// `min_host` rule for plugins: the host's pre-release tag is ignored, so a development build `0.4.0-dev`
    /// already loads packages that need `0.4.0`. The minimum itself is compared with its tag.
    pub fn satisfies_min(&self, min: &Version) -> bool {
        Version { pre: Vec::new(), ..self.clone() } >= *min
    }
}

impl Ord for Ident {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Ident::Num(a), Ident::Num(b)) => a.cmp(b),
            (Ident::Num(_), Ident::Alpha(_)) => Ordering::Less,
            (Ident::Alpha(_), Ident::Num(_)) => Ordering::Greater,
            (Ident::Alpha(a), Ident::Alpha(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for Ident {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| {
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (i, id) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match id {
                Ident::Num(n) => write!(f, "{n}")?,
                Ident::Alpha(s) => f.write_str(s)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    #[test]
    fn parses_tags() {
        assert_eq!(v("v1.2.3"), Version { major: 1, minor: 2, patch: 3, pre: vec![] });
        assert_eq!(v("0.10.0").to_string(), "0.10.0");
        assert_eq!(v("V2.0.0-rc.1+build.7").to_string(), "2.0.0-rc.1");
        assert_eq!(v("1.0.0-x-y.2").pre, vec![Ident::Alpha("x-y".into()), Ident::Num(2)]);
        for bad in ["", "v", "1", "1.2", "1.2.3.4", "01.2.3", "1.2.x", "1.2.3-", "1.2.3-a..b", "1.2.3-01", "v 1.2.3", "1.2.3-ä"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn precedence_follows_semver() {
        let order = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "1.10.0",
            "2.0.0",
        ];
        for w in order.windows(2) {
            assert!(v(w[0]) < v(w[1]), "{} < {}", w[0], w[1]);
        }
        assert_eq!(v("v0.2.0").cmp(&v("0.2.0+meta")), Ordering::Equal);
        assert!(v("0.9.0") < v("0.10.0"));
    }

    #[test]
    fn min_host_ignores_the_hosts_pre_release_tag() {
        assert!(v("0.4.0-dev").satisfies_min(&v("0.4.0")));
        assert!(v("0.4.0").satisfies_min(&v("0.4.0")));
        assert!(v("0.4.1-dev").satisfies_min(&v("0.4.0")));
        assert!(!v("0.4.0-dev").satisfies_min(&v("0.4.1")));
        assert!(!v("0.3.1").satisfies_min(&v("0.4.0")));
        assert!(v("0.4.0-dev").satisfies_min(&v("0.4.0-rc.1")));
    }

    #[test]
    fn a_development_build_is_not_offered_older_or_equal_releases() {
        let dev = v("0.4.0-dev");
        assert!(v("0.3.1") < dev);
        assert!(v("0.4.0-dev") == dev);
        assert!(v("0.4.0") > dev, "the release itself replaces the development build");
    }
}
