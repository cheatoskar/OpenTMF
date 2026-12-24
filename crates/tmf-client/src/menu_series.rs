//! Series choice of the hot seat mode (`FramePlaylistChoose`) and the track browser it opens.

use std::path::{Path, PathBuf};

use tmf_audio::UiSound;
use tmf_menu::screens::{self, Screen};

use super::{Catalog, MenuFront, Request};

impl MenuFront {
    /// `GameData\Tracks`, listed by the hot seat mode's browser only: the original merges it with the player's folder.
    pub(super) fn game_tracks(&self) -> Option<PathBuf> {
        let game = &self.data.as_ref().filter(|_| self.hotseat_pick || self.nav.current() == super::menu_cup::CUP_FRAME || self.cup_pick().is_some())?.game;
        tmf_paths::resolve_ci(game, "GameData/Tracks")
    }

    /// Reads the series this player can drive.
    pub(super) fn load_playlists(&mut self, catalog: &Catalog) {
        let user = if self.anonymous { None } else { tmf_paths::tracks_dirs_for(self.packs_dir.as_deref()).into_iter().find(|d| d.is_dir()) };
        let roots: Vec<PathBuf> = self.game_tracks().into_iter().chain(user).collect();
        let game = self.game_tracks();
        let installed = self.packs_dir.as_deref().map(crate::playlists::campaign_tracks).unwrap_or_default();
        self.playlists = crate::playlists::load(&roots, |uid| installed.get(uid).cloned().or_else(|| catalog.track_by_uid(uid)));
        // Without United the installed files of its environments are no tracks of this player.
        let allowed = |p: &PathBuf| {
            let campaign = game.as_ref().and_then(|g| p.strip_prefix(g).ok()).and_then(|r| r.components().nth(1));
            campaign.is_none_or(|c| super::playable_campaign(&self.entitlement, &c.as_os_str().to_string_lossy()))
        };
        self.playlists.retain(|p| p.tracks.iter().all(allowed));
    }

    pub(super) fn playlist_screen(&mut self, catalog: &Catalog) -> Option<Screen> {
        self.load_playlists(catalog);
        let pages = self.playlists.len().div_ceil(screens::PLAYLIST_PAGE).max(1);
        self.playlist_page = self.playlist_page.min(pages - 1);
        let shown: Vec<(String, Vec<PathBuf>)> =
            self.playlists.iter().skip(self.playlist_page * screens::PLAYLIST_PAGE).take(screens::PLAYLIST_PAGE).map(|p| (p.name.clone(), p.tracks.clone())).collect();
        let rows: Vec<screens::PlaylistRow> = shown
            .into_iter()
            .map(|(name, tracks)| {
                let mut envs = tracks.iter().map(|t| self.track_collection(t));
                let first = envs.next().flatten();
                let banner = first.filter(|f| envs.all(|e| e == Some(*f)));
                screens::PlaylistRow { name, tracks: tracks.len(), banner: self.banner_texture(banner) }
            })
            .collect();
        let mut s = screens::playlist_choose(&self.data.as_ref()?.set, &rows, self.playlists.len(), (self.playlist_page as u32 + 1, pages as u32))?;
        self.pick_header(&mut s);
        Some(s)
    }

    /// Environment of a track file as the collection its banner is stored under.
    fn track_collection(&mut self, track: &Path) -> Option<&'static str> {
        if let Some(c) = self.track_collections.get(track) {
            return *c;
        }
        let c = read_map(track).and_then(|m| crate::catalog::ui_env(m.environment)).map(super::collection_of);
        self.track_collections.insert(track.to_path_buf(), c);
        c
    }

    pub(super) fn playlist_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        match base {
            "GridCards" => {
                let Some(p) = index.and_then(|i| self.playlists.get(self.playlist_page * screens::PLAYLIST_PAGE + i)) else { return Vec::new() };
                // analysis of the original executable.
                if p.tracks.is_empty() {
                    self.show_hotseat_message("You do not have the challenges for this series.", catalog);
                } else if p.incomplete {
                    self.show_hotseat_message("Series incomplete:\nsome challenges are missing.", catalog);
                } else {
                    return self.start_series(p.tracks.clone(), catalog);
                }
            }
            "CardOfficialTracks" => self.open_series_browser(self.game_tracks().map(|g| tmf_paths::child_ci(&g, "Campaigns")), catalog),
            "CardMyTracks" => self.open_series_browser(self.user_challenges("My Challenges"), catalog),
            "CardDownloadedTracks" => self.open_series_browser(self.user_challenges("Downloaded"), catalog),
            b if b.ends_with("Page") => {
                let last = self.playlists.len().div_ceil(screens::PLAYLIST_PAGE).max(1) - 1;
                self.playlist_page = match b {
                    "ButtonFirstPage" => 0,
                    "ButtonLastPage" => last,
                    "ButtonPrevPage" => self.playlist_page.saturating_sub(1),
                    "ButtonFastPrevPage" => self.playlist_page.saturating_sub(super::FAST_PAGES),
                    "ButtonFastNextPage" => (self.playlist_page + super::FAST_PAGES).min(last),
                    _ => (self.playlist_page + 1).min(last),
                };
                self.build(catalog);
            }
            _ => {}
        }
        Vec::new()
    }

    pub(super) fn start_series(&mut self, tracks: Vec<PathBuf>, catalog: &Catalog) -> Vec<Request> {
        if self.net.pick {
            return self.net_host(tracks, catalog);
        }
        self.raced = true;
        self.sounds.push(UiSound::StartChallenge);
        vec![Request::HotSeat { tracks, players: self.hotseat_names(), setup: self.hotseat_setup }]
    }

    fn user_challenges(&self, folder: &str) -> Option<PathBuf> {
        if self.anonymous {
            return None;
        }
        tmf_paths::tracks_dirs_for(self.packs_dir.as_deref()).into_iter().map(|d| tmf_paths::child_ci(&tmf_paths::child_ci(&d, "Challenges"), folder)).find(|d| d.is_dir())
    }

    fn open_series_browser(&mut self, dir: Option<PathBuf>, catalog: &Catalog) {
        self.browse_dir = dir;
        self.browse_flat = false;
        self.browse_page = 0;
        self.browse_focus = None;
        self.nav.stack.push("FramePlayChallenge2".into());
        self.build(catalog);
    }

    /// Folders and tracks of a folder of the game's tracks (not in the library index), all tracks below it when flat.
    #[allow(clippy::type_complexity)]
    pub(super) fn game_dir(&self, dir: &Path) -> (Vec<(String, PathBuf)>, Vec<tmf_library::MapEntry>) {
        let top = dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Campaigns"));
        let (mut folders, mut maps) = (Vec::new(), Vec::new());
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        for p in entries {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if p.is_dir() {
                if top && !super::playable_campaign(&self.entitlement, &name) {
                    continue;
                }
                if self.browse_flat {
                    maps.extend(self.game_dir(&p).1);
                } else {
                    folders.push((name, p));
                }
            } else if name.to_ascii_lowercase().ends_with(".challenge.gbx") {
                maps.extend(read_map(&p));
            }
        }
        (folders, maps)
    }
}

pub(super) fn read_map(track: &Path) -> Option<tmf_library::MapEntry> {
    let size = std::fs::metadata(track).ok()?.len();
    match tmf_library::read_record(tmf_library::FileMeta { path: track.to_string_lossy().into_owned(), size, mtime_ns: 0 }) {
        tmf_library::Record::Map(m) => Some(m),
        _ => None,
    }
}
