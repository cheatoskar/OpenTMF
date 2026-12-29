//! TMX page links taken while the client runs: copied from the browser and pasted in the menu (Ctrl+V), or shared /
//! opened from a browser on Android. The file is fetched in a thread (`tmf-tmx`: cached, few requests, neutral
//! User-Agent, nothing but the track or replay number goes out) and then started like `/file=` at the PC shell.
//! Source and open points:.

use std::path::PathBuf;
use std::sync::mpsc;

use tmf_shell::link::{self, TmtpLink};
use tmf_tmx::{Dirs, Error, PageLink, Site, Tmx, TrackRef, UreqHttp};

use super::*;

type Http = tmf_tmx::http::Polite<UreqHttp>;

/// Why a link could not be opened. The text goes into the message dialog of the original menu; no original
/// message exists for these cases (draft), except "Invalid url." (a string of the original).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Text without any address.
    NoLink,
    /// An address that is no TMX track or replay page.
    Invalid,
    /// The "Play" button of TMX (`tmtp:///:tmx:download:...?token=`): only Nadeo's service resolves it.
    PlayToken,
    /// tmtp link for the online services (servers, buddies).
    Online,
    NotFound,
    Network,
    /// A ManiaCode with nothing this client carries out.
    NothingToRun,
}

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Failure::NoLink | Failure::Invalid => "Invalid url.",
            Failure::PlayToken => "This link cannot be opened.\nShare the track page instead.",
            Failure::Online => "This link needs the online services.",
            Failure::NotFound => "The file was not found.",
            Failure::Network => "Cannot download the file.",
            Failure::NothingToRun => "Nothing to open in this link.",
        }
    }
}

/// What a text asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Plan {
    Track(TrackRef),
    Replay { site: Site, id: u32 },
    /// Best replay of the track, the track itself when it has none.
    TrackReplays(TrackRef),
    ManiaCode(String),
}

/// The first address that works; else the reason of the first one that did not.
fn plan(text: &str) -> Result<Plan, Failure> {
    let mut first_failure = None;
    for url in link::urls(text) {
        let found = if link::is_tmtp(url) {
            match link::parse(url) {
                Some(TmtpLink::ManiaCodeUrl(u)) => Ok(Plan::ManiaCode(u)),
                Some(TmtpLink::ManiaLink(_)) => Err(Failure::PlayToken),
                Some(l) if l.is_online_only() => Err(Failure::Online),
                _ => Err(Failure::Invalid),
            }
        } else {
            match PageLink::parse(url) {
                Ok(PageLink::Track(t)) => Ok(Plan::Track(t)),
                Ok(PageLink::Replay { site, id }) => Ok(Plan::Replay { site, id }),
                Ok(PageLink::TrackReplays(t)) => Ok(Plan::TrackReplays(t)),
                Err(_) => Err(Failure::Invalid),
            }
        };
        match found {
            Ok(p) => return Ok(p),
            Err(f) => {
                first_failure.get_or_insert(f);
            }
        }
    }
    Err(first_failure.unwrap_or(Failure::NoLink))
}

fn failure_of(e: &Error) -> Failure {
    match e {
        Error::NotFound(_) => Failure::NotFound,
        _ => Failure::Network,
    }
}

fn fetch(plan: Plan) -> Result<PathBuf, Failure> {
    let dirs = Dirs::system().ok_or(Failure::Network)?;
    let http: Http = tmf_tmx::http::Polite::new(UreqHttp::default());
    let fail = |e: Error| {
        eprintln!("TMX-Link: {e}");
        failure_of(&e)
    };
    match plan {
        Plan::Track(t) => Tmx::new(t.site, http, dirs).download_track(t.id).map_err(fail),
        Plan::Replay { site, id } => Tmx::new(site, http, dirs).download_replay(id).map_err(fail),
        Plan::TrackReplays(t) => {
            let tmx = Tmx::new(t.site, http, dirs);
            match tmx.replays(t.id, 1).map_err(fail)?.first() {
                Some(r) => tmx.download_replay(r.replay_id).map_err(fail),
                None => tmx.download_track(t.id).map_err(fail),
            }
        }
        Plan::ManiaCode(url) => {
            let actions = tmf_tmx::maniacode::fetch(&http, &url).map_err(fail)?;
            let action = actions.iter().find(|a| a.kind != tmf_tmx::maniacode::Kind::Other).ok_or(Failure::NothingToRun)?;
            tmf_tmx::maniacode::download(&http, &dirs, action).map_err(fail)
        }
    }
}

/// A download in a thread; the result is taken once by [`LinkJob::poll`].
pub struct LinkJob {
    rx: mpsc::Receiver<Result<PathBuf, Failure>>,
}

impl LinkJob {
    /// Looks at the text (cheap, here) and starts the download (thread). An error at once means nothing was started.
    pub fn start(text: &str) -> Result<LinkJob, Failure> {
        let plan = plan(text)?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("tmx-link".into())
            .spawn(move || {
                let _ = tx.send(fetch(plan));
            })
            .map_err(|_| Failure::Network)?;
        Ok(LinkJob { rx })
    }

    /// `None` while the download runs.
    pub fn poll(&self) -> Option<Result<PathBuf, Failure>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(Failure::Network)),
        }
    }
}

impl App {
    /// Starts opening the addresses in `text`. `explicit`: the user shared the link (a message for anything else); a
    /// paste without any address stays silent, so Ctrl+V with other text in the clipboard does nothing.
    pub(crate) fn open_link_text(&mut self, el: &ActiveEventLoop, text: &str, explicit: bool) {
        if self.link_job.is_some() {
            return;
        }
        if !explicit && link::urls(text).is_empty() {
            return;
        }
        match LinkJob::start(text) {
            Ok(job) => self.link_job = Some(job),
            Err(f) => self.link_failed(el, f),
        }
    }

    /// Takes the result of the download: starts the file, or tells why not.
    pub(crate) fn poll_link(&mut self, el: &ActiveEventLoop) {
        if let Some(f) = self.link_note
            && self.original_menu_active()
            && self.menu.as_ref().is_some_and(|m| m.ready())
        {
            self.link_note = None;
            self.link_failed(el, f);
        }
        let Some(result) = self.link_job.as_ref().and_then(LinkJob::poll) else { return };
        self.link_job = None;
        match result {
            Ok(path) => {
                println!("TMX-Link: {}", path.display());
                self.open_file_now(path);
            }
            Err(f) => self.link_failed(el, f),
        }
    }

    fn link_failed(&mut self, el: &ActiveEventLoop, f: Failure) {
        eprintln!("TMX link not opened: {f:?}");
        // The menus load in the background: a link that started the app waits for them.
        if !self.menu.as_ref().is_some_and(|m| m.ready()) {
            self.link_note = Some(f);
            return;
        }
        if !self.original_menu_active() {
            if matches!(self.phase, Phase::Editor(_) | Phase::Workshop(_)) {
                self.leave_editor();
            }
            self.handle_actions(el, vec![UiAction::LeaveTrack]);
        }
        if let Some(m) = self.menu.as_mut() {
            m.show_note(f.message(), &self.catalog);
        }
    }

    /// A track or replay file from outside the menus, started like `/file=` at the PC shell (`TrackRequest::from_args`
    /// without `--live`: a track is driven live, a replay watched), from wherever the app is.
    pub(crate) fn open_file_now(&mut self, path: PathBuf) {
        if matches!(self.phase, Phase::Editor(_) | Phase::Workshop(_)) {
            self.leave_editor();
        }
        self.hotseat = None;
        if let Some(m) = self.menu.as_mut() {
            m.close_race_menu();
        }
        let req = TrackRequest {
            path: Some(path),
            mode: Some(Mode::Replay),
            packs: self.packs.clone(),
            mock: self.args.mock,
            autopilot: false,
            record: !self.args.mock && !self.args.automated(),
            match_run: false,
        };
        let ghosts = self.with_own_run(&req, None);
        self.load_with_ghosts(req, ghosts, false);
    }

    /// Ctrl+V in the menu: the clipboard text as a link.
    pub(crate) fn paste_link(&mut self, el: &ActiveEventLoop) {
        if let Some(text) = tmf_shell::clipboard::text() {
            self.open_link_text(el, &text, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(site: Site, id: u32) -> TrackRef {
        TrackRef { site, id }
    }

    #[test]
    fn plans_from_shared_text() {
        assert_eq!(plan("https://tmnf.exchange/trackshow/13809065"), Ok(Plan::Track(t(Site::Tmnf, 13809065))));
        assert_eq!(plan("Track\nhttps://tmuf.exchange/trackgbx/7 \n"), Ok(Plan::Track(t(Site::Tmuf, 7))));
        assert_eq!(plan("https://tmnf.exchange/recordgbx/99"), Ok(Plan::Replay { site: Site::Tmnf, id: 99 }));
        assert_eq!(plan("https://tmnf.exchange/trackreplayshow/4"), Ok(Plan::TrackReplays(t(Site::Tmnf, 4))));
        assert_eq!(plan("tmtp://example.org/a/code.xml"), Ok(Plan::ManiaCode("http://example.org/a/code.xml".into())));
        // A later address rescues an earlier failing one.
        assert_eq!(plan("https://example.org/x https://tmnf.exchange/trackshow/3"), Ok(Plan::Track(t(Site::Tmnf, 3))));
    }

    #[test]
    fn failures_of_text() {
        assert_eq!(plan("hello"), Err(Failure::NoLink));
        assert_eq!(plan("13809065"), Err(Failure::NoLink));
        assert_eq!(plan("https://example.org/trackshow/1"), Err(Failure::Invalid));
        assert_eq!(plan("https://tmnf.exchange/tracksearch/classic"), Err(Failure::Invalid));
        assert_eq!(plan("tmtp:///:tmx:download:tmnf?token=abc%3D"), Err(Failure::PlayToken));
        assert_eq!(plan("tmtp://#join=server"), Err(Failure::Online));
        assert_eq!(plan("tmtp://#bogus=1"), Err(Failure::Invalid));
    }

    #[test]
    fn every_failure_has_a_short_message() {
        for f in [Failure::NoLink, Failure::Invalid, Failure::PlayToken, Failure::Online, Failure::NotFound, Failure::Network, Failure::NothingToRun] {
            let m = f.message();
            assert!(!m.is_empty() && m.lines().count() <= 2 && m.len() < 60, "{f:?}");
        }
    }
}
