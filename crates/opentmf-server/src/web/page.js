"use strict";
// Names of players and tracks come from strangers: they only ever go in as text.

const $ = (id) => document.getElementById(id);
const MODES = ["items", "collision", "portal", "coop"];
const TABS = ["overview", "tracks", "game", "people", "settings", "log"];
const SESSIONS = [
  ["timeattack", "Time attack", "Everybody drives as often as they like until the time is up. The best time wins."],
  ["rounds", "Rounds", "All start together, points for every round."],
  ["cup", "Cup", "Several tracks one after the other from start places, the points add up."],
  ["coop", "Co-op", "Everybody solves the track together. What counts is the time of the last one."],
];
const ABOUT = {
  items: "Boxes on the track give things to drive faster or to stop others.",
  collision: "Cars hit each other instead of driving through.",
  portal: "Everybody places two portals. What drives in at one comes out at the other.",
  coop: "Plates open gates, and meeting points wait until everybody is there. The track has to be made for it.",
};
const PHASES = { lobby: "In the lobby", loading: "Players load the track", countdown: "Starting", race: "Racing", results: "Results", over: "The game is over" };
const PANELS = { live: false, records: false, track: false, vote: false, own: false, welcome: false, welcome_text: "" };
const LISTED = {
  "": ["off", ""], checking: ["being checked", ""], listed: ["shown", "good"], unreachable: ["port not reached", "warn"],
  refused: ["refused", "warn"], silent: ["no answer", "warn"],
};
let token = null;
let settings = null;
let tracks = [];
let verdict = null;
let status = null;
let statusAt = 0;
let lobby = null;
let last = null;
let dirty = false;
let timers = [];
let asked = 0;
let drawnPlayers = "";
const pictures = new Map();

function el(tag, text, cls) {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  if (cls) e.className = cls;
  return e;
}

function button(text, action, disabled) {
  const b = el("button", text);
  b.type = "button";
  b.disabled = !!disabled;
  b.addEventListener("click", action);
  return b;
}

function note(text) {
  $("note").textContent = text || "";
  $("note").hidden = !text;
}

async function post(path, body) {
  const headers = token ? { "X-OpenTMF-Token": token } : {};
  const r = await fetch(path, { method: "POST", headers, body, credentials: "same-origin" });
  if (r.status === 401 && token) {
    show(null);
    throw new Error("You are logged out.");
  }
  if (r.status === 429) throw new Error("Too many tries. Wait a minute.");
  if (r.status === 503) throw new Error("Another track is being sent. Try again in a moment.");
  if (!r.ok) throw new Error("The server refused this (" + r.status + ").");
  return r.json();
}

async function ask(request) {
  const reply = await post("api", JSON.stringify(request));
  if (reply.is === "error") throw new Error(reply.text);
  return reply;
}

function run(action) {
  return async () => {
    note("");
    try { await action(); } catch (e) { note(e.message); }
  };
}

function show(newToken) {
  token = newToken;
  $("login").hidden = !!token;
  $("manage").hidden = !token;
  $("logout").hidden = !token;
  timers.forEach(clearInterval);
  timers = [];
  if (token) {
    timers = [setInterval(() => refresh().catch((e) => note(e.message)), 3000), setInterval(drawTime, 250)];
    run(load)();
  } else {
    pictures.clear();
    $("state").textContent = "";
  }
}

function openTab(name) {
  for (const t of TABS) {
    const on = t === name;
    $("tab-" + t).setAttribute("aria-selected", on);
    $("tab-" + t).tabIndex = on ? 0 : -1;
    $("page-" + t).hidden = !on;
  }
  if (name === "people" && token) run(loadPeople)();
}

function field(key) {
  const path = key.split(".");
  const last = path.pop();
  return [path.reduce((o, k) => o[k], settings), last];
}

function fill() {
  for (const e of document.querySelectorAll("[data-key]")) {
    const [o, k] = field(e.dataset.key);
    if (e.type === "checkbox") e.checked = !!o[k];
    else e.value = o[k] ?? "";
  }
  $("points").value = settings.game.points.join(", ");
  $("password").value = "";
  $("no-password").checked = !settings.has_password;
}

function setDirty(on) {
  dirty = on;
  $("bar").hidden = !on;
}

function changed() {
  setDirty(true);
  run(judge)();
}

// The server says what fits together; the page only shows it.
async function judge() {
  const mine = ++asked;
  const v = await post("check", JSON.stringify({ settings, points: $("points").value }));
  if (mine !== asked) return;
  verdict = v;
  drawCards();
  drawSessions();
  drawModes();
  drawTracks();
  $("problem").textContent = v.problem || "";
  $("problem").hidden = !v.problem;
  $("start").disabled = $("save").disabled = !!v.problem;
}

function drawCards() {
  $("cards").replaceChildren(...verdict.cards.map((c) => {
    // A template only fills the fields in; the tracks stay as they were picked.
    const b = button(c.name, () => {
      const { pick, tracks: list } = settings.game;
      settings.game = { ...structuredClone(c.game), pick, tracks: list };
      for (const m of MODES) settings.modes[m] = settings.modes[m] || settings.game.modes[m];
      fill();
      changed();
    }, c.why);
    if (c.why) b.title = "Not possible: " + c.why;
    return b;
  }));
}

// Redrawn with every answer of the server, which would lose the focus.
function keepFocus(draw) {
  const focus = document.activeElement?.dataset.knob;
  draw();
  if (focus) document.querySelector("[data-knob=\"" + focus + "\"]")?.focus();
}

function drawSessions() {
  keepFocus(() => $("sessions").replaceChildren(...SESSIONS.map(([id, name, about]) => {
    const l = el("label");
    const r = el("input");
    Object.assign(r, { type: "radio", name: "session", checked: settings.game.session === id });
    r.dataset.knob = "session-" + id;
    r.addEventListener("change", () => { settings.game.session = id; changed(); });
    const text = el("span", name);
    text.append(el("small", about));
    l.append(r, text);
    return l;
  })));
}

function box(name, on, action) {
  const l = el("label");
  const c = el("input");
  c.type = "checkbox";
  c.checked = on;
  c.addEventListener("change", () => action(c.checked));
  l.append(c, " " + name);
  return l;
}

function drawModes() {
  keepFocus(() => {
    $("modes").replaceChildren(...verdict.modes.map(([id, name]) => {
      const l = box(name, settings.modes[id], (on) => { settings.modes[id] = on; changed(); });
      l.firstChild.dataset.knob = "allow-" + id;
      return l;
    }));
    const names = Object.fromEntries(verdict.modes);
    $("addons").replaceChildren(...verdict.addons.map((a) => {
      const d = el("div", undefined, "addon");
      const head = box(names[a.id], a.on, (on) => {
        settings.game.modes[a.id] = on;
        // An add-on that is played has to be allowed, too.
        if (on) settings.modes[a.id] = true;
        changed();
      });
      head.firstChild.dataset.knob = a.id;
      d.append(head, el("small", ABOUT[a.id] || ""));
      if (!a.on) return d;
      const f = el("div", undefined, "fields");
      if (a.id === "items") f.append(itemList());
      f.append(...a.knobs.map((k) => knob(a.id, k)));
      d.append(f);
      return d;
    }));
  });
}

function knob(mode, k) {
  const set = (v) => {
    const all = settings.game.options || {};
    settings.game.options = { ...all, [mode]: { ...all[mode], [k.key]: v } };
    changed();
  };
  const label = k.label + (k.hint ? " (" + k.hint + ")" : "");
  const id = mode + "." + k.key;
  if (!k.range) {
    const l = box(label, k.value === 1, set);
    l.firstChild.dataset.knob = id;
    return l;
  }
  if (k.words.length) {
    const l = el("label", label + " ");
    const s = el("select");
    s.append(...k.words.map((w) => Object.assign(el("option", w[0].toUpperCase() + w.slice(1)), { value: w })));
    s.value = k.words[k.value];
    s.dataset.knob = id;
    s.addEventListener("change", () => set(s.value));
    l.append(s);
    return l;
  }
  const [min, max] = k.range;
  const l = el("label", label + " ");
  const n = el("input");
  Object.assign(n, { type: "number", min, max, value: k.value });
  n.dataset.knob = id;
  n.addEventListener("change", () => set(Math.min(max, Math.max(min, Math.trunc(Number(n.value)) || 0))));
  l.append(n);
  return l;
}

function itemList() {
  const d = el("div", undefined, "items");
  d.append(...verdict.items.map(([word, name, on]) => {
    const l = box(name, on, (now) => {
      const left = verdict.items.filter((i) => (i[0] === word ? now : i[2])).map((i) => i[0]);
      // One always stays; all of them is no list.
      if (left.length) settings.game.items = left.length === verdict.items.length ? null : left.join(" ");
      changed();
    });
    l.firstChild.dataset.knob = "item-" + word;
    return l;
  }));
  return d;
}

// The same element again with every drawing, so that nothing is loaded twice. `place`: one element is in one place only.
function picture(track, place) {
  const frame = el("div", undefined, "picture");
  if (!track || track.model) return frame;
  const key = place + track.sha256;
  let img = pictures.get(key);
  if (!img) {
    img = el("img");
    Object.assign(img, { alt: "", loading: "lazy", src: "picture?track=" + track.sha256 });
    img.addEventListener("error", () => { img.hidden = true; });
    pictures.set(key, img);
  }
  frame.append(img);
  return frame;
}

function move(i, by) {
  const order = tracks.map((t) => t.sha256);
  [order[i], order[i + by]] = [order[i + by], order[i]];
  return run(async () => { await ask({ do: "order_tracks", sha256: order }); await loadTracks(); });
}

function drawTracks() {
  const game = settings.game;
  $("tracks-hint").textContent = tracks.length
    ? "Tick tracks to play only these; with none ticked all are played in turn."
    : "There is no track on the server yet.";
  const names = Object.fromEntries(verdict.modes);
  $("tracks").replaceChildren(...tracks.map((t, i) => {
    const li = el("li", undefined, t.current ? "current" : "");
    const c = el("input");
    c.type = "checkbox";
    c.checked = game.pick === "listed" && game.tracks.includes(t.sha256);
    c.setAttribute("aria-label", "Play " + t.title);
    c.addEventListener("change", () => {
      const list = game.pick === "listed" ? game.tracks.filter((s) => s !== t.sha256) : [];
      if (c.checked) list.push(t.sha256);
      game.tracks = list;
      game.pick = list.length ? "listed" : "in_turn";
      changed();
    });
    const about = [];
    if (t.current) about.push("on now");
    const needs = MODES.filter((m) => t.needs[m]).map((m) => names[m]);
    if (t.model) needs.push("3D Tracks");
    if (needs.length) about.push("needs " + needs.join(", "));
    if (t.credit) about.push(t.credit);
    const name = el("span", t.title || t.uid, "name");
    name.append(el("small", about.join(" · ")));
    const missing = verdict.missing[t.sha256];
    if (missing) name.append(el("small", "not allowed here: " + missing.join(", "), "warn"));
    li.append(c, picture(t, "list"), name,
      button("Up", i ? move(i, -1) : () => {}, !i),
      button("Down", i + 1 < tracks.length ? move(i, 1) : () => {}, i + 1 >= tracks.length),
      button("Remove", run(async () => {
        if (!confirm("Remove \"" + t.title + "\" from the server?")) return;
        await ask({ do: "remove_track", sha256: t.sha256 });
        await loadTracks();
      })),
    );
    return li;
  }));
}

async function loadTracks() {
  tracks = (await ask({ do: "tracks" })).tracks;
  const known = new Set(tracks.map((t) => t.sha256));
  const game = settings.game;
  game.tracks = game.tracks.filter((s) => known.has(s));
  if (game.pick === "listed" && !game.tracks.length) game.pick = "in_turn";
  await judge();
}

async function load() {
  // Left out when they are as usual.
  settings = { public: false, comment: "", player_names: "lan", chat: true, ballots: true, panels: { ...PANELS }, ...(await ask({ do: "settings" })).settings };
  setDirty(false);
  fill();
  await loadTracks();
  await refresh();
}

const two = (n) => String(n).padStart(2, "0");

function clock(ms) {
  const s = Math.floor(ms / 1000);
  return (s >= 3600 ? Math.floor(s / 3600) + ":" + two(Math.floor(s / 60) % 60) : Math.floor(s / 60)) + ":" + two(s % 60);
}

function size(bytes) {
  return bytes < 1e6 ? Math.round(bytes / 1e3) + " kB" : (bytes / 1e6).toFixed(bytes < 1e7 ? 1 : 0) + " MB";
}

function drawTime() {
  if (!status) return;
  const since = performance.now() - statusAt;
  let text = "";
  if (status.left_ms !== null) text = clock(Math.max(0, status.left_ms - since) + 999) + (status.phase === "countdown" ? " to the start" : " left");
  else if (status.race_ms !== null) text = clock(status.race_ms + since) + " since the start";
  $("now-time").textContent = text;
}

function titleOf(sha256) {
  return tracks.find((t) => t.sha256 === sha256)?.title;
}

function tile(name, value, cls) {
  const d = el("div", undefined, cls);
  d.append(el("dt", name), el("dd", value));
  return d;
}

async function refresh() {
  const [s, l, load] = await Promise.all([ask({ do: "status" }), ask({ do: "lobby" }), post("load")]);
  [status, statusAt, lobby] = [s, performance.now(), l.lobby];
  if (s.track && !titleOf(s.track)) await loadTracks();
  const online = s.players.filter((p) => p.online);
  $("title").textContent = s.name || "OpenTMF server";
  $("state").textContent = online.length + " of " + s.max_players + " players, UDP port " + s.port;

  const track = tracks.find((t) => t.sha256 === s.track);
  if ($("now-picture").dataset.track !== s.track) {
    const p = picture(track, "now");
    p.id = "now-picture";
    p.dataset.track = s.track;
    $("now-picture").replaceWith(p);
    for (const t of tracks) t.current = t.sha256 === s.track;
    if (verdict) drawTracks();
  }
  $("now-phase").textContent = (PHASES[s.phase] || s.phase) + (s.races > 1 && s.race ? ", race " + s.race + " of " + s.races : "");
  $("now-track").textContent = track ? track.title : "No track yet";
  const next = lobby.plan[lobby.played + 1];
  $("now-next").textContent = next ? "Next: " + (titleOf(next) || "another track") : "";
  drawTime();
  const waiting = s.phase === "lobby";
  const racing = ["loading", "countdown", "race"].includes(s.phase);
  $("go").hidden = !waiting;
  $("go").disabled = !s.track;
  $("next").disabled = !s.track;
  $("restart").hidden = $("end").hidden = !racing;
  $("end").disabled = s.phase !== "race";

  const now = { at: performance.now(), cpu: load.cpu_ms, received: s.received, sent: s.sent };
  const per = (key) => (last ? Math.max(0, now[key] - last[key]) / Math.max(1, now.at - last.at) : null);
  const cpu = per("cpu");
  const [inwards, outwards] = [per("received"), per("sent")];
  const rate = (v) => (v === null ? "…" : (v < 100 ? v.toFixed(1) : Math.round(v)) + " kB/s");
  const [list, cls] = settings.public && !s.listed ? ["no list is set", "warn"] : LISTED[s.listed] || [s.listed, ""];
  const hours = Math.floor(s.uptime_s / 3600);
  $("tiles").replaceChildren(
    tile("Players", online.length + " / " + s.max_players),
    tile("Processor", cpu === null ? "…" : Math.round(cpu * 100 / load.cores) + " %", cpu / load.cores > 0.8 ? "warn" : ""),
    tile("Memory", load.memory ? size(load.memory) : "unknown"),
    tile("From players", rate(inwards)),
    tile("To players", rate(outwards)),
    tile("Running for", (hours >= 48 ? Math.floor(hours / 24) + " days " + hours % 24 : hours) + " h " + Math.floor(s.uptime_s / 60) % 60 + " min"),
    tile("Public list", list, cls),
    tile("Times", s.checks_times ? "driven again" : "by the clock"),
  );
  last = now;
  $("log").textContent = s.log.join("\n");
  $("recent").textContent = s.log.slice(-6).join("\n") || "Nothing yet.";
  drawPlayers(s.players);
}

function drawPlayers(players) {
  const about = (p) => [p.role === "player" ? "" : p.role, p.online ? p.ping_ms + " ms" : "away", p.points + " points", p.ready ? "ready" : "", p.short_id].filter(Boolean).join(" · ");
  // Drawn anew only when somebody comes or goes: a button must not vanish under the finger.
  const now = JSON.stringify(players.map((p) => [p.player, p.id, p.name, p.role]));
  if (now === drawnPlayers) {
    for (const p of players) $("player-" + p.player).textContent = about(p);
    return;
  }
  drawnPlayers = now;
  $("players").replaceChildren(...(players.length ? players.map((p) => {
    const li = el("li");
    const name = el("span", p.name, "name");
    const line = el("small", about(p));
    line.id = "player-" + p.player;
    name.append(line);
    li.append(name);
    if (p.role !== "owner") {
      li.append(
        button("Kick", run(() => ask({ do: "kick", player: p.player }).then(refresh))),
        button("Ban", run(async () => { if (confirm("Ban " + p.name + "?")) { await ask({ do: "ban", id: p.id }); await refresh(); } })),
      );
    }
    return li;
  }) : [el("li", "Nobody is here yet.")]));
}

function options(select, list) {
  const old = select.value;
  select.replaceChildren(el("option", "Choose …"), ...list.map(([id, text]) => {
    const o = el("option", text);
    o.value = id;
    return o;
  }));
  select.firstChild.value = "";
  select.value = list.some(([id]) => id === old) ? old : "";
}

async function loadPeople() {
  const { people } = await ask({ do: "people" });
  const { players } = await ask({ do: "status" });
  const act = (request, sure) => run(async () => {
    if (sure && !confirm(sure)) return;
    await ask(request);
    await loadPeople();
  });
  const shown = (p) => (p.name || "(no name)") + " (" + p.short_id + ")";
  options($("old-key"), people.filter((p) => p.name && p.role !== "banned").map((p) => [p.id, shown(p)]));
  options($("new-key"), players.map((p) => [p.id, shown(p)]));
  $("people").replaceChildren(...(people.length ? people.map((p) => {
    const li = el("li");
    const name = el("span", p.name || "(no name)", "name");
    name.append(el("small", [p.role, p.friend ? "friend" : "", p.short_id].filter(Boolean).join(" · ")));
    li.append(name, p.friend ? button("Not a friend", act({ do: "disallow", id: p.id })) : button("Friend", act({ do: "allow", id: p.id })));
    if (p.role === "banned") li.append(button("Lift the ban", act({ do: "unban", id: p.id })));
    if (p.role === "player") li.append(button("Make admin", act({ do: "set_role", id: p.id, role: "admin" }, "Make " + shown(p) + " an admin? Admins can change everything but roles.")));
    if (p.role === "admin") li.append(button("No longer admin", act({ do: "set_role", id: p.id, role: "player" })));
    return li;
  }) : [el("li", "Nobody has been here yet.")]));
}

async function save() {
  await judge();
  if (verdict.problem) throw new Error(verdict.problem);
  const s = structuredClone(settings);
  s.game.points = verdict.points;
  s.has_password = false;
  s.password = $("no-password").checked ? "" : ($("password").value || null);
  await ask({ do: "change_settings", settings: s });
  await load();
}

async function upload(files) {
  const failed = [];
  $("progress").hidden = false;
  for (const [i, f] of files.entries()) {
    $("progress").value = i / files.length;
    try {
      const r = await post("upload?name=" + encodeURIComponent(f.name), f);
      if (r.is === "error") failed.push(f.name + ": " + r.text);
    } catch (e) {
      failed.push(f.name + ": " + e.message);
    }
  }
  $("progress").hidden = true;
  $("files").value = "";
  if (token) await loadTracks();
  if (failed.length) throw new Error(failed.join("\n"));
}

for (const [i, t] of TABS.entries()) {
  $("tab-" + t).addEventListener("click", () => openTab(t));
  $("tab-" + t).addEventListener("keydown", (e) => {
    const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!by) return;
    const to = TABS[(i + by + TABS.length) % TABS.length];
    openTab(to);
    $("tab-" + to).focus();
  });
}
for (const e of document.querySelectorAll("[data-key]")) {
  e.addEventListener("change", () => {
    const [o, k] = field(e.dataset.key);
    if (e.type === "checkbox") o[k] = e.checked;
    else if (e.type === "number") o[k] = e.value === "" ? (k === "laps" ? null : 0) : Math.trunc(Number(e.value));
    else o[k] = e.value;
    changed();
  });
}
$("public").addEventListener("change", () => {
  if ($("public").checked && !confirm("Show this server to everybody? Its internet address can then be seen by all players.")) {
    $("public").checked = settings.public = false;
  }
});
$("points").addEventListener("change", changed);
$("password").addEventListener("input", () => { setDirty(true); if ($("password").value) $("no-password").checked = false; });
$("no-password").addEventListener("change", () => setDirty(true));

$("login-form").addEventListener("submit", (e) => {
  e.preventDefault();
  note("");
  fetch("login", { method: "POST", body: $("code").value, credentials: "same-origin" }).then(async (r) => {
    $("code").value = "";
    if (r.ok) show((await r.json()).token);
    else note(r.status === 429 ? "Too many tries. Wait a minute." : "This code is wrong, used up or too old.");
  }).catch(() => note("The server does not answer."));
});
$("logout").addEventListener("click", run(async () => { await post("logout", ""); show(null); }));
$("save").addEventListener("click", run(save));
$("undo").addEventListener("click", run(load));
$("start").addEventListener("click", run(async () => {
  await save();
  await ask({ do: "choose", game: settings.game });
  if (status.phase === "lobby") await ask({ do: "start" });
  await refresh();
}));
$("go").addEventListener("click", run(() => ask({ do: "start" }).then(refresh)));
$("next").addEventListener("click", run(() => ask({ do: "next" }).then(refresh)));
$("restart").addEventListener("click", run(async () => {
  if (confirm("Restart the race? What was driven in it does not count.")) await ask({ do: "restart" }).then(refresh);
}));
$("end").addEventListener("click", run(() => ask({ do: "end" }).then(refresh)));
$("read").addEventListener("click", run(async () => {
  await ask({ do: "read_tracks" });
  // The folder is read beside the race; the log says what was found.
  await new Promise((done) => setTimeout(done, 1500));
  await loadTracks();
  await refresh();
}));
$("transfer").addEventListener("click", run(async () => {
  const [from, to] = [$("old-key"), $("new-key")];
  if (!from.value || !to.value) throw new Error("Choose both keys.");
  const names = [from, to].map((s) => s.selectedOptions[0].textContent);
  if (!confirm("Name and rights of " + names[0] + " go to " + names[1] + ". The old key loses them. Sure?")) return;
  await ask({ do: "transfer", from: from.value, to: to.value });
  await loadPeople();
}));
$("stop").addEventListener("click", run(async () => {
  if (!confirm("Stop the server? All players are sent away, and this page ends with it.")) return;
  await ask({ do: "stop" });
  setDirty(false);
  show(null);
  note("The server has stopped.");
}));
$("files").addEventListener("change", run(() => upload([...$("files").files])));
for (const kind of ["dragover", "dragleave", "drop"]) {
  $("drop").addEventListener(kind, (e) => {
    e.preventDefault();
    $("drop").classList.toggle("over", kind === "dragover");
    if (kind === "drop") run(() => upload([...e.dataTransfer.files]))();
  });
}
addEventListener("beforeunload", (e) => { if (dirty && token) e.preventDefault(); });

openTab("overview");
fetch("session", { credentials: "same-origin" }).then((r) => r.json()).then((s) => show(s.token)).catch(() => note("The server does not answer."));
