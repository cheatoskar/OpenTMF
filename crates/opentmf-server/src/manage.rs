//! The entrances to the administration ([`Admin`]): the launcher over the standard streams, the web page, and a signal
//! that prints a new one-time code for somebody who is logged in on the machine.

use crate::code::CodeFile;
use crate::stop::STOP;
use crate::web::{self, WebConfig};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tmf_mp::admin::Admin;

/// `admin`: `None` as long as this server has none. `stdio`: the launcher is the parent process and the owner; the server
/// ends with it.
pub fn open(admin: Option<Arc<dyn Admin>>, web: &WebConfig, stdio: bool, codes: &CodeFile, log: fn(&str)) -> Result<(), String> {
    if admin.is_none() && !stdio && !web.enabled {
        return Ok(());
    }
    let admin = admin.ok_or("this version of the server cannot be managed while it runs (--stdio, [web])")?;
    if web.enabled {
        let at = web::start(web, admin.clone())?;
        log(&format!("management page on {at}"));
    }
    if !stdio {
        code_on_signal(admin, codes.clone(), log);
    } else {
        let serve = move || {
            tmf_admin::lines::serve(std::io::stdin().lock(), std::io::stdout(), &*admin);
            STOP.store(true, Ordering::Relaxed);
        };
        std::thread::Builder::new().name("stdio".into()).spawn(serve).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `systemctl kill -s USR1 opentmf-server` and `docker kill -s USR1`: whoever may send it owns the machine.
#[cfg(unix)]
fn code_on_signal(admin: Arc<dyn Admin>, codes: CodeFile, log: fn(&str)) {
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};
    use tmf_mp::admin::{Reply, Request, Role};
    use tmf_mp::pairing::LIFE_US;

    static WANTED: AtomicBool = AtomicBool::new(false);
    extern "C" fn wanted(_: libc::c_int) {
        WANTED.store(true, Ordering::Relaxed);
    }
    // SAFETY: the handler only stores to an atomic, which is allowed in a signal handler.
    unsafe { libc::signal(libc::SIGUSR1, wanted as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    let watch = move || {
        let mut ends: Option<Instant> = None;
        while !STOP.load(Ordering::Relaxed) {
            if ends.take_if(|t| Instant::now() >= *t).is_some() {
                codes.remove();
            }
            if WANTED.swap(false, Ordering::Relaxed) {
                match admin.handle(Role::Owner, Request::NewCode) {
                    Reply::Code { code } => {
                        codes.show(&code, "10 minutes", false, log);
                        ends = Some(Instant::now() + Duration::from_micros(LIFE_US));
                    }
                    _ => log("no new code could be made"),
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    let _ = std::thread::Builder::new().name("code".into()).spawn(watch);
}

#[cfg(not(unix))]
fn code_on_signal(_: Arc<dyn Admin>, _: CodeFile, _: fn(&str)) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_an_administration_no_entrance_opens() {
        let quiet: fn(&str) = |_| {};
        let codes = CodeFile::new(&std::env::temp_dir().join(format!("opentmf-none-{}/server.toml", std::process::id())));
        assert_eq!(open(None, &WebConfig::default(), false, &codes, quiet), Ok(()));
        assert!(open(None, &WebConfig::default(), true, &codes, quiet).is_err());
        assert!(open(None, &WebConfig { enabled: true, ..Default::default() }, false, &codes, quiet).is_err());
    }
}
