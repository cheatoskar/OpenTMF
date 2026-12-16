//! Script step `crawl:<file>`: clicks every target of every reachable page with pointer events at its centre and
//! writes what each click did (a request, another page, a change of the page, or nothing). Requests are recorded,
//! never carried out. Runtime texts that are not catalogue msgids are listed too.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::Path;

use tmf_menu::interact::{Input, Key};

use super::{Catalog, MenuFront, Request};

const MAX_DEPTH: usize = 7;

impl MenuFront {
    pub(super) fn crawl(&mut self, out: &Path, catalog: &Catalog) -> Vec<Request> {
        let mut report = String::new();
        let mut texts: BTreeSet<(String, String)> = BTreeSet::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<Vec<String>> = VecDeque::new();
        self.probe_reset(catalog);
        seen.insert(self.page_key());
        queue.push_back(Vec::new());
        let (mut pages, mut clicks) = (0, 0);
        while let Some(path) = queue.pop_front() {
            self.probe_reset(catalog);
            if let Err(e) = self.probe_walk(&path, catalog) {
                let _ = writeln!(report, "\n## {} -> path broken: {e}", path.join(" > "));
                continue;
            }
            pages += 1;
            let key = self.page_key();
            self.collect_texts(&mut texts);
            let _ = writeln!(report, "\n## {key}\npath: {}", if path.is_empty() { "-".into() } else { path.join(" > ") });
            let mut ids: Vec<(String, bool, [f32; 2])> = Vec::new();
            let mut bases = HashSet::new();
            let vp = self.viewport();
            for t in &self.state.targets {
                let base = grid_base(&t.id);
                if bases.insert(base) {
                    let r = t.rect;
                    let p = vp.px((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
                    ids.push((t.id.clone(), t.enabled, [p[0] / vp.w, p[1] / vp.h]));
                }
            }
            for (id, enabled, at) in ids {
                let id_at = format!("{id} @{:.3},{:.3}", at[0], at[1]);
                if !enabled {
                    let _ = writeln!(report, "- {id_at}: disabled");
                    continue;
                }
                self.probe_reset(catalog);
                if self.probe_walk(&path, catalog).is_err() {
                    let _ = writeln!(report, "- {id_at}: path broken");
                    continue;
                }
                let before = self.fingerprint();
                self.probe_unbound = false;
                clicks += 1;
                let outcome = match self.probe_click(&id, catalog) {
                    Err(e) => e,
                    Ok(reqs) if !reqs.is_empty() => {
                        let r: Vec<String> = reqs.iter().map(|r| short(&format!("{r:?}"))).collect();
                        format!("request {}", r.join(", "))
                    }
                    Ok(_) => {
                        let after = self.page_key();
                        if self.fingerprint() == before {
                            if self.probe_unbound { "DEAD (not bound in the client)".into() } else { "DEAD (no change)".into() }
                        } else if after != key {
                            self.collect_texts(&mut texts);
                            if seen.insert(after.clone()) && path.len() < MAX_DEPTH {
                                let mut p = path.clone();
                                p.push(id.clone());
                                queue.push_back(p);
                            }
                            format!("opens {after}")
                        } else {
                            self.collect_texts(&mut texts);
                            "changes the page".into()
                        }
                    }
                };
                let _ = writeln!(report, "- {id_at}: {outcome}");
            }
        }
        let cat = self.data.as_ref().map(|d| &d.set.assets.catalog);
        let _ = writeln!(report, "\n## Runtime texts that are not catalogue msgids");
        for (k, v) in &texts {
            if cat.is_some_and(|c| !c.knows(v)) && v.chars().any(char::is_alphabetic) {
                let _ = writeln!(report, "- {k} = {v:?}");
            }
        }
        let _ = writeln!(report, "\n{pages} pages, {clicks} clicks");
        if let Err(e) = std::fs::write(out, report) {
            eprintln!("crawl: {}: {e}", out.display());
        }
        self.probe_reset(catalog);
        vec![Request::Quit]
    }

    fn probe_reset(&mut self, catalog: &Catalog) {
        for _ in 0..12 {
            let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
            if self.nav.stack.len() <= 1 && !modal {
                break;
            }
            let _ = self.input(Input::Key(Key::Back), catalog);
        }
        if self.nav.stack.len() > 1 {
            self.nav.stack.truncate(1);
        }
        self.campaign = 0;
        self.group = 0;
        self.solo_mode = None;
        self.modes_open = false;
        self.hotseat_pick = false;
        self.paint_editor = false;
        self.browse_edit = false;
        self.browse_dir = None;
        self.replay_dir = None;
        self.video_message = false;
        self.video_wait = None;
        self.build(catalog);
    }

    fn probe_walk(&mut self, path: &[String], catalog: &Catalog) -> Result<(), String> {
        for id in path {
            self.probe_click(id, catalog)?;
        }
        Ok(())
    }

    /// Pointer move, press and release at the centre of target `id`.
    fn probe_click(&mut self, id: &str, catalog: &Catalog) -> Result<Vec<Request>, String> {
        let Some(t) = self.state.targets.iter().find(|t| t.id == id) else { return Err(format!("{id} missing")) };
        let r = t.rect;
        let p = self.viewport().px((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
        let _ = self.input(Input::PointerMove(p), catalog);
        let hover = self.state.hover.and_then(|h| self.state.targets.get(h)).map(|t| t.id.clone());
        if hover.as_deref() != Some(id) {
            return Err(format!("NOT CLICKABLE: centre hits {}", hover.unwrap_or_else(|| "nothing".into())));
        }
        let mut reqs = self.input(Input::PointerDown(p), catalog);
        reqs.extend(self.input(Input::PointerUp(p), catalog));
        Ok(reqs)
    }

    /// Frame stack, dialog and the target ids with grid indices folded.
    fn page_key(&self) -> String {
        let modal = self.screen.as_ref().and_then(|s| s.runtime.modal.clone()).unwrap_or_default();
        let ids: BTreeSet<String> = self.state.targets.iter().map(|t| grid_base(&t.id)).collect();
        let ids: Vec<String> = ids.into_iter().collect();
        format!("{} [{modal}] {{{}}}", self.nav.stack.join(">"), ids.join(" "))
    }

    fn fingerprint(&self) -> String {
        let Some(s) = self.screen.as_ref() else { return String::new() };
        let rt = &s.runtime;
        let sorted = |it: &mut dyn Iterator<Item = String>| -> String {
            let v: BTreeSet<String> = it.collect();
            v.into_iter().collect::<Vec<_>>().join("|")
        };
        let mut f = format!("{}\n{:?}\n", self.nav.stack.join(">"), rt.modal);
        f += &sorted(&mut rt.texts.iter().map(|(k, v)| format!("{k}={v}")));
        f += &sorted(&mut rt.hidden.iter().cloned());
        f += &sorted(&mut rt.selected.iter().cloned());
        f += &sorted(&mut rt.disabled.iter().cloned());
        f += &sorted(&mut rt.images.iter().map(|(k, v)| format!("{k}={v}")));
        f += &sorted(&mut rt.sliders.iter().map(|(k, v)| format!("{k}={v:.3}")));
        f += &sorted(&mut rt.icons.iter().map(|(k, v)| format!("{k}={v}")));
        f += &sorted(&mut rt.list_rows.iter().map(|(k, v)| format!("{k}={v:?}")));
        f += &format!("{}", s.root.children.len());
        f += &sorted(&mut self.state.targets.iter().map(|t| format!("{}{}", t.id, t.enabled)));
        f
    }

    fn collect_texts(&self, out: &mut BTreeSet<(String, String)>) {
        let Some(s) = self.screen.as_ref() else { return };
        let frame = self.nav.current();
        for (k, v) in &s.runtime.texts {
            if !s.runtime.literal.contains(k) && !v.is_empty() && !k.ends_with("EnumNat1") && !k.contains("Enum") {
                out.insert((format!("{frame} {k}"), v.clone()));
            }
        }
    }
}

/// `GridCards#3/ButtonRemove` -> `GridCards/ButtonRemove`.
fn grid_base(id: &str) -> String {
    match id.split_once('#') {
        Some((g, rest)) => match rest.split_once('/') {
            Some((_, inner)) => format!("{g}/{inner}"),
            None => g.to_string(),
        },
        None => id.to_string(),
    }
}

fn short(s: &str) -> String {
    if s.len() > 120 { format!("{}...", &s[..s.char_indices().nth(117).map_or(s.len(), |(i, _)| i)]) } else { s.to_string() }
}
