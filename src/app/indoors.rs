//! Walking into a house without leaving the map: the player crosses the
//! threshold on the overworld, the view eases in on the building
//! (`iso::InsideView`) and from then on moves on the plan's cells
//! (`interior::Plan`, three to a tile) until they walk back out of the
//! front door. Nothing here is saved: a save made indoors puts the
//! player on the doorstep.
//!
//! Two cells beyond the front door, on the doorstep tile, are walkable
//! too (the porch), so entering and leaving are ordinary steps and the
//! hand-over to the overworld happens at the doorstep's centre, where
//! the overworld would have the player stand anyway.

use super::*;
use crate::interior::{Act, Plan, Side, SUB};
use crate::iso::{Indoor, InsideView, Highlight};
use crate::wayfarer::Walker;
use crate::world::Build;
use std::collections::VecDeque;
use std::sync::Arc;
use crate::interior::fishing::Shop;

/// Ticks one cell takes: a third of a tile in a tenth of a second.
const CELL_TICKS: u64 = 2;
/// Seconds the zoom and the blur take to come on or go off.
const FADE_S: f32 = 0.45;
/// People drawn in one house at most.
const FOLK_MAX: usize = 6;

/// The player inside a building.
pub(crate) struct Inside {
    pub build: Build,
    pub plan: Arc<Plan>,
    /// The cell the player is on, or stepping onto.
    pub cell: (i32, i32),
    /// Where the current step started, plan-local tiles.
    from: (f32, f32),
    step_at: u64,
    path: VecDeque<(i32, i32)>,
    then: Option<Then>,
    pub face: (i32, i32),
    walked: f32,
    /// Stepped out through the front door: the view is easing out.
    leaving: bool,
    /// A clicked floor cell being walked to, for its ring.
    goal: Option<(i32, i32)>,
}

/// What to do at the end of a clicked walk.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    Use(usize),
    Talk(u64),
    /// Out of the door, then on to an overworld tile if one was clicked.
    Leave(Option<(i32, i32)>),
}

/// The zoom and blur easing between two levels.
pub(crate) struct Fade {
    build: Build,
    from: f32,
    to: f32,
    at: Instant,
}

impl Fade {
    fn level(&self) -> f32 {
        let t = (self.at.elapsed().as_secs_f32() / FADE_S).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * t
    }
    fn done(&self) -> bool {
        self.at.elapsed().as_secs_f32() >= FADE_S
    }
}

/// The two porch cells, doorway outward: the one against the door and
/// the doorstep tile's centre.
fn porch(plan: &Plan) -> [(i32, i32); 2] {
    let f = plan.front();
    [(f.0, f.1 + 1), (f.0, f.1 + 2)]
}

/// What a pointer is over, indoors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Hit {
    Person(usize),
    Item(usize),
    Floor((i32, i32)),
    /// Outside the building: an overworld tile.
    Out((i32, i32)),
}

/// The frame a pointer position is resolved through.
#[derive(Clone, Copy)]
pub struct Frame {
    pub player: (i32, i32),
    pub slide: (f32, f32),
    pub zoom: f32,
    pub w: i32,
    pub h: i32,
}

/// What a mouse report asks of the view indoors.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Move,
    Left,
    Right,
}

/// The indoor highlight, see `App::indoor_lit`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IndoorLit {
    /// Under the pointer: outlined grey, or a ring on a floor cell.
    pub hover: Option<Highlight>,
    /// The cell a click on the hover walks to, when it is not the hover.
    pub walk: Option<(i32, i32)>,
    /// Being walked to, or faced: outlined yellow.
    pub focus: Option<Highlight>,
}

impl App {
    // ---- state the renderer and the main loop read ------------------

    /// The building in view and how far in the view is, 0..1. Also while
    /// easing out after leaving.
    fn focus(&self) -> Option<(Build, f32)> {
        match (&self.fade, &self.indoors) {
            (Some(f), _) => Some((f.build, f.level())),
            (None, Some(i)) => Some((i.build, 1.0)),
            _ => None,
        }
    }

    /// Whether the pointer and the keys drive the indoor walk: inside, or
    /// still easing in or out.
    pub fn indoor_active(&self) -> bool {
        self.indoors.is_some() || self.fade.is_some()
    }

    /// The zoom the next frame is drawn at.
    pub fn view_zoom(&self) -> f32 {
        self.inside_view().map_or(1.0, |v| v.zoom())
    }

    pub fn inside_view(&self) -> Option<InsideView> {
        if self.world.dim != crate::world::Dimension::Surface {
            return None;
        }
        let (build, focus) = self.focus()?;
        let mut folk = [None; crate::iso::INDOOR_FOLK];
        let (face, step, gait) = match &self.indoors {
            Some(i) => {
                for (k, f) in self.indoor_folk.iter().take(crate::iso::INDOOR_FOLK).enumerate() {
                    folk[k] = Some(*f);
                }
                // The stride is the app's one clock, shared with the
                // street, so it carries through the door unbroken.
                let w = self.walk_marks();
                ((i.face.0 as f32, i.face.1 as f32), w.phase, w.gait)
            }
            None => ((0.0, 1.0), 0.0, 0.0),
        };
        Some(InsideView { build, cut: self.indoors.is_some(), focus, face, step, gait, folk })
    }

    fn frac(&self) -> f32 {
        (self.tick_at.elapsed().as_secs_f32() / 0.050).clamp(0.0, 1.0)
    }

    /// How far through its step the player is, 0..1.
    fn indoor_t(&self, frac: f32) -> f32 {
        let Some(i) = &self.indoors else {
            return 1.0;
        };
        ((self.anim_tick.wrapping_sub(i.step_at) as f32 + frac) / CELL_TICKS as f32).clamp(0.0, 1.0)
    }

    /// Where the player is drawn, plan-local tiles.
    fn indoor_pos(&self, frac: f32) -> Option<(f32, f32)> {
        let i = self.indoors.as_ref()?;
        let t = self.indoor_t(frac);
        let to = Plan::mid(i.cell);
        Some((i.from.0 + (to.0 - i.from.0) * t, i.from.1 + (to.1 - i.from.1) * t))
    }

    /// More indoor steps are queued.
    pub(crate) fn indoor_going(&self) -> bool {
        self.indoors.as_ref().is_some_and(|i| !i.path.is_empty())
    }

    /// The camera slide indoors: where the player is drawn less the
    /// middle of the tile they count as standing on.
    pub(crate) fn indoor_slide(&self) -> Option<(f32, f32)> {
        let p = self.indoor_pos(self.frac())?;
        let o = self.indoors.as_ref()?.plan.origin;
        Some((
            o.0 as f32 + p.0 - (self.player.x as f32 + 0.5),
            o.1 as f32 + p.1 - (self.player.y as f32 + 0.5),
        ))
    }

    // ---- going in and coming out ------------------------------------

    /// Walk into `b` from where the player stands. False, and nothing
    /// changed, for a building without an interior.
    pub(crate) fn enter(&mut self, b: Build) -> bool {
        let Some(plan) = crate::interior::plan_for(&self.world, &b) else {
            return false;
        };
        let _sp = crate::spike::scope("enter house", 2.0);
        // From wherever the overworld has the player drawn, so a walk
        // that ends at the door carries straight on through it.
        let sl = self.view_slide();
        let here = (
            self.player.x as f32 + 0.5 + sl.0 - plan.origin.0 as f32,
            self.player.y as f32 + 0.5 + sl.1 - plan.origin.1 as f32,
        );
        let [p0, p1] = porch(&plan);
        let front = plan.front();
        let inward = (front.0, front.1 - 1);
        let level = self.focus().map_or(0.0, |f| f.1);
        self.cancel_walk();
        self.held_dir = None;
        self.step_from = None;
        self.step_tick = None;
        self.player.facing = (0, -1);
        let (px, py) = plan.tile_of(p1);
        self.player.x = px;
        self.player.y = py;
        self.indoors = Some(Inside {
            build: b,
            cell: p1,
            from: here,
            step_at: self.anim_tick,
            path: [p0, front, inward].into_iter().collect(),
            then: None,
            face: (0, -1),
            walked: 0.0,
            leaving: false,
            goal: None,
            plan,
        });
        self.fade = Some(Fade { build: b, from: level, to: 1.0, at: Instant::now() });
        self.refresh_folk();
        // ---- trade ----
        if crate::interior::trade::sells_rods(&b) {
            self.narrator.say("You step into the tavern. Rods are sold over the bar: use the bar or talk to the keeper.");
            return true;
        }
        // ---- end trade ----
        // ---- fishing trade ----
        match crate::interior::fishing::shop(&b) {
            Some(Shop::Rods) => {
                self.narrator.say("You step into the rod shop. Talk to the shopkeeper or use the counter to buy.");
                return true;
            }
            Some(Shop::School) => {
                self.narrator.say("You step into the fishing school. Talk to the teacher or use the desk for lessons.");
                return true;
            }
            None => {}
        }
        self.narrator.say("You step inside.");
        true
    }

    // ---- trade ----
    /// Open the menu this building serves: the rod rack over a tavern's
    /// bar (if its door was the rod shop's), the rod shop's own, or the
    /// school's lessons. True if one opened.
    pub(crate) fn serve_menu(&mut self) -> bool {
        let Some(i) = &self.indoors else { return false };
        // ---- fishing trade ----
        match crate::interior::fishing::shop(&i.build) {
            Some(Shop::School) => {
                self.narrator.say("The teacher opens the register. \"Which lesson today?\"");
                self.scene = crate::app::Scene::FishingSchool { cursor: 0, tab: 0 };
                return true;
            }
            Some(Shop::Rods) => self.narrator.say("The shopkeeper lifts the rods down for you to try."),
            None if !crate::interior::trade::sells_rods(&i.build) => return false,
            None => self.narrator.say("The keeper reaches down the rod rack from behind the bar."),
        }
        let last = (crate::rod::rods().len() as u32).saturating_sub(1);
        let cursor = self.player.rods.max_owned.min(last);
        self.scene = crate::app::Scene::RodShop { cursor };
        self.mode = crate::app::Mode::Insert;
        true
    }
    // ---- end trade ----

    /// Back on the overworld, on the doorstep.
    fn finish_leave(&mut self) {
        let Some(i) = self.indoors.take() else {
            return;
        };
        let (x, y) = i.plan.doorstep();
        self.player.x = x;
        self.player.y = y;
        self.player.facing = (0, 1);
        self.step_from = None;
        self.step_tick = None;
        self.indoor_folk.clear();
        if self.fade.as_ref().is_none_or(|f| f.to != 0.0) {
            let level = self.focus().map_or(1.0, |f| f.1);
            self.fade = Some(Fade { build: i.build, from: level, to: 0.0, at: Instant::now() });
        }
        self.narrator.say("You step back outside.");
        if let Some(Then::Leave(Some(t))) = i.then {
            self.click_tile(t);
        }
    }

    /// Straight out, wherever the player is: Esc, or a scene that takes
    /// them elsewhere.
    pub(crate) fn leave_now(&mut self) {
        if let Some(i) = &mut self.indoors {
            i.then = None;
            i.path.clear();
        }
        self.finish_leave();
    }

    // ---- walking ------------------------------------------------------

    /// Someone at home standing on a cell, other than in a chair or a
    /// bed: they are in the way.
    fn folk_on(&self, c: (i32, i32)) -> Option<usize> {
        let o = self.indoors.as_ref()?.plan.origin;
        self.indoor_folk.iter().position(|f| {
            !matches!(f.act, Act::Sit | Act::Sleep)
                && ((f.at.0 - o.0 as f32) * SUB as f32).floor() as i32 == c.0
                && ((f.at.1 - o.1 as f32) * SUB as f32).floor() as i32 == c.1
        })
    }

    fn walkable_in(&self, c: (i32, i32)) -> bool {
        let Some(i) = &self.indoors else {
            return false;
        };
        (i.plan.walkable(c) || porch(&i.plan).contains(&c)) && self.folk_on(c).is_none()
    }

    /// Shortest walk from the player's cell to any of `goals`, porch
    /// included, excluding the start.
    fn indoor_route(&self, goals: &[(i32, i32)]) -> Option<Vec<(i32, i32)>> {
        let i = self.indoors.as_ref()?;
        let (w, h) = (i.plan.w, i.plan.h + 2);
        let idx = |c: (i32, i32)| (c.1 * w + c.0) as usize;
        let inb = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < w && c.1 < h;
        let mut prev = vec![u32::MAX; (w * h) as usize];
        let start = i.cell;
        prev[idx(start)] = idx(start) as u32;
        let mut q = VecDeque::from([start]);
        while let Some(c) = q.pop_front() {
            if goals.contains(&c) {
                let mut out = Vec::new();
                let mut k = idx(c);
                while k != idx(start) {
                    out.push(((k as i32) % w, (k as i32) / w));
                    k = prev[k] as usize;
                }
                out.reverse();
                return Some(out);
            }
            for s in [Side::N, Side::E, Side::S, Side::W] {
                let (dx, dy) = s.step();
                let n = (c.0 + dx, c.1 + dy);
                if inb(n) && prev[idx(n)] == u32::MAX && self.walkable_in(n) {
                    prev[idx(n)] = idx(c) as u32;
                    q.push_back(n);
                }
            }
        }
        None
    }

    /// One step onto a neighbouring cell. False if it is not open; the
    /// player turns to face it either way.
    fn indoor_step(&mut self, to: (i32, i32)) -> bool {
        let open = self.walkable_in(to);
        let now = self.anim_tick;
        let Some(i) = &mut self.indoors else {
            return false;
        };
        let d = ((to.0 - i.cell.0).signum(), (to.1 - i.cell.1).signum());
        if d != (0, 0) {
            i.face = d;
        }
        if !open {
            return false;
        }
        let [p0, _] = porch(&i.plan);
        let out = to == p0 && i.cell == i.plan.front();
        let back_in = i.cell == p0 && to == i.plan.front();
        i.from = Plan::mid(i.cell);
        i.cell = to;
        i.step_at = now;
        i.walked += 1.0 / SUB as f32;
        self.walk_clock.fire(now, 1.0 / SUB as f32, CELL_TICKS as f32);
        let Some(i) = &mut self.indoors else {
            return false;
        };
        let (b, (tx, ty)) = (i.build, i.plan.tile_of(to));
        if out {
            i.leaving = true;
        } else if back_in {
            i.leaving = false;
        }
        self.player.x = tx;
        self.player.y = ty;
        self.player.facing = d;
        // The view eases out as the player steps over the threshold, and
        // back in if they turn round on it.
        if out || back_in {
            let level = self.focus().map_or(1.0, |f| f.1);
            let to = if out { 0.0 } else { 1.0 };
            self.fade = Some(Fade { build: b, from: level, to, at: Instant::now() });
        }
        true
    }

    /// A direction key indoors: drop any clicked walk and take one cell
    /// that way, now or as soon as the step under way is done.
    pub(crate) fn indoor_key_step(&mut self, dx: i32, dy: i32) {
        let ready = self.indoor_t(0.0) >= 1.0;
        let Some(i) = &mut self.indoors else {
            return;
        };
        i.then = None;
        i.goal = None;
        i.path.clear();
        let c = i.cell;
        // Out of the front door is the way out: the porch is walkable
        // only to leave by.
        if (dx, dy) == (0, 1) && c == i.plan.front() {
            i.then = Some(Then::Leave(None));
        }
        i.path.push_back((c.0 + dx.signum(), c.1 + dy.signum()));
        if ready {
            self.indoor_advance();
        }
    }

    /// Take the next step of the walk, or finish it.
    fn indoor_advance(&mut self) {
        let Some(i) = &self.indoors else {
            return;
        };
        if i.leaving && i.cell == porch(&i.plan)[1] {
            self.finish_leave();
            return;
        }
        let next = i.path.front().copied();
        match next {
            Some(n) => {
                let ok = self.indoor_step(n);
                let Some(i) = &mut self.indoors else { return };
                i.path.pop_front();
                if !ok {
                    i.path.clear();
                    i.then = None;
                }
            }
            None => {
                let then = self.indoors.as_mut().and_then(|i| i.then.take());
                match then {
                    Some(Then::Use(k)) => {
                        let cells: Vec<_> = self.indoors.as_ref().map_or(Vec::new(), |i| i.plan.items[k].cells().collect());
                        self.turn_to(&cells);
                        self.use_item(k);
                    }
                    Some(Then::Talk(who)) => {
                        if let Some(c) = self.indoor_folk.iter().position(|f| f.w.who == who).and_then(|k| self.folk_cell(k)) {
                            self.turn_to(&[c]);
                        }
                        if let Some(f) = self.indoor_folk.iter().find(|f| f.w.who == who) {
                            let w = f.w;
                            self.talk_indoor(w);
                        }
                    }
                    Some(Then::Leave(t)) => {
                        // Not yet out: walk the rest of the way.
                        let Some(i) = &self.indoors else { return };
                        let [p0, p1] = porch(&i.plan);
                        if i.cell == p0 || i.cell == i.plan.front() {
                            let rest: VecDeque<_> = if i.cell == p0 { [p1].into() } else { [p0, p1].into() };
                            let i = self.indoors.as_mut().unwrap();
                            i.path = rest;
                            i.then = Some(Then::Leave(t));
                            self.indoor_advance();
                        }
                    }
                    None => {}
                }
            }
        }
    }

    /// Indoors, once a tick: the walk, held keys, the fade and the
    /// household.
    pub(crate) fn tick_indoors(&mut self) {
        if self.fade.as_ref().is_some_and(|f| f.done()) {
            self.fade = None;
        }
        if self.indoors.is_none() {
            return;
        }
        // The player's walk pauses under a menu, the people inside do not;
        // out at once if the world itself changed.
        if self.world.dim != crate::world::Dimension::Surface {
            self.leave_now();
            return;
        }
        if !matches!(self.scene, Scene::Overworld) {
            if self.anim_tick % 20 == 0 {
                self.refresh_folk();
            }
            return;
        }
        // Moved by something else (a command, a boat): not in here now.
        if self.indoors.as_ref().is_some_and(|i| (self.player.x, self.player.y) != i.plan.tile_of(i.cell)) {
            self.indoors = None;
            self.fade = None;
            self.indoor_folk.clear();
            return;
        }
        if self.anim_tick % 20 == 0 {
            self.refresh_folk();
        }
        if self.indoor_t(0.0) < 1.0 {
            return;
        }
        // A held key walks on, cell after cell.
        let idle = self.indoors.as_ref().is_some_and(|i| i.path.is_empty() && i.then.is_none());
        if idle {
            if let Some(d) = self.held_dir {
                if self.anim_tick > self.held_until_tick {
                    self.held_dir = None;
                } else {
                    let i = self.indoors.as_mut().unwrap();
                    i.path.push_back((i.cell.0 + d.0, i.cell.1 + d.1));
                    if d == (0, 1) && i.cell == i.plan.front() {
                        i.then = Some(Then::Leave(None));
                    }
                }
            }
        }
        self.indoor_advance();
    }

    // ---- the household ----------------------------------------------

    /// Put whoever is at home where the hour has them: in bed at night,
    /// at the table at mealtimes, otherwise about the house.
    pub(crate) fn refresh_folk(&mut self) {
        let Some(i) = &self.indoors else {
            self.indoor_folk.clear();
            return;
        };
        let (plan, door) = (i.plan.clone(), i.build.door);
        let now = self.anim_tick;
        let secs = self.total_play_secs() as i64;
        let hour_at = |t: u64| crate::gametime::hour_f((secs + (t as i64 - now as i64) / 20).max(0) as u64);
        let hour = hour_at(now);
        // ---- sacred ----
        if is_sacred(&plan) {
            self.indoor_folk = sacred_folk(&plan, door, self.world.seed, hour);
            return;
        }
        let mut home = self.villagers.home_now(door, now, &hour_at);
        // ---- farm ----
        if plan.kind == crate::world::BuildKind::FarmHut {
            home = crate::farmers::at_home(&self.world, door);
        }
        // ---- civic and roman ----
        if home.is_empty() {
            home = crate::interior::staff_now(&plan, door, hour);
        }
        self.indoor_folk = place_folk(&plan, &home, hour);
        // ---- trade ----
        self.indoor_folk.extend(crate::iso::staff_folk(&plan, hour));
        // ---- end trade ----
    }

    // ---- using things -------------------------------------------------

    fn folk_cell(&self, k: usize) -> Option<(i32, i32)> {
        let o = self.indoors.as_ref()?.plan.origin;
        let f = self.indoor_folk.get(k)?;
        Some((((f.at.0 - o.0 as f32) * SUB as f32).floor() as i32, ((f.at.1 - o.1 as f32) * SUB as f32).floor() as i32))
    }

    /// Face whichever of `cells` is next to the player.
    fn turn_to(&mut self, cells: &[(i32, i32)]) {
        let Some(i) = &mut self.indoors else { return };
        let c = i.cell;
        if let Some(t) = cells.iter().find(|t| (t.0 - c.0).abs() + (t.1 - c.1).abs() == 1) {
            i.face = (t.0 - c.0, t.1 - c.1);
            self.player.facing = i.face;
        }
    }

    fn faced(&self) -> Option<(i32, i32)> {
        let i = self.indoors.as_ref()?;
        Some((i.cell.0 + i.face.0, i.cell.1 + i.face.1))
    }

    /// Who or what is under a cell: a person first.
    fn hit_cell(&self, c: (i32, i32)) -> Option<Hit> {
        let i = self.indoors.as_ref()?;
        let o = i.plan.origin;
        if let Some(k) = self.indoor_folk.iter().position(|f| {
            ((f.at.0 - o.0 as f32) * SUB as f32).floor() as i32 == c.0 && ((f.at.1 - o.1 as f32) * SUB as f32).floor() as i32 == c.1
        }) {
            return Some(Hit::Person(k));
        }
        let k = i.plan.items.iter().enumerate().filter(|(_, it)| it.covers(c)).max_by_key(|(_, it)| (it.solid as u8, (it.lift != 0.0) as u8)).map(|(k, _)| k);
        k.map(Hit::Item)
    }

    /// `f` indoors: use what is faced, talk to who is faced, or step
    /// out of the door.
    pub(crate) fn indoor_use(&mut self) {
        let Some(c) = self.faced() else { return };
        match self.hit_cell(c) {
            Some(Hit::Person(k)) => {
                // Faced or clicked, everyone goes through `talk_indoor`.
                let w = self.indoor_folk[k].w;
                self.talk_indoor(w);
            }
            Some(Hit::Item(k)) => self.use_item(k),
            _ => {
                let i = self.indoors.as_ref().unwrap();
                if i.cell == i.plan.front() && i.face == (0, 1) {
                    self.indoor_key_step(0, 1);
                } else {
                    self.narrator.say("Nothing to do here.");
                }
            }
        }
    }

    /// `x` indoors: say what is faced.
    pub(crate) fn indoor_inspect(&mut self) {
        let Some(c) = self.faced() else { return };
        let h = self.hit_cell(c);
        self.describe_hit(h, c);
    }

    fn describe_hit(&mut self, h: Option<Hit>, c: (i32, i32)) {
        let Some(i) = &self.indoors else { return };
        // ---- sacred ----
        if let Some(w) = sacred_words(&i.plan, &self.indoor_folk, h, c) {
            self.narrator.say(w);
            return;
        }
        let words: String = match h {
            // ---- civic and roman ----
            Some(Hit::Person(k)) if self.indoor_folk[k].w.home.is_none() && crate::interior::staff(i.plan.kind).is_some() => {
                let what = crate::interior::staff(i.plan.kind).map_or("guard", |s| s.1);
                match self.indoor_folk[k].act {
                    Act::Sleep => format!("The {what}, asleep."),
                    Act::Sit => format!("The {what}, sitting down to it."),
                    Act::Work => format!("The {what}, at work."),
                    _ => format!("The {what}, on duty."),
                }
            }
            Some(Hit::Person(k)) => {
                let f = &self.indoor_folk[k];
                // ---- trade ----
                if let Some(tr) = f.trade {
                    let rods = tr == crate::interior::Trade::Keeper && crate::interior::trade::sells_rods(&i.build) || tr == crate::interior::Trade::Shopkeeper;
                    let school = tr == crate::interior::Trade::Teacher;
                    self.narrator.say(if rods {
                        format!("{} Talk to him for rods.", tr.words())
                    } else if school {
                        format!("{} Talk to him for lessons.", tr.words())
                    } else {
                        tr.words().to_string()
                    });
                    return;
                }
                // ---- end trade ----
                match f.act {
                    Act::Sleep => "Asleep. Best not to wake them.".into(),
                    Act::Sit => "One of the household, sitting.".into(),
                    Act::Cook => "One of the household, busy at the fire.".into(),
                    Act::Work => "One of the household, at their work.".into(),
                    Act::Stand => "One of the household.".into(),
                }
            }
            Some(Hit::Item(k)) => {
                let it = i.plan.items[k];
                // ---- trade ----
                if matches!(it.kind, crate::interior::Furn::Bar | crate::interior::Furn::Taps) && crate::interior::trade::sells_rods(&i.build) {
                    format!("{} Rods hang racked behind it: use the bar to buy.", it.kind.words(it.var))
                // ---- fishing trade ----
                } else if let Some(sh) = crate::interior::fishing::shop(&i.build).filter(|&sh| crate::interior::fishing::serves(sh, it.kind)) {
                    let how = if sh == Shop::Rods { "Use it to buy." } else { "Use it for lessons." };
                    format!("{} {how}", it.kind.words(it.var))
                } else {
                    it.kind.words(it.var).into()
                }
            }
            _ => match i.plan.at(c) {
                crate::interior::Cell::Wall if i.plan.windows.iter().any(|w| w.cell == c) => "A small window onto the street.".into(),
                crate::interior::Cell::Wall => "A limewashed wall.".into(),
                crate::interior::Cell::Gap if c == i.plan.front() => "The front door.".into(),
                crate::interior::Cell::Gap => "A doorway.".into(),
                crate::interior::Cell::Floor(r) => match i.plan.rooms[r as usize].floor {
                    crate::interior::FloorMat::Boards => "Bare boards, scrubbed pale.".into(),
                    crate::interior::FloorMat::Flags => "Flagstones, worn hollow by the hearth.".into(),
                    crate::interior::FloorMat::Brick => "A brick floor.".into(),
                    crate::interior::FloorMat::Earth => "Beaten earth, strewn with rushes.".into(),
                    // ---- civic and roman ----
                    crate::interior::FloorMat::Mosaic => "A mosaic floor, every tessera laid by hand.".into(),
                    // ---- trade ----
                    crate::interior::FloorMat::Cinder => "Beaten earth, black with cinders and scale.".into(),
                    // ---- end trade ----
                },
                crate::interior::Cell::Out => "Nothing there.".into(),
            },
        };
        self.narrator.say(words);
    }

    fn use_item(&mut self, k: usize) {
        let Some(i) = &self.indoors else { return };
        let Some(it) = i.plan.items.get(k).copied() else { return };
        use crate::interior::Furn::*;
        let night = !(6.0..20.0).contains(&crate::gametime::hour_f(self.total_play_secs()));
        let shop = crate::interior::fishing::shop(&i.build);
        // ---- sacred ----
        if let Some(l) = sacred_use(it, night) {
            self.narrator.say(l);
            return;
        }
        // ---- trade ----
        if matches!(it.kind, Bar | Taps | Bottles) && self.serve_menu() {
            return;
        }
        // ---- fishing trade ----
        if shop.is_some_and(|sh| crate::interior::fishing::serves(sh, it.kind)) && self.serve_menu() {
            return;
        }
        if it.kind == CastTank {
            self.narrator.say("You flick a practice plug at the nearest ring. Close, but the teacher saw.");
            return;
        }
        // ---- end trade ----
        let line: String = match it.kind {
            Bed | Cot | Pallet => if night { "Not your bed. You would sleep better in your own." } else { "The bed is made. It is not yours to lie on." }.into(),
            Chest | Cupboard => "It is not yours to open.".into(),
            Stairs => "The stairs creak up to the bedrooms. You stay down here.".into(),
            Hearth | Stove | FirePit => "You warm your hands.".into(),
            Chair | Stool | Bench => "You sit a moment, then get up again.".into(),
            _ => it.kind.words(it.var).into(),
        };
        self.narrator.say(line);
    }

    // ---- the pointer ----------------------------------------------------

    /// What output pixel (px, py) of a frame drawn indoors points at.
    pub(crate) fn indoor_hit(&self, fr: Frame, px: f32, py: f32) -> Option<Hit> {
        let i = self.indoors.as_ref()?;
        let plan = &i.plan;
        let floor = crate::iso::floor_of(&i.build)
            .unwrap_or_else(|| crate::iso::eye_y(&self.world, fr.player, fr.w, fr.h, fr.slide, fr.zoom));
        let at = |y: f32| crate::iso::unproject(&self.world, fr.player, fr.w, fr.h, fr.slide, fr.zoom, px, py, floor + y);
        let local = |p: (f32, f32)| (p.0 - plan.origin.0 as f32, p.1 - plan.origin.1 as f32);
        // Down the ray from head height: the first person or piece it
        // passes through is the one in front.
        let mut y = 1.2;
        while y > 0.0 {
            let p = local(at(y));
            for (k, f) in self.indoor_folk.iter().enumerate() {
                let fl = local(f.at);
                let top = if matches!(f.act, Act::Sleep) { 0.40 } else if f.act == Act::Sit { 0.85 } else { 1.05 };
                if y <= top && (p.0 - fl.0).hypot(p.1 - fl.1) < 0.17 {
                    return Some(Hit::Person(k));
                }
            }
            let c = ((p.0 * SUB as f32).floor() as i32, (p.1 * SUB as f32).floor() as i32);
            for (k, it) in plan.items.iter().enumerate() {
                if !it.covers(c) {
                    continue;
                }
                let (lo, hi) = match it.kind.height() {
                    crate::interior::Height::Flat => (0.0, 0.03),
                    crate::interior::Height::Wall => (0.55, 1.1),
                    crate::interior::Height::Tall => (0.0, 1.05),
                    crate::interior::Height::Low => (0.0, (it.lift.max(0.0) + it.kind.top() + 0.08).max(0.25)),
                };
                if y >= lo && y <= hi && it.kind.height() != crate::interior::Height::Flat {
                    return Some(Hit::Item(k));
                }
            }
            y -= 0.1;
        }
        let p = local(at(0.0));
        let c = ((p.0 * SUB as f32).floor() as i32, (p.1 * SUB as f32).floor() as i32);
        if c.0 < 0 || c.1 < 0 || c.0 >= plan.w || c.1 >= plan.h {
            let w = at(0.0);
            return Some(Hit::Out((w.0.floor() as i32, w.1.floor() as i32)));
        }
        match self.hit_cell(c) {
            Some(Hit::Item(k)) if plan.items[k].kind.height() == crate::interior::Height::Flat && plan.walkable(c) => Some(Hit::Floor(c)),
            Some(h) => Some(h),
            None => Some(Hit::Floor(c)),
        }
    }

    /// A mouse report over the world while indoors. True if the frame
    /// needs redrawing.
    pub fn indoor_mouse(&mut self, press: Press, fr: Frame, px: f32, py: f32) -> bool {
        if self.indoors.is_none() {
            // Easing out: the overworld takes clicks again once it is
            // back at its own zoom.
            return false;
        }
        let hit = self.indoor_hit(fr, px, py);
        let changed = hit != self.indoor_hover;
        self.indoor_hover = hit;
        if press == Press::Move {
            return changed;
        }
        let Some(hit) = hit else { return false };
        if press == Press::Right {
            let c = match hit {
                Hit::Floor(c) => c,
                _ => (-9, -9),
            };
            self.describe_hit(Some(hit).filter(|h| !matches!(h, Hit::Floor(_) | Hit::Out(_))), c);
            return true;
        }
        self.indoor_click(hit);
        true
    }

    /// The pointer left the world: nothing indoors is under it. True if
    /// that changed anything.
    pub fn clear_indoor_hover(&mut self) -> bool {
        self.indoor_hover.take().is_some()
    }

    /// What the indoor highlight shows: the piece or floor cell under
    /// the pointer, the cell a click there would walk to, and the piece
    /// being walked to or faced, which `x` and `f` act on.
    pub fn indoor_lit(&self) -> IndoorLit {
        let Some(i) = &self.indoors else { return IndoorLit::default() };
        let lit = |h: Hit| match h {
            Hit::Item(k) => Some(Highlight::Item(k)),
            Hit::Person(k) if k < FOLK_MAX => Some(Highlight::Person(k)),
            Hit::Floor(c) => Some(Highlight::Cell(c)),
            _ => None,
        };
        // Walking to something: that, as the overworld outlines the
        // thing being walked to. Walking to a cell: a ring on it.
        // Otherwise whatever is faced.
        let focus = match i.then {
            Some(Then::Use(k)) => Some(Highlight::Item(k)),
            Some(Then::Talk(who)) => self.indoor_folk.iter().take(FOLK_MAX).position(|f| f.w.who == who).map(Highlight::Person),
            Some(Then::Leave(_)) => None,
            None => match i.goal {
                Some(g) if !i.path.is_empty() => Some(Highlight::Cell(g)),
                _ => self.faced().and_then(|c| self.hit_cell(c)).filter(|h| matches!(h, Hit::Item(_) | Hit::Person(_))).and_then(lit),
            },
        };
        let live = matches!(self.scene, Scene::Overworld) && self.menu.is_none() && !i.leaving;
        let Some(h) = self.indoor_hover.filter(|_| live) else {
            return IndoorLit { focus, ..IndoorLit::default() };
        };
        let (goals, _) = self.click_goals(&i.plan, h);
        let walk = if goals.contains(&i.cell) { Some(i.cell) } else { self.indoor_route(&goals).and_then(|r| r.last().copied()) };
        // A wall or anything else a click cannot get to is not a target.
        let hover = match h {
            Hit::Floor(_) if walk.is_none() => None,
            _ => lit(h),
        };
        let hover = hover.filter(|&l| Some(l) != focus);
        // The ring on the hovered cell is the hover itself.
        let walk = walk.filter(|&w| hover != Some(Highlight::Cell(w)) && focus != Some(Highlight::Cell(w)));
        IndoorLit { hover, walk, focus }
    }

    /// Where a click on `hit` walks to, and what it does there.
    fn click_goals(&self, plan: &Plan, hit: Hit) -> (Vec<(i32, i32)>, Option<Then>) {
        let near = |cells: Vec<(i32, i32)>| -> Vec<(i32, i32)> {
            let mut v = Vec::new();
            for c in cells {
                for s in [Side::N, Side::E, Side::S, Side::W] {
                    let (dx, dy) = s.step();
                    v.push((c.0 + dx, c.1 + dy));
                }
            }
            v
        };
        match hit {
            Hit::Floor(c) => (vec![c], None),
            Hit::Item(k) => (near(plan.items[k].cells().collect()), Some(Then::Use(k))),
            Hit::Person(k) => {
                let f = self.indoor_folk[k];
                let o = plan.origin;
                let c = (((f.at.0 - o.0 as f32) * SUB as f32).floor() as i32, ((f.at.1 - o.1 as f32) * SUB as f32).floor() as i32);
                (near(vec![c]), Some(Then::Talk(f.w.who)))
            }
            Hit::Out(t) => (vec![porch(plan)[1]], Some(Then::Leave(Some(t)))),
        }
    }

    /// Walk to what was clicked, and use it there.
    pub(crate) fn indoor_click(&mut self, hit: Hit) {
        let Some(i) = &self.indoors else { return };
        let plan = i.plan.clone();
        let (goals, then) = self.click_goals(&plan, hit);
        // Already there: just turn and do it.
        let here = self.indoors.as_ref().unwrap().cell;
        let route = if goals.contains(&here) { Some(Vec::new()) } else { self.indoor_route(&goals) };
        let Some(route) = route else {
            if let Some(Then::Use(_) | Then::Talk(_)) = then {
                self.narrator.say("You can't get to that from here.");
            }
            return;
        };
        let ready = self.indoor_t(0.0) >= 1.0;
        let i = self.indoors.as_mut().unwrap();
        i.goal = if then.is_none() { route.last().copied() } else { None };
        i.path = route.into();
        i.then = then;
        if ready {
            self.indoor_advance();
        }
    }
}

/// Seat the household at spots of the plan for the hour. Deterministic
/// in who is home and the hour (by the half hour), so people do not
/// shuffle between ticks.
pub(crate) fn place_folk(plan: &Plan, home: &[(Walker, bool)], hour: f32) -> Vec<Indoor> {
    let mut used = vec![false; plan.spots.len()];
    let meal = (6.5..8.0).contains(&hour) || (12.0..13.5).contains(&hour) || (18.0..20.0).contains(&hour);
    let mut out = Vec::new();
    for (w, asleep) in home.iter().take(FOLK_MAX) {
        let h = (w.who ^ ((hour * 2.0) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 32;
        let order: &[Act] = if *asleep {
            &[Act::Sleep]
        } else if meal {
            &[Act::Sit, Act::Cook, Act::Stand]
        } else {
            match h % 4 {
                0 => &[Act::Cook, Act::Work, Act::Sit, Act::Stand],
                1 => &[Act::Work, Act::Sit, Act::Cook, Act::Stand],
                2 => &[Act::Sit, Act::Work, Act::Stand, Act::Cook],
                _ => &[Act::Stand, Act::Sit, Act::Work, Act::Cook],
            }
        };
        let n = plan.spots.len().max(1);
        let pick = order.iter().find_map(|&a| {
            (0..n).map(|k| (k + h as usize) % n).find(|&k| plan.spots.get(k).is_some_and(|s| s.act == a) && !used[k])
        });
        let Some(k) = pick else { continue };
        used[k] = true;
        let s = plan.spots[k];
        out.push(Indoor {
            w: *w,
            act: s.act,
            at: (plan.origin.0 as f32 + s.at.0, plan.origin.1 as f32 + s.at.1),
            face: s.face,
            trade: None,
        });
    }
    out
}

// ---- sacred -------------------------------------------------------------

fn is_sacred(plan: &Plan) -> bool {
    matches!(plan.kind, crate::world::BuildKind::Church | crate::world::BuildKind::Shrine)
}

fn sacred_mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Who is in a church or at a shrine at an hour. Nobody lives there, so
/// these are the building's own people, the same faces at the same
/// hours: the priest (or the shrine's keeper), the congregation at the
/// morning service and at evensong, the organist, and now and then
/// someone come in to pray alone.
pub(crate) fn sacred_folk(plan: &Plan, door: (i32, i32), seed: u32, hour: f32) -> Vec<Indoor> {
    use crate::interior::{Furn, Purpose, Spot};
    let base = sacred_mix(((seed as u64) << 32) ^ ((door.0 as u32 as u64) << 16) ^ (door.1 as u32 as u64) ^ 0x5AC2_ED00);
    let half = (hour * 2.0) as u64;
    let purpose = |s: &Spot| plan.room_of(s.cell).map(|r| plan.rooms[r].purpose);
    let on = |s: &Spot, k: Furn| plan.items.iter().any(|i| i.kind == k && i.covers(s.cell));
    let mut used = vec![false; plan.spots.len()];
    let mut out: Vec<Indoor> = Vec::new();
    let pick = |used: &mut Vec<bool>, out: &mut Vec<Indoor>, ok: &dyn Fn(&Spot) -> bool, who: u64, fig: u8| -> bool {
        let n = plan.spots.len();
        if n == 0 || out.len() >= FOLK_MAX {
            return false;
        }
        let off = (sacred_mix(who ^ half) % n as u64) as usize;
        let Some(k) = (0..n).map(|j| (j + off) % n).find(|&k| !used[k] && ok(&plan.spots[k])) else { return false };
        used[k] = true;
        let s = plan.spots[k];
        let w = Walker {
            who,
            fig,
            kind: crate::wayfarer::Kind::Resident,
            tile: plan.tile_of(s.cell),
            pos: (0.5, 0.5),
            face: s.face,
            walked: 0.0,
            moving: false,
            home: None,
            chore: 0,
        };
        out.push(Indoor { w, act: s.act, at: (plan.origin.0 as f32 + s.at.0, plan.origin.1 as f32 + s.at.1), face: s.face, trade: None });
        true
    };
    let priest = base | 1;
    let roll = |k: u64| (sacred_mix(base ^ k.wrapping_mul(0x2545_F491_4F6C_DD1D)) >> 11) as f32 / (1u64 << 53) as f32;
    if plan.kind == crate::world::BuildKind::Shrine {
        // The keeper tends it at first light and at dusk.
        if (6.0..9.0).contains(&hour) || (16.5..20.0).contains(&hour) {
            pick(&mut used, &mut out, &|s| s.act == Act::Stand, priest, crate::iso::CLERIC_FIG);
        }
        // Someone kneeling on the mat, most hours of the day.
        if (5.5..21.5).contains(&hour) && roll(half) < 0.55 {
            pick(&mut used, &mut out, &|s| s.act == Act::Sit, base ^ 0x51 ^ (half / 3), 0);
        }
        return out;
    }
    if !(6.5..21.0).contains(&hour) {
        return out;
    }
    let service = (8.0..10.0).contains(&hour);
    let evensong = (17.5..18.5).contains(&hour);
    // The priest: at the altar or the lectern in a service, at the
    // vestry desk in the late morning and the afternoon, saying the
    // office at the altar at noon, otherwise about the church.
    let in_room = |p: Purpose| move |s: &Spot| purpose(s) == Some(p);
    let placed = if service || evensong {
        let at_altar = half % 2 == 0;
        pick(&mut used, &mut out, &|s| s.act == Act::Stand && (purpose(s) == Some(Purpose::Chancel)) == at_altar, priest, crate::iso::CLERIC_FIG)
    } else if (10.0..12.0).contains(&hour) || (14.0..16.5).contains(&hour) {
        pick(&mut used, &mut out, &|s| s.act == Act::Sit && in_room(Purpose::TowerBase)(s), priest, crate::iso::CLERIC_FIG)
    } else {
        false
    };
    if !placed {
        pick(&mut used, &mut out, &|s| s.act == Act::Stand, priest, crate::iso::CLERIC_FIG);
    }
    let pews = plan.items.iter().filter(|i| i.kind == Furn::Pew).count() as u64;
    let n = if service {
        // The organist, then the faithful.
        pick(&mut used, &mut out, &|s| s.act == Act::Sit && on(s, Furn::Bench), base ^ 0x0A, 0);
        (pews / 2 + 2).min(4)
    } else if evensong {
        1 + (roll(0xE5) < 0.5) as u64
    } else {
        (roll(half) < 0.3) as u64
    };
    for k in 0..n {
        pick(&mut used, &mut out, &|s| s.act == Act::Sit && purpose(s) == Some(Purpose::Nave) && !on(s, Furn::Bench), base ^ (0x100 + k), 0);
    }
    out
}

impl App {
    /// Talking to someone indoors: in a church or at a shrine nobody
    /// stops to chat, they answer in a line.
    pub(crate) fn talk_indoor(&mut self, w: Walker) {
        let Some(i) = &self.indoors else { return };
        let f = self.indoor_folk.iter().find(|f| f.w.who == w.who).copied();
        // ---- trade ---- everyone here answers in the dialogue box
        // (app/dialogue.rs); a rod-selling tavern keeper offers the rack.
        let villager = w.kind.npc();
        let speak = |app: &mut App, role: &str, line: String, act| {
            let mut name = role.to_string();
            if let Some(c) = name.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            app.talk_line(villager, &name, role, line, act);
        };
        if let Some(tr) = f.and_then(|f| f.trade) {
            let rods = tr == crate::interior::Trade::Keeper && crate::interior::trade::sells_rods(&i.build) || tr == crate::interior::Trade::Shopkeeper;
            let act = match tr {
                _ if rods => super::dialogue::LineAct::Rods,
                // ---- fishing trade ----
                crate::interior::Trade::Teacher => super::dialogue::LineAct::School,
                _ => super::dialogue::LineAct::None,
            };
            let role = format!("{tr:?}").to_lowercase();
            speak(self, &role, tr.greeting(w.who ^ self.anim_tick / 200).to_string(), act);
            return;
        }
        // ---- civic and roman ----
        let staff = crate::interior::staff(i.plan.kind).filter(|_| w.home.is_none());
        if let (Some((_, what)), Some(f)) = (staff, f) {
            let line = match (what, f.act) {
                (_, Act::Sleep) => {
                    self.narrator.say("Asleep. You let them be.");
                    return;
                }
                ("guard", _) => "The guard looks you over. \"No visitors for the cells. Mind how you go.\"",
                ("watchman", _) => "The watchman nods. \"Quiet out there today. Quiet is good.\"",
                _ => "The keeper glances up from his log. \"Mind the oil on the stair.\"",
            };
            speak(self, what, line.to_string(), super::dialogue::LineAct::None);
            return;
        }
        // ---- end civic and roman ----
        let Some(i) = &self.indoors else { return };
        if !is_sacred(&i.plan) {
            return self.talk_walker(w);
        }
        let shrine = i.plan.kind == crate::world::BuildKind::Shrine;
        let pick = |v: &[&'static str]| v[(w.who as usize >> 3) % v.len()];
        let line = if w.fig == crate::iso::CLERIC_FIG {
            if shrine {
                pick(&["The keeper bows. \"She watches the boats. Leave her a little salt.\"", "\"Ring the bell if you are going out,\" says the keeper. \"She likes to know.\""])
            } else {
                pick(&[
                    "The priest smiles. \"Stay as long as you like. The pews are free.\"",
                    "\"Mind the third step of the pulpit,\" says the priest. \"It has opinions.\"",
                    "The priest looks up. \"Christenings on Thursday, if you know anyone.\"",
                ])
            }
        } else {
            pick(&["They are praying. You leave them to it.", "A nod, and a finger to the lips.", "\"For my brother's boat,\" they whisper, and go back to it."])
        };
        let role = match (w.fig == crate::iso::CLERIC_FIG, shrine) {
            (true, true) => "shrine keeper",
            (true, false) => "priest",
            _ => "worshipper",
        };
        speak(self, role, line.to_string(), super::dialogue::LineAct::None);
    }
}

/// What is said of a person, a wall or a floor in a sacred building, if
/// it differs from a house's.
fn sacred_words(plan: &Plan, folk: &[Indoor], h: Option<Hit>, c: (i32, i32)) -> Option<String> {
    use crate::interior::{Cell, FloorMat};
    if !is_sacred(plan) {
        return None;
    }
    let shrine = plan.kind == crate::world::BuildKind::Shrine;
    let s: &str = match h {
        Some(Hit::Person(k)) => match (folk.get(k)?.w.fig == crate::iso::CLERIC_FIG, shrine) {
            (true, true) => "The shrine's keeper, in a plain grey robe.",
            (true, false) => "The priest, in a black cassock, a stole round the neck.",
            (false, _) if folk[k].act == Act::Sit => "Someone at prayer, head bowed.",
            _ => "Someone come in out of the weather.",
        },
        Some(Hit::Item(_)) => return None,
        _ => match plan.at(c) {
            Cell::Wall if shrine => "The kerb of the plinth, worn smooth by bare feet.",
            Cell::Wall if plan.windows.iter().any(|w| w.cell == c) => "A lancet of coloured glass: a boat, a net full of fish, a star.",
            Cell::Wall => "Dressed stone, cold to the touch.",
            Cell::Gap if c == plan.front() => if shrine { "The way down off the plinth." } else { "The porch door, studded with iron." },
            Cell::Gap => "The south door into the nave.",
            Cell::Floor(r) => match (shrine, plan.rooms[r as usize].floor) {
                (true, _) => "Flagstones, swept clean.",
                (false, FloorMat::Brick) => "Red and yellow tiles laid in a pattern of fishes.",
                _ => "Flagstones, a name and a date cut into one of them.",
            },
            Cell::Out => return None,
        },
    };
    Some(s.into())
}

/// What using a sacred piece does: a line, nothing more.
fn sacred_use(it: crate::interior::Item, night: bool) -> Option<String> {
    use crate::interior::Furn::*;
    let s = match it.kind {
        Pew => "You sit in a pew a while. The quiet settles on you.",
        Altar => "You stand before the altar a moment, then step back.",
        AltarRail => "You kneel at the rail a moment.",
        Pulpit => "You think better of climbing into the pulpit.",
        Lectern => "You read a verse: \"They that go down to the sea in ships, that do business in great waters.\"",
        Font => "You dip your fingers in the font. The water is cold as the stone.",
        CandleStand => "You light a candle from another and set it on a pricket.",
        BellRope if night => "Not at this hour. The village is asleep.",
        BellRope => "You haul on the sally. High in the tower a bell speaks once, and the walls hum.",
        Ladder => "The ladder climbs into the dark of the ringing chamber. You stay down here.",
        Vestments => "Not yours to wear.",
        Desk => "The parish register lies open: births, banns and burials, in a careful hand.",
        AlmsBox => "You rattle the box. Not much in it.",
        Organ => "You press a key. Nothing: the bellows want someone to pump them.",
        Harmonium => "You pump the pedals and press a chord. It wheezes, then sings.",
        Idol => "You touch the worn stone for luck, as the fishers do.",
        OfferingTable | OfferingBowl => "You leave the offerings as they are.",
        Incense => "You light a stick of incense from the one burning. The smoke climbs straight up.",
        Mat => "You kneel on the mat a moment. The sea is very loud from here.",
        ShrineBell if night => "You lay a hand on the bell to still it. Not at night.",
        ShrineBell => "You strike the bell. The note goes out over the water and takes its time coming back.",
        Votives => "You read the names on the tablets. Boats, mostly, and who sailed them.",
        _ => return None,
    };
    Some(s.into())
}
// ---- end sacred ---------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    /// The nearest house with an interior to where a new game starts,
    /// with open ground on its doorstep.
    fn house(app: &App) -> Build {
        let (px, py) = (app.player.x, app.player.y);
        for r in 0..80i32 {
            for i in -r..=r {
                for (x, y) in [(px + i, py - r), (px + i, py + r), (px - r, py + i), (px + r, py + i)] {
                    if app.world.get_cached(x, y) != crate::world::Tile::DoorHouse {
                        continue;
                    }
                    let Some(b) = crate::world::build_at(x, y, app.world.seed) else { continue };
                    if b.door == (x, y) && crate::interior::enterable(&b) && app.world.get_cached(x, y + 1).walkable() {
                        return b;
                    }
                }
            }
        }
        panic!("no house near the start");
    }

    fn key(app: &mut App, c: char) {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }

    /// In through the door from the doorstep.
    fn go_in(app: &mut App) -> Build {
        let b = house(app);
        app.player.x = b.door.0;
        app.player.y = b.door.1 + 1;
        app.player.facing = (0, -1);
        app.interact_facing();
        assert!(app.indoors.is_some(), "the door did not open");
        for _ in 0..12 {
            app.tick();
        }
        b
    }

    fn cell(app: &App) -> (i32, i32) {
        app.indoors.as_ref().unwrap().cell
    }

    #[test]
    fn entering_and_leaving_puts_the_player_back_on_the_doorstep() {
        let mut app = App::fresh();
        let b = go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        // Walked in: past the door, standing on the floor of a room.
        assert!(matches!(plan.at(cell(&app)), crate::interior::Cell::Floor(_)), "at {:?}", cell(&app));
        assert_eq!((app.player.x, app.player.y), plan.tile_of(cell(&app)));
        // A save made indoors wakes on the doorstep.
        let s = app.current_save();
        assert_eq!((s.player_x, s.player_y), (b.door.0, b.door.1 + 1));
        // And out again the way they came.
        for _ in 0..40 {
            if app.indoors.is_none() {
                break;
            }
            key(&mut app, 's');
            app.tick();
            app.tick();
        }
        assert!(app.indoors.is_none(), "still inside at {:?}", app.indoors.as_ref().map(|i| i.cell));
        assert_eq!((app.player.x, app.player.y), (b.door.0, b.door.1 + 1));
        assert_eq!(app.indoor_slide(), None);
    }

    /// The stride runs on through the door and through every third of
    /// a tile indoors: no restart, no jump, and a calm cadence.
    #[test]
    fn the_stride_carries_through_the_door() {
        let tau = std::f32::consts::TAU;
        let mut app = App::fresh();
        let b = house(&app);
        app.player.x = b.door.0;
        app.player.y = b.door.1 + 2;
        // One step up to the door, then in, then about inside and out.
        app.step_dispatch(0, -1);
        let mut last = (app.walk_at(0.0).phase, app.anim_tick as f32, 0.0f32);
        let (mut total, mut most, mut secs) = (0.0f64, 0.0f64, 0.0f64);
        // Cycles a second between successive samples, so a jump shows
        // however far apart they are. Only where the legs are swinging:
        // a step taken from rest starts on the tick it was keyed in,
        // and that catch-up lands while the gait is still at nothing.
        let mut sample = |app: &App, f: f32| {
            let w = app.walk_at(f);
            let t = app.anim_tick as f32 + f;
            let d = ((w.phase - last.0) / tau).rem_euclid(1.0) as f64;
            let dt = (t - last.1) as f64 * 0.05;
            let seen = w.gait.min(last.2) > 0.3;
            last = (w.phase, t, w.gait);
            total += d;
            secs += dt;
            if seen {
                most = most.max(d / dt);
            }
        };
        for _ in 0..3 {
            app.tick();
            sample(&app, 0.5);
        }
        app.player.facing = (0, -1);
        app.interact_facing();
        assert!(app.indoors.is_some(), "the door did not open");
        for k in 0..40 {
            if k > 12 {
                key(&mut app, if k < 26 { 'k' } else { 'j' });
            }
            app.tick();
            for f in [0.0, 0.5] {
                sample(&app, f);
            }
        }
        // Never faster than 2.5 Hz between any two samples: a jump at a
        // tile, a third or the threshold would be far faster.
        assert!(total > 0.5 && most <= 2.5, "{total:.2} cycles in {secs:.2} s, {most:.2} Hz at most");
    }

    #[test]
    fn the_player_cannot_walk_through_walls_or_furniture() {
        let mut app = App::fresh();
        go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        let porch = porch(&plan);
        // Every way, far further than any room is wide.
        for c in ['k', 'h', 'k', 'l', 'k', 'l', 'j', 'h'] {
            for _ in 0..30 {
                key(&mut app, c);
                app.tick();
                app.tick();
                let Some(i) = &app.indoors else { return };
                assert!(plan.walkable(i.cell) || porch.contains(&i.cell), "{c} took the player onto {:?} ({:?})", i.cell, plan.at(i.cell));
            }
        }
    }

    #[test]
    fn indoors_keeps_its_direction_keys() {
        let mut app = App::fresh();
        go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        let at = cell(&app);
        let (code, to) = [('w', (0, -1)), ('a', (-1, 0)), ('d', (1, 0))]
            .into_iter()
            .map(|(k, d)| (k, (at.0 + d.0, at.1 + d.1)))
            .find(|(_, c)| plan.walkable(*c))
            .expect("the doorway must have an open neighbour");
        key(&mut app, code);
        assert_eq!(cell(&app), to);
    }

    #[test]
    fn a_click_on_furniture_walks_up_to_it() {
        let mut app = App::fresh();
        go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        let k = plan.items.iter().position(|i| i.solid && i.lift == 0.0).expect("an empty house");
        app.indoor_click(Hit::Item(k));
        for _ in 0..200 {
            app.tick();
        }
        let c = cell(&app);
        let it = plan.items[k];
        assert!(it.cells().any(|t| (t.0 - c.0).abs() + (t.1 - c.1).abs() == 1), "stopped at {c:?}, not beside {:?}", (it.x, it.y));
    }
    // ---- trade ----
    /// The nearest `kind` whose door is `tile`, with open ground on its
    /// doorstep.
    fn door_of(app: &App, kind: crate::world::BuildKind, tile: crate::world::Tile) -> Build {
        let (px, py) = (app.player.x, app.player.y);
        for r in 0..400i32 {
            for i in -r..=r {
                for (x, y) in [(px + i, py - r), (px + i, py + r), (px - r, py + i), (px + r, py + i)] {
                    let Some(b) = crate::world::build_at(x, y, app.world.seed) else { continue };
                    if b.kind == kind && b.door_tile == tile && b.door == (x, y) && app.world.get_cached(x, y + 1).walkable() {
                        return b;
                    }
                }
            }
        }
        panic!("no {kind:?} near the start");
    }

    fn knock(app: &mut App, b: &Build) {
        app.player.x = b.door.0;
        app.player.y = b.door.1 + 1;
        app.player.facing = (0, -1);
        app.interact_facing();
    }

    #[test]
    fn a_tavern_door_walks_in_and_the_bar_sells_rods() {
        let mut app = App::fresh();
        let b = door_of(&app, crate::world::BuildKind::Tavern, crate::world::Tile::DoorRod);
        knock(&mut app, &b);
        assert!(app.indoors.is_some(), "the tavern door did not open");
        assert!(matches!(app.scene, Scene::Overworld), "the door opened a menu, not the taproom");
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        let k = plan.items.iter().position(|i| i.kind == crate::interior::Furn::Bar).expect("a taproom without a bar");
        app.use_item(k);
        assert!(matches!(app.scene, Scene::RodShop { .. }), "the bar did not open the rods");
        app.exit_subscene();
        assert!(app.indoors.is_some(), "leaving the rod rack left the tavern");
        // The keeper talks, and offers the rods as a reply.
        if let Some(f) = app.indoor_folk.iter().find(|f| f.trade == Some(crate::interior::Trade::Keeper)).copied() {
            app.talk_indoor(f.w);
            assert!(matches!(app.scene, Scene::Dialogue { .. }), "the keeper did not talk");
            assert_eq!(app.talk_opts()[0].1, "See the rods");
            app.talk_choose(0);
            assert!(matches!(app.scene, Scene::RodShop { .. }), "the keeper did not open the rods");
            app.exit_subscene();
        }
    }

    // ---- fishing trade ----
    /// The rod shop and the school are walked into; the counter or the
    /// desk (walked up to and used) and the shopkeeper or the teacher
    /// (talked to) open the old menus; closing them keeps the player
    /// inside, and the door lets them out onto the doorstep.
    #[test]
    fn rod_shop_and_school_walk_in_and_serve_their_menus() {
        use crate::interior::{Furn, Trade};
        use crate::world::{BuildKind, Tile};
        for (kind, tile, piece, who) in [
            (BuildKind::RodShop, Tile::DoorRod, Furn::ShopCounter, Trade::Shopkeeper),
            (BuildKind::FishingSchool, Tile::DoorSchool, Furn::TeachDesk, Trade::Teacher),
        ] {
            let rods = tile == Tile::DoorRod;
            let menu = |app: &App| if rods { matches!(app.scene, Scene::RodShop { .. }) } else { matches!(app.scene, Scene::FishingSchool { .. }) };
            let mut app = App::fresh();
            app.set_hour(11.0);
            let b = door_of(&app, kind, tile);
            knock(&mut app, &b);
            assert!(app.indoors.is_some(), "{kind:?} was not walked into");
            assert!(matches!(app.scene, Scene::Overworld), "{kind:?} opened a menu at the door");
            for _ in 0..12 {
                app.tick();
            }
            let plan = app.indoors.as_ref().unwrap().plan.clone();
            let k = plan.items.iter().position(|i| i.kind == piece).unwrap_or_else(|| panic!("{kind:?} without a {piece:?}"));
            app.indoor_click(Hit::Item(k));
            for _ in 0..300 {
                app.tick();
                if menu(&app) {
                    break;
                }
            }
            let c = cell(&app);
            assert!(plan.items[k].cells().any(|t| (t.0 - c.0).abs() + (t.1 - c.1).abs() == 1), "{kind:?}: stopped at {c:?}, not at the {piece:?}");
            assert!(menu(&app), "{kind:?}: the {piece:?} did not open the menu");
            app.exit_subscene();
            assert!(app.indoors.is_some() && matches!(app.scene, Scene::Overworld), "{kind:?}: closing the menu left the building");
            let f = app.indoor_folk.iter().find(|f| f.trade == Some(who)).copied().unwrap_or_else(|| panic!("{kind:?}: no {who:?} at 11:00"));
            app.talk_indoor(f.w);
            assert!(matches!(app.scene, Scene::Dialogue { .. }), "{kind:?}: the {who:?} did not talk");
            assert_eq!(app.talk_opts()[0].1, if rods { "See the rods" } else { "Take a lesson" });
            app.talk_choose(0);
            assert!(menu(&app), "{kind:?}: the {who:?} did not open the menu");
            app.exit_subscene();
            assert!(app.indoors.is_some(), "{kind:?}: talking left the building");
            // Out by a click on the doorstep: the walk goes round the furniture.
            app.indoor_click(Hit::Out(plan.doorstep()));
            for _ in 0..400 {
                if app.indoors.is_none() {
                    break;
                }
                app.tick();
            }
            assert!(app.indoors.is_none(), "{kind:?}: could not walk out, at {:?}", app.indoors.as_ref().map(|i| i.cell));
            assert_eq!((app.player.x, app.player.y), (b.door.0, b.door.1 + 1));
        }
    }

    /// Cottages and lake huts whose door is the rod shop's or the
    /// school's still open the menu at the door.
    #[test]
    fn other_rod_and_school_doors_still_open_their_menus() {
        use crate::world::Tile;
        let app = App::fresh();
        let (px, py) = (app.player.x, app.player.y);
        let mut seen = [false; 2];
        'look: for r in 0..700i32 {
            for i in -r..=r {
                for (x, y) in [(px + i, py - r), (px + i, py + r), (px - r, py + i), (px + r, py + i)] {
                    let Some(b) = crate::world::build_at(x, y, app.world.seed) else { continue };
                    let n = match b.door_tile {
                        Tile::DoorRod => 0,
                        Tile::DoorSchool => 1,
                        _ => continue,
                    };
                    if seen[n] || b.door != (x, y) || crate::interior::enterable(&b) || !app.world.get_cached(x, y + 1).walkable() {
                        continue;
                    }
                    seen[n] = true;
                    let mut app = App::fresh();
                    knock(&mut app, &b);
                    assert!(app.indoors.is_none(), "{:?} at {:?} was walked into", b.kind, b.door);
                    let ok = if n == 0 { matches!(app.scene, Scene::RodShop { .. }) } else { matches!(app.scene, Scene::FishingSchool { .. }) };
                    assert!(ok, "{:?} at {:?} did not open its menu", b.kind, b.door);
                    if seen == [true; 2] {
                        break 'look;
                    }
                }
            }
        }
        assert!(seen.iter().any(|&s| s), "no rod-shop or school cottage near the start");
    }
    // ---- end trade ----

    // ---- indoor highlight ----

    /// A frame through the player's camera at the full indoor zoom.
    fn frame(app: &App) -> Frame {
        Frame { player: (app.player.x, app.player.y), slide: app.view_slide(), zoom: 2.5, w: 1500, h: 1000 }
    }

    /// The output pixel a point (plan cell fractions, height over the
    /// floor) is drawn at.
    fn screen(app: &App, fr: Frame, c: (f32, f32), y: f32) -> (f32, f32) {
        let i = app.indoors.as_ref().unwrap();
        let iv = app.inside_view().unwrap();
        let o = i.plan.origin;
        let p = (o.0 as f32 + c.0 / SUB as f32, o.1 as f32 + c.1 / SUB as f32, y);
        crate::iso::lit_screen(&app.world, &iv, fr.player, fr.w, fr.h, fr.slide, fr.zoom, p)
    }

    /// The hover sprite as `paint_hover` builds it.
    fn hover_sprite(app: &App, fr: Frame) -> Option<crate::iso::Sprite> {
        let lit = app.indoor_lit();
        let mut parts = Vec::new();
        parts.extend(lit.walk.map(|c| (Highlight::Cell(c), crate::iso::LIT_RING)));
        parts.extend(lit.hover.map(|l| (l, crate::iso::LIT_HOVER)));
        crate::iso::lit_sprite(&app.world, fr.player, fr.w, fr.h, fr.slide, fr.zoom, &app.inside_view().unwrap(), &parts)
    }

    /// Whether `s` draws the hover outline both left and right of `p`
    /// on its row: the point is inside it.
    fn enclosed(s: &crate::iso::Sprite, p: (f32, f32)) -> bool {
        let (x, y) = (p.0 as i32 - s.x, p.1 as i32 - s.y);
        if x < 0 || y < 0 || x >= s.w || y >= s.h {
            return false;
        }
        let on = |x: i32| {
            let i = ((y * s.w + x) * 4) as usize;
            s.px[i..i + 4] == crate::iso::LIT_HOVER
        };
        (0..x).any(on) && (x..s.w).any(on)
    }

    #[test]
    fn hovering_any_cell_of_a_piece_outlines_the_whole_piece() {
        let mut app = App::fresh();
        go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        let fr = frame(&app);
        let (mut whole, mut blocks) = (0, 0);
        for (k, it) in plan.items.iter().enumerate() {
            if it.w * it.h < 2 || it.lift != 0.0 || !it.solid || it.kind.height() == crate::interior::Height::Flat {
                continue;
            }
            let top = it.kind.top().max(0.1) * 0.8;
            let mut hit = 0;
            for c in it.cells() {
                let (px, py) = screen(&app, fr, (c.0 as f32 + 0.5, c.1 as f32 + 0.5), top);
                app.indoor_mouse(Press::Move, fr, px, py);
                let lit = app.indoor_lit();
                // Something in front can take the pointer; this piece
                // has to be lit whole whenever it has it.
                if app.indoor_hover != Some(Hit::Item(k)) {
                    continue;
                }
                hit += 1;
                assert_eq!(lit.hover, Some(Highlight::Item(k)), "{:?} cell {c:?}", it.kind);
                let s = hover_sprite(&app, fr).expect("nothing drawn");
                // A solid block of a piece covers the middle of every
                // cell it stands on, so the outline has to go round all
                // of them. (A hoist or a ladder is open framing.)
                use crate::interior::Furn::*;
                if matches!(it.kind, Bed | Table | Bench | Chest | Cupboard | Dresser | Counter | Pew | Desk | Altar | Barrel | Sacks) {
                    blocks += 1;
                    for d in it.cells() {
                        let p = screen(&app, fr, (d.0 as f32 + 0.5, d.1 as f32 + 0.5), top);
                        assert!(enclosed(&s, p), "{:?}: hovering {c:?} left {d:?} outside the outline", it.kind);
                    }
                }
                // And a ring where a click on it would walk to.
                if let Some(w) = lit.walk {
                    assert!(it.cells().any(|t| (t.0 - w.0).abs() + (t.1 - w.1).abs() == 1), "walk ring at {w:?}, not beside {:?}", it.kind);
                }
            }
            if hit == it.w * it.h {
                whole += 1;
            }
        }
        assert!(whole > 0, "no multi-cell piece took the pointer on every one of its cells");
        assert!(blocks > 1, "no solid multi-cell piece was checked");
    }

    #[test]
    fn hovering_empty_floor_rings_that_cell() {
        let mut app = App::fresh();
        go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        let fr = frame(&app);
        let mut rung = 0;
        for c in (0..plan.h).flat_map(|y| (0..plan.w).map(move |x| (x, y))) {
            if !plan.walkable(c) || plan.items.iter().any(|it| it.covers(c)) || app.folk_on(c).is_some() {
                continue;
            }
            let (px, py) = screen(&app, fr, (c.0 as f32 + 0.5, c.1 as f32 + 0.5), 0.0);
            app.indoor_mouse(Press::Move, fr, px, py);
            let lit = app.indoor_lit();
            match app.indoor_hover {
                Some(Hit::Floor(f)) if f == c => {
                    assert_eq!(lit.hover, Some(Highlight::Cell(c)));
                    assert_eq!(lit.walk, None, "the hovered cell is where it walks");
                    let s = hover_sprite(&app, fr).expect("nothing drawn");
                    let (x, y) = (px as i32 - s.x, py as i32 - s.y);
                    assert!(x >= 0 && y >= 0 && x < s.w && y < s.h, "ring off the pointer at {c:?}");
                    rung += 1;
                }
                // Something standing in front took the pointer.
                Some(Hit::Item(_) | Hit::Person(_)) => assert!(lit.hover.is_some()),
                h => panic!("floor at {c:?} picked as {h:?}"),
            }
        }
        assert!(rung > 0, "no open floor in the house");
        // Off the world: nothing.
        assert!(app.clear_indoor_hover());
        assert_eq!(app.indoor_lit().hover, None);
    }

    #[test]
    fn the_piece_faced_is_outlined_for_the_keys() {
        let mut app = App::fresh();
        go_in(&mut app);
        let plan = app.indoors.as_ref().unwrap().plan.clone();
        // A piece with open floor beside it, and the cell that names it.
        let (k, at, d) = plan
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.solid && it.lift == 0.0)
            .find_map(|(k, it)| {
                it.cells().find_map(|c| {
                    [(0, 1), (1, 0), (0, -1), (-1, 0)].into_iter().find_map(|d: (i32, i32)| {
                        let n = (c.0 - d.0, c.1 - d.1);
                        (app.walkable_in(n) && !it.covers(n) && app.hit_cell(c) == Some(Hit::Item(k))).then_some((k, n, d))
                    })
                })
            })
            .expect("no piece with floor beside it");
        let i = app.indoors.as_mut().unwrap();
        i.cell = at;
        i.face = d;
        assert_eq!(app.indoor_lit().focus, Some(Highlight::Item(k)));
        // What `x` would describe is what is lit.
        assert_eq!(app.faced().and_then(|c| app.hit_cell(c)), Some(Hit::Item(k)));
        let fr = frame(&app);
        let s = crate::iso::lit_sprite(&app.world, fr.player, fr.w, fr.h, fr.slide, fr.zoom, &app.inside_view().unwrap(), &[(Highlight::Item(k), crate::iso::LIT_FOCUS)]);
        assert!(s.is_some_and(|s| s.px.chunks_exact(4).any(|p| p == crate::iso::LIT_FOCUS)), "no yellow outline drawn");
        // Hovering the same piece does not draw it twice.
        app.indoor_hover = Some(Hit::Item(k));
        assert_eq!(app.indoor_lit().hover, None);
        // Turned away from it, it goes dark.
        app.indoors.as_mut().unwrap().face = (-d.0, -d.1);
        assert_ne!(app.indoor_lit().focus, Some(Highlight::Item(k)));
    }

    /// Cost of the highlight per pointer move: the pick, the highlight
    /// state and both sprites, over a grid of pointer positions.
    /// `cargo test --release -- --ignored --exact
    /// app::indoors::tests::highlight_timing --nocapture`
    #[test]
    #[ignore]
    fn highlight_timing() {
        let mut app = App::fresh();
        go_in(&mut app);
        let fr = frame(&app);
        let iv = app.inside_view().unwrap();
        let (mut pick, mut lit, mut spr) = (Vec::new(), Vec::new(), Vec::new());
        let (mut piece_spr, mut floor_spr) = (Vec::new(), Vec::new());
        let mut bytes = 0usize;
        for gy in 0..20 {
            for gx in 0..30 {
                let (px, py) = (fr.w as f32 * (gx as f32 + 0.5) / 30.0, fr.h as f32 * (gy as f32 + 0.5) / 20.0);
                let t = Instant::now();
                app.indoor_mouse(Press::Move, fr, px, py);
                pick.push(t.elapsed().as_secs_f64() * 1e3);
                let t = Instant::now();
                let l = app.indoor_lit();
                lit.push(t.elapsed().as_secs_f64() * 1e3);
                let t = Instant::now();
                let mut parts = Vec::new();
                parts.extend(l.walk.map(|c| (Highlight::Cell(c), crate::iso::LIT_RING)));
                parts.extend(l.hover.map(|h| (h, crate::iso::LIT_HOVER)));
                let s = crate::iso::lit_sprite(&app.world, fr.player, fr.w, fr.h, fr.slide, fr.zoom, &iv, &parts);
                let f = l.focus.and_then(|h| crate::iso::lit_sprite(&app.world, fr.player, fr.w, fr.h, fr.slide, fr.zoom, &iv, &[(h, crate::iso::LIT_FOCUS)]));
                let dt = t.elapsed().as_secs_f64() * 1e3;
                spr.push(dt);
                match l.hover {
                    Some(Highlight::Cell(_)) => floor_spr.push(dt),
                    Some(_) => piece_spr.push(dt),
                    None => {}
                }
                bytes = bytes.max(s.map_or(0, |s| s.px.len())).max(f.map_or(0, |s| s.px.len()));
            }
        }
        let stat = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            (v.iter().sum::<f64>() / v.len() as f64, v[v.len() / 2], v[v.len() * 99 / 100], v[v.len() - 1])
        };
        for (name, v) in [("pick", &mut pick), ("indoor_lit", &mut lit), ("sprites, all", &mut spr), ("sprites, piece hovered", &mut piece_spr), ("sprites, floor hovered", &mut floor_spr)] {
            if v.is_empty() {
                continue;
            }
            let (mean, med, p99, max) = stat(v);
            eprintln!("{name}: mean {mean:.3} ms, median {med:.3}, p99 {p99:.3}, max {max:.3} (n {})", v.len());
        }
        eprintln!("largest sprite {} KB raw", bytes / 1024);
    }
}
