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
        KEY_ENTER = "Enter";
        KEY_TAB = "Tab";
        KEY_ESC = "Esc";
        KEY_ARROWS = "Arrow keys";
        KEY_PAGES = "Alt+1 to {n}";
        DO_PLAY = "Play";
        DO_DRIVE = "Drive";
        DO_CHOOSE = "Choose";
        DO_NEXT = "Next";
        DO_PAGES = "Pages";
        DO_BACK = "Back";
        DO_SETTING = "Setting";
        DO_CHANGE = "Change";
        DO_SEARCH = "Search";
        SEARCH_HINT = "Search";
        SEARCH_EMPTY = "No matching settings found.";
        RESET_PAGE = "Default values";
        QUIT = "Quit";
        AUTO_SAVE_IN = "Saved automatically";
        SAVE_FAILED = "Saving failed";
        SETTINGS_CORRUPT_PREFIX = "The settings file could not be read";
        SETTINGS_CORRUPT_HINT = "Defaults apply; a clean file is written on the next change, the old one stays beside it.";
    }
}

pub mod edition {
    text! {
        ORIGINAL = "Original";
        MODS = "Mods";
        ORIGINAL_GAME = "Original game";
        WITHOUT = "No mods on";
        WITH_ONE = "With 1 mod";
        WITH_MANY = "With {n} mods";
    }
}

pub mod nav {
    text! {
        RACING = "Racing";
        AGENT = "Map-MCP";
        SETTINGS = "Settings";
        PLAY = "Play";
        GRAPHICS = "Graphics";
        AUDIO = "Sound";
        CONTROLS = "Inputs";
        PATHS = "Paths";
        MODS = "Mods";
        SERVERS = "Servers";
        TRACKS = "Tracks";
        INFO = "Info";
    }
}

pub mod servers {
    text! {
        TAB_HOST = "Host a server";
        TAB_JOIN = "Join";
        TAB_REMOTE = "Manage another server";

        STEP_GAME = "What to play";
        STEP_TRACKS = "Tracks";
        STEP_PEOPLE = "Who can join";
        BACK = "Back";
        NEXT_STEP = "Next";
        START_ANY = "You can start right away: everything has a sensible default, and tracks are chosen for you.";
        HELP_GAME = "Pick a card: it sets everything needed for that kind of evening. The line below the picture says what happens and for how many people it works. You can change it at any time, also while the server is running.";
        HELP_TRACKS = "These are the tracks your server plays, from left to right. Take a ready-made cup, let the launcher draw four, or click tracks one by one. Your friends need the same tracks; the ones that came with the game are on every computer.";
        HELP_PEOPLE = "Only people who have your invitation can find you over the internet. A password keeps out anybody the invitation was passed on to. In your own network others see the server without an invitation.";
        HELP_START = "Without these switches the players wait together until you press start. That is fine if you play along. Switch something on if the server should look after itself.";
        HELP_RUNNING = "Copy an invitation below and send it to your friends; they paste it under Join. Press Join yourself to play along. The server runs until you stop it or close the launcher.";
        HELP_CUP = "One click sends all tracks of that cup to the server and plays them one after the other. A race that is being driven is finished first.";
        HELP_PLAYERS = "Friend marks somebody who may always join, also when only friends are let in. Kick sends somebody away, but they may come back. Ban keeps them out for good. The number behind the name is the delay to them: below 100 is good.";
        HELP_SERVER_TRACKS = "Tracks your server has. The green one is being played. Remove only takes the copy off the server, never your own file.";
        HELP_FAVOURITES = "Servers you visit often. Add one below and join it from here with one click.";
        HELP_JOIN = "Paste the invitation your friend sent you, it begins with opentmf://. If the server has a password, your friend has to tell you that as well.";
        HELP_LAN = "Finds servers on computers in the same house or on the same Wi-Fi. It asks your own network only, nothing goes out to the internet.";
        HELP_REMOTE = "Only for people who run a server on another computer, for example a rented one that is on day and night. For an evening with friends, use Host a server instead.";
        T_KART = "Items, bumps and points over several races. The last one of a race starts the next in front.";
        T_KART_SOFT = "Items and points as in the Kart Cup, but cars drive through each other.";
        T_CRASH = "Cars push each other around. No extras, points decide.";
        T_KART_PORTALS = "Everything at once: items, bumps and portals you place yourself.";
        T_PORTALS = "Place two portals and take the short way. The fastest wins.";
        T_COOP = "Solve the track together: gates open when somebody stands on the switch.";
        T_FOOTBALL = "Two teams and a ball on a track with a pitch. Collect boost, jump and fly to it first.";
        T_TIME = "Everybody drives as often as they like; the best time counts.";
        T_ROUNDS = "All start together, points for every round. The classic.";
        T_OWN = "Your own template on this server.";
        FOR_GROUP = "Best with 2 to 8 players";
        FOR_COOP = "Best with 2 to 4 players";
        FOR_ANY = "Any number, also alone";
        CUSTOMIZE = "Customize";
        CUSTOMIZE_HINT = "Every single value of the chosen card. Nothing here has to be changed.";
        CHANGE_GAME = "Change the game";
        CHANGE_PEOPLE = "Change who can join";
        ADVANCED = "Advanced";
        ADVANCED_HINT = "The defaults suit almost everybody.";
        DRAW_TRACKS = "4 random tracks";
        DRAW_TRACKS_HINT = "Suit what you play, and only come from what the filter below shows.";
        KEEP_CUP = "Laps, and keep this choice as a cup";
        SEC_START = "Starting by itself";
        START_WITH_LAUNCHER = "Start the server when the launcher opens";
        START_WITH_LAUNCHER_HINT = "With the settings and tracks of the last time. A password is never stored: with one, you are asked for it first.";
        GUIDE = "How friends get onto your server";
        GUIDE_1 = "Start the server and copy the invitation. Send the line to your friends, for example in a chat. They open the launcher, go to Servers, Join and paste it.";
        GUIDE_2 = "Same house or same Wi-Fi: that is all.";
        GUIDE_3 = "Over the internet: your router keeps strangers out, and at first your friends too. Once the server runs, the launcher asks the router and shows a button that opens the way, if the router can do that.";
        GUIDE_4 = "Otherwise whoever has the password of the router opens port {port} (UDP) in it. The launcher then shows every step.";
        START = "Start server";
        START_HINT = "The server runs on this computer and ends with the launcher.";
        NO_TRACK = "Nothing chosen yet.";
        NOT_POSSIBLE = "Not possible";
        NEEDS = "needs";
        NOT_ALLOWED = "not allowed on this server:";
        TRACKS_3D = "3D Tracks";
        TRACK_3D = "3D track";
        TRACK_WORD = "track";
        TRACKS_WORD = "tracks";
        LAP_WORD = "lap";
        LAPS_WORD = "laps";
        CUPS = "Cups";
        CUPS_HINT = "One click chooses all their tracks.";
        MISSING_TRACKS = "not installed";
        NOT_INSTALLED = "Not installed:";
        ORDER_CHOSEN = "Chosen order";
        CUP_NAME = "Name of the cup";
        SAVE_CUP = "Save cup";
        SAVE_CUP_NEW = "Save as new cup";
        CUP_SAVED = "Cup saved:";
        DELETE_CUP = "Delete cup";
        DELETE_CUP_ASK = "Delete this cup?";
        DELETE_CUP_HINT = "The tracks themselves stay.";
        ALL_TRACKS = "All tracks";
        ALL_TRACKS_HINT = "One click adds a track, another one removes it.";
        FIND = "Name, author, environment";
        CIRCUITS = "Circuits";
        ANY_ENVIRONMENT = "Every environment";
        ANY_LENGTH = "Any length";
        SHORT = "Under 1 minute";
        MEDIUM = "1 to 3 minutes";
        LONG = "Over 3 minutes";
        LISTING = "Listing your tracks…";
        NOTHING_FOUND = "No track found.";
        PLAY_CUP = "Play a cup";
        PLAY_CUP_HINT = "One click sends all its tracks and makes them the next game.";
        PLAY_CUP_SENDS = "The tracks are being sent…";
        REMOVE = "Remove";
        UP = "Up";
        DEFAULT = "Default";
        CLOSE = "Close";

        SEC_RUNNING = "Your server";
        STARTING = "Starting…";
        STOPPING = "Stopping…";
        PLAYERS = "Players";
        NOBODY = "Nobody is here yet.";
        RACE = "race";
        CHECKED = "times are driven again";
        READY = "ready";
        KICK = "Kick";
        BAN = "Ban";
        REACH = "Can your friends get in?";
        HELP_REACH = "Green means your friends can join from there. In your own network that needs nothing. Over the internet your router has to let them in, and only its owner can change that. Whether it truly works is certain once somebody from outside has joined.";
        REACH_HOME = "In your network:";
        REACH_HOME_TEXT = "Works for everybody in the same house or on the same Wi-Fi.";
        REACH_NO_NETWORK = "This computer is in no network";
        COPY_HOME = "Copy invitation for your network";
        COPY_NET = "Copy invitation for the internet";
        COPY_VALUE = "Copy";
        NET_PROVEN = "Internet: reachable";
        NET_PROVEN_TEXT = "Somebody from outside has joined. Everything is set up.";
        NET_SHOULD = "Internet: should be reachable";
        NET_DIRECT_TEXT = "This computer is on the internet itself, no router is in between. It is certain once a friend has joined.";
        NET_OPEN_TEXT = "Your router lets your friends through to this computer, until the server stops. It is certain once a friend has joined.";
        NET_ASKING = "Internet: asking your router";
        NET_OPENING = "Internet: opening the port";
        NET_ASKING_TEXT = "This takes a few seconds.";
        NET_CLOSED = "Internet: not open yet";
        NET_CAN_OPEN_TEXT = "Your router keeps strangers out, and your friends too. It can open the port for this server by itself; when the server stops, it is closed again. If you have opened it yourself before, your friends can already join.";
        NET_BY_HAND_TEXT = "Your router does not open the port by itself. If you have not done it yet, it takes three steps:";
        NET_TAKEN_TEXT = "Another computer in your network already uses this port. Stop the server and choose another port under Advanced, for example 23601, or change it in the router:";
        NET_SHARED = "Internet: your provider prevents it";
        NET_SHARED_TEXT = "Your router has no address of its own on the internet; your provider shares one among many customers. Opening a port does not help then. These ways are left:";
        SHARED_1 = "Ask your provider for a public IPv4 address, or for IPv6 if your friends have it too.";
        SHARED_2 = "Rent a small server and run the server program there; then manage it with Manage another server.";
        SHARED_3 = "Join a virtual private network together with your friends, and invite them with its address.";
        NET_NO_ANSWER = "Internet: your router did not answer";
        NET_NO_ANSWER_TEXT = "It was asked to open the port and said nothing. Try again, or do it yourself:";
        OPEN_AGAIN = "Try again";
        OPEN_PORT = "Open the port in the router";
        NO_ADDRESS = "Your address on the internet is still missing. Your router shows it; enter it below under Network.";
        HAND_WHO = "Whoever has the password of the router can do this.";
        HAND_1 = "Open the page of your router in the browser and log in:";
        HAND_2 = "Look for port forwarding (in some routers: port sharing, virtual server). Choose UDP and this port:";
        HAND_3 = "Send it to this computer, then save:";
        WALL = "Windows Firewall";
        WALL_OPEN = "Lets the server through.";
        WALL_ASKS = "Has no rule for the server yet. If Windows asks, choose Allow access.";
        WALL_PARTLY = "Lets the server through in some networks only. If friends cannot join: Windows Security, Firewall, Allow an app through firewall, and tick both boxes at opentmf-server.";
        WALL_SHUT = "Blocks the server. Windows Security, Firewall, Allow an app through firewall, and tick opentmf-server there. The launcher does not change this for you.";
        JOIN_OWN = "Join";
        START_RACE = "Start the race";
        NEXT = "Next track";
        END = "End this race";
        STOP = "Stop server";
        SAVE = "Apply";
        SAVE_HINT = "Changes to the track count from the next one on.";
        SERVER_TRACKS = "Tracks on the server";
        PHASE_LOBBY = "in the lobby";
        PHASE_LOADING = "loading";
        PHASE_COUNTDOWN = "starting";
        PHASE_RACE = "racing";
        PHASE_RESULTS = "results";
        PHASE_OVER = "over";

        SEC_MODES = "Allowed on this server";
        MODES_HINT = "What the next game may use, whoever chooses it.";
        ADDON_SETTINGS = "Settings";
        WHICH_ITEMS = "Which items";
        WHICH_ITEMS_HINT = "A track can narrow this down further.";
        KIND = "Kind";
        KIND_HINT = "Best times, points per round, points over several races, or together.";
        TIME_ATTACK = "Time attack";
        ROUNDS = "Rounds";
        CUP = "Cup";
        COOP = "Co-op";
        LAPS = "Laps";
        LAPS_HINT = "0: as the track says";
        TIME_LIMIT = "Minutes per track";
        POINTS_LIMIT = "Points that win";
        ZERO_OFF = "0: off";
        RACES = "Races in a cup";
        ORDER = "Start order";
        ORDER_REVERSE = "Last of the race before starts first";
        ORDER_STANDINGS = "Leader starts first";
        ORDER_JOINED = "Who joined first";
        ARENA_AUTO = "By the number of players";
        ARENA_SMALL = "Small";
        ARENA_LARGE = "Large";
        FEW_PLACES = "5 against 5 needs 10 places. Raise \"Players at most\" under Advanced.";
        POINTS = "Points by place";
        POINTS_HINT = "Empty: 15, 12, 10 ... with items, else 10, 6, 4 ...";
        POINTS_RULE = "Points";
        POINTS_AUTO = "Kart with items, else as in the game";
        POINTS_GAME = "As in the game (10, 6, 4 ...)";
        POINTS_KART = "Kart (15, 12, 10 ...)";
        POINTS_OWN = "Own list";
        CHOICE = "Who chooses what is played next";
        CHOICE_HINT = "Between two games, in the lobby.";
        CHOICE_HOST = "Owner and admins";
        CHOICE_VOTE = "Everybody votes";
        CHOICE_NOBODY = "Nobody, always this game";
        VOTE_SECONDS = "Seconds to vote";
        VOTE_SECONDS_HINT = "Counted from the first proposal on.";
        START_READY = "Start when enough players are ready";
        START_READY_HINT = "Players say so in the lobby. Enter how many you expect.";
        PLAYERS_READY = "players ready";
        START_AFTER = "Start after a while";
        START_AFTER_HINT = "Counted from the first player who comes in.";
        SECONDS = "seconds";
        NAME = "Name of the server";
        NAME_HINT = "Your friends see it in their list.";
        MAX_PLAYERS = "Players at most";
        MAX_PLAYERS_HINT = "More need a faster connection on this computer.";
        MAX_PING = "Longest delay in milliseconds";
        MAX_PING_HINT = "Players with a slower connection are not let in. 0: everybody.";
        PASSWORD = "Password";
        PASSWORD_HINT = "Recommended over the internet. Do not use one you also use elsewhere.";
        PASSWORD_KEPT = "unchanged";
        FRIENDS = "Friends only";
        FRIENDS_HINT = "Only players marked as friends get in. Let them join once, mark them in the list of players, then switch this on.";
        FRIEND = "Friend";
        LAN = "Shown in the local network";
        LAN_HINT = "Others in your house or Wi-Fi find it without an invitation.";
        SHARE = "Send tracks to players who lack them";
        SHARE_HINT = "Only share tracks you may pass on.";
        PANELS = "Shown to the players during a race";
        PANELS_HINT = "Small panels at the edge of the screen. Every player can hide them.";
        PANEL_LIVE = "Live ranking";
        PANEL_RECORDS = "Server records";
        PANEL_RECORDS_HINT = "The best times on each track. Only a server that drives every finish again itself (packs in its server.toml) keeps them.";
        PANEL_TRACK = "This track and the next one";
        PANEL_VOTE = "Button to vote for the next track";
        PANEL_VOTE_HINT = "Only while votes are allowed.";
        PANEL_OWN = "Your own panels";
        PANEL_OWN_HINT = "From panels.json in the server's folder.";
        PANEL_WELCOME = "Greeting for new players";
        PANEL_WELCOME_HINT = "At most 80 characters; colors as in names, like $f00.";
        SEC_NETWORK = "Network";
        PORT = "UDP port";
        PORT_HINT = "The door your friends come in through. Only change it if another program uses it.";
        ADDRESS = "Your address on the internet";
        ADDRESS_HINT = "For the invitation over the internet. Only needed if the launcher does not find it by itself; your router shows it.";
        OWN_ADDRESS = "Address in your network";
        OWN_ADDRESS_HINT = "This computer has several; friends have to be in the same network.";
        ADDRESS_EXAMPLE = "203.0.113.7 or a name";
        SEC_LOG = "Log";
        SEC_LAST_LOG = "Log of the last server";

        SEC_FAVOURITES = "Favourites";
        NO_FAVOURITES = "Servers you add stay here.";
        SEC_JOIN = "Join by address";
        JOIN = "Join";
        JOIN_ADDRESS = "Invitation or address";
        JOIN_ADDRESS_HINT = "As your friend sent it.";
        FAVOURITE_NAME = "Name for the favourite";
        ADD_FAVOURITE = "Add to favourites";
        SEC_LAN = "In your network";
        SEARCH_LAN = "Search";
        OTHER_VERSION = "A game of another version";

        GAME_RUNS = "The game is already running. Join from its menu, or close it first.";

        STRANGER_TITLE = "This is not the server you know under this address";
        STRANGER = "Its key is another one than last time. Either the server was set up anew, or somebody else pretends to be it. Ask its owner before you go on.";
        STRANGER_TRUST = "The owner confirmed it: trust the new one";
        STRANGER_CANCEL = "Cancel";

        SEC_KEY = "Your key";
        KEY_ID = "Your id";
        KEY_ID_HINT = "Servers recognise you by a key that only this computer has. There is no account and no password.";
        KEY_LOST = "Nobody can restore a lost key, not even we. With it you lose your names and the servers you own. Keep a backup.";
        KEY_PASSPHRASE = "Passphrase of the backup";
        KEY_PASSPHRASE_HINT = "At least 8 characters. Whoever has the file and the passphrase can play as you.";
        KEY_FILE = "Backup file to restore";
        KEY_FILE_HINT = "Full path of a backup from this or another computer.";
        KEY_EXPORT = "Save a backup";
        KEY_IMPORT = "Restore from the file";
        KEY_EXPORTED = "Backup saved:";
        KEY_IMPORTED = "The key was restored. Restart the game if it is running.";

        SEC_REMOTE = "A server somewhere else";
        REMOTE_HINT = "For a server you run on a rented computer: its address and the one-time code it printed.";
        CODE = "One-time code";
        CODE_HINT = "Only the first time. Works once; the server prints a new one when asked.";
        REMOTE_PASSWORD_HINT = "Only if the server has one.";
        CONNECT = "Connect";
        DISCONNECT = "Disconnect";
        SEND_TRACKS = "Send the tracks chosen under Host a server";
    }
}

pub mod library {
    text! {
        BY_NEW = "Newest first";
        SEC_RACE = "While racing";
        OWN_SPLITS = "Split times against your best run";
        OWN_SPLITS_HINT = "At every checkpoint, also when opponents run along. Off: against the first opponent, as in the original";
        TRIES = "Count attempts";
        TRIES_HINT = "Under the track name: since the start of the game, and in all in brackets. Not with game modes, on servers or in split screen";
        SORT_AUTOSAVES = "Autosaves in a folder for each track";
        SORT_AUTOSAVES_HINT = "Off: all in one folder. Switching sorts the files that are there, in both directions. Only OpenTMF's own replay folder, never that of TrackMania";
        SAVE_TRIES = "Save every attempt";
        SAVE_TRIES_HINT = "Also unfinished ones, from 3 seconds on. In the replay folder under Autosaves, up to 1000 attempts for a track; then the oldest are deleted, unfinished ones first. In split screen for every player, on servers only your own; not in Car Football";
        TALLY = "{driven} of {all} tracks driven";
        FIND = "Find a track…";
        ANY_ENVIRONMENT = "Any environment";
        ALL = "All tracks";
        DRIVEN = "Driven";
        NOT_DRIVEN = "Not driven";
        NO_MEDAL = "Without a medal";
        BRONZE = "Bronze";
        SILVER = "Silver";
        GOLD = "Gold";
        AUTHOR = "Author";
        BY_NAME = "By name";
        BY_DRIVEN = "Last driven first";
        BY_MEDAL = "Best medal first";
        BY_LENGTH = "Shortest first";
        RESPAWNS = "respawns";
        POINTS = "points";
        OWN_BLOCKS = "Own blocks: no records";
        NEXT = "Next:";
        LOADING = "Listing the tracks…";
        NOTHING = "No tracks found.";
    }
}

pub mod play {
    text! {
        TAB_REPLAYS = "Replays";
        ALL_TRACKS = "All tracks";
        MODS = "Mods";
        MORE = "+{n} more";
        OFF_FOR_NOW = "Horizon and external mods are switched off.";
        NEW_IN = "New in {version}";
        WHATS_NEW = "What's new";
        CLOSE = "Close";
        FIND_TITLE = "Where is TrackMania installed?";
        FIND_TEXT = "OpenTMF plays with the files of your TrackMania Nations Forever or United Forever. Give the folder of the game.";
        FIND_HINT = "Folder of the game";
        FIND_USE = "Use this folder";
        FIND_WRONG = "There is no Packs folder with packlist.dat in it.";
        FIND_SEEN = "Found:";
        BTN_PLAY = "Play";
        BTN_RUNNING = "Game running…";
        BTN_PATHS = "Check paths";

        CLIENT_STARTED = "Client started.";
        CLIENT_MISSING_TITLE = "The game program {name} was not found";
        CLIENT_EXPECTED_DIR = "Expected folder";
        CLIENT_SPAWN_ERR = "The client could not be started";
        CLIENT_EXITED = "Game ended";

        FOUND = "Found";
        MISSING = "Missing";
        READY = "Ready";
        NOT_BUILT = "Missing";

        PHYSICS_MISSING_HINT = "The folder with the physics library is missing. Set it under Settings, Paths.";
        CLIENT_ABSENT_DIR_PREFIX = "Expected in:";

        BACK_ONE = "Previous mod";
        NEXT_ONE = "Next mod";

        TAB_DRIVEN = "Recently driven";
        NOTHING_DRIVEN = "Nothing driven yet. After your first saved race the track is here, one click away.";
        ALL_MODS = "All mods";
        BOX_SERVERS = "Servers";
        OPEN = "Open";
        NO_SERVERS = "Race with friends on your own server, or join theirs.";
        SERVER_RUNS = "Your server is running.";
        YOUR_SERVER = "Your server";
        TRACKS = "tracks";
        LAST_JOINED = "Last joined";
        BTN_HOST = "Start a server";
        BTN_JOIN = "Join with invitation";
        BTN_JOIN_ONE = "Join";
        NO_REPLAYS = "No replays yet. Save one at the end of a race and watch it again here.";
        LIB_LOADING = "Loading library index…";
        MAP_UNINDEXED = "(track not in the index)";
        ACTION_WATCH = "Watch";
    }
}

pub mod graphics {
    text! {
        SEC_DISPLAY = "Display";
        SEC_QUALITY = "Quality";
        SEC_EFFECTS = "Effects and world";
        SEC_HUD = "Interface";

        GPU_LABEL = "Graphics card";
        GPU_UNKNOWN = "Default graphics adapter";
        PRESET_LABEL = "Visual preset";
        PRESET_HINT = "Sets antialiasing, filtering, shadows, shaders, textures and effects together.";
        PRESET_LOW = "Low";
        PRESET_MEDIUM = "|BackgroundQuality|Medium";
        PRESET_HIGH = "High";
        PRESET_MAX = "Maximum";
        PRESET_CUSTOM = "Custom";

        DISPLAY_MODE = "Display mode";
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
        SHADOWS_HINT = "Off disables real-time shadows.";
        SHADER_QUALITY = "Shader quality";
        SHADER_QUALITY_HINT = "The levels of the original, PC0 to PC3.";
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
        IMPROVED_LOOK = "Improved visuals";
        IMPROVED_LOOK_HINT = "Soft shadows, clouds, light shafts, lamp beams, night sky; off = original look. Pauses while TMVS is on";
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
        START_PAGES = "Add-ons and news in the main menu";
        START_PAGES_HINT = "Fills the middle of the main menu once an add-on is on; off = original look";

        OFF = "Off";
        TRILINEAR = "Off (trilinear)";
    }
}

pub mod audio {
    text! {
        SEC_DEVICE = "Sound device";
        SEC_VOLUMES = "Volume";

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
        SEC_DEVICES = "Devices";
        SEC_CAMERA = "Camera";
        SEC_OPPONENTS = "Opponents";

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

        TAB_SETTINGS = "Settings";
        TAB_PLAYERS = "Players";
        TAB_ALL_KEYS = "All keys";
        KEYS_SEARCH = "Search for a key or what it does…";
        KEYS_NOTE = "Race keys are the ones set under Settings. All others are fixed.";
        KEYS_NONE = "No key found.";

        PLAYERS_NOTE = "Keys for split screen, and for each gamepad. Somebody who drives alone uses the keys under Settings, and a gamepad without keys of its own the ones of all gamepads.";
        LEFT_HALF = "Left half of the keyboard";
        RIGHT_HALF = "Right half of the keyboard";
        ALL_PADS = "All gamepads";
        COL_KEY3 = "Key 3";
        COL_BUTTON1 = "Button 1";
        COL_BUTTON2 = "Button 2";
        COL_BUTTON3 = "Button 3";
        CLASH_USED = "%1 is already used for “%2”.";
        CLASH_USED_LEFT = "%1 is already used for “%2” on the left half.";
        CLASH_USED_RIGHT = "%1 is already used for “%2” on the right half.";
        CLASH_RESERVED = "%1 is reserved for “%2”.";
        CLASH_STICKY = "%1 opens the sticky keys of Windows when it is pressed five times.";
        CLASH_TAKE = "Use it here";
        CLASH_KEEP = "Cancel";
        CLASH_OK = "OK";
        ALSO = "%1 is also “%2”.";
        PLAYER_RESET = "Reset to default";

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
        CAM3_SEAT = "First person as camera 3";
        CAM3_SEAT_HINT = "Camera 3 becomes the view from the driver's seat, instead of the game's own camera 3";
        CAM_SHAKE = "Camera shake";
        SHOW_GHOSTS = "Show ghosts";
        SHOW_GHOSTS_HINT = "Off: ghosts drive invisibly (while racing: G)";
        OPPONENTS = "Show opponent ghosts";
        OPPONENTS_HINT = "Further opponents besides the first ghost (while racing: O)";
        MAX_OPPONENTS = "Maximum opponents";
        HIDE_CLOSE = "Hide opponents that are too close";
        HIDE_CLOSE_HINT = "As in the original: a car that stands inside yours is not drawn";
        MAX_OPPONENTS_HINT = "Opponents shown at once besides the first ghost";
        ASK_OPPONENTS = "Ask for opponents before the start";
        ASK_OPPONENTS_HINT = "Shows the ghost quick selection before a track starts";
        RACE_HELP = "Show race help";
        RACE_HELP_HINT = "Hints before the first race of a game mode";
    }
}

pub mod bindings {
    text! {
        SEC_DRIVING = "Driving";
        SEC_CAMERA = "Cameras";
        SEC_MODES = "Items, Car Football and portals";
        SEC_OTHER = "Other keys";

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
        SEC_CONFIG = "Game data and libraries";
        SEC_OWN = "Own folders, and folders that are only read";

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
        SEC = "Updates";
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
        SEC_BUILD = "Version and system";
        SEC_SCOPE = "Good to know";
        SEC_SHORTCUTS = "Keyboard";

        PRODUCT = "Application";
        VERSION = "Build version";
        PLATFORM = "Platform";
        GPU = "Graphics adapter";
        CLIENT_BIN = "Client program";
        PACKS_STATUS = "Game data";
        PHYSICS_STATUS = "Physics library";
        DEFAULT_ADAPTER = "Default adapter";

        SCOPE_1 = "• All modern graphics, display, sound, path and performance options live here in the launcher. The game itself only has the original menu pages.";
        SCOPE_2 = "• The client also starts directly without the launcher and reads the same settings.toml and paths.toml.";
        SCOPE_3 = "• The launcher goes online for the update check above (GitHub), in Mods also for the list and downloads of mods (hub.tm-horizon.com, GitHub), and for servers you host, join or manage. No account, no telemetry, and no original TrackMania is started.";
        SCOPE_3_ORIGINAL = "• The launcher goes online for the update check above (GitHub) and for servers you host, join or manage. No account, no telemetry, and no original TrackMania is started.";
        SCOPE_4 = "• All game data and Documents\\TrackMania stay unchanged (read access only).";
        SCOPE_5 = "• Standalone build: if tmf-client is missing next to the launcher, build it with: cargo build --release -p tmf-client --features fv";

        SHORTCUT_1_KEYS = "Alt + 1 to {n}";
        SHORTCUT_1_TEXT = "Switch between the pages, from left to right";
        SHORTCUT_2_KEYS = "Tab / Shift + Tab";
        SHORTCUT_2_TEXT = "Move the focus between controls";
        SHORTCUT_3_KEYS = "Enter / Space";
        SHORTCUT_3_TEXT = "Press the selected button or flip the switch";
        SHORTCUT_4_KEYS = "Arrow keys";
        SHORTCUT_4_TEXT = "Up and down: next setting. Left and right: change its value";
        SHORTCUT_5_KEYS = "Ctrl + F";
        SHORTCUT_5_TEXT = "Search all settings";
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

pub mod news {
    text! {
        BTN_NOTES = "Release notes";
        BTN_MOD = "View mod";
    }
}

pub mod mods {
    text! {
        SEC_OWN = "OpenTMF";
        SEC_HORIZON = "Horizon";
        SEC_EXTERNAL = "External mods";
        UNCHECKED = "Not checked";
        FROM_HUB = "From the TM Horizon hub.";
        FROM_ZIP = "From a ZIP file. Nobody checked it for you: keep it only if you trust its author.";
        FROM_INDEX = "Not from the TM Horizon hub. Nobody checked it for you: keep it only if you trust its author. Source:";
        FROM_UNKNOWN_HUB = "The TM Horizon hub has a mod of this id. Where this copy came from was not recorded.";
        FROM_UNKNOWN = "Where this copy came from was not recorded.";
        EMPTY_HUB_OFF = "The TM Horizon hub is switched off. Switch it on under \"Manage\".";
        EMPTY_HUB = "The hub has no mods for this system yet.";
        EMPTY_EXTERNAL = "None. ZIP files and other sources are added under \"Manage\".";
        PREVIEW = "Preview";
        ADDON_SUB = "Comes with OpenTMF  ·  Preview";
        SEARCH_HINT = "Find a mod";
        SHOW_ALL = "All";
        SHOW_UPDATES = "Updates";
        NO_MATCH = "No mod fits.";
        BTN_SHOW_ALL = "Show all";
        BACK_HINT = "Back (Esc)";
        BTN_MANAGE = "Manage";
        BTN_UPDATE_ALL = "Update all";
        ONE_UPDATE = "1 update is ready";
        MANY_UPDATES = "updates are ready";
        ALL_CURRENT = "Everything is up to date";
        NOT_CHECKED = "Not checked for updates";
        INDEX_FAILED = "The index could not be read";
        ASK_WAITS = "An update waits for your answer";
        NOTE_UPDATE = "Update ready";
        NOTE_ASKS = "Asks for new rights";
        CHANGES = "What is new";
        ADDONS_HINT = "Game modes that come with OpenTMF, still being built out: rules and track formats may change. Adding one puts its tools and choices into the game; normal races and records stay as they are. A track built for a mode runs without adding it.";
        EXAMPLE_TRACK = "Example track";
        EXAMPLE_GET = "Get";
        EXAMPLE_LOADING = "Loading…";
        EXAMPLE_HERE = "In your 3D tracks";
        EXAMPLE_FAILED = "The example track could not be loaded";

        SEC_SOURCES = "Index sources";
        SEC_ZIP = "Install from a ZIP file";

        NO_DATA_DIR = "The data folder could not be found, so there are no mods to show.";
        GAME_RUNNING = "The game is running. It takes over new mods and those you turn on when its mod menu is open (Insert). Updates and mods you turn off take effect at its next start; remove mods with the game closed.";
        PROFILE_ERR = "profile.json could not be read and was left untouched";
        BTN_CLOSE = "Close";

        ALL_SWITCH = "Horizon and external mods";
        ALL_HINT = "TM Vibrant Shaders is one of them. Your choices are kept. Takes effect at the next start of the game.";
        ALL_OFF = "Off";
        ALL_OFF_HINT = "Horizon and external mods are switched off above the tiles, so the game does not load this one.";
        MOD_MENU = "Menu in the game";
        MOD_MENU_ON = "Menu in the game: on while a mod is on";
        MOD_MENU_HINT = "Opens with Insert: mods, add-ons and graphics while you play. Off keeps the game plain.";
        MOD_MENU_FORCED = "On as long as a mod or an add-on is switched on. It opens with Insert.";
        AUTO_UPDATE = "Update automatically";
        AUTO_UPDATE_HINT = "All installed mods, once at each start of the launcher and never while the game runs. New rights are asked for first.";
        AUTO_UPDATE_HORIZON = "TM Horizon updates the mods of this install.";

        BADGE_ON = "On";
        BADGE_OFF = "Off";
        BADGE_FAILED = "Failed";
        BADGE_RESTART = "Needs restart";
        RESTART_HINT = "Takes effect at the next start of the game.";

        KIND_NATIVE = "Native plugin";
        KIND_SCRIPT = "Script";
        KIND_SHADER = "Shader pack";
        BY = "by";
        RIGHTS = "Rights";
        NET_HOSTS = "Connects to:";
        NET_WHY = "Why:";
        NO_RIGHTS = "No special rights.";

        PERM_UI = "Draws its own windows and overlays in the game";
        PERM_SETTINGS = "Keeps its own settings";
        PERM_READ_GAME = "Reads what happens in the game (race, times, cars)";
        PERM_GAME_CONTROL = "Steers the game (starts tracks, replays and similar)";
        PERM_NETWORK = "Connects to the internet, only to the hosts named here";
        PERM_SHADER = "Changes the picture with shader passes";
        PERM_MENU = "Adds menu entries (reserved, no effect yet)";

        ENABLED = "On";
        DISABLED = "Off";
        NETWORK = "Network access";
        BTN_UPDATE = "Update to";
        BTN_REMOVE = "Remove";
        BTN_AGAIN = "Check again";
        FAILED_HINT = "Update OpenTMF or this mod. If that does not help, remove the mod.";
        BTN_INSTALL = "Install";
        BTN_REFRESH = "Refresh list";
        BTN_ADD = "Add";
        BTN_REMOVE_SOURCE = "Remove";
        BTN_TURN_ON = "Turn on";
        BTN_ALLOW = "Allow and update";
        BTN_KEEP = "Keep the installed version";
        BTN_SHOW = "Show";
        BTN_CANCEL = "Cancel";
        BTN_REMOVE_CONFIRM = "Remove it";
        NEEDS_HOST = "Needs OpenTMF";
        NEEDS_HOST_SUFFIX = "or newer";
        ONLY_GAME_CLOSED = "Only with the game closed";
        UPDATE_WAITS = "The running game keeps the old version until its next start";
        NOTE_WAITS = "Updated at next start";
        WAITS = "Version %1 is installed and is used from the next start of the game.";

        CONFIRM_ENABLE = "Turn this mod on? It runs inside the game with these rights:";
        CONFIRM_ENABLE_NATIVE = "A native plugin is program code from its author and runs with the rights of the game. Rights are a promise of the plugin, not a lock.";
        ASK_RIGHTS = "This update asks for rights the installed version does not have. Update to";
        ASK_BANNER = "An update of a mod asks for new rights.";
        PERM_HOST = "Connects to";
        CONFIRM_REMOVE = "Remove this mod? Its folder is deleted. The previous version, if any, stays in a hidden folder.";
        ALSO_DELETE_DATA = "Also delete its settings and data";

        INDEX_NOT_LOADED = "Press \"Refresh list\" under \"Manage\" to see mods you can install.";
        INDEX_LOADING = "Reading the index…";
        INSTALL_NOTE = "A mod you install starts switched off; you see its rights before you turn it on.";
        WORKING = "Working on";

        SOURCES_HINT = "The TM Horizon hub is built in. Extra index URLs (https:// or file://) are not signed: only add indexes you trust, their mods run inside the game.";
        SOURCES_EMPTY = "No extra index source.";
        HUB_NAME = "TM Horizon hub";
        HUB_NOTE = "Signed index of hub.tm-horizon.com; the packages come from the GitHub releases of their authors.";
        SOURCE_PLACEHOLDER = "https://…/index.json";

        ZIP_WARNING = "Warning: a native plugin from a ZIP is foreign program code that runs with the rights of the game. Only install ZIPs from people you trust.";
        ZIP_PLACEHOLDER = "Path of the ZIP file, e.g. C:\\Downloads\\my-mod.zip";
        ZIP_HINT = "Same checks as for the index (no .., no links, plugin.json at the root), but there is no checksum to compare.";
        BTN_ZIP = "Install ZIP…";
        BTN_ZIP_CONFIRM = "I trust it, install";
    }

    pub fn perm(p: &str) -> Option<&'static str> {
        Some(match p {
            "ui" => PERM_UI(),
            "settings" => PERM_SETTINGS(),
            "read-game" => PERM_READ_GAME(),
            "game-control" => PERM_GAME_CONTROL(),
            "network" => PERM_NETWORK(),
            "shader" => PERM_SHADER(),
            "menu" => PERM_MENU(),
            _ => return None,
        })
    }

    pub fn kind(k: &str) -> &str {
        match k {
            "native" => KIND_NATIVE(),
            "script" => KIND_SCRIPT(),
            "shader" => KIND_SHADER(),
            other => other,
        }
    }
}

/// The page of each add-on (`tmf_ui::addons`): what the client does, as its code says it.
pub mod agent {
    text! {
        SECTION = "Map-MCP (beta)";
        DOES = "A coding agent, for example Claude Code, builds Stadium tracks for you: normal ones for the original game, or tracks with the objects of OpenTMF. It places the blocks, drives the track, looks at it and checks it for falls and shortcuts.";
        READS = "It works in the folder you give it and reads your TrackMania installation. The launcher changes nothing in other programs, it only copies text.";
        STEP_FOLDER = "Create an empty folder for the tracks";
        FOLDER_HINT = "Folder for the tracks";
        STEP_TELL = "Tell your agent about the server";
        CLAUDE = "Claude Code, in a terminal";
        OTHERS = "Other agents, in their JSON file";
        BTN_COPY = "Copy";
        COPIED = "Copied";
        COPY_FAILED = "The text could not be copied.";
        STEP_ASK = "Ask for a track";
        ASK_FOR = "Build a Stadium track of about 40 seconds with a loop and two checkpoints, drive it and show me pictures.";
        BTN_GUIDE = "Open the guide";
        MISSING = "{file} is missing. It belongs next to the launcher; the complete package of OpenTMF contains it.";
    }
}

pub mod addon {
    text! {
        TURN_ON = "How to switch it on";
        KEYS = "Keys and controller";
        PLACES = "Where it works";
        SETTINGS = "Settings in the game";
        NO_SETTINGS = "None.";
        NO_KEYS = "No keys of its own.";

        IN_LAUNCHER = "Launcher";
        IN_LAUNCHER_TEXT = "Add it with the switch above. That puts its choices into the game.";
        ALONE = "Alone";
        SPLIT = "Split screen";
        SERVER = "Server";
        TRACK = "Track";
        PICK_ALONE = "Choose a track, tick it in the window \"Add-ons\" and press Start.";
        PICK_SPLIT = "Party Play, Split screen: tick it in the field \"Add-ons\".";
        PICK_SERVER = "Tick it when the game is set up: here on the page \"Servers\" or in the game. The server decides for everybody.";
        PICK_TRACK = "A track built for it switches it on by itself, even when it is not added here.";
        NO_RECORD = "Races with it do not count as records.";
        YES = "Yes.";
        KEYBOARD = "Keyboard";
        KEYBOARD_SHARED = "Shared keyboard";
        MOUSE = "Mouse";
        CONTROLLER = "Controller";

        KART_1 = "Drive through an item box and your empty hand gets an item: Green, Triple, Red or Blue Hubcap, Banana Peel, Star, Turbo or Bomb, and five extra items if you switch them on. The further behind you are, the more it helps you to catch up.";
        KART_2 = "On a track without boxes the checkpoints give the items. The track editor gets tools for item boxes and rows of them.";
        KART_KEYBOARD = "Q uses the item. If you gave Q another job it is X, then the key left of the right Shift key.";
        KART_SHARED = "Q for the player on W A S D, the key left of the right Shift key for the one on the arrows.";
        KART_PAD = "LB uses the item. If you gave LB another job it is RB, then Back.";
        KART_WHICH = "Which items";
        KART_WHICH_TEXT = "Each one on or off.";
        KART_TIME = "Box returns after";
        KART_TIME_TEXT = "2, 5, 10, 20 or 30 seconds. At first 5.";
        KART_AT = "Item boxes at";
        KART_AT_TEXT = "Every checkpoint, every second or every third one, on tracks without boxes of their own.";

        PORTAL_1 = "Place two portals on road or walls. What drives in at one comes out at the other. You also fall into one that lies in the floor while your car stands still or lies on its roof or side.";
        PORTAL_2 = "The crosshair shows both portals in your colours: a half is filled while that portal stands, and it turns pale where none fits. On a track with portals of its own you place none. The track editor gets a tool for them.";
        PORTAL_AIM = "Aim";
        PORTAL_AIM_TEXT = "Look around with the mouse or the right stick; the portal goes where the crosshair points.";
        PORTAL_MOUSE = "The left button places the first portal, the right button the second.";
        PORTAL_PAD = "LB places the first portal, RB the second, unless you gave them another job.";
        PORTAL_ZOOM = "Zoom";
        PORTAL_ZOOM_TEXT = "Hold C to see three times closer while aiming with the mouse. Not while somebody drives with W A S D on a shared keyboard.";
        PORTAL_SPLIT = "Yes, everybody has two portals. The mouse belongs to the player on the keyboard, on a shared one to W A S D; the other one there needs a controller to aim.";
        PORTAL_SERVER = "Yes, everybody has two portals.";
        PORTAL_REACH = "Reach";
        PORTAL_REACH_TEXT = "How far away you can place one: unlimited, 50, 100 or 200 m. At first unlimited.";
        PORTAL_OWN = "Only own portals";
        PORTAL_OWN_TEXT = "You go only through your own portals and those of the track. In split screen and on servers. At first off.";

        COOP_1 = "Tracks with plates, gates and meeting points: a plate opens gates while a car stands on it or for good, and a meeting point waits until everybody is there. The race counts when all have finished.";
        COOP_2 = "The OpenTMF editor has the tools to build such tracks.";
        COOP_ALONE = "A track that needs a second player can be driven alone too, but then all its gates are open.";
        COOP_SERVER = "Yes, except in Time Attack and without fire and water.";
        COOP_FIRE = "Fire and water";
        COOP_FIRE_TEXT = "Players 1 and 3 are fire, 2 and 4 water; on the wrong half of a divided field a car slows down. In split screen only. At first off.";
        COOP_HELP = "Way opens after";
        COOP_HELP_TEXT = "After 1, 3, 5 or 10 respawns without getting on, or never. At first 3.";

        MOVE_1 = "Tracks with sliding, rolling and iris gates, platforms that lift or carry the car, jump plates, and switches that ask for speed, cars, checkpoints or time.";
        MOVE_2 = "The OpenTMF editor has the tools to build such tracks.";
        MOVE_ON = "Add it with the switch above. An example track with one of everything is then among your own tracks.";
        MOVE_SERVER = "Yes, if the server allows moving parts.";

        SEAT_1 = "Camera 3 shows the race from the driver's seat, and you can turn your head. When you let go, the view returns to the front.";
        SEAT_ON = "Add it with the switch above. It is then on in every race; there is nothing to choose before the start. It changes only the view, so records count.";
        SEAT_KEYBOARD = "3 switches to camera 3.";
        SEAT_MOUSE = "Move it to look around.";
        SEAT_PAD = "Look around with the right stick. Press it to go through the cameras, unless you changed that button.";
        SEAT_SPLIT = "Yes. The mouse belongs to the player on the keyboard, on a shared one to W A S D; the other one there needs a controller to look around.";

        MODEL_1 = "Turn a 3D model (.glb) into a race track: import it, set its size and surfaces and place start, checkpoints and finish. Tracks others shared with you (.otm3d) can be imported too.";
        MODEL_PLACE = "Game";
        MODEL_ON = "In the game open Editors, 3D Tracks. There you import, change, race and share your tracks.";
        MODEL_CAMERA = "Camera in the editor";
        MODEL_CAMERA_TEXT = "W A S D or the arrows move, the right mouse button turns, Alt and the left button drag the track, the wheel zooms. Esc goes back.";
        MODEL_ALONE = "Yes. Best time and ghost are kept apart from the records of the game.";
        MODEL_SPLIT = "Yes, for up to four players: set the number under Players in 3D Tracks. Also in a cup.";
        MODEL_SERVER = "Yes, if the server allows 3D tracks.";
        MODEL_PLAYERS = "Players";
        MODEL_PLAYERS_TEXT = "1 to 4, for races started in 3D Tracks.";
        MODEL_TRACK = "For each track";
        MODEL_TRACK_TEXT = "Scale, surfaces, laps, which items come out of its boxes and whether cars hit each other.";

        HIT_1 = "Cars touch and push each other instead of driving through one another. That begins once they have driven apart after the start.";
        HIT_ALONE = "No, it needs a second car.";
        HIT_BOUNCE = "Bounce";
        HIT_BOUNCE_TEXT = "How hard cars bounce off each other: none, normal or strong. At first normal.";
        HIT_SPIN = "Spin";
        HIT_SPIN_TEXT = "How much a hit turns the car: none, normal or strong. At first normal.";

        BALL_1 = "Push the big ball into the goal of the others. Players 1 and 3 are blue, 2 and 4 orange.";
        BALL_2 = "It needs a track with a pitch. Two come with it: a small arena for up to 3 against 3 and a large one for 5 against 5. In the OpenTMF editor one click places either on level ground.";
        BALL_3 = "Cars hit each other. Holding the boost empties the tank; the plates in the ground fill it, small ones a little and the six large ones all of it.";
        BALL_4 = "Jump, jump again in the air, tilt the nose up and boost: that way the car flies to a high ball. A car on its roof gets up by itself, or at once with a jump.";
        BALL_5 = "Goals, assists, saves and shots on goal give points, with a table at the end. The clock stands from a goal to the next kickoff.";
        BALL_KEYBOARD = "Q boosts while held, E jumps. In the air Brake and Accelerate tilt the nose up and down and steering turns the car; with E held after the second jump it rolls.";
        BALL_SHARED = "W A S D: Q boosts, Space jumps. Arrows: Num 1 or the key left of the right Shift key boosts, Num 2 or the key left of that one jumps.";
        BALL_PAD = "LB boosts while held, RB jumps, the left stick tilts and turns the car in the air.";
        BALL_ALONE = "Yes, for practice.";
        BALL_TIME = "Match lasts";
        BALL_TIME_TEXT = "3, 5 or 10 minutes, or without end. At first 5. After a draw the next goal wins.";
        BALL_GOALS = "Goals to win";
        BALL_GOALS_TEXT = "So many goals end the match at once. At first unlimited.";
        BALL_ARENA = "Arena";
        BALL_ARENA_TEXT = "On a server: the small or the large arena for every match, or the one that fits the number of players. At first that.";
    }

    pub type Pairs = Vec<(&'static str, &'static str)>;

    /// Names on the left are those of the game's own menu where it has the thing.
    pub struct Page {
        pub does: Vec<&'static str>,
        pub turn_on: Pairs,
        pub keys: Pairs,
        pub places: Pairs,
        pub settings: Pairs,
    }

    /// `None` for an add-on without a page; a test keeps that from happening.
    pub fn page(id: &str) -> Option<Page> {
        let launcher = (IN_LAUNCHER(), IN_LAUNCHER_TEXT());
        let (alone, split, server, track) =
            ((ALONE(), PICK_ALONE()), (SPLIT(), PICK_SPLIT()), (SERVER(), PICK_SERVER()), (TRACK(), PICK_TRACK()));
        Some(match id {
            "kart" => Page {
                does: vec![KART_1(), KART_2(), NO_RECORD()],
                turn_on: vec![launcher, alone, split, server, track],
                keys: vec![(KEYBOARD(), KART_KEYBOARD()), (KEYBOARD_SHARED(), KART_SHARED()), (CONTROLLER(), KART_PAD())],
                places: vec![(ALONE(), YES()), (SPLIT(), YES()), (SERVER(), YES())],
                settings: vec![(KART_WHICH(), KART_WHICH_TEXT()), (KART_TIME(), KART_TIME_TEXT()), (KART_AT(), KART_AT_TEXT())],
            },
            "portal" => Page {
                does: vec![PORTAL_1(), PORTAL_2(), NO_RECORD()],
                turn_on: vec![launcher, alone, split, server, track],
                keys: vec![
                    (PORTAL_AIM(), PORTAL_AIM_TEXT()),
                    (MOUSE(), PORTAL_MOUSE()),
                    (CONTROLLER(), PORTAL_PAD()),
                    (PORTAL_ZOOM(), PORTAL_ZOOM_TEXT()),
                ],
                places: vec![(ALONE(), YES()), (SPLIT(), PORTAL_SPLIT()), (SERVER(), PORTAL_SERVER())],
                settings: vec![(PORTAL_REACH(), PORTAL_REACH_TEXT()), (PORTAL_OWN(), PORTAL_OWN_TEXT())],
            },
            "coop" => Page {
                does: vec![COOP_1(), COOP_2(), NO_RECORD()],
                turn_on: vec![launcher, split, server, track],
                keys: Vec::new(),
                places: vec![(ALONE(), COOP_ALONE()), (SPLIT(), YES()), (SERVER(), COOP_SERVER())],
                settings: vec![(COOP_FIRE(), COOP_FIRE_TEXT()), (COOP_HELP(), COOP_HELP_TEXT())],
            },
            "machines" => Page {
                does: vec![MOVE_1(), MOVE_2(), NO_RECORD()],
                turn_on: vec![(IN_LAUNCHER(), MOVE_ON()), track],
                keys: Vec::new(),
                places: vec![(ALONE(), YES()), (SPLIT(), YES()), (SERVER(), MOVE_SERVER())],
                settings: Vec::new(),
            },
            "firstperson" => Page {
                does: vec![SEAT_1()],
                turn_on: vec![(IN_LAUNCHER(), SEAT_ON())],
                keys: vec![(KEYBOARD(), SEAT_KEYBOARD()), (MOUSE(), SEAT_MOUSE()), (CONTROLLER(), SEAT_PAD())],
                places: vec![(ALONE(), YES()), (SPLIT(), SEAT_SPLIT()), (SERVER(), YES())],
                settings: Vec::new(),
            },
            "track3d" => Page {
                does: vec![MODEL_1()],
                turn_on: vec![launcher, (MODEL_PLACE(), MODEL_ON())],
                keys: vec![(MODEL_CAMERA(), MODEL_CAMERA_TEXT())],
                places: vec![(ALONE(), MODEL_ALONE()), (SPLIT(), MODEL_SPLIT()), (SERVER(), MODEL_SERVER())],
                settings: vec![(MODEL_PLAYERS(), MODEL_PLAYERS_TEXT()), (MODEL_TRACK(), MODEL_TRACK_TEXT())],
            },
            "collision" => Page {
                does: vec![HIT_1(), NO_RECORD()],
                turn_on: vec![launcher, split, server, track],
                keys: Vec::new(),
                places: vec![(ALONE(), HIT_ALONE()), (SPLIT(), YES()), (SERVER(), YES())],
                settings: vec![(HIT_BOUNCE(), HIT_BOUNCE_TEXT()), (HIT_SPIN(), HIT_SPIN_TEXT())],
            },
            "football" => Page {
                does: vec![BALL_1(), BALL_2(), BALL_3(), BALL_4(), BALL_5(), NO_RECORD()],
                turn_on: vec![launcher, alone, split, server, track],
                keys: vec![(KEYBOARD(), BALL_KEYBOARD()), (KEYBOARD_SHARED(), BALL_SHARED()), (CONTROLLER(), BALL_PAD())],
                places: vec![(ALONE(), BALL_ALONE()), (SPLIT(), YES()), (SERVER(), YES())],
                settings: vec![(BALL_TIME(), BALL_TIME_TEXT()), (BALL_GOALS(), BALL_GOALS_TEXT()), (BALL_ARENA(), BALL_ARENA_TEXT())],
            },
            _ => return None,
        })
    }
}
