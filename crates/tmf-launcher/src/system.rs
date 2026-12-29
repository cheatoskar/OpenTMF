//! System discovery and `paths.toml` configuration (packs, physics DLL, monitors, audio devices, gamepads).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use tmf_paths::Config;
use tmf_ui::player_keys::PadId;
use tmf_ui::settings::GpButton;

use crate::strings::paths as S;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub name: String,
    pub resolutions: Vec<[u32; 2]>,
}

#[derive(Clone, Debug)]
pub struct ShimStatus {
    pub found_dir: Option<PathBuf>,
    pub missing_files: Vec<String>,
    pub searched: Vec<PathBuf>,
}

impl ShimStatus {
    pub fn is_ok(&self) -> bool {
        self.found_dir.is_some()
    }
}

/// A font file of the system or the user, by its name.
pub fn font_file(name: &str) -> Option<PathBuf> {
    font_dirs().iter().find_map(|d| find_file(d, name, 4))
}

#[cfg(windows)]
fn font_dirs() -> Vec<PathBuf> {
    let user = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Microsoft/Windows/Fonts"));
    std::env::var_os("WINDIR").map(|d| PathBuf::from(d).join("Fonts")).into_iter().chain(user).collect()
}

#[cfg(target_os = "macos")]
fn font_dirs() -> Vec<PathBuf> {
    ["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from).to_vec()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn font_dirs() -> Vec<PathBuf> {
    let user = std::env::var_os("HOME").map(|d| PathBuf::from(d).join(".local/share/fonts"));
    ["/usr/share/fonts", "/usr/local/share/fonts"].into_iter().map(PathBuf::from).chain(user).collect()
}

fn find_file(dir: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    let here = dir.join(name);
    if here.is_file() {
        return Some(here);
    }
    // Windows keeps its fonts in one folder.
    if cfg!(windows) || depth == 0 {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).find_map(|e| find_file(&e.path(), name, depth - 1))
}

/// Whether Windows animates its own windows (Settings, Accessibility, Visual effects). Always yes elsewhere.
pub fn animations_on() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SystemParametersInfoW(action: u32, param: u32, value: *mut std::ffi::c_void, flags: u32) -> i32;
        }
        const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
        let mut on = 1i32;
        // SAFETY: this action writes one BOOL to `value`.
        let known = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
        known == 0 || on != 0
    }
    #[cfg(not(windows))]
    true
}

pub fn expected_shim_files() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["fv_shim.dll", "libcrypto-3-x64.dll", "z.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libfv_shim.dylib"]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        &["libfv_shim.so"]
    }
}

pub fn validate_fv_dir(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(S::ERR_FV_NOT_DIR().to_string());
    }
    let missing: Vec<&str> = expected_shim_files().iter().copied().filter(|f| !dir.join(f).is_file()).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("{}: {}. {}", S::ERR_FV_MISSING_FILES(), missing.join(", "), S::ERR_FV_HINT()))
    }
}

pub fn validate_packs_dir(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(S::ERR_PACKS_NOT_DIR().to_string());
    }
    if !tmf_paths::is_packs_dir(dir) {
        return Err(S::ERR_PACKS_NO_DAT().to_string());
    }
    Ok(())
}

/// Checks `paths.toml` override (if set), next to the client executable, and `tmf_paths::fv_dist_dirs()`.
pub fn detect_fv_shim(override_dir: Option<&Path>, client_exe: &Path) -> ShimStatus {
    let mut searched = Vec::new();
    if let Some(d) = override_dir {
        searched.push(d.to_path_buf());
    }
    if let Some(dir) = client_exe.parent()
        && !dir.as_os_str().is_empty()
    {
        searched.push(dir.to_path_buf());
    }
    for d in tmf_paths::fv_dist_dirs() {
        if !searched.contains(&d) {
            searched.push(d);
        }
    }
    let needed = expected_shim_files();
    for dir in &searched {
        if needed.iter().all(|f| dir.join(f).is_file()) {
            return ShimStatus { found_dir: Some(dir.clone()), missing_files: Vec::new(), searched };
        }
    }
    let missing_files = needed.iter().map(|s| (*s).to_string()).collect();
    ShimStatus { found_dir: None, missing_files, searched }
}

/// Editable fields backed by `%LOCALAPPDATA%\tmnf-rust\paths.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathsDraft {
    pub packs: String,
    pub fv_dist: String,
    pub lightmap_cache: String,
    pub cache_dir: String,
    pub ffmpeg: String,
}

impl PathsDraft {
    pub fn load_from(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let cfg = Config::parse(&text);
        Self {
            packs: cfg.get("packs").unwrap_or("").to_string(),
            fv_dist: cfg.get("fv_dist").unwrap_or("").to_string(),
            lightmap_cache: cfg.get("lightmap_cache").unwrap_or("").to_string(),
            cache_dir: cfg.get("cache_dir").unwrap_or("").to_string(),
            ffmpeg: cfg.get("ffmpeg").unwrap_or("").to_string(),
        }
    }

    pub fn to_toml_lines(&self) -> String {
        let mut out = String::from("# Path configuration for tmf-client, tmf-launcher and tools\n");
        let entries = [
            ("packs", self.packs.trim()),
            ("fv_dist", self.fv_dist.trim()),
            ("lightmap_cache", self.lightmap_cache.trim()),
            ("cache_dir", self.cache_dir.trim()),
            ("ffmpeg", self.ffmpeg.trim()),
        ];
        for (k, v) in entries {
            if !v.is_empty() {
                let esc = v.replace('\\', "\\\\").replace('"', "\\\"");
                out.push_str(&format!("{k} = \"{esc}\"\n"));
            }
        }
        out
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let content = self.to_toml_lines();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, content).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn packs_override(&self) -> Option<PathBuf> {
        let t = self.packs.trim();
        (!t.is_empty()).then(|| PathBuf::from(t))
    }

    pub fn fv_override(&self) -> Option<PathBuf> {
        let t = self.fv_dist.trim();
        (!t.is_empty()).then(|| PathBuf::from(t))
    }

    pub fn effective_packs(&self) -> Option<PathBuf> {
        if let Some(p) = self.packs_override() {
            return validate_packs_dir(&p).ok().map(|()| p);
        }
        tmf_paths::find_packs(None)
    }

    pub fn packs_error(&self) -> Option<String> {
        if let Some(p) = self.packs_override() {
            validate_packs_dir(&p).err()
        } else if tmf_paths::find_packs(None).is_none() {
            Some(S::ERR_PACKS_MISSING().to_string())
        } else {
            None
        }
    }

    pub fn fv_error(&self, client_exe: &Path) -> Option<String> {
        if let Some(p) = self.fv_override() {
            validate_fv_dir(&p).err()
        } else if !detect_fv_shim(None, client_exe).is_ok() {
            Some(format!("{}. {}", S::ERR_FV_MISSING_FILES(), S::ERR_FV_HINT()))
        } else {
            None
        }
    }

    pub fn ffmpeg_error(&self) -> Option<String> {
        let t = self.ffmpeg.trim();
        if t.is_empty() {
            return None;
        }
        (!Path::new(t).is_file()).then(|| S::ERR_FFMPEG_MISSING().to_string())
    }
}

/// Enumerates audio output devices without opening an audio stream.
pub fn spawn_audio_probe() -> Receiver<Vec<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(tmf_audio::output_devices());
    });
    rx
}

pub struct GamepadProbe {
    gilrs: Option<gilrs::Gilrs>,
    pub names: Vec<String>,
    /// Connected gamepads as the settings know them, by gilrs id.
    pub pads: Vec<(usize, PadId)>,
    /// Those seen since the start: one that comes back is the same.
    known: Vec<(usize, PadId)>,
}

impl GamepadProbe {
    pub fn new(shot: bool) -> Self {
        if shot {
            return Self { gilrs: None, names: Vec::new(), pads: Vec::new(), known: Vec::new() };
        }
        let mut probe = Self { gilrs: gilrs::Gilrs::new().ok(), names: Vec::new(), pads: Vec::new(), known: Vec::new() };
        probe.look();
        probe
    }

    pub fn refresh(&mut self) {
        match self.gilrs.as_mut() {
            Some(g) => while g.next_event().is_some() {},
            None => self.gilrs = gilrs::Gilrs::new().ok(),
        }
        self.look();
    }

    fn look(&mut self) {
        self.names = collect_pads(self.gilrs.as_ref());
        self.pads.clear();
        let Some(g) = self.gilrs.as_ref() else { return };
        for (id, pad) in g.gamepads().filter(|(_, p)| p.is_connected()) {
            let id = usize::from(id);
            if !self.known.iter().any(|(k, _)| *k == id) {
                let ids: Vec<&str> = self.known.iter().map(|(_, p)| p.id.as_str()).collect();
                let new = PadId::new(pad.uuid(), pad.name(), &ids);
                self.known.push((id, new));
            }
            self.pads.extend(self.known.iter().find(|(k, _)| *k == id).cloned());
        }
    }

    /// Polls for a pressed gamepad button and who pressed it (used during binding capture on Controls page).
    pub fn poll_pressed_button(&mut self) -> Option<(GpButton, Option<PadId>)> {
        let g = self.gilrs.as_mut()?;
        let (mut out, mut plugged) = (None, false);
        while let Some(ev) = g.next_event() {
            match ev.event {
                gilrs::EventType::ButtonPressed(b, _) if out.is_none() => {
                    out = tmf_ui::gamepad::map_button(b).map(|b| (b, usize::from(ev.id)));
                }
                gilrs::EventType::Connected | gilrs::EventType::Disconnected => plugged = true,
                _ => {}
            }
        }
        if plugged {
            self.look();
        }
        out.map(|(b, id)| (b, self.known.iter().find(|(k, _)| *k == id).map(|(_, p)| p.clone())))
    }
}

fn collect_pads(gilrs: Option<&gilrs::Gilrs>) -> Vec<String> {
    let Some(g) = gilrs else { return Vec::new() };
    let mut out = Vec::new();
    for (_, pad) in g.gamepads() {
        if pad.is_connected() {
            let name = pad.name().trim().to_string();
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Masks home path prefix in screenshot mode so personal usernames never appear in docs.
pub fn mask_user_path(p: &Path, shot: bool) -> String {
    let s = p.display().to_string();
    if shot {
        for var in ["USERPROFILE", "HOME"] {
            if let Ok(h) = std::env::var(var)
                && !h.is_empty()
                && s.starts_with(&h)
            {
                return format!("~{}", &s[h.len()..]);
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_draft_roundtrip_preserves_windows_backslashes() {
        let dir = std::env::temp_dir().join(format!("tmf-launcher-paths-{}", std::process::id()));
        let file = dir.join("paths.toml");
        let d = PathsDraft {
            packs: r"C:\Program Files (x86)\TmUnitedForever\Packs".into(),
            fv_dist: r"D:\opentmf\fv-dist".into(),
            lightmap_cache: String::new(),
            cache_dir: r"D:\opentmf\cache".into(),
            ffmpeg: r"C:\tools\ffmpeg.exe".into(),
        };
        d.save_to(&file).unwrap();
        let back = PathsDraft::load_from(&file);
        assert_eq!(back, d);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_packs_rejects_non_packs_dir() {
        let dir = std::env::temp_dir().join(format!("tmf-launcher-packval-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(validate_packs_dir(&dir).is_err());
        std::fs::write(dir.join("packlist.dat"), b"x").unwrap();
        assert!(validate_packs_dir(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_fv_dir_checks_all_required_files() {
        let dir = std::env::temp_dir().join(format!("tmf-launcher-fvval-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(validate_fv_dir(&dir).is_err());
        for f in expected_shim_files() {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        assert!(validate_fv_dir(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
