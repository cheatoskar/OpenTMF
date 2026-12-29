//! `opentmf-list <folder>`: the public list of OpenTMF servers.

use opentmf_list::{Options, Ports, run};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use tmf_mp::{identity, listing};

const USAGE: &str = "\
opentmf-list <folder> [--port <n>] [--address <ip>] [--here <ip>] [--local]
    runs the list; UDP and TCP on the same port (23610)
    <folder>/list.key      the key of the list, made on the first start: keep a copy, all games know the list by it
    <folder>/blocked.txt   servers to keep out: one key or IP address per line, read again when it changes
    --here <ip>            the address players reach this machine at: a server on the same machine reports to 127.0.0.1
                           and is listed there. Needed behind a provider's address translation (Oracle Cloud, AWS)
    --local                also lists servers with private addresses (for a list in the own network)
opentmf-list --key <folder>
    prints the public key, for \"<name of this machine>#<key>\" in games and servers
opentmf-list --version";

const KEY_FILE: &str = "list.key";

struct Args {
    folder: PathBuf,
    key: bool,
    port: u16,
    address: Option<IpAddr>,
    here: Option<IpAddr>,
    local: bool,
}

fn args(all: impl IntoIterator<Item = String>) -> Option<Args> {
    let mut a = Args { folder: PathBuf::new(), key: false, port: listing::DEFAULT_PORT, address: None, here: None, local: false };
    let mut it = all.into_iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--key" => a.key = true,
            "--local" => a.local = true,
            "--port" => a.port = it.next()?.parse().ok().filter(|p| *p > 0)?,
            "--here" => a.here = Some(it.next()?.parse().ok()?),
            "--address" => a.address = Some(it.next()?.parse().ok()?),
            x if !x.starts_with('-') && a.folder.as_os_str().is_empty() => a.folder = x.into(),
            _ => return None,
        }
    }
    (!a.folder.as_os_str().is_empty()).then_some(a)
}

fn start(a: &Args) -> Result<(), String> {
    let path = a.folder.join(KEY_FILE);
    if a.key && !Path::new(&path).is_file() {
        return Err(format!("there is no {KEY_FILE} in this folder yet; it is made on the first start"));
    }
    let me = identity::load_or_create(&path)?;
    if a.key {
        println!("{}", me.id().text());
        return Ok(());
    }
    let id = me.id();
    let o = Options { me, address: a.address, port: a.port, local: a.local, here: a.here, blocked: Some(a.folder.join("blocked.txt")) };
    let ports = Ports::open(&o).map_err(|e| format!("port {}: {e}", a.port))?;
    eprintln!("list of servers on port {} (UDP and TCP), key {}", ports.port, id.text());
    static STOP: AtomicBool = AtomicBool::new(false);
    run(o, ports, &STOP, |line| eprintln!("{line}"));
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args().skip(1).eq(["--version"]) {
        println!("version {}, protocol {}", env!("CARGO_PKG_VERSION"), tmf_mp::PROTOCOL);
        return ExitCode::SUCCESS;
    }
    let Some(a) = args(std::env::args().skip(1)) else {
        println!("{USAGE}");
        return ExitCode::from(2);
    };
    match start(&a) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let a = |s: &str| args(s.split_whitespace().map(String::from));
        assert!(a("data --port 5 --address 127.0.0.1 --local").is_some_and(|a| a.port == 5 && a.local && a.address.is_some()));
        assert!(a("data --here 8.8.4.4").is_some_and(|a| a.here.is_some()) && a("data --here example.org").is_none());
        assert!(a("--key data").is_some_and(|a| a.key));
        for bad in ["", "--port 5", "data --port", "data --port 0", "data --address x", "data more", "data --what"] {
            assert!(a(bad).is_none(), "{bad}");
        }
    }
}
