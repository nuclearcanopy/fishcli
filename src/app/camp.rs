//! App glue for camping: the camp menu, pitching, the build minigame,
//! cooking at the fire, sleeping, the P.D.S., and publishing the camp to
//! the renderer. Rules live in `camp` and `cooking`; models in
//! `iso/camp.rs`.

use super::*;
use crate::camp::{Boost, Cost, Part, Pitch, Pose, Show, Stow, Tempo};
use crate::cooking::{self, Ing, Input, Run, Src};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

/// Game-clock seconds in a game hour.
const HOUR: u64 = 360;

/// Building or packing one piece.
pub(crate) struct Job {
    part: Part,
    packing: bool,
    tempo: Tempo,
    /// Animation phase, radians: one blow per turn.
    anim: f32,
    phase: usize,
    /// Seconds left on the "wrong key" flash.
    wrong: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Camp,
    Pds,
    Cook,
    Dishes,
    Pantry,
}

const TABS: [Tab; 5] = [Tab::Camp, Tab::Pds, Tab::Cook, Tab::Dishes, Tab::Pantry];

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Camp => "camp",
            Tab::Pds => "P.D.S.",
            Tab::Cook => "cookbook",
            Tab::Dishes => "dishes",
            Tab::Pantry => "pantry",
        }
    }
}

pub(crate) struct Panel {
    pub(crate) tab: Tab,
    pub(crate) sel: usize,
    /// Opened at a village kitchen: crafting, the pantry and selling.
    kitchen: bool,
}

#[derive(Clone)]
enum Act {
    None,
    Craft,
    Pitch,
    Build(Part),
    Pack(Part),
    Upgrade(Part),
    Sleep,
    Take(usize),
    Put(Stow),
    Cook(usize),
    Eat(usize),
    Sell(usize),
    Buy(&'static str),
}

struct Row {
    text: String,
    note: String,
    ok: bool,
    act: Act,
}

/// Runtime camp state that is not saved.
#[derive(Default)]
pub(crate) struct Rt {
    pub(crate) job: Option<Job>,
    pub(crate) run: Option<Run>,
    pub(crate) panel: Option<Panel>,
    /// Walk back to the camp, then do this.
    pending: Option<(Part, bool)>,
    t0: Option<std::time::Instant>,
    last: f64,
    /// Fire as drawn, eased.
    fire: f32,
    /// Weather the camp last reacted to.
    told: Option<crate::weather::Weather>,
    lens: Lens,
}

/// Camera magnification while building: the piece and the player both
/// fill the view.
pub(crate) const BUILD_ZOOM: f32 = 2.5;
/// Closer on the fire while cooking.
pub(crate) const COOK_ZOOM: f32 = 3.0;
/// Seconds to ease in or out, as the house interiors do.
const LENS_EASE: f32 = 0.45;

/// The camp zoom as it eases: progress 0..1 and what full zoom is.
#[derive(Default, Clone, Copy)]
struct Lens {
    t: f32,
    zoom: f32,
    focus: (f32, f32),
    blur: f32,
}

impl Lens {
    /// What the camera shows now: magnification, eye offset, blur.
    fn now(&self) -> (f32, (f32, f32), f32) {
        let e = self.t * self.t * (3.0 - 2.0 * self.t);
        (1.0 + (self.zoom.max(1.0) - 1.0) * e, (self.focus.0 * e, self.focus.1 * e), self.blur * e)
    }
}

fn cost_line(c: &Cost) -> String {
    let mut v = Vec::new();
    if c.valu > 0 {
        v.push(format!("{}$V", c.valu));
    }
    if c.wood > 0 {
        v.push(format!("{} wood", c.wood));
    }
    for (n, k) in c.items {
        v.push(format!("{k} {n}"));
    }
    for (n, k) in c.ingots {
        v.push(format!("{k} {n} ingot"));
    }
    if v.is_empty() {
        "free".into()
    } else {
        v.join(", ")
    }
}

fn food_item(name: &str, note: &str) -> crate::item::Item {
    crate::item::Item { name: name.to_string(), category: crate::item::Category::Plant, description: note.to_string() }
}

impl App {
    /// On load: a camp whose ground the world has since taken (a town
    /// moved onto it, a tree grew through it) is rolled up and the kit
    /// kept, with a line saying so.
    pub(crate) fn roll_up_lost_camp(&mut self) {
        let Some(p) = self.camp.pitch.as_ref() else { return };
        let (x, y) = (p.x, p.y);
        let Err(why) = crate::camp::check_site(&AppGround(self), x, y) else { return };
        self.camp.pitch = None;
        let what = match why {
            crate::camp::Refusal::NearSettlement => "a settlement stands there now",
            crate::camp::Refusal::Water => "water has come up round it",
            crate::camp::Refusal::Road => "a road runs through it now",
            crate::camp::Refusal::Farm => "it is somebody's field now",
            _ => "the ground is no longer clear",
        };
        self.narrator.say(format!("Your camp had to come down: {what}. The set is back in your pack."));
    }

    fn camp_now(&mut self) -> f64 {
        let t0 = *self.camp_rt.t0.get_or_insert_with(std::time::Instant::now);
        t0.elapsed().as_secs_f64()
    }

    fn camp_centre(&self) -> Option<(i32, i32)> {
        self.camp.pitch.as_ref().map(|p| (p.x, p.y))
    }

    /// A camp piece blocks walking.
    pub(crate) fn camp_blocks(&self, x: i32, y: i32) -> bool {
        self.world.dim == crate::world::Dimension::Surface && self.camp.piece_at(x, y).is_some()
    }

    pub(crate) fn camp_name_at(&self, x: i32, y: i32) -> Option<String> {
        let p = self.camp.piece_at(x, y)?;
        p.tier(self.camp.tier(p)).map(|t| t.name.to_string())
    }

    pub(crate) fn camp_describe(&self, x: i32, y: i32) -> Option<String> {
        let p = self.camp.piece_at(x, y)?;
        let t = p.tier(self.camp.tier(p))?;
        let pct = (self.camp.standing(p) * 100.0).round();
        Some(if pct >= 100.0 { t.blurb.to_string() } else { format!("{} ({pct}% up). {}", t.name, t.blurb) })
    }

    // ---- inventory --------------------------------------------------

    fn item_count(&self, name: &str) -> u32 {
        self.player.items.iter().filter(|i| i.name.eq_ignore_ascii_case(name)).count() as u32
    }

    fn take_items(&mut self, name: &str, mut n: u32) {
        while n > 0 {
            let Some(i) = self.player.items.iter().position(|i| i.name.eq_ignore_ascii_case(name)) else { break };
            self.player.items.remove(i);
            n -= 1;
        }
    }

    fn missing(&self, c: &Cost) -> Vec<String> {
        let mut m = Vec::new();
        if self.player.valu < c.valu {
            m.push(format!("{}$V", c.valu - self.player.valu));
        }
        if self.player.wood < c.wood {
            m.push(format!("{} wood", c.wood - self.player.wood));
        }
        for (n, k) in c.items {
            let have = self.item_count(n);
            if have < *k {
                m.push(format!("{} {n}", k - have));
            }
        }
        for (n, k) in c.ingots {
            let have = self.player.ingots.get(*n).copied().unwrap_or(0);
            if have < *k {
                m.push(format!("{} {n} ingot", k - have));
            }
        }
        m
    }

    fn pay(&mut self, c: &Cost) {
        self.player.valu -= c.valu;
        self.player.wood -= c.wood;
        for (n, k) in c.items {
            self.take_items(n, *k);
        }
        for (n, k) in c.ingots {
            if let Some(v) = self.player.ingots.get_mut(*n) {
                *v -= *k;
            }
        }
    }

    /// Crops are looked up here and only here: the `crop:<id>` stack a
    /// crop store or the pantry put in the pack (`crate::crops`), and any
    /// loose item of the same name an older save bought.
    pub(crate) fn crop_have(&self, id: &str) -> u32 {
        self.player.bait.count(&crate::crops::bait_id(id)) + self.item_count(id)
    }

    /// Takes from the crop stack first, then the loose items.
    pub(crate) fn crop_take(&mut self, id: &str, n: u32) {
        let bid = crate::crops::bait_id(id);
        let from_stack = n.min(self.player.bait.count(&bid));
        if from_stack > 0 {
            if let Some(s) = self.player.bait.stock.get_mut(&bid) {
                *s -= from_stack;
                if *s == 0 {
                    self.player.bait.stock.remove(&bid);
                }
            }
            if self.player.bait.count(&bid) == 0 && self.player.bait.active.as_deref() == Some(bid.as_str()) {
                self.player.bait.active = None;
            }
        }
        if n > from_stack {
            self.take_items(id, n - from_stack);
        }
    }

    fn ing_have(&self, i: &Ing) -> u32 {
        match i.src {
            Src::Fish(_) | Src::Species(_) => self.player.inventory.iter().filter(|f| cooking::fish_fits(i, f)).count() as u32,
            Src::Forage | Src::Staple(_) => self.item_count(i.id),
            Src::Crop { .. } => self.crop_have(i.id),
        }
    }

    fn ing_take(&mut self, i: &Ing, mut n: u32) {
        match i.src {
            Src::Fish(_) | Src::Species(_) => {
                // Cheapest fitting fish first: a family recipe should
                // not eat the prize of the day.
                while n > 0 {
                    let pick = self
                        .player
                        .inventory
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| cooking::fish_fits(i, f))
                        .min_by_key(|(_, f)| f.sell_price())
                        .map(|(k, _)| k);
                    let Some(k) = pick else { break };
                    self.player.inventory.remove(k);
                    n -= 1;
                }
            }
            Src::Forage | Src::Staple(_) => self.take_items(i.id, n),
            Src::Crop { .. } => self.crop_take(i.id, n),
        }
    }

    fn recipe_missing(&self, r: &cooking::Recipe) -> Vec<String> {
        if self.jump.free_cook {
            return Vec::new();
        }
        r.ings
            .iter()
            .filter_map(|(id, n)| {
                let i = cooking::ing_by(id)?;
                let have = self.ing_have(i);
                (have < *n).then(|| format!("{} {}", n - have, i.name))
            })
            .collect()
    }

    /// Wild ingredients turn up while foraging. Hooked from
    /// `try_forage_at`.
    pub(crate) fn camp_forage(&mut self, action: crate::forage::ForageAction, biome: crate::world::Biome) {
        use crate::forage::ForageAction as F;
        if matches!(action, F::PickBerries) {
            self.player.items.push(food_item("wild berries", "Foraged. Good in a camp kitchen."));
            self.narrator.say("You also gather some wild berries.".to_string());
            return;
        }
        if crate::fish::next_rand_f32(&mut self.rng_state) > 0.40 {
            return;
        }
        let tree = matches!(action, F::SearchTrunk | F::SearchLeaves | F::SearchRoots);
        let flower = matches!(action, F::SearchFlower);
        let table = cooking::forage_finds(tree, flower, biome);
        if let Some(name) = crate::forage::pick(table, &mut self.rng_state) {
            self.player.items.push(food_item(name, "Foraged. Good in a camp kitchen."));
            self.narrator.say(format!("You also gather some {name}."));
        }
    }

    // ---- the menu ---------------------------------------------------

    /// Open the camp menu. `kitchen`: at a village kitchen.
    pub(crate) fn open_camp_menu(&mut self, cook: bool, kitchen: bool) {
        self.menu = None;
        let tab = if cook { Tab::Cook } else { Tab::Camp };
        self.camp_rt.panel = Some(Panel { tab, sel: 0, kitchen });
    }

    fn tabs(&self) -> Vec<Tab> {
        let kitchen = self.camp_rt.panel.as_ref().is_some_and(|p| p.kitchen);
        TABS.into_iter().filter(|t| *t != Tab::Pantry || kitchen).collect()
    }

    fn at_centre(&self) -> bool {
        self.camp_centre() == Some((self.player.x, self.player.y))
    }

    fn rows(&self, tab: Tab, kitchen: bool) -> Vec<Row> {
        let mut v = Vec::new();
        let c = &self.camp;
        match tab {
            Tab::Camp => {
                if !c.owned {
                    let miss = self.missing(&crate::camp::CAMP_SET);
                    v.push(Row {
                        text: "Craft a camp set".into(),
                        note: if kitchen {
                            format!("Hay Bed, Campfire and P.D.S. Pouch in one roll. Costs {}.", cost_line(&crate::camp::CAMP_SET))
                        } else {
                            "Only the cook at a village kitchen (the town's cooking pot) can sew you one.".into()
                        },
                        ok: kitchen && miss.is_empty(),
                        act: Act::Craft,
                    });
                    return v;
                }
                match &c.pitch {
                    None => v.push(Row {
                        text: "Pitch camp here".into(),
                        note: format!(
                            "Anywhere in the wild on open dry ground, at least {} tiles from any settlement.",
                            crate::camp::SETTLEMENT_MARGIN
                        ),
                        ok: !kitchen,
                        act: Act::Pitch,
                    }),
                    Some(p) => {
                        let far = (p.x - self.player.x).abs().max((p.y - self.player.y).abs());
                        if far > 12 {
                            v.push(Row {
                                text: format!("Your camp stands at {},{}", p.x, p.y),
                                note: "Walk back to it to build, cook or sleep.".into(),
                                ok: false,
                                act: Act::None,
                            });
                        }
                    }
                }
                for part in Part::ALL {
                    let t = c.tier(part);
                    let Some(tier) = part.tier(t) else { continue };
                    let n = tier.phases.len();
                    let built = c.pitch.as_ref().map(|s| s.built[part.idx()]).unwrap_or(0.0);
                    if c.pitch.is_some() {
                        if built < n as f32 {
                            v.push(Row {
                                text: format!("{} {}: {}", if built > 0.0 { "Resume" } else { "Build" }, part.label(), tier.name),
                                note: format!("{} phases, {:.0}% up. Tap the key shown, in rhythm.", n, built / n as f32 * 100.0),
                                ok: true,
                                act: Act::Build(part),
                            });
                        }
                        if built > 0.0 {
                            v.push(Row {
                                text: format!("Pack {}: {}", part.label(), tier.name),
                                note: "Take it down, piece by piece. Quicker than putting it up.".into(),
                                ok: true,
                                act: Act::Pack(part),
                            });
                        }
                    }
                    if let Some(next) = part.tier(t + 1) {
                        let miss = self.missing(&next.cost);
                        let packed = built <= 0.0;
                        v.push(Row {
                            text: format!("Upgrade {} to {}", part.label(), next.name),
                            note: if !packed {
                                format!("Pack the {} first. Unlocks: {}. Costs {}.", tier.name, next.unlocks, cost_line(&next.cost))
                            } else if miss.is_empty() {
                                format!("Unlocks: {}. Costs {}.", next.unlocks, cost_line(&next.cost))
                            } else {
                                format!("Unlocks: {}. Missing {}.", next.unlocks, miss.join(", "))
                            },
                            ok: packed && miss.is_empty(),
                            act: Act::Upgrade(part),
                        });
                    }
                }
                if c.complete(Part::Shelter) {
                    let w = self.current_weather();
                    let ok = crate::camp::sheltered(c.tier(Part::Shelter), w);
                    v.push(Row {
                        text: "Sleep".into(),
                        note: if ok {
                            "Sleep eight hours: full stamina and a rested bonus.".into()
                        } else {
                            format!("Not in this {}. Needs a better shelter.", w.value().to_lowercase())
                        },
                        ok,
                        act: Act::Sleep,
                    });
                }
            }
            Tab::Pds => {
                let reach = self.pds_open();
                v.push(Row {
                    text: format!("P.D.S. {}/{} stacks", c.pds.len(), c.slots()),
                    note: if reach {
                        "Enter takes a stack out. Below: enter puts a stack from your pack in.".into()
                    } else {
                        "Reachable only while it stands at your camp. Contents weigh nothing packed.".into()
                    },
                    ok: false,
                    act: Act::None,
                });
                for (i, (s, n)) in c.pds.iter().enumerate() {
                    v.push(Row { text: format!("{} x{n}", s.name()), note: "In the P.D.S.".into(), ok: reach, act: Act::Take(i) });
                }
                v.push(Row { text: "-- your pack --".into(), note: String::new(), ok: false, act: Act::None });
                let mut fish: Vec<(String, u32)> = Vec::new();
                for f in &self.player.inventory {
                    match fish.iter_mut().find(|(n, _)| *n == f.name) {
                        Some((_, k)) => *k += 1,
                        None => fish.push((f.name.clone(), 1)),
                    }
                }
                for (name, k) in fish {
                    v.push(Row { text: format!("{name} x{k}"), note: "Fish.".into(), ok: reach, act: Act::Put(Stow::Fish(name)) });
                }
                let mut items: Vec<(crate::item::Item, u32)> = Vec::new();
                for it in &self.player.items {
                    match items.iter_mut().find(|(i, _)| i.name == it.name && i.category == it.category) {
                        Some((_, k)) => *k += 1,
                        None => items.push((it.clone(), 1)),
                    }
                }
                for (it, k) in items {
                    v.push(Row { text: format!("{} x{k}", it.name), note: it.category.label().into(), ok: reach, act: Act::Put(Stow::Item(it)) });
                }
                if self.player.wood > 0 {
                    v.push(Row { text: format!("wood x{}", self.player.wood), note: "Logs.".into(), ok: reach, act: Act::Put(Stow::Wood) });
                }
                for (ore, k) in self.player.ingots.iter().filter(|(_, k)| **k > 0) {
                    v.push(Row { text: format!("{ore} ingot x{k}"), note: "Ingots.".into(), ok: reach, act: Act::Put(Stow::Ingot(ore.clone())) });
                }
                for (id, g) in &c.dishes {
                    v.push(Row {
                        text: Stow::Dish(id.clone(), *g).name(),
                        note: "A dish.".into(),
                        ok: reach,
                        act: Act::Put(Stow::Dish(id.clone(), *g)),
                    });
                }
            }
            Tab::Cook => {
                let kt = if c.complete(Part::Kitchen) { c.tier(Part::Kitchen) } else { 0 };
                let mut order: Vec<usize> = (0..cooking::RECIPES.len()).collect();
                order.sort_by_key(|&i| (cooking::RECIPES[i].tier, i));
                for i in order {
                    let r = &cooking::RECIPES[i];
                    let miss = self.recipe_missing(r);
                    let steps: Vec<&str> = r.steps.iter().map(|s| s.name()).collect();
                    let tier_name = Part::Kitchen.tier(r.tier).map(|t| t.name).unwrap_or("?");
                    let made = self.cooking_mastery.get(i).copied().unwrap_or(0);
                    let stat = crate::effects::Stat::ALL.iter().find(|s| s.key() == r.stat).map(|s| s.label()).unwrap_or(r.stat);
                    let gain = if r.stat == "stamina_max" { format!("+{:.0} {stat}", r.pct) } else { format!("+{:.0}% {stat}", r.pct) };
                    let note = if c.tier(Part::Kitchen) < r.tier && !self.jump.free_cook {
                        format!("Locked: needs a {tier_name}. {gain}, {}h.", r.hours)
                    } else if miss.is_empty() {
                        format!("{} | {gain} for {}h, +{:.0} stamina | cooked {made}x", steps.join(" > "), r.hours, r.stamina)
                    } else {
                        format!("Missing {} | {}", miss.join(", "), steps.join(" > "))
                    };
                    let need: Vec<String> = r.ings.iter().map(|(id, n)| format!("{n} {}", cooking::ing_by(id).map(|i| i.name).unwrap_or(id))).collect();
                    v.push(Row {
                        text: format!("T{} {:<26} {}", r.tier, r.name, need.join(", ")),
                        note: format!("{} {note}", r.blurb),
                        ok: kt >= r.tier && miss.is_empty(),
                        act: if c.tier(Part::Kitchen) >= r.tier { Act::Cook(i) } else { Act::None },
                    });
                }
            }
            Tab::Dishes => {
                if c.dishes.is_empty() {
                    v.push(Row { text: "(no dishes)".into(), note: "Cook something at your camp.".into(), ok: false, act: Act::None });
                }
                for (i, (id, g)) in c.dishes.iter().enumerate() {
                    let Some(r) = cooking::recipe(id) else { continue };
                    let gr = &cooking::GRADES[(*g as usize).min(4)];
                    let price = (cooking::base_value(r) as f32 * gr.mult) as u64;
                    v.push(Row {
                        text: format!("{} {}", gr.name, r.name),
                        note: if kitchen {
                            format!("enter eats it; s sells it here for {price}$V")
                        } else {
                            format!("enter eats it. Sells for {price}$V at a village kitchen.")
                        },
                        ok: true,
                        act: Act::Eat(i),
                    });
                }
            }
            Tab::Pantry => {
                for i in cooking::INGS {
                    let price = match i.src {
                        Src::Staple(p) => p,
                        Src::Crop { pantry: Some(p) } => p,
                        _ => continue,
                    };
                    v.push(Row {
                        text: format!("{:<14} {price}$V   (have {})", i.name, self.ing_have(i)),
                        note: match i.src {
                            Src::Crop { .. } => "Brought in from far-off farms, at two to four times a crop store's price. Enter buys one, B buys five.".into(),
                            _ => "A pantry staple. Enter buys one, B buys five.".into(),
                        },
                        ok: self.player.valu >= price,
                        act: Act::Buy(i.id),
                    });
                }
            }
        }
        v
    }

    fn pds_open(&self) -> bool {
        self.camp.complete(Part::Storage) && self.near_camp(2)
    }

    fn near_camp(&self, r: i32) -> bool {
        self.camp_centre().is_some_and(|(x, y)| (x - self.player.x).abs() <= r && (y - self.player.y).abs() <= r)
            && self.world.dim == crate::world::Dimension::Surface
    }

    fn panel_key(&mut self, code: KeyCode) {
        let tabs = self.tabs();
        let Some(p) = self.camp_rt.panel.as_ref() else { return };
        let (tab, kitchen) = (p.tab, p.kitchen);
        let rows = self.rows(tab, kitchen);
        let p = self.camp_rt.panel.as_mut().unwrap();
        let ti = tabs.iter().position(|t| *t == tab).unwrap_or(0);
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.camp_rt.panel = None,
            KeyCode::Char('h') | KeyCode::Left | KeyCode::BackTab => {
                p.tab = tabs[(ti + tabs.len() - 1) % tabs.len()];
                p.sel = 0;
            }
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Tab => {
                p.tab = tabs[(ti + 1) % tabs.len()];
                p.sel = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => p.sel = (p.sel + 1).min(rows.len().saturating_sub(1)),
            KeyCode::Char('k') | KeyCode::Up => p.sel = p.sel.saturating_sub(1),
            KeyCode::PageDown => p.sel = (p.sel + 10).min(rows.len().saturating_sub(1)),
            KeyCode::PageUp => p.sel = p.sel.saturating_sub(10),
            KeyCode::Enter => {
                if let Some(r) = rows.get(p.sel) {
                    let act = r.act.clone();
                    self.camp_act(act, 1);
                }
            }
            KeyCode::Char('B') => {
                if let Some(Row { act: Act::Buy(id), .. }) = rows.get(p.sel) {
                    let id = *id;
                    self.camp_act(Act::Buy(id), 5);
                }
            }
            KeyCode::Char('1') => {
                if let Some(r) = rows.get(p.sel) {
                    let act = r.act.clone();
                    self.camp_act(act, 0);
                }
            }
            KeyCode::Char('s') if kitchen && tab == Tab::Dishes => {
                if let Some(Row { act: Act::Eat(i), .. }) = rows.get(p.sel) {
                    let i = *i;
                    self.camp_act(Act::Sell(i), 1);
                }
            }
            _ => {}
        }
        if let Some((tab, kitchen)) = self.camp_rt.panel.as_ref().map(|p| (p.tab, p.kitchen)) {
            let n = self.rows(tab, kitchen).len();
            let p = self.camp_rt.panel.as_mut().unwrap();
            p.sel = p.sel.min(n.saturating_sub(1));
        }
    }

    /// Do a menu action. `n`: how many (0 means one, for "move one").
    fn camp_act(&mut self, act: Act, n: u32) {
        match act {
            Act::None => {}
            Act::Craft => {
                let kitchen = self.camp_rt.panel.as_ref().is_some_and(|p| p.kitchen);
                if !kitchen {
                    self.narrator.say("The cook at a village kitchen makes camp sets.");
                    return;
                }
                let miss = self.missing(&crate::camp::CAMP_SET);
                if !miss.is_empty() {
                    self.narrator.say(format!("You still need {}.", miss.join(", ")));
                    return;
                }
                self.pay(&crate::camp::CAMP_SET);
                self.camp.craft_set();
                self.narrator.say("The cook rolls a hay bed, a fire kit and a small pouch into one bundle. \"The pouch is bigger on the inside. Don't ask.\"");
                self.narrator.say("Camp set crafted. Pitch it in the wild from the camp menu (c).");
            }
            Act::Pitch => self.pitch_here(),
            Act::Build(p) => self.begin_work(p, false),
            Act::Pack(p) => self.begin_work(p, true),
            Act::Upgrade(p) => {
                let t = self.camp.tier(p);
                let Some(next) = p.tier(t + 1) else { return };
                if self.camp.pitch.as_ref().is_some_and(|s| s.built[p.idx()] > 0.0) {
                    self.narrator.say(format!("Pack the {} first: you can't rebuild it while it's standing.", p.label()));
                    return;
                }
                let miss = self.missing(&next.cost);
                if !miss.is_empty() {
                    self.narrator.say(format!("For the {} you still need {}.", next.name, miss.join(", ")));
                    return;
                }
                self.pay(&next.cost);
                self.camp.tiers[p.idx()] = t + 1;
                self.narrator.say(format!("Your {} is now a {}. {}", p.label(), next.name, next.blurb));
            }
            Act::Sleep => self.camp_sleep(),
            Act::Take(i) => {
                if !self.pds_open() {
                    self.narrator.say("The P.D.S. has to be standing at your camp, and you beside it.");
                    return;
                }
                let k = if n == 0 { 1 } else { u32::MAX };
                if let Some((s, got)) = self.camp.unstow(i, k) {
                    self.give_stow(s, got);
                }
            }
            Act::Put(s) => {
                if !self.pds_open() {
                    self.narrator.say("The P.D.S. has to be standing at your camp, and you beside it.");
                    return;
                }
                let have = self.stow_have(&s);
                let k = if n == 0 { have.min(1) } else { have };
                let fit = self.camp.stow(s.clone(), k);
                self.take_stow(&s, fit);
                if fit < k {
                    self.narrator.say("The P.D.S. is full. Even physics has limits, apparently.");
                } else if fit > 0 {
                    self.narrator.say(format!("Into the P.D.S.: {} x{fit}. It does not get any heavier.", s.name()));
                }
            }
            Act::Cook(i) => self.begin_cook(i),
            Act::Eat(i) => self.eat_dish(i),
            Act::Sell(i) => {
                if i >= self.camp.dishes.len() {
                    return;
                }
                let (id, g) = self.camp.dishes.remove(i);
                let Some(r) = cooking::recipe(&id) else { return };
                let gr = &cooking::GRADES[(g as usize).min(4)];
                let price = (cooking::base_value(r) as f32 * gr.mult) as u64;
                self.player.valu += price;
                self.lifetime_valu = self.lifetime_valu.saturating_add(price);
                self.narrator.say(format!("The cook buys your {} {} for {price}$V.", gr.name, r.name));
            }
            Act::Buy(id) => {
                let Some(i) = cooking::ing_by(id) else { return };
                let price = match i.src {
                    Src::Staple(p) | Src::Crop { pantry: Some(p) } => p,
                    _ => return,
                };
                let mut got = 0;
                for _ in 0..n.max(1) {
                    if self.player.valu < price {
                        break;
                    }
                    self.player.valu -= price;
                    if matches!(i.src, Src::Crop { .. }) {
                        self.player.bait.add(&crate::crops::bait_id(i.id), 1);
                    } else {
                        self.player.items.push(food_item(i.name, "From a village pantry."));
                    }
                    got += 1;
                }
                if got == 0 {
                    self.narrator.say("Not enough valu.");
                } else {
                    self.narrator.say(format!("Bought {got} {}.", i.name));
                }
            }
        }
    }

    fn stow_have(&self, s: &Stow) -> u32 {
        match s {
            Stow::Fish(n) => self.player.inventory.iter().filter(|f| f.name == *n).count() as u32,
            Stow::Item(it) => self.player.items.iter().filter(|i| i.name == it.name && i.category == it.category).count() as u32,
            Stow::Wood => self.player.wood,
            Stow::Ingot(o) => self.player.ingots.get(o).copied().unwrap_or(0),
            Stow::Dish(id, g) => self.camp.dishes.iter().filter(|d| d.0 == *id && d.1 == *g).count() as u32,
        }
    }

    fn take_stow(&mut self, s: &Stow, mut n: u32) {
        while n > 0 {
            let gone = match s {
                Stow::Fish(name) => self.player.inventory.iter().position(|f| f.name == *name).map(|i| {
                    self.player.inventory.remove(i);
                }),
                Stow::Item(it) => self.player.items.iter().position(|i| i.name == it.name && i.category == it.category).map(|i| {
                    self.player.items.remove(i);
                }),
                Stow::Wood => {
                    self.player.wood -= n;
                    return;
                }
                Stow::Ingot(o) => {
                    if let Some(v) = self.player.ingots.get_mut(o) {
                        *v -= n;
                    }
                    return;
                }
                Stow::Dish(id, g) => self.camp.dishes.iter().position(|d| d.0 == *id && d.1 == *g).map(|i| {
                    self.camp.dishes.remove(i);
                }),
            };
            if gone.is_none() {
                break;
            }
            n -= 1;
        }
    }

    fn give_stow(&mut self, s: Stow, n: u32) {
        match &s {
            Stow::Fish(name) => {
                if let Some(f) = crate::fishlist::fish().iter().find(|f| f.name == *name) {
                    for _ in 0..n {
                        self.player.inventory.push(f);
                    }
                }
            }
            Stow::Item(it) => {
                for _ in 0..n {
                    self.player.items.push(it.clone());
                }
            }
            Stow::Wood => self.player.wood += n,
            Stow::Ingot(o) => *self.player.ingots.entry(o.clone()).or_insert(0) += n,
            Stow::Dish(id, g) => {
                for _ in 0..n {
                    self.camp.dishes.push((id.clone(), *g));
                }
            }
        }
        self.narrator.say(format!("Out of the P.D.S.: {} x{n}.", s.name()));
    }

    // ---- pitching and building ---------------------------------------

    fn pitch_here(&mut self) {
        let (x, y) = (self.player.x, self.player.y);
        let r = if !self.camp.owned {
            Err(crate::camp::Refusal::NoKit)
        } else if self.camp.pitch.is_some() {
            Err(crate::camp::Refusal::AlreadyPitched)
        } else if self.world.dim != crate::world::Dimension::Surface || !matches!(self.scene, Scene::Overworld) {
            Err(crate::camp::Refusal::NotOutside)
        } else if self.player.on_boat {
            Err(crate::camp::Refusal::OnBoat)
        } else {
            crate::camp::check_site(&AppGround(self), x, y)
        };
        match r {
            Err(e) => self.narrator.say(e.line()),
            Ok(()) => {
                self.camp.pitch = Some(Pitch { x, y, ..Default::default() });
                self.camp_rt.panel = None;
                self.narrator.say("You drop the camp set and pick a spot. Time to build. Tap the key shown, in rhythm: the steadier, the faster.");
                self.begin_work(Part::Shelter, false);
            }
        }
    }

    fn begin_work(&mut self, part: Part, packing: bool) {
        let Some((cx, cy)) = self.camp_centre() else { return };
        if self.camp_rt.run.is_some() {
            return;
        }
        self.camp_rt.panel = None;
        if (self.player.x, self.player.y) != (cx, cy) {
            if !self.near_camp(14) {
                self.narrator.say("Your camp is too far away. Walk back to it first.");
                return;
            }
            match self.path_to((cx, cy)) {
                Some(path) if !path.is_empty() => {
                    self.walk_to = Some((cx, cy));
                    self.walk_path = path.into();
                    self.camp_rt.pending = Some((part, packing));
                }
                _ => self.narrator.say("You can't get back to the middle of your camp."),
            }
            return;
        }
        let tier = self.camp.tier(part);
        let name = part.tier(tier).map(|t| t.name).unwrap_or("piece");
        self.narrator.say(format!("{} the {name}.", if packing { "Packing up" } else { "Building" }));
        self.camp_rt.job = Some(Job { part, packing, tempo: Tempo::default(), anim: 0.0, phase: 0, wrong: 0.0 });
    }

    /// The next piece to work on after one finishes, if any.
    fn next_piece(&self, packing: bool) -> Option<Part> {
        let s = self.camp.pitch.as_ref()?;
        if packing {
            [Part::Storage, Part::Kitchen, Part::Shelter].into_iter().find(|p| s.built[p.idx()] > 0.0)
        } else {
            Part::ALL.into_iter().find(|p| s.built[p.idx()] < self.camp.phases(*p) as f32)
        }
    }

    fn tick_job(&mut self, now: f64, dt: f32) {
        let Some(job) = self.camp_rt.job.as_mut() else { return };
        job.tempo.tick(now, dt);
        job.wrong = (job.wrong - dt).max(0.0);
        let speed = job.tempo.speed();
        let (part, packing) = (job.part, job.packing);
        job.anim += dt * (1.5 + 10.0 * job.tempo.pace);
        let (ph, done) = self.camp.work(part, packing, speed, dt);
        let job = self.camp_rt.job.as_mut().unwrap();
        let entered = ph != job.phase;
        job.phase = ph;
        if entered && !done {
            if let Some(t) = part.tier(self.camp.tier(part)) {
                if let Some(p) = t.phases.get(ph) {
                    self.narrator.say(format!("Next: {} [{}]", p.verb, p.key.to_ascii_uppercase()));
                }
            }
        }
        if !done {
            return;
        }
        let tempo = self.camp_rt.job.take().map(|j| j.tempo).unwrap_or_default();
        let name = part.tier(self.camp.tier(part)).map(|t| t.name).unwrap_or("piece");
        if packing {
            self.narrator.say(format!("{name} packed."));
        } else {
            self.narrator.say(format!("{name} is up!{}", if tempo.flourish() { " Speed build!" } else { "" }));
        }
        match self.next_piece(packing) {
            Some(next) => {
                // Flow straight on, keeping the rhythm.
                let t = next.tier(self.camp.tier(next)).map(|t| t.name).unwrap_or("piece");
                self.narrator.say(format!("{} the {t}.", if packing { "Packing" } else { "Now" }));
                self.camp_rt.job = Some(Job { part: next, packing, tempo, anim: 0.0, phase: usize::MAX, wrong: 0.0 });
            }
            None if packing => {
                self.camp.pitch = None;
                self.narrator.say("Camp rolled up. Whatever is in the P.D.S. travels with it, weighing nothing at all.");
            }
            None => self.narrator.say("Camp is up. Right-click a piece to cook, sleep or open the P.D.S."),
        }
    }

    fn camp_sleep(&mut self) {
        if !self.camp.complete(Part::Shelter) || !self.near_camp(2) {
            self.narrator.say("You need your shelter standing, and to be beside it.");
            return;
        }
        let tier = self.camp.tier(Part::Shelter);
        let w = self.current_weather();
        if !crate::camp::sheltered(tier, w) {
            let line = match crate::camp::weather_need(w) {
                3 => "Thunder splits the sky and the canvas bucks like a sail. Nobody sleeps in this without a Reinforced Tent.",
                _ => "The hay is soaked and so are you. A Tent would keep this off.",
            };
            self.narrator.say(line);
            return;
        }
        self.camp_rt.panel = None;
        self.saved_play_secs += 8 * HOUR;
        self.stamina = self.stamina_max();
        let secs = self.total_play_secs();
        let (regen, xp, hours) = match tier {
            1 => (10.0, 0.0, 3),
            2 => (15.0, 5.0, 4),
            _ => (20.0, 10.0, 5),
        };
        self.camp.set_boost(Boost { stat: "stamina_regen".into(), pct: regen, until: secs + hours * HOUR, label: "rested".into() }, secs);
        if xp > 0.0 {
            self.camp.set_boost(Boost { stat: "xp".into(), pct: xp, until: secs + hours * HOUR, label: "rested-xp".into() }, secs);
        }
        let place = part_name(Part::Shelter, tier);
        self.narrator.say(format!(
            "You sleep eight hours in the {place}. Rested: +{regen:.0}% stamina regen{} for {hours}h.",
            if xp > 0.0 { format!(", +{xp:.0}% xp") } else { String::new() }
        ));
    }

    // ---- cooking ----------------------------------------------------

    fn begin_cook(&mut self, i: usize) {
        let Some(r) = cooking::RECIPES.get(i) else { return };
        if !self.camp.complete(Part::Kitchen) || !self.near_camp(2) {
            self.narrator.say("Cook at your camp: the kitchen has to be standing, and you beside it.");
            return;
        }
        if self.camp.tier(Part::Kitchen) < r.tier && !self.jump.free_cook {
            let need = part_name(Part::Kitchen, r.tier);
            self.narrator.say(format!("{} needs a {need}.", r.name));
            return;
        }
        if self.camp.pitch.as_ref().is_some_and(|p| p.doused) {
            self.narrator.say("The fire is out and the weather won't let you light it. A better shelter keeps it going.");
            return;
        }
        let miss = self.recipe_missing(r);
        if !miss.is_empty() {
            self.narrator.say(format!("For {} you still need {}.", r.name, miss.join(", ")));
            return;
        }
        let (cx, cy) = self.camp_centre().unwrap();
        if (self.player.x, self.player.y) != (cx, cy) {
            // One hop back to the cook's spot; the menu was opened beside it.
            self.player.x = cx;
            self.player.y = cy;
        }
        let free = self.jump.free_cook;
        for (id, n) in r.ings.iter().filter(|_| !free) {
            if let Some(ing) = cooking::ing_by(id) {
                self.ing_take(ing, *n);
            }
        }
        self.camp_rt.panel = None;
        let seed = (self.anim_tick as u32).wrapping_mul(2654435761) ^ i as u32;
        self.camp_rt.run = Some(Run::new(r, seed));
        self.narrator.say(format!("Cooking {}: {}", r.name, r.steps[0].hint()));
    }

    fn tick_run(&mut self, now: f64, dt: f32) {
        let pivot = self.pot_pivot();
        let Some(run) = self.camp_rt.run.as_mut() else { return };
        run.set_pivot(pivot);
        let before = run.i;
        run.tick(now, dt);
        if run.i != before && !run.revealing() {
            let h = run.step().hint();
            self.narrator.say(format!("Next: {h}"));
        }
        if !run.finished {
            return;
        }
        let run = self.camp_rt.run.take().unwrap();
        self.finish_dish(&run);
    }

    /// Plate what is there now: the steps not done score nothing.
    fn plate_early(&mut self) {
        if let Some(run) = self.camp_rt.run.as_mut() {
            if run.revealing() {
                return;
            }
            let s = run.state.score();
            run.scores.push(s);
            while run.scores.len() < run.recipe.steps.len() {
                run.scores.push(0.0);
            }
            run.gap = 0.0;
        }
    }

    fn finish_dish(&mut self, run: &Run) {
        let r = run.recipe;
        let g = run.grade();
        let gr = &cooking::GRADES[g as usize];
        let idx = cooking::index_of(r.id).unwrap_or(0);
        self.camp.dishes.push((r.id.to_string(), g));
        let first = self.cooking_mastery.get(idx).copied().unwrap_or(0) == 0;
        if let Some(m) = self.cooking_mastery.get_mut(idx) {
            *m = m.saturating_add(1);
        }
        if let Some(d) = self.recipe_discovered.get_mut(idx) {
            *d = true;
        }
        if first {
            self.register_discovery(format!("First cook: {}", r.name), 30 + r.tier as u64 * 10, true);
        }
        let xp = ((20 + r.tier as u64 * 15) as f32 * gr.mult) as u64;
        self.skills.cooking_xp += xp;
        let lvl = self.skills.cooking_level();
        self.show_xp_gain("Cooking", xp, self.skills.cooking_xp, lvl);
        self.quest_progress_silent("cook", "any");
        self.quest_progress_silent("cook", r.name);
        self.tal_event(crate::effects::Ev::Cook);
        self.check_encyclopedia_milestones();
        self.narrator.say(format!(
            "*** {} {} ({:.0}%) *** Into your pack. Eat it from the camp menu's dishes tab.",
            gr.name,
            r.name,
            run.score() * 100.0
        ));
    }

    fn eat_dish(&mut self, i: usize) {
        if i >= self.camp.dishes.len() {
            return;
        }
        let (id, g) = self.camp.dishes.remove(i);
        let Some(r) = cooking::recipe(&id) else { return };
        let gr = &cooking::GRADES[(g as usize).min(4)];
        let secs = self.total_play_secs();
        let pct = r.pct * gr.mult;
        let hours = r.hours * gr.mult.sqrt();
        self.grant_stamina(r.stamina * gr.mult);
        self.camp.set_boost(Boost { stat: r.stat.into(), pct, until: secs + (hours * HOUR as f32) as u64, label: "meal".into() }, secs);
        let stat = crate::effects::Stat::ALL.iter().find(|s| s.key() == r.stat).map(|s| s.label()).unwrap_or(r.stat);
        let unit = if r.stat == "stamina_max" { "" } else { "%" };
        self.narrator.say(format!(
            "You eat the {} {}. +{:.0} stamina, +{pct:.0}{unit} {stat} for {hours:.1}h.",
            gr.name,
            r.name,
            r.stamina * gr.mult
        ));
    }

    /// The pot's centre on screen, output pixels inside the world canvas.
    fn pot_pivot(&self) -> (f32, f32) {
        let (_, _, cw, ch) = crate::kitty::world_rect();
        let (cpw, cph) = crate::kitty::cell_px();
        let (w, h) = (cw as i32 * cpw, ch as i32 * cph);
        let Some((cx, cy)) = self.camp_centre() else { return (w as f32 * 0.5, h as f32 * 0.5) };
        let (dx, dy) = Part::Kitchen.offset();
        crate::iso::screen_at(
            &self.world,
            (self.player.x, self.player.y),
            w,
            h,
            self.view_slide(),
            ((cx + dx) as f32 + 0.5, (cy + dy) as f32 + 0.5),
            0.4,
        )
    }

    // ---- input ------------------------------------------------------

    /// Keys for the camp. True when consumed.
    pub(crate) fn camp_key(&mut self, key: KeyEvent) -> bool {
        let press = key.kind == KeyEventKind::Press;
        let repeat = key.kind == KeyEventKind::Repeat;
        if self.camp_rt.run.is_some() {
            let now = self.camp_now();
            let input = match (key.code, key.kind) {
                (KeyCode::Esc, KeyEventKind::Press) => {
                    self.plate_early();
                    return true;
                }
                (KeyCode::Char(' ') | KeyCode::Enter, KeyEventKind::Press) => Some(Input::Act),
                (KeyCode::Char(' ') | KeyCode::Enter, KeyEventKind::Release) => Some(Input::Release),
                (KeyCode::Char(c), KeyEventKind::Press) => Some(Input::Key(c.to_ascii_lowercase())),
                (KeyCode::Char(c), KeyEventKind::Repeat) => Some(Input::Repeat(c.to_ascii_lowercase())),
                // Arrows stand in for A/D: the keyboard stir, the mash.
                (KeyCode::Left, KeyEventKind::Press) => Some(Input::Key('a')),
                (KeyCode::Right, KeyEventKind::Press) => Some(Input::Key('d')),
                _ => None,
            };
            if let (Some(i), Some(run)) = (input, self.camp_rt.run.as_mut()) {
                run.input(i, now);
            }
            return true;
        }
        if self.camp_rt.job.is_some() {
            let now = self.camp_now();
            let job = self.camp_rt.job.as_mut().unwrap();
            let want = job.part.tier(self.camp.tier(job.part)).and_then(|t| t.phases.get(job.phase.min(t.phases.len() - 1))).map(|p| p.key);
            match key.code {
                KeyCode::Esc if press => {
                    self.camp_rt.job = None;
                    self.narrator.say("You stop for a breather. It stays as far along as you got: build again to carry on.");
                }
                KeyCode::Char(c) if press || repeat => {
                    let c = c.to_ascii_lowercase();
                    if Some(c) == want {
                        if repeat {
                            job.tempo.hold(now);
                        } else {
                            job.tempo.tap(now);
                        }
                    } else if press && matches!(c, 'a' | 's' | 'd') {
                        job.wrong = 0.6;
                        job.tempo.combo = 0;
                    }
                }
                _ => {}
            }
            return true;
        }
        if self.camp_rt.panel.is_some() {
            if press || repeat {
                self.panel_key(key.code);
            }
            return true;
        }
        false
    }

    /// Mouse for the camp: cooking takes every event, uncoalesced.
    pub(crate) fn camp_mouse(&mut self, m: &MouseEvent) -> bool {
        if self.camp_rt.run.is_some() {
            let now = self.camp_now();
            let (ox, oy, _, _) = crate::kitty::world_rect();
            let (cpw, cph) = crate::kitty::cell_px();
            let (px, py) = if crate::kitty::pixel_mouse() {
                (m.column as f32 - (ox as i32 * cpw) as f32, m.row as f32 - (oy as i32 * cph) as f32)
            } else {
                ((m.column as f32 - ox as f32 + 0.5) * cpw as f32, (m.row as f32 - oy as f32 + 0.5) * cph as f32)
            };
            let input = match m.kind {
                MouseEventKind::Down(MouseButton::Left) => Some(Input::Act),
                MouseEventKind::Up(MouseButton::Left) => Some(Input::Release),
                MouseEventKind::Moved | MouseEventKind::Drag(_) => Some(Input::Motion(px, py)),
                _ => None,
            };
            if let (Some(i), Some(run)) = (input, self.camp_rt.run.as_mut()) {
                run.input(i, now);
            }
            return true;
        }
        if self.camp_rt.job.is_some() {
            // Clicking away while building pauses it.
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.camp_rt.job = None;
                self.narrator.say("You down tools. Build again to carry on where you left off.");
                return false;
            }
            return true;
        }
        if self.camp_rt.panel.is_some() {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.camp_rt.panel = None;
            }
            return true;
        }
        false
    }

    /// Use a camp piece the player is facing. Hooked from
    /// `interact_facing`.
    pub(crate) fn camp_interact(&mut self, x: i32, y: i32) -> bool {
        let Some(p) = self.camp.piece_at(x, y) else { return false };
        let cook = p == Part::Kitchen && self.camp.complete(p);
        self.open_camp_menu(cook, false);
        if p == Part::Storage && self.camp.complete(p) {
            if let Some(pn) = self.camp_rt.panel.as_mut() {
                pn.tab = Tab::Pds;
            }
        }
        true
    }

    // ---- the tick ---------------------------------------------------

    pub(crate) fn tick_camp(&mut self) {
        let now = self.camp_now();
        let dt = ((now - self.camp_rt.last) as f32).clamp(0.0, 0.2);
        self.camp_rt.last = now;
        // Expired boosts go.
        let secs = self.total_play_secs();
        self.camp.boosts.retain(|b| b.until > secs);
        if let Some((part, packing)) = self.camp_rt.pending {
            if self.at_centre() && self.walk_path.is_empty() {
                self.camp_rt.pending = None;
                self.begin_work(part, packing);
            } else if self.walk_path.is_empty() {
                self.camp_rt.pending = None;
            }
        }
        // Wandering off stops the work; it stays half built.
        if self.camp_rt.job.is_some() && !self.at_centre() {
            self.camp_rt.job = None;
        }
        if self.camp_rt.run.is_some() && !matches!(self.scene, Scene::Overworld) {
            self.plate_early();
        }
        self.tick_job(now, dt);
        self.tick_run(now, dt);
        if self.anim_tick % 20 == 0 {
            self.camp_weather();
        }
        self.publish_camp(dt);
    }

    fn camp_weather(&mut self) {
        let Some(p) = self.camp.pitch.as_ref() else { return };
        if self.world.dim != crate::world::Dimension::Surface {
            return;
        }
        let w = self.current_weather();
        let need = crate::camp::weather_need(w);
        let tier = if self.camp.complete(Part::Shelter) { self.camp.tier(Part::Shelter) } else { 0 };
        let doused = need >= 2 && tier < need;
        let was = p.doused;
        let lit = self.camp.standing(Part::Kitchen) * self.camp.phases(Part::Kitchen) as f32 >= 3.0;
        if doused != was {
            self.camp.pitch.as_mut().unwrap().doused = doused;
            if self.near_camp(20) && lit {
                self.narrator.say(if doused {
                    if need == 3 {
                        "The storm hammers the camp and the fire hisses out. Only a Reinforced Tent would keep it going in this."
                    } else {
                        "Rain sweeps the camp and the fire drowns in its ring. A Tent would have kept it in."
                    }
                } else {
                    "The weather eases. You coax the fire back to life."
                });
            }
        }
        if self.camp_rt.told != Some(w) {
            self.camp_rt.told = Some(w);
        }
    }

    /// Ease the camp lens toward what the job or run wants: in on the
    /// piece being built, closer on the fire for cooking, back out when
    /// either ends or pauses.
    fn ease_lens(&mut self, dt: f32) {
        let on = self.world.dim == crate::world::Dimension::Surface;
        let me = (self.player.x, self.player.y);
        let want = match (self.camp_centre(), &self.camp_rt.job, &self.camp_rt.run) {
            (Some((cx, cy)), Some(j), _) if on => Some((j.part, BUILD_ZOOM, 0.5, 0.0, (cx, cy))),
            (Some((cx, cy)), None, Some(_)) if on => Some((Part::Kitchen, COOK_ZOOM, 0.7, 1.0, (cx, cy))),
            _ => None,
        };
        let l = &mut self.camp_rt.lens;
        let step = dt / LENS_EASE;
        match want {
            Some((part, zoom, pull, blur, (cx, cy))) => {
                let (dx, dy) = part.offset();
                // Eye between the player and the piece, so both read.
                let f = (((cx + dx - me.0) as f32) * pull, ((cy + dy - me.1) as f32) * pull);
                if l.t <= 0.0 {
                    *l = Lens { t: 0.0, zoom, focus: f, blur };
                }
                let k = 1.0 - (-dt * 6.0).exp();
                l.zoom += (zoom - l.zoom) * k;
                l.focus = (l.focus.0 + (f.0 - l.focus.0) * k, l.focus.1 + (f.1 - l.focus.1) * k);
                l.blur += (blur - l.blur) * k;
                l.t = (l.t + step).min(1.0);
            }
            None => l.t = (l.t - step).max(0.0),
        }
    }

    fn publish_camp(&mut self, dt: f32) {
        self.ease_lens(dt);
        let (zoom, focus, blur) = self.camp_rt.lens.now();
        let on = self.world.dim == crate::world::Dimension::Surface && self.camp.pitch.is_some();
        if !on {
            // Packed away mid-zoom: the lens still eases out.
            let lensed = self.camp_rt.lens.t > 0.0;
            if self.world.camp.at.is_some() || lensed || self.world.camp.zoom > 1.0 {
                self.world.camp = std::sync::Arc::new(if lensed { Show { zoom, focus, ..Default::default() } } else { Default::default() });
            }
            return;
        }
        let p = self.camp.pitch.as_ref().unwrap();
        let mut s = Show { at: Some((p.x, p.y)), wind: self.current_weather().wind(), zoom, focus, blur, ..Default::default() };
        for part in Part::ALL {
            let i = part.idx();
            s.pieces[i] = crate::camp::PieceShow {
                tier: self.camp.tier(part),
                built: p.built[i],
                phases: self.camp.phases(part) as u8,
                busy: self.camp_rt.job.as_ref().filter(|j| j.part == part).map(|j| j.tempo.pace).unwrap_or(0.0),
            };
        }
        // The fire is lit by the third kitchen phase.
        let k = p.built[Part::Kitchen.idx()];
        let want = if p.doused { 0.0 } else { ((k - 2.0) / 1.0).clamp(0.0, 1.0) };
        let heat = self.camp_rt.run.as_ref().map(|r| r.show().heat).unwrap_or(0.75);
        let target = want * heat.max(0.3);
        self.camp_rt.fire += (target - self.camp_rt.fire) * (1.0 - (-dt * 3.0).exp());
        s.fire = self.camp_rt.fire;
        let face_of = |part: Part| {
            let (dx, dy) = part.offset();
            let l = ((dx * dx + dy * dy) as f32).sqrt().max(1.0);
            (dx as f32 / l, dy as f32 / l)
        };
        if let Some(j) = &self.camp_rt.job {
            s.pose = j
                .part
                .tier(self.camp.tier(j.part))
                .and_then(|t| t.phases.get(j.phase.min(t.phases.len() - 1)))
                .map(|ph| ph.pose)
                .unwrap_or(Pose::Hammer);
            s.work = j.anim;
            s.face = face_of(j.part);
        } else if let Some(r) = &self.camp_rt.run {
            let c = r.show();
            s.cook = Some(c);
            s.pose = r.pose();
            // The stirring hand goes round with the spoon's real sweep.
            s.work = if s.pose == Pose::Stir { -c.swirl } else { r.t * 6.0 };
            s.face = face_of(Part::Kitchen);
        }
        self.world.camp = std::sync::Arc::new(s);
    }

    // ---- drawing ----------------------------------------------------

    /// The camp menu and the minigame HUD strips, over the world.
    pub(crate) fn render_camp(&mut self, frame: &mut Frame, term: Rect) {
        let (ox, oy, cw, ch) = crate::kitty::world_rect();
        let world = Rect::new(ox, oy, cw, ch).intersection(term);
        if self.camp_rt.job.is_some() {
            self.render_build_hud(frame, world);
        }
        if self.camp_rt.run.is_some() {
            self.render_cook_hud(frame, world);
        }
        if self.camp_rt.panel.is_some() {
            self.render_panel(frame, term);
        }
    }

    fn strip(world: Rect, h: u16) -> Rect {
        let w = world.width.min(76);
        Rect::new(world.x + (world.width - w) / 2, (world.y + world.height).saturating_sub(h + 1), w, h)
    }

    fn render_build_hud(&self, frame: &mut Frame, world: Rect) {
        let Some(j) = &self.camp_rt.job else { return };
        let Some(tier) = j.part.tier(self.camp.tier(j.part)) else { return };
        let n = tier.phases.len();
        let ph = j.phase.min(n - 1);
        let phase = tier.phases[ph];
        let built = self.camp.pitch.as_ref().map(|p| p.built[j.part.idx()]).unwrap_or(0.0);
        let frac = if j.packing { 1.0 - (built - ph as f32) } else { built - ph as f32 }.clamp(0.0, 1.0);
        let r = Self::strip(world, 5);
        frame.render_widget(Clear, r);
        let title = format!(" {} {} ", if j.packing { "packing" } else { "building" }, tier.name);
        let block = crate::theme::popup(title);
        let inner = block.inner(r);
        frame.render_widget(block, r);
        let bar = |v: f32, w: usize| -> String {
            let k = (v.clamp(0.0, 1.0) * w as f32).round() as usize;
            format!("{}{}", "\u{2588}".repeat(k), "\u{2591}".repeat(w - k))
        };
        let key = phase.key.to_ascii_uppercase();
        let beat = j.tempo.beats % 2 == 0;
        let keyst = Style::default().fg(crate::theme::BG).bg(if beat { crate::theme::GOLD } else { crate::theme::ORANGE }).add_modifier(Modifier::BOLD);
        let mut l1 = vec![Span::styled(format!(" {key} "), keyst), Span::raw("  "), Span::styled(phase.verb, Style::default().fg(crate::theme::TEXT).add_modifier(Modifier::BOLD))];
        if j.wrong > 0.0 {
            l1.push(Span::styled(format!("   wrong key: tap {key}"), Style::default().fg(crate::theme::RED)));
        } else if j.tempo.flourish() {
            l1.push(Span::styled(format!("   SPEED BUILD x{}!", j.tempo.combo), Style::default().fg(crate::theme::MAGENTA).add_modifier(Modifier::BOLD)));
        }
        let w = (inner.width as usize).saturating_sub(22).max(10);
        let pace = j.tempo.pace;
        let pc = if pace > 0.85 { crate::theme::GREEN } else if pace > 0.4 { crate::theme::GOLD } else { crate::theme::RED };
        let l2 = vec![Span::styled(" tempo  ", Style::default().fg(crate::theme::DIM)), Span::styled(bar(pace, w), Style::default().fg(pc))];
        let l3 = vec![
            Span::styled(format!(" phase {}/{n} ", ph + 1), Style::default().fg(crate::theme::DIM)),
            Span::styled(bar(frac, w), Style::default().fg(crate::theme::ACCENT)),
        ];
        frame.render_widget(Paragraph::new(vec![Line::from(l1), Line::from(l2), Line::from(l3)]), inner);
    }

    fn render_cook_hud(&self, frame: &mut Frame, world: Rect) {
        let Some(run) = &self.camp_rt.run else { return };
        let r = Self::strip(world, 5);
        frame.render_widget(Clear, r);
        let n = run.recipe.steps.len();
        let title = format!(" {} ", run.recipe.name);
        let block = crate::theme::popup(title);
        let inner = block.inner(r);
        frame.render_widget(block, r);
        let w = (inner.width as usize).saturating_sub(14).max(10);
        if run.revealing() {
            let g = &cooking::GRADES[run.grade() as usize];
            let c = [crate::theme::MUTE, crate::theme::DIM, crate::theme::TEXT, crate::theme::GOLD, crate::theme::MAGENTA][run.grade() as usize];
            let stars = "\u{2605}".repeat(run.grade() as usize + 1);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(format!("  {stars}  {}  {}", g.name, run.recipe.name), Style::default().fg(c).add_modifier(Modifier::BOLD))),
                    Line::from(Span::styled(format!("  {:.0}% across {n} steps", run.score() * 100.0), Style::default().fg(crate::theme::DIM))),
                ]),
                inner,
            );
            return;
        }
        let step = run.step();
        let (v, (lo, hi), prog) = run.state.meter();
        // The meter: band marked, value as a caret.
        let mut m: Vec<Span> = Vec::new();
        m.push(Span::styled(format!(" {:<12}", step.name()), Style::default().fg(crate::theme::GOLD).add_modifier(Modifier::BOLD)));
        for k in 0..w {
            let x = (k as f32 + 0.5) / w as f32;
            let inband = x >= lo && x <= hi;
            let at = (v * w as f32) as usize == k;
            let (ch, col) = if at {
                ("\u{25c6}", crate::theme::TEXT)
            } else if inband {
                ("\u{2588}", crate::theme::GREEN)
            } else {
                ("\u{2591}", crate::theme::MUTE)
            };
            m.push(Span::styled(ch, Style::default().fg(col)));
        }
        let dots: String = (0..n).map(|k| if k < run.scores.len() { '\u{25cf}' } else if k == run.i { '\u{25c9}' } else { '\u{25cb}' }).collect();
        let pbar = {
            let k = (prog.clamp(0.0, 1.0) * w as f32).round() as usize;
            format!("{}{}", "\u{2588}".repeat(k), "\u{2591}".repeat(w - k))
        };
        let lines = vec![
            Line::from(m),
            Line::from(vec![Span::styled(format!(" {dots:<12}"), Style::default().fg(crate::theme::ACCENT)), Span::styled(pbar, Style::default().fg(crate::theme::ACCENT))]),
            Line::from(Span::styled(format!(" {}   (esc plates it as it is)", step.hint()), Style::default().fg(crate::theme::DIM))),
        ];
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn render_panel(&mut self, frame: &mut Frame, term: Rect) {
        let tabs = self.tabs();
        let Some(p) = self.camp_rt.panel.as_ref() else { return };
        let (tab, sel, kitchen) = (p.tab, p.sel, p.kitchen);
        let rows = self.rows(tab, kitchen);
        let _ = term;
        let r = super::popup::open(frame, 100, popup_h(rows.len()));
        let title = if kitchen { " village kitchen " } else { " camp " };
        let block = crate::theme::panel_hint(title, " h/l tab  j/k pick  enter do  q close ");
        let inner = block.inner(r);
        frame.render_widget(block, r);
        let mut tl: Vec<Span> = Vec::new();
        for t in &tabs {
            let st = if *t == tab {
                Style::default().fg(crate::theme::BG).bg(crate::theme::ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::theme::DIM)
            };
            tl.push(Span::styled(format!(" {} ", t.label()), st));
            tl.push(Span::raw(" "));
        }
        let c = &self.camp;
        let tiers: Vec<String> = Part::ALL
            .iter()
            .map(|p| format!("{}: {}", p.label(), p.tier(c.tier(*p)).map(|t| t.name).unwrap_or("-")))
            .collect();
        frame.render_widget(Paragraph::new(vec![Line::from(tl), Line::from(Span::styled(format!(" {}", tiers.join("   ")), Style::default().fg(crate::theme::MUTE)))]), Rect::new(inner.x, inner.y, inner.width, 2));
        let list = Rect::new(inner.x, inner.y + 3, inner.width, inner.height.saturating_sub(6));
        let top = sel.saturating_sub(list.height as usize / 2).min(rows.len().saturating_sub(list.height as usize));
        let mut lines = Vec::new();
        for (i, row) in rows.iter().enumerate().skip(top).take(list.height as usize) {
            let base = crate::theme::row_style(i, i == sel);
            let fg = if row.ok { crate::theme::TEXT } else { crate::theme::MUTE };
            let mark = if row.ok { "\u{2713}" } else { "\u{00b7}" };
            lines.push(Line::styled(format!(" {mark} {:<w$}", row.text, w = list.width as usize - 4), base.fg(fg)));
        }
        frame.render_widget(Paragraph::new(lines), list);
        if let Some(row) = rows.get(sel) {
            let d = Rect::new(inner.x, inner.y + inner.height.saturating_sub(3), inner.width, 3);
            frame.render_widget(Paragraph::new(Line::styled(format!(" {}", row.note), Style::default().fg(crate::theme::DIM))).wrap(ratatui::widgets::Wrap { trim: true }), d);
        }
    }
}

/// The camp panel's height for `rows` list rows: tabs, tier line, gap,
/// note and border.
fn popup_h(rows: usize) -> u16 {
    super::popup::tall(rows.max(6), 8)
}

fn part_name(p: Part, t: u8) -> &'static str {
    p.tier(t).map(|t| t.name).unwrap_or("?")
}

/// The world as a camp placement check sees it.
// ---- test-jump hooks (see `testjump`) ---------------------------------

impl App {
    /// A build, a cooking run, the menu or a walk back to camp is live.
    #[cfg(test)]
    pub(super) fn camp_busy(&self) -> bool {
        self.camp_rt.job.is_some() || self.camp_rt.run.is_some() || self.camp_rt.panel.is_some() || self.camp_rt.pending.is_some()
    }

    /// Drop every live camp minigame and the menu. Half-built pieces stay
    /// as far up as they got; a cooking run is abandoned uncooked.
    pub(super) fn camp_halt(&mut self) {
        self.camp_rt.job = None;
        self.camp_rt.run = None;
        self.camp_rt.panel = None;
        self.camp_rt.pending = None;
    }

    /// Debug console: a fresh kit of `tier` pitched here, playing the
    /// real build. Any standing camp is dropped first.
    pub(super) fn camp_debug_build(&mut self, tier: u8) {
        self.camp_halt();
        self.camp.owned = true;
        for p in Part::ALL {
            self.camp.tiers[p.idx()] = tier.clamp(1, p.max_tier());
        }
        self.camp.pitch = None;
        self.pitch_here();
    }

    /// Whether a camp could be pitched centred here.
    pub(super) fn camp_site_ok(&self, x: i32, y: i32) -> bool {
        crate::camp::check_site(&AppGround(self), x, y).is_ok()
    }

    /// The cookbook tab open with recipe `i` selected.
    pub(super) fn camp_cookbook_at(&mut self, i: usize) {
        self.open_camp_menu(true, false);
        let mut order: Vec<usize> = (0..cooking::RECIPES.len()).collect();
        order.sort_by_key(|&k| (cooking::RECIPES[k].tier, k));
        if let (Some(p), Some(sel)) = (self.camp_rt.panel.as_mut(), order.iter().position(|&k| k == i)) {
            p.sel = sel;
        }
    }

    /// The selected cookbook recipe, if the cookbook tab is open.
    #[cfg(test)]
    pub(super) fn camp_cookbook_sel(&self) -> Option<usize> {
        let p = self.camp_rt.panel.as_ref().filter(|p| p.tab == Tab::Cook)?;
        let mut order: Vec<usize> = (0..cooking::RECIPES.len()).collect();
        order.sort_by_key(|&k| (cooking::RECIPES[k].tier, k));
        order.get(p.sel).copied()
    }

    /// Start a build job on the first unfinished piece (test use).
    #[cfg(test)]
    pub(super) fn camp_start_build(&mut self) {
        if let Some(p) = self.next_piece(false) {
            self.begin_work(p, false);
        }
    }
}

struct AppGround<'a>(&'a App);

impl crate::camp::Ground for AppGround<'_> {
    fn tile(&self, x: i32, y: i32) -> crate::world::Tile {
        self.0.world.get(x, y)
    }
    fn road(&self, x: i32, y: i32) -> bool {
        self.0.on_road(x, y)
    }
    fn near_settlement(&self, x: i32, y: i32, margin: i32) -> bool {
        !crate::world::settlements_near(x, y, margin, self.0.world.seed).is_empty()
    }
    fn occupied(&self, x: i32, y: i32) -> bool {
        self.0.person_at(x, y).is_some() || self.0.find_at(x, y).is_some()
    }
    /// A farm's fields, yard, fence, track and crop store.
    fn farm(&self, x: i32, y: i32) -> bool {
        crate::farms::farms_near(x, y, self.0.world.seed).any(|f| f.claims(x, y, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut a = App::fresh();
        a.scene = Scene::Overworld;
        a
    }

    #[test]
    fn one_camp_at_a_time() {
        let mut a = app();
        a.camp.craft_set();
        a.camp.pitch = Some(Pitch { x: 500, y: 500, ..Default::default() });
        a.pitch_here();
        assert_eq!(a.camp.pitch.as_ref().map(|p| (p.x, p.y)), Some((500, 500)));
    }

    #[test]
    fn debug_build_starts_the_real_build_and_free_cook_needs_nothing() {
        let mut a = app();
        let (x, y) = super::super::testjump::find(&a.world, (a.player.x, a.player.y), super::super::testjump::Thing::CampSite, 0).expect("a camp site").stand;
        a.player.x = x;
        a.player.y = y;
        a.camp_debug_build(2);
        let p = a.camp.pitch.as_ref().expect("pitched");
        assert_eq!((p.x, p.y, p.built), (x, y, [0.0; 3]), "pitched bare, not prebuilt");
        assert!(a.camp_busy(), "the build minigame did not start");
        assert!(Part::ALL.iter().all(|&q| a.camp.tier(q) == 2.min(q.max_tier())));
        let top = cooking::RECIPES.iter().max_by_key(|r| r.tier).unwrap();
        assert!(!a.recipe_missing(top).is_empty());
        a.jump.free_cook = true;
        assert!(a.recipe_missing(top).is_empty());
    }

    #[test]
    fn no_kit_no_camp() {
        let mut a = app();
        a.pitch_here();
        assert!(a.camp.pitch.is_none());
    }

    #[test]
    fn the_home_village_refuses_a_camp() {
        let mut a = app();
        a.camp.craft_set();
        a.player.x = 0;
        a.player.y = 2;
        a.pitch_here();
        assert!(a.camp.pitch.is_none());
    }

    #[test]
    fn pds_round_trip_leaves_the_pack_lighter() {
        let mut a = app();
        a.camp.craft_set();
        a.camp.pitch = Some(Pitch { x: a.player.x, y: a.player.y, built: [3.0, 3.0, 3.0], doused: false });
        a.player.wood = 40;
        a.camp_act(Act::Put(Stow::Wood), 1);
        assert_eq!(a.player.wood, 0);
        assert_eq!(a.camp.pds[0], (Stow::Wood, 40));
        // Packed and carried: the contents ride along, out of the pack.
        a.camp.pitch = None;
        assert_eq!(a.player.wood, 0);
        assert_eq!(a.camp.pds.len(), 1);
        // Unreachable while packed.
        a.camp_act(Act::Take(0), 1);
        assert_eq!(a.player.wood, 0);
        a.camp.pitch = Some(Pitch { x: a.player.x, y: a.player.y, built: [3.0, 3.0, 3.0], doused: false });
        a.camp_act(Act::Take(0), 1);
        assert_eq!(a.player.wood, 40);
        assert!(a.camp.pds.is_empty());
    }

    #[test]
    fn a_class_ingredient_takes_the_cheapest_fish() {
        let mut a = app();
        let fish = crate::fishlist::fish();
        let pan: Vec<_> = fish.iter().filter(|f| cooking::in_class(f, cooking::Class::Panfish)).collect();
        let (lo, hi) = (pan.iter().min_by_key(|f| f.sell_price()).unwrap(), pan.iter().max_by_key(|f| f.sell_price()).unwrap());
        a.player.inventory = vec![hi, lo];
        let i = cooking::ing_by("panfish").unwrap();
        assert_eq!(a.ing_have(i), 2);
        a.ing_take(i, 1);
        assert_eq!(a.player.inventory[0].name, hi.name);
    }

    #[test]
    fn store_crops_cook_and_the_pantry_sells_the_same_stack() {
        let mut a = app();
        let potato = cooking::ing_by("potato").unwrap();
        a.player.bait.add(&crate::crops::bait_id("potato"), 2);
        // A loose potato from an older save counts as well.
        a.player.items.push(food_item("potato", "old"));
        assert_eq!(a.ing_have(potato), 3);
        a.ing_take(potato, 2);
        assert_eq!(a.player.bait.count(&crate::crops::bait_id("potato")), 0);
        assert_eq!(a.ing_have(potato), 1);
        // Every crop row is a farm crop, eggs or milk.
        for i in cooking::INGS.iter().filter(|i| matches!(i.src, Src::Crop { .. })) {
            assert!(crate::crops::by_id(i.id).is_some() || i.id == crate::crops::EGGS || i.id == crate::crops::MILK, "{}", i.id);
        }
        // The pantry puts crops in the same stack, at more than a store's price.
        a.player.valu = 100;
        a.camp_act(Act::Buy("potato"), 1);
        assert_eq!(a.player.bait.count(&crate::crops::bait_id("potato")), 1);
        let Src::Crop { pantry: Some(p) } = potato.src else { panic!() };
        assert!(p >= 2 * crate::crops::item_value("potato"));
    }

    #[test]
    fn no_camp_on_a_town_farm() {
        let a = app();
        let g = AppGround(&a);
        let farms = crate::farms::farms_in(-700, -500, 0, 0, a.world.seed);
        assert!(!farms.is_empty());
        let mut refused = 0;
        for f in &farms {
            let (x0, y0, x1, y1) = f.rect;
            for &(x, y) in [(x0, y0), (x1, y1), ((x0 + x1) / 2, (y0 + y1) / 2), f.store.door, f.track_path[f.track_path.len() / 2]].iter() {
                assert!(crate::camp::Ground::farm(&g, x, y), "({x},{y})");
            }
            // Somewhere on the fields far enough from town that only the
            // farm stands in the way.
            for y in (y0 + 2..y1 - 1).step_by(5) {
                for x in (x0 + 2..x1 - 1).step_by(5) {
                    if f.tile(x, y) == Some(crate::world::Tile::Field) && !crate::camp::Ground::near_settlement(&g, x, y, crate::camp::SETTLEMENT_MARGIN) {
                        // A farm path under the footprint is refused as a road first.
                        let r = crate::camp::check_site(&g, x, y);
                        assert!(r.is_err(), "({x},{y})");
                        refused += (r == Err(crate::camp::Refusal::Farm)) as u32;
                    }
                }
            }
        }
        assert!(refused > 0);
        assert!(!crate::camp::Ground::farm(&g, farms[0].bbox.2 + 40, farms[0].bbox.3 + 40));
    }

    #[test]
    fn sleeping_needs_the_right_shelter() {
        let mut a = app();
        a.camp.craft_set();
        a.camp.pitch = Some(Pitch { x: a.player.x, y: a.player.y, built: [3.0, 0.0, 0.0], doused: false });
        a.stamina = 1.0;
        let before = a.saved_play_secs;
        a.camp_sleep();
        let w = a.current_weather();
        if crate::camp::sheltered(1, w) {
            assert!(a.saved_play_secs > before);
            assert!(a.stamina > 1.0);
        } else {
            assert_eq!(a.saved_play_secs, before);
        }
    }

    #[test]
    fn crafting_the_kit_at_the_village_kitchen() {
        let mut a = app();
        // A village kitchen near home, with the player facing it.
        let (px, py) = (a.player.x, a.player.y);
        let pot = (-80..=80)
            .flat_map(|dy| (-80..=80).map(move |dx| (px + dx, py + dy)))
            .filter(|&(x, y)| a.world.get(x, y) == crate::world::Tile::CookingPot)
            .min_by_key(|&(x, y)| (x - px).abs() + (y - py).abs())
            .expect("a kitchen near home");
        a.player.x = pot.0;
        a.player.y = pot.1 + 1;
        a.player.facing = (0, -1);
        a.player.valu = 200;
        a.player.wood = 20;
        let pebble = crate::item::Item { name: "pebble".into(), category: crate::item::Category::Mineral, description: String::new() };
        a.player.items = vec![pebble; 7];
        // Away from a kitchen the craft row is greyed and refuses.
        a.open_camp_menu(false, false);
        assert!(a.rows(Tab::Camp, false).iter().any(|r| matches!(r.act, Act::Craft) && !r.ok));
        a.camp_act(Act::Craft, 1);
        assert!(!a.camp.owned);
        a.camp_rt.panel = None;
        a.interact_facing();
        assert!(a.camp_rt.panel.as_ref().is_some_and(|p| p.kitchen), "the kitchen opens its menu");
        let row = a.rows(Tab::Camp, true).into_iter().find(|r| matches!(r.act, Act::Craft)).expect("craft row");
        assert!(row.ok);
        a.camp_act(Act::Craft, 1);
        assert!(a.camp.owned);
        assert_eq!(a.camp.tiers, [1, 1, 1]);
        assert_eq!((a.player.valu, a.player.wood, a.item_count("pebble")), (50, 8, 1));
        // Short of pebbles, a second set is refused and nothing is paid.
        a.camp = Default::default();
        a.camp_act(Act::Craft, 1);
        assert!(!a.camp.owned);
        assert_eq!((a.player.valu, a.player.wood, a.item_count("pebble")), (50, 8, 1));
    }

    #[test]
    fn the_lens_eases_in_on_a_build_and_out_when_it_stops() {
        let mut a = app();
        a.camp.craft_set();
        a.camp.pitch = Some(Pitch { x: a.player.x, y: a.player.y, ..Default::default() });
        a.publish_camp(0.1);
        assert!(a.world.camp.zoom <= 1.0);
        a.begin_work(Part::Shelter, false);
        assert!(a.camp_rt.job.is_some());
        a.publish_camp(0.1);
        let early = a.world.camp.zoom;
        assert!(early > 1.0 && early < BUILD_ZOOM);
        for _ in 0..30 {
            a.publish_camp(0.1);
        }
        assert!((a.world.camp.zoom - BUILD_ZOOM).abs() < 0.01);
        // Halfway from the player to the shelter.
        let (dx, dy) = Part::Shelter.offset();
        let f = a.world.camp.focus;
        assert!((f.0 - dx as f32 * 0.5).abs() < 0.02 && (f.1 - dy as f32 * 0.5).abs() < 0.02, "{f:?}");
        assert!(a.world.camp.blur < 0.01);
        // Paused: back out over the same ease.
        a.camp_rt.job = None;
        a.publish_camp(0.2);
        assert!(a.world.camp.zoom > 1.0 && a.world.camp.zoom < BUILD_ZOOM);
        a.publish_camp(0.3);
        assert!(a.world.camp.zoom <= 1.0);
        assert_eq!(crate::iso::camp_lens(&a.world), (1.0, (0.0, 0.0)));
    }

    #[test]
    fn old_saves_load_with_no_camp() {
        // A save from before camping: no `camp` key, the old 20-long
        // cook counts.
        let mut v = serde_json::to_value(crate::save::SaveData { cooking_mastery: vec![3, 0, 0, 0, 0, 7], ..Default::default() }).unwrap();
        v.as_object_mut().unwrap().remove("camp");
        let data: crate::save::SaveData = serde_json::from_value(v).unwrap();
        assert!(!data.camp.owned && data.camp.pitch.is_none());
        let mut a = app();
        a.apply_save(&data);
        assert_eq!(a.cooking_mastery.len(), cooking::RECIPES.len());
        assert_eq!(a.cooking_mastery[0], 3);
        assert_eq!(cooking::RECIPES[5].id, cooking::LEGACY[5]);
        assert_eq!(a.cooking_mastery[5], 7);
    }
}
