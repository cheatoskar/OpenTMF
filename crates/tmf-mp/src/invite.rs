//! An invitation: address and the server's key in one line of text, so that the first contact already knows whom to
//! expect. It goes from player to player; only a server whose owner wants it is in the public list ([`crate::listing`]).

use crate::DEFAULT_PORT;
use crate::secure::Id;
use crate::udp::split_address;

const SCHEME: &str = "opentmf://";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub host: String,
    pub port: u16,
    /// `None`: a bare address; the key met first is remembered.
    pub server: Option<Id>,
}

impl Invite {
    /// An invitation or a plain address.
    pub fn parse(text: &str) -> Result<Invite, String> {
        let text = text.trim();
        let plain = text.strip_prefix(SCHEME).unwrap_or(text).trim_end_matches('/');
        let (address, key) = match plain.split_once('#') {
            Some((a, k)) => (a, Some(Id::parse(k).ok_or("the key in the invitation is damaged")?)),
            None => (plain, None),
        };
        let (host, port) = split_address(address)?;
        Ok(Invite { host, port, server: key })
    }

    pub fn address(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == DEFAULT_PORT { host } else { format!("{host}:{}", self.port) }
    }
}

impl std::fmt::Display for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{SCHEME}{}", self.address())?;
        self.server.map_or(Ok(()), |k| write!(f, "#{}", k.text()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitations_and_addresses() {
        let id = Id([7; 32]);
        for (host, port) in [("example.org", DEFAULT_PORT), ("192.0.2.7", 4000), ("2001:db8::1", 4000), ("2001:db8::1", DEFAULT_PORT)] {
            let i = Invite { host: host.into(), port, server: Some(id) };
            assert_eq!(Invite::parse(&format!(" {i} ")), Ok(i));
        }
        assert_eq!(Invite::parse("192.0.2.7"), Ok(Invite { host: "192.0.2.7".into(), port: DEFAULT_PORT, server: None }));
        for bad in ["", "opentmf://", "a#b", "http://x#", "opentmf://a b"] {
            assert!(Invite::parse(bad).is_err(), "{bad}");
        }
    }
}
