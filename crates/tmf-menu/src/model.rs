//! Resolved control tree: instances expanded (model + anchor children), external models loaded,
//! child locations accumulated.

use std::sync::Arc;

use crate::archive::{self, Archive, Library, Node, Value};
use crate::classes;

/// A node inside a loaded archive.
#[derive(Clone)]
pub struct NodeRef {
    pub archive: Arc<Archive>,
    pub index: u32,
}

impl NodeRef {
    pub fn node(&self) -> Option<&Node> {
        self.archive.node(self.index)
    }
}

/// One control with its absolute position.
#[derive(Clone)]
pub struct Item {
    pub class: u32,
    pub id: Option<String>,
    /// The node carrying the control's chunks (the model for an instance).
    pub node: NodeRef,
    /// Instance own data (anchors, instance id), if this control is an instance.
    pub instance: Option<NodeRef>,
    /// Absolute position of the control's origin (x right, y up, z depth).
    pub pos: [f32; 3],
    /// Accumulated 2x2 linear part of the child locations (scale).
    pub scale: [f32; 2],
    /// Quarter turns (counter-clockwise on screen) of the own location; icons are drawn turned.
    pub turn: u8,
    pub children: Vec<Item>,
    /// Cell layout of a `CControlGrid`.
    pub grid: Option<Grid>,
    /// Card model a `CGameControlGridCard` repeats per entry (see [`Item::fill_grid`]).
    pub template: Option<Box<Item>>,
    /// Fields of this copy that replace those of the data ([`Item::set_field`]).
    pub own: Vec<(&'static str, Value)>,
}

/// Cards that carry their own box sit this far below the grid's top edge in the original (measured: campaign tiles
/// 10 px and profile cards 9 px of 1364, from reference images; cards placed by their button do not). Not in file
/// lists, see [`Item::fill_grid_rows`].
const GRID_DROP: f32 = 0.0104;

/// Layout of a grid: cells run left to right, then top to bottom, from the grid's origin (its
/// top-left corner). The data stores the children at whole-number offsets (column, row); the
/// original places them one cell apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub rows: u32,
    pub cols: u32,
    /// Cell size in menu units.
    pub cell: [f32; 2],
}

impl Item {
    pub fn set_field(&mut self, name: &'static str, value: Value) {
        self.own.retain(|(n, _)| *n != name);
        self.own.push((name, value));
    }

    pub fn field(&self, name: &str) -> Option<&Value> {
        if let Some((_, v)) = self.own.iter().find(|(n, _)| *n == name) {
            return Some(v);
        }
        self.node.node().and_then(|n| n.get(name))
    }

    pub fn walk<'a>(&'a self, out: &mut Vec<&'a Item>) {
        out.push(self);
        for c in &self.children {
            c.walk(out);
        }
    }

    pub fn find(&self, id: &str) -> Option<&Item> {
        if self.id.as_deref() == Some(id) {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Item> {
        if self.id.as_deref() == Some(id) {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }

    /// Moves the control and its subtree.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.pos[0] += dx;
        self.pos[1] += dy;
        if let Some(t) = self.template.as_mut() {
            t.translate(dx, dy);
        }
        for c in &mut self.children {
            c.translate(dx, dy);
        }
    }

    /// Moves the subtree in depth (smaller z is drawn in front).
    pub fn shift_z(&mut self, dz: f32) {
        self.pos[2] += dz;
        if let Some(t) = self.template.as_mut() {
            t.shift_z(dz);
        }
        for c in &mut self.children {
            c.shift_z(dz);
        }
    }

    /// Union of the boxes of the subtree (menu space: min x, min y, max x, max y).
    pub fn extent(&self) -> Option<[f32; 4]> {
        let mut r: Option<[f32; 4]> = None;
        let mut add = |b: [f32; 4]| {
            r = Some(match r {
                None => b,
                Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
            })
        };
        if let Some(b) = self.field("box").and_then(Value::as_floats)
            && b[3] >= 0.0
            && b[4] >= 0.0
        {
            let (cx, cy) = (self.pos[0] + b[0], self.pos[1] + b[1]);
            add([cx - b[3], cy - b[4], cx + b[3], cy + b[4]]);
        }
        for c in &self.children {
            if let Some(e) = c.extent() {
                add(e);
            }
        }
        r
    }

    /// Bounds a card occupies in its grid cell: its own box, else its selection button (cards
    /// without a box: profile skins), else the union of its parts.
    pub fn card_bounds(&self) -> Option<[f32; 4]> {
        let own = |it: &Item| {
            let b = it.field("box").and_then(Value::as_floats)?;
            (b[3] >= 0.0 && b[4] >= 0.0).then(|| {
                let (cx, cy) = (it.pos[0] + b[0], it.pos[1] + b[1]);
                [cx - b[3], cy - b[4], cx + b[3], cy + b[4]]
            })
        };
        own(self)
            .or_else(|| self.children.iter().find(|c| c.id.as_deref() == Some("ButtonSelection")).and_then(own))
            .or_else(|| self.extent())
    }

    /// Card models of a grid card (the children of its card manager).
    pub fn card_models(&self) -> Vec<&str> {
        self.template.as_deref().map(|t| t.children.iter().filter_map(|c| c.id.as_deref()).collect()).unwrap_or_default()
    }

    /// Fills a grid card with `n` copies of the card model `model` (by id; the first model if
    /// `None`), one per cell from cell `first` on (ids `<grid id>#<i>`). Entries beyond the
    /// grid's cells are dropped. Returns the number placed.
    pub fn fill_grid(&mut self, n: usize, model: Option<&str>, first: usize) -> usize {
        self.fill_grid_models(&vec![model; n], first)
    }

    /// [`Item::fill_grid`] with a card model per entry.
    pub fn fill_grid_models(&mut self, models: &[Option<&str>], first: usize) -> usize {
        self.fill_cards(models, first, GRID_DROP)
    }

    /// [`Item::fill_grid_models`] for file lists (folder and file rows): the original starts every row at the grid's
    /// top edge on one pitch, whether its model is boxed (`ReplayDir`, `ClassicChallengeInfo`) or not (reference
    /// images 2026-12-05 233211 replays, 2026-12-06 190409 tracks).
    pub fn fill_grid_rows(&mut self, models: &[Option<&str>], first: usize) -> usize {
        self.fill_cards(models, first, 0.0)
    }

    fn fill_cards(&mut self, models: &[Option<&str>], first: usize, grid_drop: f32) -> usize {
        let Some(g) = self.grid else { return 0 };
        let Some(m) = self.template.as_deref() else { return 0 };
        let pick = |model: Option<&str>| {
            let t = match model {
                Some(id) => m.children.iter().find(|c| c.id.as_deref() == Some(id)),
                None => m.children.first(),
            };
            t.or(if m.children.is_empty() { Some(m) } else { None }).cloned()
        };
        let n = models.len().min(((g.rows * g.cols) as usize).saturating_sub(first));
        let base = self.id.clone().unwrap_or_default();
        // Cards start at the top-left of the grid box (menu x is mirrored: left = max x). Models
        // are stored at the grid origin, which differs for bottom-aligned grids (profile skins).
        let corner = self
            .field("box")
            .and_then(Value::as_floats)
            .map(|b| [self.pos[0] + b[0] + b[3], self.pos[1] + b[1] + b[4]]);
        let mut cards = Vec::with_capacity(n);
        for (i, model) in models.iter().take(n).enumerate() {
            let Some(mut c) = pick(*model) else { break };
            let cell = (first + i) as u32;
            let (col, row) = ((cell % g.cols.max(1)) as f32, (cell / g.cols.max(1)) as f32);
            let (dx, dy) = match (corner, c.card_bounds()) {
                (Some(k), Some(e)) => (k[0] - e[2], k[1] - e[3]),
                _ => (0.0, 0.0),
            };
            let boxed = c.field("box").and_then(Value::as_floats).is_some_and(|b| b[3] >= 0.0 && b[4] >= 0.0);
            let drop = if boxed { grid_drop } else { 0.0 };
            c.translate(dx - col * g.cell[0], dy - row * g.cell[1] - drop);
            c.id = Some(format!("{base}#{i}"));
            cards.push(c);
        }
        self.children = cards;
        self.children.len()
    }
}

/// Resolves a node index of `a` to a node (an external ref is loaded; its root is returned).
pub fn resolve(lib: &mut Library, a: &Arc<Archive>, index: u32) -> Option<NodeRef> {
    if index == u32::MAX {
        return None;
    }
    if a.node(index).is_some() {
        return Some(NodeRef { archive: a.clone(), index });
    }
    let path = a.external.get(&index)?;
    crate::engine_res::load_node(lib, path)
}

struct Ctx<'l, 'p> {
    lib: &'l mut Library<'p>,
    depth: u32,
}

/// Substitution of anchor containers by the children an instance supplies.
#[derive(Clone)]
struct Subst {
    model: Arc<Archive>,
    archive: Arc<Archive>,
    /// (anchor node index in the model archive, child list owned by `archive`).
    map: Vec<(u32, Value)>,
}

pub fn build(lib: &mut Library, root: NodeRef) -> Option<Item> {
    let mut cx = Ctx { lib, depth: 0 };
    build_node(&mut cx, root, None, [0.0; 3], [1.0, 1.0], &[])
}

fn build_node(
    cx: &mut Ctx,
    r: NodeRef,
    instance: Option<NodeRef>,
    pos: [f32; 3],
    scale: [f32; 2],
    substs: &[Subst],
) -> Option<Item> {
    if cx.depth > 48 {
        return None;
    }
    let node = r.node()?.clone();
    // Instance: continue with the model and remember the anchor contents.
    if let Some(m) = node.node("model") {
        let model = resolve(cx.lib, &r.archive, m)?;
        let mut list = Vec::new();
        archive::anchors(&model.archive.nodes, model.index, false, &mut list);
        let mut map = Vec::new();
        if let Some(entries) = node.get("anchors").and_then(Value::as_list) {
            for e in entries {
                let k = e.field("anchor").and_then(Value::as_u32).unwrap_or(0) as usize;
                if let (Some(a), Some(c)) = (list.get(k), e.field("childs")) {
                    map.push((*a, c.clone()));
                }
            }
        }
        let mut s = substs.to_vec();
        s.push(Subst { model: model.archive.clone(), archive: r.archive.clone(), map });
        cx.depth += 1;
        let mut item = build_node(cx, model, Some(r.clone()), pos, scale, &s);
        cx.depth -= 1;
        if let Some(it) = item.as_mut()
            && let Some(id) = node.str("instance_id").filter(|s| !s.is_empty())
        {
            it.id = Some(id.to_string());
        }
        return item;
    }
    let mut item = Item {
        class: node.class,
        id: node.str("id").map(str::to_string),
        node: r.clone(),
        instance,
        pos,
        scale,
        turn: 0,
        children: Vec::new(),
        grid: None,
        template: None,
        own: Vec::new(),
    };
    if !classes::is_kind_of(node.class, classes::CCONTROL_CONTAINER) {
        return Some(item);
    }
    // Children: from the innermost instance that substitutes this anchor, else own.
    let mut childs: Option<(Arc<Archive>, Value)> = None;
    for s in substs.iter().rev() {
        if !Arc::ptr_eq(&r.archive, &s.model) {
            continue;
        }
        if let Some((_, c)) = s.map.iter().find(|(a, _)| *a == r.index) {
            childs = Some((s.archive.clone(), c.clone()));
            break;
        }
    }
    let (ca, cl) = match childs {
        Some(x) => x,
        None => match node.get("childs") {
            Some(c) => (r.archive.clone(), c.clone()),
            None => return Some(item),
        },
    };
    let Some(list) = cl.as_list() else { return Some(item) };
    for c in list {
        let Some(idx) = c.field("node").and_then(Value::as_node) else { continue };
        let Some(cr) = resolve(cx.lib, &ca, idx) else { continue };
        let (mut p, mut sc, mut turn) = (pos, scale, 0);
        if let Some(l) = c.field("location").and_then(Value::as_floats) {
            p = [
                pos[0] + l[9] * scale[0],
                pos[1] + l[10] * scale[1],
                pos[2] + l[11],
            ];
            sc = [scale[0] * l[0], scale[1] * l[4]];
            turn = quarter_turns(l);
        } else if let Some(g) = c.field("grid_pos").and_then(Value::as_floats) {
            p = [pos[0] + g[0] * scale[0], pos[1] + g[1] * scale[1], pos[2]];
        }
        cx.depth += 1;
        if let Some(mut ch) = build_node(cx, cr, None, p, sc, substs) {
            ch.turn = turn;
            item.children.push(ch);
        }
        cx.depth -= 1;
    }
    if classes::is_kind_of(node.class, classes::CCONTROL_GRID) {
        layout_grid(cx, &mut item, &node, substs);
    }
    Some(item)
}

/// Quarter turns (counter-clockwise on screen) of a child location's 2x2 part, applied as `M * v`
/// (menu x runs right to left). The skin cards' `ArrowGreen` has [0, 1, -1, 0]: the right arrow points up
/// (reference `original-lackierung-auswahl-221028.png`).
fn quarter_turns(l: &[f32]) -> u8 {
    let (sx, sy) = (l[0], -l[3]);
    if sx.abs() >= sy.abs() {
        if sx >= 0.0 { 0 } else { 2 }
    } else if sy > 0.0 {
        1
    } else {
        3
    }
}

/// Grid cells: a grid card divides its box into `rows x cols` (CGameControlGrid 030b9000:
/// rows, columns; checked on the campaign track grid, 5x3 of 9x5 cells visible); a plain grid
/// takes the size of its first child.
fn layout_grid(cx: &mut Ctx, item: &mut Item, node: &Node, substs: &[Subst]) {
    let rows = node.u32("030b9_000_0").unwrap_or(1).max(1);
    let cols = node.u32("030b9_000_1").unwrap_or(1).max(1);
    let b = node.floats("box").filter(|b| b.len() >= 6 && b[3] >= 0.0).map(|b| [b[3] * 2.0, b[4] * 2.0]);
    let origin = item.pos;
    if classes::is_kind_of(node.class, classes::CGAME_CONTROL_GRID_CARD) {
        let Some(b) = b else { return };
        item.grid = Some(Grid { rows, cols, cell: [b[0] / cols as f32, b[1] / rows as f32] });
        if let Some(m) = node.node("030ba_004_0")
            && let Some(mr) = resolve(cx.lib, &item.node.archive, m)
        {
            cx.depth += 1;
            let mut t = build_node(cx, mr.clone(), None, origin, item.scale, substs);
            // A card manager (CGameControlCardManager 0309b000/001) lists the card models.
            if let Some(t) = t.as_mut()
                && t.class == classes::CGAME_CONTROL_CARD_MANAGER
                && let Some(mn) = mr.node()
            {
                let list: Vec<u32> = ["0309b_001_0", "0309b_000_0"]
                    .iter()
                    .find_map(|k| mn.get(k).and_then(Value::as_list))
                    .map(|l| l.iter().filter_map(Value::as_node).collect())
                    .unwrap_or_default();
                // Entries are CGameControlDataType (0309c000/001: type name, [u32], card model).
                for i in list {
                    let Some(dr) = resolve(cx.lib, &mr.archive, i) else { continue };
                    let Some(dn) = dr.node() else { continue };
                    let name = ["0309c_001_0", "0309c_000_0"].iter().find_map(|k| dn.str(k)).map(str::to_string);
                    let Some(m) = ["0309c_001_2", "0309c_000_1"].iter().find_map(|k| dn.node(k)) else { continue };
                    if let Some(cr) = resolve(cx.lib, &dr.archive, m)
                        && let Some(mut c) = build_node(cx, cr, None, origin, item.scale, substs)
                    {
                        if name.is_some() {
                            c.id = name;
                        }
                        t.children.push(c);
                    }
                }
            }
            item.template = t.map(Box::new);
            cx.depth -= 1;
        }
        return;
    }
    let Some(e) = item.children.first().and_then(Item::extent) else { return };
    let own = item.children.first().and_then(|c| c.field("base_node_23")).and_then(Value::as_node).filter(|n| *n != u32::MAX);
    let (pad, shift) = own
        .and_then(|n| resolve(cx.lib, &item.children[0].node.archive, n))
        .or_else(|| node.node("07015_001_0").and_then(|n| resolve(cx.lib, &item.node.archive, n)))
        .and_then(|r| r.node().map(layout_padding))
        .unwrap_or_default();
    let cell = [e[2] - e[0] + 2.0 * pad[0], e[3] - e[1] + 2.0 * pad[1]];
    item.grid = Some(Grid { rows, cols, cell });
    for c in &mut item.children {
        let (gx, gy) = (c.pos[0] - origin[0], c.pos[1] - origin[1]);
        let (col, row) = (gx.abs().round(), gy.abs().round());
        c.translate(-col * cell[0] - gx - shift[0], -row * cell[1] - gy - shift[1]);
    }
}

/// Padding (x, y) of a `CControlLayout` (chunk 0700c000/001: +0x1c x, +0x20 y). analysis of the original executable
/// grows each child's half size by it (analysis of the original executable) before it sizes the cells; a child
/// without its own layout (+0x8c) takes the grid's (chunk 07015001, +0x180), else none (analysis of the original executable).
/// The second value is the child's distance from the left and top edge of its cell: `ApplyFormat` aligns the
/// box without padding (+0x18 horizontal, +0x14 vertical).
fn layout_padding(n: &Node) -> ([f32; 2], [f32; 2]) {
    let x = n.f32("0700c_001_3").or_else(|| n.f32("0700c_000_3")).unwrap_or(0.0);
    let y = n.f32("0700c_001_2").or_else(|| n.f32("0700c_000_2")).unwrap_or(0.0);
    let from_edge = |code: Option<u32>, pad: f32| match code {
        Some(0) => 0.0,
        Some(2) => 2.0 * pad,
        _ => pad,
    };
    let h = n.u32("0700c_001_1").or_else(|| n.u32("0700c_000_1"));
    let v = n.u32("0700c_001_0").or_else(|| n.u32("0700c_000_0"));
    ([x, y], [from_edge(h, x), from_edge(v, y)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_child_stands_at_the_edge_its_layout_names() {
        let at = |v: u32, h: u32| {
            let fields = vec![
                ("0700c_001_0", Value::U32(v)),
                ("0700c_001_1", Value::U32(h)),
                ("0700c_001_2", Value::F32(0.5)),
                ("0700c_001_3", Value::F32(0.25)),
            ];
            layout_padding(&Node { index: 0, class: 0, fields, chunks: Vec::new() })
        };
        // `GridMedalsCards` of the opponent window: centred between the rows, at the left edge.
        assert_eq!(at(1, 0), ([0.25, 0.5], [0.0, 0.5]));
        assert_eq!(at(0, 1), ([0.25, 0.5], [0.25, 0.0]));
        assert_eq!(at(2, 2), ([0.25, 0.5], [0.5, 1.0]));
    }
}
