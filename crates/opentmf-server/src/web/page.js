"use strict";
// Names of players and tracks come from strangers: they only ever go in as text.

const $ = (id) => document.getElementById(id);
const MODES = ["items", "collision", "portal", "coop"];
let token = null;
let settings = null;
let tracks = [];
let verdict = null;
let dirty = false;
let timer = 0;
let asked = 0;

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
  clearInterval(timer);
  if (token) {
    timer = setInterval(() => refresh().catch((e) => note(e.message)), 3000);
    run(load)();
  } else {
    $("state").textContent = "";
  }
}

function field(key) {
  const path = key.split(".");
  const last = path.pop();
  return [path.reduce((o, k) => o[k], settings), last];
}

function fill() {
  for (const e of document.querySelectorAll("[data-key]")) {
    const [o, k] = field(e.dataset.key);
    if (e.type === "checkbox") e.checked = o[k];
    else e.value = o[k] === null ? "" : o[k];
  }
  $("points").value = settings.game.points.join(", ");
  $("password").value = "";
  $("no-password").checked = !settings.has_password;
}

function changed() {
  dirty = true;
  run(judge)();
}

// The server says what fits together; the page only shows it.
async function judge() {
  const mine = ++asked;
  const v = await post("check", JSON.stringify({ settings, points: $("points").value }));
  if (mine !== asked) return;
  verdict = v;
  drawCards();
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
  $("modes").replaceChildren(...verdict.modes.map(([id, name]) => box(name, settings.modes[id], (on) => { settings.modes[id] = on; changed(); })));
  // The focus would be lost with every answer of the server.
  const focus = document.activeElement?.dataset.knob;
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
    d.append(head);
    if (!a.on) return d;
    const f = el("div", undefined, "fields");
    if (a.id === "items") f.append(itemList());
    f.append(...a.knobs.map((k) => knob(a.id, k)));
    d.append(f);
    return d;
  }));
  if (focus) document.querySelector("[data-knob=\"" + focus + "\"]")?.focus();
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
    const li = el("li");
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
    const needs = MODES.filter((m) => t.needs[m]).map((m) => names[m]);
    if (t.model) needs.push("3D Tracks");
    li.append(c, el("span", t.title || t.uid, "name"));
    if (t.current) li.append(el("small", "running now"));
    if (needs.length) li.append(el("small", "needs " + needs.join(", ")));
    if (t.credit) li.append(el("small", t.credit));
    const missing = verdict.missing[t.sha256];
    if (missing) li.append(el("small", "not allowed here: " + missing.join(", "), "warn"));
    li.append(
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
  settings = (await ask({ do: "settings" })).settings;
  dirty = false;
  fill();
  await loadTracks();
  await refresh();
}

const PHASES = { lobby: "in the lobby", loading: "loading", countdown: "starting", race: "racing", results: "results", over: "over" };

async function refresh() {
  const s = await ask({ do: "status" });
  const online = s.players.filter((p) => p.online);
  $("title").textContent = s.name || "OpenTMF server";
  $("state").textContent = online.length + " of " + s.max_players + " players, " + (PHASES[s.phase] || s.phase)
    + (s.races > 1 ? ", race " + s.race + " of " + s.races : "") + ", UDP port " + s.port
    + (s.checks_times ? ", times are driven again" : "");
  $("log").textContent = s.log.join("\n");
  $("players").replaceChildren(...(s.players.length ? s.players.map((p) => {
    const li = el("li");
    li.append(el("span", p.name, "name"), el("small", p.short_id), el("small", p.online ? p.ping_ms + " ms" : "away"), el("small", p.points + " points"));
    if (p.ready) li.append(el("small", "ready"));
    if (p.role !== "owner") {
      li.append(
        button("Kick", run(() => ask({ do: "kick", player: p.player }).then(refresh))),
        button("Ban", run(async () => { if (confirm("Ban " + p.name + "?")) { await ask({ do: "ban", id: p.id }); await refresh(); } })),
      );
    }
    return li;
  }) : [el("li", "Nobody is here yet.")]));
}

async function loadPeople() {
  const { people } = await ask({ do: "people" });
  const act = (request) => run(async () => { await ask(request); await loadPeople(); });
  $("people").replaceChildren(...people.map((p) => {
    const li = el("li");
    li.append(el("span", p.name || "(no name)", "name"), el("small", p.short_id), el("small", p.role));
    li.append(p.friend ? button("Not a friend", act({ do: "disallow", id: p.id })) : button("Friend", act({ do: "allow", id: p.id })));
    if (p.role === "banned") li.append(button("Lift the ban", act({ do: "unban", id: p.id })));
    if (p.role === "player") li.append(button("Make admin", act({ do: "set_role", id: p.id, role: "admin" })));
    if (p.role === "admin") li.append(button("No longer admin", act({ do: "set_role", id: p.id, role: "player" })));
    return li;
  }));
}

async function save() {
  await judge();
  if (verdict.problem) throw new Error(verdict.problem);
  const s = structuredClone(settings);
  s.game.points = verdict.points;
  s.has_password = false;
  s.password = $("no-password").checked ? "" : ($("password").value || null);
  await ask({ do: "change_settings", settings: s });
  dirty = false;
  await load();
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
$("points").addEventListener("change", changed);
$("password").addEventListener("input", () => { dirty = true; if ($("password").value) $("no-password").checked = false; });
$("no-password").addEventListener("change", () => { dirty = true; });
$("people").closest("details").addEventListener("toggle", (e) => { if (e.target.open) run(loadPeople)(); });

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
$("start").addEventListener("click", run(async () => {
  await save();
  await ask({ do: "choose", game: settings.game });
  await ask({ do: "start" });
  await refresh();
}));
$("next").addEventListener("click", run(() => ask({ do: "next" }).then(refresh)));
$("end").addEventListener("click", run(() => ask({ do: "end" }).then(refresh)));
$("stop").addEventListener("click", run(async () => {
  if (!confirm("Stop the server? All players are sent away, and this page ends with it.")) return;
  await ask({ do: "stop" });
  show(null);
  note("The server has stopped.");
}));
$("files").addEventListener("change", run(async () => {
  const files = [...$("files").files];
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
}));
addEventListener("beforeunload", (e) => { if (dirty && token) e.preventDefault(); });

fetch("session", { credentials: "same-origin" }).then((r) => r.json()).then((s) => show(s.token)).catch(() => note("The server does not answer."));
