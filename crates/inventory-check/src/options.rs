//! Original options (parameters of the reflection classes CSystemConfig, CSystemConfigDisplay,
//! CGamePlayerProfile, CTrackManiaPlayerProfile) against our settings fields.
//!
//! The original names come from `trackmania-internals/data/reflection/tmnf_classes.json`; the table
//! below is the classification made by hand and is the thing to review. With `--reflection` the tool
//! checks that every name still exists in that file; with `--settings-src` that our field table
//! matches the structs in `tmf-ui/src/settings.rs`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Group {
    Display,
    DisplayOther,
    Audio,
    Input,
    Game,
    Profile,
    Technical,
    Online,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Group::Display => "Display (confirmed in the launcher screenshot)",
            Group::DisplayOther => "Display (not in the screenshot)",
            Group::Audio => "Audio",
            Group::Input => "Input",
            Group::Game => "Game (Game tab, menu, advertising)",
            Group::Profile => "Profile",
            Group::Technical => "Technical (driver, compatibility, other game)",
            Group::Online => "Online/network/update",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Effect {
    /// Field exists and the client reads it.
    Works,
    /// Field exists, client reads it but only part of the original meaning is implemented.
    Partial,
    /// Field exists and is stored/shown, the client does not act on it.
    FieldOnly,
}

use Effect::*;
use Group::*;

type Row = (&'static str, &'static str, Group, Option<(&'static str, Effect)>);

#[rustfmt::skip]
const ORIGINAL: &[Row] = &[
    ("CSystemConfigDisplay", "FullScreen", Display, Some(("graphics.fullscreen", Works))),
    ("CSystemConfigDisplay", "StereoscopyByDefault", Display, None),
    ("CSystemConfigDisplay", "StereoscopyAdvanced", Display, None),
    ("CSystemConfigDisplay", "VSync", Display, Some(("graphics.vsync", Works))),
    ("CSystemConfigDisplay", "Customize", Display, None),
    ("CSystemConfigDisplay", "Preset", Display, None),
    ("CSystemConfigDisplay", "Antialiasing", Display, Some(("graphics.msaa", Works))),
    ("CSystemConfigDisplay", "ShaderQuality", Display, Some(("graphics.shader_quality", Partial))),
    ("CSystemConfigDisplay", "TexturesQuality", Display, None),
    ("CSystemConfigDisplay", "FilterAnisoQ", Display, Some(("graphics.anisotropy", Works))),
    ("CSystemConfigDisplay", "ZClip", DisplayOther, None),
    ("CSystemConfigDisplay", "ZClipAuto", DisplayOther, None),
    ("CSystemConfigDisplay", "ZClipNbBlock", DisplayOther, None),
    ("CSystemConfigDisplay", "GeomLodScaleZ", Display, Some(("graphics.detail", Partial))),
    ("CSystemConfigDisplay", "WaterGeom", Display, Some(("graphics.water_geometry", Partial))),
    ("CSystemConfigDisplay", "WaterGeomStadium", Display, None),
    ("CSystemConfigDisplay", "TreeAlwaysHq", Display, Some(("graphics.high_quality_trees", Partial))),
    ("CSystemConfigDisplay", "PostFxEnable", Display, None),
    ("CSystemConfigDisplay", "ForceFxColors", Display, Some(("graphics.dynamic_colors", Partial))),
    ("CSystemConfigDisplay", "ForceFxMotionBlur", Display, Some(("graphics.motion_blur", FieldOnly))),
    ("CSystemConfigDisplay", "ForceFxBloom", Display, None),
    ("CSystemConfigDisplay", "LightMapQuality", DisplayOther, Some(("graphics.lightmap_quality", Works))),
    ("CSystemConfigDisplay", "Shadows", Display, Some(("graphics.shadows", Works))),
    ("CSystemConfigDisplay", "RefreshRate", Technical, None),
    ("CSystemConfigDisplay", "AutoScale", Technical, None),
    ("CSystemConfigDisplay", "ColorDepth", Technical, None),
    ("CSystemConfigDisplay", "GpuSync", Technical, None),
    ("CSystemConfigDisplay", "GpuSyncTimeOut", Technical, None),
    ("CSystemConfigDisplay", "VertexProcess", Technical, None),
    ("CSystemConfigDisplay", "DisableShadowBuffer", Technical, None),
    ("CSystemConfigDisplay", "EmulateCursorGDI", Technical, None),
    ("CSystemConfigDisplay", "OptimizePartDyna", Technical, None),
    ("CSystemConfigDisplay", "IgnoreDriverCrashes", Technical, None),
    ("CSystemConfigDisplay", "DisableColorWMask", Technical, None),
    ("CSystemConfigDisplay", "DisableZBufferRange", Technical, None),
    ("CSystemConfigDisplay", "DisableWindowedAntiAlias", Technical, None),
    ("CSystemConfigDisplay", "EnableFullscreenGDI", Technical, None),
    ("CSystemConfigDisplay", "LightMapCompute", Technical, None),
    ("CSystemConfigDisplay", "LightFromMap", Technical, None),
    ("CSystemConfigDisplay", "EnableCheckLags", Technical, None),
    ("CSystemConfigDisplay", "EnableRenderReadBack", Technical, None),
    ("CSystemConfigDisplay", "AgpUseFactor", Technical, None),
    ("CSystemConfigDisplay", "MultiThreadEnable", Technical, None),
    ("CSystemConfigDisplay", "MultiThreadCountMax", Technical, None),
    ("CSystemConfig", "IsSafeMode", Technical, None),
    ("CSystemConfig", "Display", Technical, None),
    ("CSystemConfig", "DisplaySafe", Technical, None),
    ("CSystemConfig", "NetworkUseProxy", Online, None),
    ("CSystemConfig", "NetworkProxyLogin", Online, None),
    ("CSystemConfig", "NetworkProxyPassword", Online, None),
    ("CSystemConfig", "NetworkServerPort", Online, None),
    ("CSystemConfig", "NetworkP2PServerPort", Online, None),
    ("CSystemConfig", "NetworkClientPort", Online, None),
    ("CSystemConfig", "NetworkDownloadRate", Online, None),
    ("CSystemConfig", "NetworkUploadRate", Online, None),
    ("CSystemConfig", "NetworkForceUseLocalAddress", Online, None),
    ("CSystemConfig", "NetworkForceServerAddress", Online, None),
    ("CSystemConfig", "NetworkServerBroadcastLength", Online, None),
    ("CSystemConfig", "NetworkUseNatUPnP", Online, None),
    ("CSystemConfig", "FileTransferEnableDownload", Online, None),
    ("CSystemConfig", "FileTransferEnableUpload", Online, None),
    ("CSystemConfig", "FileTransferMaxCacheSize", Online, None),
    ("CSystemConfig", "EnableLocators", Online, None),
    ("CSystemConfig", "AutoUpdateFromLocator", Online, None),
    ("CSystemConfig", "AutoUpdateLocatorDBUrl", Online, None),
    ("CSystemConfig", "EnableCrashLogUpload", Online, None),
    ("CSystemConfig", "MenuSkin", Game, None),
    ("CSystemConfig", "IsIgnorePlayerSkins", Game, None),
    ("CSystemConfig", "IsSkipRollingDemo", Game, None),
    ("CSystemConfig", "ProfileEnableMulti", Profile, None),
    ("CSystemConfig", "ProfileName", Profile, None),
    ("CSystemConfig", "SetProfileNameUnassigned", Profile, None),
    ("CSystemConfig", "PlayerInfoDisplaySize", Game, None),
    ("CSystemConfig", "PlayerInfoDisplayType", Game, None),
    ("CSystemConfig", "Vsk3SeaQuality", Technical, None),
    ("CSystemConfig", "Vsk3BoatQuality", Technical, None),
    ("CSystemConfig", "Vsk3TeamMate", Technical, None),
    ("CSystemConfig", "Vsk3Stem", Technical, None),
    ("CSystemConfig", "TmCarQuality", Game, None),
    ("CSystemConfig", "TmCarParticlesQuality", Game, None),
    ("CSystemConfig", "TmCarProjector", Game, None),
    ("CSystemConfig", "TmOpponents", Game, None),
    ("CSystemConfig", "TmOppShadows", Game, None),
    ("CSystemConfig", "TmMaxOpponents", Game, None),
    ("CSystemConfig", "TmBackgroundQuality", Game, None),
    ("CSystemConfig", "AudioEnabled", Audio, Some(("audio.enabled", Works))),
    ("CSystemConfig", "AudioSoundVolume", Audio, Some(("audio.effects", Works))),
    ("CSystemConfig", "AudioMusicVolume", Audio, Some(("audio.music", Works))),
    ("CSystemConfig", "AudioGlobalQuality", Audio, None),
    ("CSystemConfig", "AudioDevice_Oal", Audio, Some(("audio.device", Works))),
    ("CSystemConfig", "AudioAcceleration_Dx9", Audio, None),
    ("CSystemConfig", "AudioQuality3d_Dx9", Audio, None),
    ("CSystemConfig", "AudioUseEAX", Audio, None),
    ("CSystemConfig", "AudioDisableDoppler", Audio, None),
    ("CSystemConfig", "AudioSpeakerConfig", Audio, None),
    ("CSystemConfig", "InputsAlternateMethod", Input, None),
    ("CSystemConfig", "InputsCaptureKeyboard", Input, None),
    ("CSystemConfig", "InputsFreezeUnusedAxes", Input, None),
    ("CSystemConfig", "InputsEnableRumble", Input, None),
    ("CSystemConfig", "Advertising_Enabled", Game, None),
    ("CSystemConfig", "Advertising_TunningCoef", Game, None),
    ("CSystemConfig", "Advertising_DisabledByUser", Game, None),
    ("CGamePlayerProfile", "ProfileName", Profile, None),
    ("CGamePlayerProfile", "DisplayProfileName", Profile, None),
    ("CGamePlayerProfile", "NickName", Profile, Some(("profile.nickname", FieldOnly))),
    ("CGamePlayerProfile", "OnlinePath", Online, None),
    ("CGamePlayerProfile", "OnlineWishedPath", Online, None),
    ("CGamePlayerProfile", "OnlineLogin", Online, None),
    ("CGamePlayerProfile", "OnlinePassword", Online, None),
    ("CGamePlayerProfile", "OnlineValidationKey", Online, None),
    ("CGamePlayerProfile", "League", Online, None),
    ("CGamePlayerProfile", "LoginValidated", Online, None),
    ("CGamePlayerProfile", "RememberOnlinePassword", Online, None),
    ("CGamePlayerProfile", "ReceiveNews", Online, None),
    ("CGamePlayerProfile", "AutoConnect", Online, None),
    ("CGamePlayerProfile", "EnableCarSkinGeom", Profile, Some(("profile.custom_car_models", FieldOnly))),
    ("CGamePlayerProfile", "EnableAvatars", Profile, Some(("profile.show_avatars", FieldOnly))),
    ("CGamePlayerProfile", "EnableChat", Profile, Some(("profile.chat", FieldOnly))),
    ("CGamePlayerProfile", "EnableUnlimitedHorns", Profile, Some(("profile.unlimited_horns", FieldOnly))),
    ("CGamePlayerProfile", "IsShowPlayerGhost", Profile, None),
    ("CGamePlayerProfile", "Description", Profile, None),
    ("CGamePlayerProfile", "CurrentSoloPlaylistName", Profile, None),
    ("CGamePlayerProfile", "CurrentSoloPlaylistPath", Profile, None),
    ("CGamePlayerProfile", "OnlineCoppers", Online, None),
    ("CGamePlayerProfile", "UnlockAllCheat", Profile, None),
    ("CGamePlayerProfile", "AskOpponents", Profile, Some(("profile.solo_opponents", Works))),
    ("CGamePlayerProfile", "LockHigherDifficulties", Profile, None),
    ("CTrackManiaPlayerProfile", "NbCollections", Profile, None),
    ("CTrackManiaPlayerProfile", "ClickedOnShare", Online, None),
    ("CTrackManiaPlayerProfile", "CustomCampaigns", Profile, None),
    ("CTrackManiaPlayerProfile", "IsDisplayRaceHelp", Profile, None),
];

/// Our settings fields (`tmf-ui/src/settings.rs`) with the effect found in the client code
/// (reads of `ui.settings.*` in tmf-client, tmf-ui screens, tmf-audio).
#[rustfmt::skip]
const OURS: &[(&str, Effect, &str)] = &[
    ("graphics.resolution", Works, "main.rs apply_graphics"),
    ("graphics.fullscreen", Works, "main.rs apply_graphics"),
    ("graphics.vsync", Works, "gfx.set_vsync"),
    ("graphics.fps_limit", Works, "main.rs redraw"),
    ("graphics.msaa", Works, "gfx.set_quality"),
    ("graphics.anisotropy", Works, "gfx.set_quality"),
    ("graphics.shadows", Works, "gfx.scene.set_quality (Off disables the shadows)"),
    ("graphics.detail", Partial, "particle quality (tmf-fx); renderer does not evaluate detail yet"),
    ("graphics.shader_quality", Partial, "set_quality; renderer does not evaluate the field yet"),
    ("graphics.dynamic_colors", Partial, "set_quality; renderer does not evaluate the field yet"),
    ("graphics.motion_blur", FieldOnly, "no reader except tmf-ui"),
    ("graphics.lightmap_quality", Works, "main.rs export_lightmap_quality (TMF_LIGHTMAP_QUALITY, from the next start)"),
    ("graphics.water_geometry", Partial, "set_quality; renderer does not evaluate the field yet"),
    ("graphics.high_quality_trees", Partial, "set_quality; renderer does not evaluate the field yet"),
    ("camera.fov_deg", FieldOnly, "client uses a fixed original FOV (camera.rs)"),
    ("camera.default_view", Works, "main.rs start_view"),
    ("camera.distance", FieldOnly, "no reader in the client"),
    ("camera.height", FieldOnly, "no reader in the client"),
    ("camera.smoothing", FieldOnly, "no reader in the client"),
    ("camera.shake", FieldOnly, "no reader in the client"),
    ("audio.enabled", Works, "main.rs sound"),
    ("audio.master", Works, "sound.rs effective_volumes"),
    ("audio.effects", Works, "sound.rs effective_volumes"),
    ("audio.music", Works, "sound.rs effective_volumes"),
    ("audio.engine", Works, "sound.rs effective_volumes"),
    ("audio.mute_in_background", Works, "sound.rs effective_volumes"),
    ("audio.device", Works, "main.rs open sound"),
    ("interface.ui_scale", Works, "tmf-ui lib.rs"),
    ("interface.show_fps", Works, "tmf-ui hud.rs"),
    ("controls.keyboard", Works, "input.rs with_settings (7 actions)"),
    ("controls.gamepad", FieldOnly, "client gamepad uses a fixed table (input.rs)"),
    ("controls.dead_zone", Works, "main.rs apply_controls"),
    ("controls.sensitivity", Works, "main.rs apply_controls"),
    ("profile.trail_hue", FieldOnly, "profile page only"),
    ("profile.solo_opponents", Works, "main.rs PlayTrack (Ghost)"),
    ("profile.show_avatars", FieldOnly, "profile page only"),
    ("profile.chat", FieldOnly, "profile page only"),
    ("profile.custom_car_models", FieldOnly, "profile page only"),
    ("profile.unlimited_horns", FieldOnly, "profile page only"),
    ("profile.skins", Works, "main.rs skin selection"),
    ("profile.nickname", FieldOnly, "profile page only"),
    ("profile.avatar", FieldOnly, "profile page only"),
    ("profile.horn", FieldOnly, "profile page only, the horn does not sound"),
];

pub fn run(reflection: Option<&Path>, settings_src: Option<&Path>) -> Result<()> {
    if let Some(p) = reflection {
        let text = std::fs::read_to_string(p)?;
        let missing: Vec<&str> = ORIGINAL.iter().filter(|r| !text.contains(&format!("\"name\": \"{}\"", r.1))).map(|r| r.1).collect();
        println!("Reflection file checked: {} of {} names present{}", ORIGINAL.len() - missing.len(), ORIGINAL.len(), if missing.is_empty() { String::new() } else { format!(", missing: {missing:?}") });
    }
    if let Some(p) = settings_src {
        let text = std::fs::read_to_string(p)?;
        let mut section = String::new();
        let mut found = Vec::new();
        for line in text.lines() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("pub struct ") {
                section = rest.split([' ', '{']).next().unwrap_or("").to_ascii_lowercase();
            } else if let Some(rest) = t.strip_prefix("pub ")
                && let Some((name, _)) = rest.split_once(':')
                && !name.contains(' ')
                && !name.contains('(')
                && !section.is_empty()
            {
                found.push(format!("{section}.{name}"));
            }
        }
        let ours: Vec<&str> = OURS.iter().map(|o| o.0).collect();
        let sections = ["graphics", "camera", "audio", "interface", "controls", "profile"];
        let in_src: Vec<&String> = found.iter().filter(|f| sections.iter().any(|s| f.starts_with(&format!("{s}.")))).collect();
        let unknown: Vec<&&String> = in_src.iter().filter(|f| !ours.contains(&f.as_str())).collect();
        let gone: Vec<&&str> = ours.iter().filter(|o| !in_src.iter().any(|f| f.as_str() == **o)).collect();
        println!("Settings source: {} fields found, table {}; not in table: {unknown:?}; no longer in source: {gone:?}", in_src.len(), ours.len());
    }

    let mut groups: BTreeMap<Group, (usize, usize, usize, usize, usize)> = BTreeMap::new();
    for (_, _, g, ours) in ORIGINAL {
        let e = groups.entry(*g).or_default();
        e.0 += 1;
        match ours {
            Some((_, Works)) => e.1 += 1,
            Some((_, Partial)) => e.2 += 1,
            Some((_, FieldOnly)) => e.3 += 1,
            None => e.4 += 1,
        }
    }
    println!("\n## Original parameters (reflection) against our fields\n");
    println!("| Group | Original | field works | partial | field without effect | missing |\n|---|---:|---:|---:|---:|---:|");
    let mut tot = (0, 0, 0, 0, 0);
    for (g, v) in &groups {
        println!("| {} | {} | {} | {} | {} | {} |", g.label(), v.0, v.1, v.2, v.3, v.4);
        tot = (tot.0 + v.0, tot.1 + v.1, tot.2 + v.2, tot.3 + v.3, tot.4 + v.4);
    }
    println!("| **Sum** | **{}** | **{}** | **{}** | **{}** | **{}** |", tot.0, tot.1, tot.2, tot.3, tot.4);
    let relevant = tot.0 - groups.get(&Online).map_or(0, |v| v.0) - groups.get(&Technical).map_or(0, |v| v.0);
    let covered: usize = groups.iter().filter(|(g, _)| !matches!(g, Online | Technical)).map(|(_, v)| v.1).sum();
    let partial: usize = groups.iter().filter(|(g, _)| !matches!(g, Online | Technical)).map(|(_, v)| v.2).sum();
    println!("\nWithout online and technical: {relevant} parameters, {covered} effective, {partial} partial.");

    println!("\n## Our settings fields\n");
    let count = |e: Effect| OURS.iter().filter(|o| o.1 == e).count();
    println!("{} fields: {} work, {} partial, {} only stored/shown (field without effect).", OURS.len(), count(Works), count(Partial), count(FieldOnly));
    for (n, e, why) in OURS {
        println!("- {n}: {} ({why})", match e { Works => "works", Partial => "partial", FieldOnly => "no effect" });
    }
    Ok(())
}
