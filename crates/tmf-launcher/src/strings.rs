//! Launcher texts as English msgids, resolved through `i18n::t` (English only for now).

macro_rules! text {
    ($($name:ident = $msgid:literal;)*) => {
        $(
            #[allow(non_snake_case)]
            pub fn $name() -> &'static str {
                crate::i18n::t($msgid)
            }
        )*
    };
}

pub mod app {
    text! {
        TAGLINE = "Standalone launcher for your installed game data";
        SEARCH_HINT = "Search settings… (Ctrl+F)";
        SEARCH_CLEAR = "Clear";
        SEARCH_EMPTY = "No matching settings found.";
        SEARCH_TITLE = "Search results";
        RESET_PAGE = "Default values";
        QUIT = "Quit";
        SHOT_NOTICE = "Screenshot mode: changes are not saved.";
        SAVED_IN = "Saved in";
        AUTO_SAVE_IN = "Saved automatically in";
        SAVE_FAILED = "Saving failed";
        SETTINGS_CORRUPT_PREFIX = "The settings file could not be read";
        SETTINGS_CORRUPT_HINT = "Defaults apply; a clean file is written on the next change.";
    }
}

pub mod nav {
    text! {
        PLAY = "Play";
        GRAPHICS = "Graphics";
        AUDIO = "Sound";
        CONTROLS = "Inputs";
        PATHS = "Paths";
        INFO = "Info";

        PLAY_SUB = "Start the game, check the status and open recent replays or tracks";
        GRAPHICS_SUB = "Display, visual presets, quality, effects and interface";
        AUDIO_SUB = "Output device, volumes and background behaviour";
        CONTROLS_SUB = "Input devices, gamepad response, key bindings and camera";
        PATHS_SUB = "Game data, physics library, cache and own data folders";
        INFO_SUB = "Build version, system detection, notes and keyboard shortcuts";
    }
}

pub mod play {
    text! {
        BTN_PLAY = "Play";
        BTN_RUNNING = "Game running…";
        BTN_GRAPHICS = "Adjust graphics";
        BTN_PATHS = "Check paths";

        CLIENT_STARTED = "Client started.";
        CLIENT_MISSING_TITLE = "Game program tmf-client not found";
        CLIENT_EXPECTED_DIR = "Expected folder";
        CLIENT_SPAWN_ERR = "The client could not be started";
        CLIENT_EXITED = "Game ended";

        STATUS_PACKS = "Game data (Packs)";
        STATUS_PHYSICS = "Physics DLL";
        STATUS_BUILD = "Build & client";
        FOUND = "Found";
        MISSING = "Missing";
        READY = "Ready";
        NOT_BUILT = "Client missing";

        PACKS_MISSING_HINT = "The \"Packs\" folder with packlist.dat is missing. Set it under Paths.";
        PHYSICS_MISSING_HINT = "The folder with the physics DLL is missing. Set it under Paths.";
        CLIENT_READY_HINT = "tmf-client sits next to the launcher";
        CLIENT_ABSENT_DIR_PREFIX = "Expected in:";

        SUMMARY_FULLSCREEN = "Fullscreen";
        SUMMARY_WINDOWED = "Window";
        SUMMARY_VSYNC = "VSync";
        SUMMARY_UNLIMITED = "No FPS limit";

        TAB_REPLAYS = "Latest replays";
        TAB_MAPS = "Latest tracks";
        LIB_LOADING = "Loading library index…";
        LIB_EMPTY = "No library index yet. It is created the first time the game starts.";
        MAP_UNINDEXED = "(track not in the index)";
        ACTION_WATCH = "Watch";
        ACTION_DRIVE = "Drive";
        AUTHOR_TIME = "Author";
    }
}

pub mod graphics {
    text! {
        SEC_PRESET = "VISUAL PRESET & GRAPHICS CARD";
        SEC_DISPLAY = "DISPLAY & WINDOW";
        SEC_QUALITY = "QUALITY & RENDERING";
        SEC_EFFECTS = "EFFECTS & WORLD";
        SEC_HUD = "INTERFACE";

        GPU_LABEL = "Detected graphics card";
        GPU_UNKNOWN = "Default graphics adapter";
        PRESET_LABEL = "Visual preset";
        PRESET_HINT = "Preset for MSAA, filtering, shadows, shaders, textures and effects";
        PRESET_LOW = "Low";
        PRESET_MEDIUM = "|BackgroundQuality|Medium";
        PRESET_HIGH = "High";
        PRESET_MAX = "Maximum";
        PRESET_CUSTOM = "Custom";

        DISPLAY_MODE = "Display Mode";
        MODE_WINDOW = "Window";
        MODE_FULLSCREEN = "Fullscreen";
        MONITOR = "Monitor";
        MONITOR_HINT = "Target screen for the game window (applies from the next game start)";
        MONITOR_DEFAULT = "System default (primary screen)";
        MONITOR_SAVED_SUFFIX = " (saved)";
        RESOLUTION = "Resolution";
        RESOLUTION_HINT = "Window size or fullscreen resolution";
        VSYNC = "Vertical synchronisation (VSync)";
        VSYNC_HINT = "Prevents tearing but limits the frame rate to the monitor refresh rate";
        FPS_LIMIT = "FPS limit";
        FPS_LIMIT_HINT = "Maximum frame rate without VSync";
        FPS_LIMIT_VSYNC_HINT = "Disabled while VSync is on";
        FPS_UNLIMITED = "Unlimited";

        MSAA = "Antialiasing (MSAA)";
        MSAA_HINT = "Edge smoothing of the 3D geometry";
        ANISO = "Texture filtering (Max filtering)";
        ANISO_HINT = "Anisotropic filtering for sharp roads at shallow angles";
        SHADOWS = "Shadows";
        SHADOWS_HINT = "Off disables real-time shadows; levels are passed to the renderer";
        SHADER_QUALITY = "Shader quality";
        SHADER_QUALITY_HINT = "Original level (PC0–PC3); stored for the renderer's control";
        TEXTURE_QUALITY = "Texture quality";
        TEXTURE_QUALITY_HINT = "Resolution of the loaded world and car textures (applies from the next race)";
        DETAIL = "Geometry details";
        DETAIL_HINT = "Level of detail for geometry and scene";
        CAR_PARTICLES = "Car particles";
        CAR_PARTICLES_HINT = "Tyre smoke, dust, sparks and water spray";
        LIGHTMAP_QUALITY = "Lightmap quality";
        LIGHTMAP_QUALITY_HINT = "2k² uses the game's lighting; 4k²/8k² bake a sharper own one once per track (needs a lot of RAM)";

        POST_FX = "FX post-processing (PostFX)";
        POST_FX_HINT = "Post-processing after the world pass (PostFxEnable)";
        IMPROVED_LOOK = "Improved look";
        IMPROVED_LOOK_HINT = "Soft shadows, light shafts, glow, night sky; off = original look";
        FORCE_BLOOM = "Force Bloom";
        FORCE_BLOOM_HINT = "Force glow of bright surfaces (ForceFxBloom)";
        DYNAMIC_COLORS = "Force Dynamic Colors";
        DYNAMIC_COLORS_HINT = "Colour correction of the environment (Colors)";
        MOTION_BLUR = "Force Motion Blur";
        MOTION_BLUR_HINT = "Speed blur at high velocity (MotionBlur)";
        WATER_GEOMETRY = "Water geometry";
        WATER_GEOMETRY_HINT = "Reflective water surfaces in Island, Bay, Coast and Rally";
        STADIUM_WATER = "Stadium water geometry";
        STADIUM_WATER_HINT = "Water blocks inside Stadium tracks";
        HIGH_TREES = "Trees always high quality";
        HIGH_TREES_HINT = "High level of detail for trees regardless of distance";

        UI_SCALE = "Interface size in game";
        SHOW_FPS = "FPS display while racing";
        SHOW_FPS_HINT = "Can be toggled at any time with F3 while racing";

        OFF = "Off";
        TRILINEAR = "Off (trilinear)";
    }
}

pub mod audio {
    text! {
        SEC_DEVICE = "AUDIO DEVICE & PLAYBACK";
        SEC_VOLUMES = "VOLUMES";

        ENABLED = "Sound enabled";
        ENABLED_HINT = "Off: no audio device is opened";
        DEVICE = "Output device";
        DEVICE_HINT = "Playback device for engine, effects, menu and music";
        DEVICE_DEFAULT = "System default";
        DEVICE_MISSING_SUFFIX = " (not connected)";
        REFRESH_DEVICES = "Search devices";
        MUTE_BG = "Mute in background";
        MUTE_BG_HINT = "Mutes the sound as soon as the game window loses focus";
        MASTER = "Master volume";
        EFFECTS = "Effects & menu";
        ENGINE = "Engine sound";
        MUSIC = "Music";
        MIXER_NOTE = "Note: the built-in stereo mixer replaces the original's OpenAL/EAX without extra drivers.";
    }
}

pub mod controls {
    text! {
        SEC_DEVICES = "INPUT DEVICES & ANALOGUE";
        SEC_CAMERA = "CAMERA & RACE";

        DETECTED_PADS = "Connected gamepads";
        NO_PAD_DETECTED = "No gamepad detected (keyboard always active)";
        PREFERRED_PAD = "Preferred gamepad";
        PREFERRED_PAD_HINT = "Selects the active controller for analogue steering and pad buttons";
        PAD_AUTO = "Automatic (any detected gamepad)";
        REFRESH_PADS = "Search";

        DEAD_ZONE = "Stick dead zone";
        DEAD_ZONE_HINT = "Area around the centre position without steering (original: 10 %)";
        SENSITIVITY = "Stick sensitivity";
        SENSITIVITY_HINT = "Shortens the travel to full steering lock (original: 1.0)";
        RUMBLE = "Vibration (force feedback)";
        RUMBLE_HINT = "Controller vibration on impact and surface";
        FREEZE_AXES = "Lock unused axes";
        FREEZE_AXES_HINT = "Prevents noise from unused analogue axes";

        COL_ACTION = "Action";
        COL_KEY1 = "Key 1";
        COL_KEY2 = "Key 2";
        COL_PAD = "Gamepad";
        BIND_PRESS_KEY = "Press a key… (Esc)";
        BIND_PRESS_PAD = "Pad button… (Esc)";
        CLEAR_BINDING = "Clear binding";
        PAD_NOT_CONNECTED_SUFFIX = " (not connected)";
        BIND_NOTE = "Click a field to rebind or × to clear. A key or button belongs to one action: binding it here moves it. Analogue rows use the left stick and are fixed; a second pad button of an action shows as +1 and stays.";

        CAM_VIEW = "Default race camera";
        CAM_FOV = "Field of view (FOV)";
        CAM_DISTANCE = "Chase camera distance";
        CAM_HEIGHT = "Chase camera height";
        CAM_SMOOTHING = "Camera inertia";
        CAM_SHAKE = "Camera shake";
        SHOW_GHOSTS = "Show ghosts";
        SHOW_GHOSTS_HINT = "Off: ghosts drive invisibly (while racing: G)";
        OPPONENTS = "Show opponent ghosts";
        OPPONENTS_HINT = "Further opponents besides the first ghost (while racing: O)";
        MAX_OPPONENTS = "Maximum opponents";
        MAX_OPPONENTS_HINT = "Opponents shown at once besides the first ghost";
        ASK_OPPONENTS = "Ask for opponents before the start";
        ASK_OPPONENTS_HINT = "Shows the ghost quick selection before a track starts";
        RACE_HELP = "Show race help";
        RACE_HELP_HINT = "Hints before the first race of a game mode";
    }
}

pub mod bindings {
    text! {
        SEC_DRIVING = "DRIVING KEYS";
        SEC_CAMERA = "CAMERA KEYS";
        SEC_OTHER = "OTHER KEYS";

        MENU = "Menu";
        GIVE_UP = "Give up";
        RESPAWN = "Respawn";
        ACCELERATE = "Accelerate";
        BRAKE = "Brake / reverse";
        ACCELERATE_ANALOG = "Accelerate (analogue)";
        STEER_LEFT = "Steer left";
        STEER_RIGHT = "Steer right";
        STEER_ANALOG = "Steer (analogue)";
        HORN = "Horn";
        CHAT = "Chat";
        SCREENSHOT = "Take screenshot";
        SAVE_REPLAY = "Save replay";
        CHAT_TOGGLE = "Open/close chat";
        GHOST_TOGGLE = "Show/hide ghost";
        OPPONENTS_TOGGLE = "Show/hide opponents";
        HEAD_TRACK = "Head tracking";
        SCORES_TOGGLE = "Show/hide scores";
        CAR_NAMES_TOGGLE = "Show/hide car names";
        FREE_CAM_FORWARD = "Free camera forward (camera key 8)";
        FREE_CAM_BACK = "Free camera back (camera key 5)";
        FREE_CAM_LEFT = "Free camera left (camera key 4)";
        FREE_CAM_RIGHT = "Free camera right (camera key 6)";
        FREE_CAM_UP = "Free camera up";
        FREE_CAM_DOWN = "Free camera down";
        CAM_RESET = "Reset camera";
        INTERFACE_TOGGLE = "Show/hide interface";
        CAM_PAN = "Camera pan mode";
        FOV_DOWN = "Decrease field of view";
        FOV_UP = "Increase field of view";
        SPEC_FOLLOW = "Spectator camera: follow";
        SPEC_FREE = "Spectator camera: free";
        SPEC_REPLAY = "Spectator camera: replay";
        SPEC_SAVE = "Spectator free camera: save preset";
        CAM_1 = "Camera 1";
        CAM_2 = "Camera 2";
        CAM_3 = "Camera 3";
        CAM_7 = "Free camera (camera key 7)";
        CAM_9 = "Camera 9";
        CAM_0 = "Camera 0";
        PREV_SCORES = "Previous score page";
        NEXT_SCORES = "Next score page";
        ANALYZER = "Analyzer";
    }

    /// Readable label of an action of the original's table; unknown names stay as they are.
    pub fn label(name: &'static str) -> &'static str {
        match name {
            "Menu" => MENU(),
            "Give up" => GIVE_UP(),
            "Respawn" => RESPAWN(),
            "Accelerate" => ACCELERATE(),
            "Brake" => BRAKE(),
            "Accelerate (analog)" => ACCELERATE_ANALOG(),
            "Steer left" => STEER_LEFT(),
            "Steer right" => STEER_RIGHT(),
            "Steer (analog)" => STEER_ANALOG(),
            "Horn" => HORN(),
            "Chat" => CHAT(),
            "Do screenShot" => SCREENSHOT(),
            "Save replay" => SAVE_REPLAY(),
            "Open/close chat" => CHAT_TOGGLE(),
            "Show/hide ghost" => GHOST_TOGGLE(),
            "Show/hide opponents" => OPPONENTS_TOGGLE(),
            "Enable head track" => HEAD_TRACK(),
            "Show/hide scores" => SCORES_TOGGLE(),
            "Show/hide car names" => CAR_NAMES_TOGGLE(),
            "CameraUp" => FREE_CAM_UP(),
            "CameraDown" => FREE_CAM_DOWN(),
            "CameraResetParams" => CAM_RESET(),
            "SwitchInterface" => INTERFACE_TOGGLE(),
            "CameraPanMode" => CAM_PAN(),
            "Decrease cam fov" => FOV_DOWN(),
            "Increase cam fov" => FOV_UP(),
            "Spectator camera : Follow" => SPEC_FOLLOW(),
            "Spectator camera : Free" => SPEC_FREE(),
            "Spectator camera : Replay" => SPEC_REPLAY(),
            "Spectator camera free : Save preset" => SPEC_SAVE(),
            "Camera key 1" => CAM_1(),
            "Camera Key 2" => CAM_2(),
            "Camera Key 3" => CAM_3(),
            "Camera Key 4" => FREE_CAM_LEFT(),
            "Camera Key 5" => FREE_CAM_BACK(),
            "Camera Key 6" => FREE_CAM_RIGHT(),
            "Camera Key 7" => CAM_7(),
            "Camera Key 8" => FREE_CAM_FORWARD(),
            "Camera Key 9" => CAM_9(),
            "Camera Key 0" => CAM_0(),
            "Prev score page " => PREV_SCORES(),
            "Next score page " => NEXT_SCORES(),
            "Analyzer" => ANALYZER(),
            other => other,
        }
    }
}

pub mod paths {
    text! {
        SEC_CONFIG = "GAME DATA & LIBRARIES (PATHS.TOML)";
        SEC_OWN = "OWN & READ-ONLY FOLDERS";

        PACKS_LABEL = "Game data (Packs folder)";
        PACKS_HINT = "Contains packlist.dat (e.g. C:\\Program Files (x86)\\TmUnitedForever\\Packs)";
        FV_LABEL = "Physics library (fv_dist)";
        FV_HINT = "Folder with fv_shim.dll (Windows) or libfv_shim.so/.dylib";
        LIGHTMAP_LABEL = "Original lightmap cache";
        LIGHTMAP_HINT = "Optional extra path to the original game's cache";
        CACHE_LABEL = "Own cache folder";
        CACHE_HINT = "Library index (library.bin) and unpacked track data";
        FFMPEG_LABEL = "FFmpeg for video export";
        FFMPEG_HINT = "Optional path to ffmpeg.exe for MP4 output";

        AUTO_PLACEHOLDER = "Automatic detection";
        EFFECTIVE_PREFIX = "Active:";
        CANDIDATES_LABEL = "Suggestions:";

        BTN_SAVE = "Save paths";
        BTN_RESET = "Reset";
        SAVED_OK = "Path configuration saved. All status checks were updated.";
        SAVE_ERR = "paths.toml could not be written";

        ERR_PACKS_NOT_DIR = "The given path is not an existing folder. Please choose the \"Packs\" folder of your TMNF/TMUF installation.";
        ERR_PACKS_NO_DAT = "packlist.dat was not found in this folder. Please give the \"Packs\" subfolder (not the parent game folder).";
        ERR_PACKS_MISSING = "No game data found. Give the \"Packs\" folder or set TMF_PACKS.";
        ERR_FV_NOT_DIR = "The folder for the physics DLL does not exist. Build the DLL with scripts\\build-fv.ps1 or check the path.";
        ERR_FV_MISSING_FILES = "Missing files in the physics folder";
        ERR_FV_HINT = "Please run scripts\\build-fv.ps1 and give the output folder (e.g. %LOCALAPPDATA%\\tmnf-fv-build\\dist).";
        ERR_FFMPEG_MISSING = "The given FFmpeg file was not found. Leave empty to search the PATH.";

        DATA_DIR = "Own data folder";
        SETTINGS_FILE = "Settings file";
        PATHS_FILE = "Path configuration";
        LIB_CACHE = "Library index";
        USER_DIRS = "Original user folders (read-only)";
        USER_DIRS_NOTE = "OpenTMF never writes to Documents\\TrackMania. Own replays go to the own data folder.";
        NOT_DETECTED = "Not found";

        BADGE_FOUND = "Found";
        BADGE_MISSING = "Missing";
        BADGE_AUTO = "Auto";
        BADGE_SET = "Set";
        BADGE_DEFAULT = "Default";
        BADGE_OWN = "Own";
        BADGE_OPTIONAL = "Optional";
        FOLDER_NOT_YET = "The folder does not exist yet.";
    }
}

pub mod update {
    text! {
        SEC = "UPDATES";
        INSTALLED = "Installed version";
        LATEST = "Latest release";
        NOT_CHECKED = "Not checked yet";
        CHECKING = "Checking…";
        UP_TO_DATE = "Up to date";
        AVAILABLE_BADGE = "Update available";
        FAILED_PREFIX = "Update check failed:";
        BTN_CHECK = "Check for updates";
        ON_START = "Check for updates on start";
        ON_START_HINT = "Asks GitHub for the latest OpenTMF release when the launcher opens; nothing else is sent";
        PREFS_ERR = "launcher.toml could not be written";

        BANNER_AVAILABLE = "is available";
        BTN_UPDATE = "Update now";
        BTN_NOTES = "Release notes";
        BTN_LATER = "Later";
        BTN_DOWNLOAD_PAGE = "Open download page";
        BTN_CLOSE = "Close";
        PREPARING = "Preparing update…";
        DOWNLOADING = "Downloading update…";
        VERIFYING = "Verifying the download…";
        INSTALLING = "Installing files…";
        RESTARTING = "Update installed. Restarting OpenTMF…";
        FAILED = "Update failed:";
        RESTART_FAILED = "Update installed, but the new launcher could not be started. Please start OpenTMF.exe again";
        BLOCKED_BY_UPDATE = "An update is being installed. Please wait.";
    }
}

pub mod info {
    text! {
        SEC_BUILD = "VERSION & SYSTEM";
        SEC_SCOPE = "SETUP & NOTES";
        SEC_SHORTCUTS = "KEYBOARD NAVIGATION";

        PRODUCT = "Application";
        VERSION = "Build version";
        PLATFORM = "Platform";
        GPU = "Graphics adapter";
        CLIENT_BIN = "Client program";
        PACKS_STATUS = "Game data";
        PHYSICS_STATUS = "Physics DLL";
        DEFAULT_ADAPTER = "Default adapter";

        SCOPE_1 = "• All modern graphics, display, sound, path and performance options live here in the launcher. The game itself only has the original menu pages.";
        SCOPE_2 = "• The client also starts directly without the launcher and reads the same settings.toml and paths.toml.";
        SCOPE_3 = "• The launcher only goes online for the update check below (latest release on GitHub, no account, no telemetry); no other data is sent and no original TrackMania is started.";
        SCOPE_4 = "• All game data and Documents\\TrackMania stay unchanged (read access only).";
        SCOPE_5 = "• Standalone build: if tmf-client is missing next to the launcher, build it with: cargo build --release -p tmf-client --features fv";

        SHORTCUT_1_KEYS = "Alt + 1 to 6";
        SHORTCUT_1_TEXT = "Switch between Play, Graphics, Sound, Inputs, Paths and Info";
        SHORTCUT_2_KEYS = "Tab / Shift + Tab";
        SHORTCUT_2_TEXT = "Move the focus between controls";
        SHORTCUT_3_KEYS = "Enter / Space";
        SHORTCUT_3_TEXT = "Press the selected button or flip the switch";
        SHORTCUT_4_KEYS = "Arrow left / right";
        SHORTCUT_4_TEXT = "Adjust sliders step by step";
        SHORTCUT_5_KEYS = "Ctrl + F";
        SHORTCUT_5_TEXT = "Focus the search field at the top right";
        SHORTCUT_6_KEYS = "Esc";
        SHORTCUT_6_TEXT = "Cancel key capture, clear the search or return to Play";
    }

    pub fn shortcuts() -> [(&'static str, &'static str); 6] {
        [
            (SHORTCUT_1_KEYS(), SHORTCUT_1_TEXT()),
            (SHORTCUT_2_KEYS(), SHORTCUT_2_TEXT()),
            (SHORTCUT_3_KEYS(), SHORTCUT_3_TEXT()),
            (SHORTCUT_4_KEYS(), SHORTCUT_4_TEXT()),
            (SHORTCUT_5_KEYS(), SHORTCUT_5_TEXT()),
            (SHORTCUT_6_KEYS(), SHORTCUT_6_TEXT()),
        ]
    }
}
