//! The player's storage as one list of stacks, in category tabs.
//!
//! Storage is unlimited. The stores themselves stay where gameplay keeps
//! them (the fish basket, items, wood, ingots, bait, gear, talismans);
//! this module folds them into counted [`Stack`]s, and a [`View`] keeps
//! the filtered, sorted list cached so a frame with thousands of stacks
//! only walks the rows it draws. The cache is rebuilt when the cheap
//! [`signature`] of the stores changes.

use crate::accessories::Accessories;
use crate::equipment::{Body, Piece};
use crate::fish::FishDef;
use crate::item::{Category, Item};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    All,
    Fish,
    Ore,
    Wood,
    Plants,
    Bait,
    Gear,
    Trinkets,
    Junk,
    Fossils,
    Quest,
}

impl Tab {
    pub const ALL: [Tab; 11] = [
        Tab::All,
        Tab::Fish,
        Tab::Ore,
        Tab::Wood,
        Tab::Plants,
        Tab::Bait,
        Tab::Gear,
        Tab::Trinkets,
        Tab::Junk,
        Tab::Fossils,
        Tab::Quest,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tab::All => "all",
            Tab::Fish => "fish",
            Tab::Ore => "ore",
            Tab::Wood => "wood",
            Tab::Plants => "plants",
            Tab::Bait => "bait",
            Tab::Gear => "gear",
            Tab::Trinkets => "trinkets",
            Tab::Junk => "junk",
            Tab::Fossils => "fossils",
            Tab::Quest => "quest",
        }
    }

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sort {
    Name,
    Count,
    Value,
    Rarity,
}

impl Sort {
    pub fn next(self) -> Sort {
        match self {
            Sort::Name => Sort::Count,
            Sort::Count => Sort::Value,
            Sort::Value => Sort::Rarity,
            Sort::Rarity => Sort::Name,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Count => "count",
            Sort::Value => "value",
            Sort::Rarity => "rarity",
        }
    }
}

/// What a stack is, precisely enough to act on it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// Index into `fishlist::fish()`.
    Fish(usize),
    Fossil(usize),
    Item(Category, String),
    Wood,
    Ingot(String),
    Bait(String),
    Piece(Piece),
    Talisman(u32),
}

#[derive(Clone, Debug)]
pub struct Stack {
    pub key: Key,
    pub name: String,
    pub count: u64,
    pub tab: Tab,
    /// 1..=5.
    pub rarity: u8,
    /// Sell value of one, 0 if it does not sell.
    pub value: u64,
    pub note: String,
    lname: String,
}

impl Stack {
    fn new(key: Key, name: String, count: u64, tab: Tab, rarity: u8, value: u64, note: String) -> Stack {
        let lname = name.to_lowercase();
        Stack { key, name, count, tab, rarity, value, note, lname }
    }

    pub fn matches(&self, filter_lower: &str) -> bool {
        filter_lower.is_empty() || self.lname.contains(filter_lower)
    }
}

/// Everything storage is folded from.
pub struct Sources<'a> {
    pub fish: &'a [&'static FishDef],
    pub fossils: &'a [&'static FishDef],
    pub items: &'a [Item],
    pub wood: u32,
    pub ingots: &'a BTreeMap<String, u32>,
    pub bait: &'a crate::bait::BaitStock,
    pub body: Body<'a>,
    pub acc: &'a Accessories,
}

fn fish_index(f: &'static FishDef) -> usize {
    use std::sync::OnceLock;
    static IDX: OnceLock<HashMap<usize, usize>> = OnceLock::new();
    let m = IDX.get_or_init(|| {
        crate::fishlist::fish()
            .iter()
            .enumerate()
            .map(|(i, d)| (d as *const FishDef as usize, i))
            .collect()
    });
    m.get(&(f as *const FishDef as usize)).copied().unwrap_or(usize::MAX)
}

fn fish_rarity(f: &FishDef) -> u8 {
    f.difficulty.clamp(1, 5)
}

/// A cheap fingerprint of the stores: changes whenever a stack would.
pub fn signature(s: &Sources) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    eat(s.fish.len() as u64);
    eat(s.fish.iter().fold(0u64, |a, f| a.wrapping_add(*f as *const FishDef as u64)));
    eat(s.fossils.len() as u64);
    eat(s.items.len() as u64);
    eat(s.items.iter().fold(0u64, |a, i| a.wrapping_mul(31).wrapping_add(i.name.len() as u64)));
    eat(s.wood as u64);
    for (k, v) in s.ingots {
        eat(k.len() as u64 ^ ((*v as u64) << 8));
    }
    for (k, v) in &s.bait.stock {
        eat(k.len() as u64 ^ ((*v as u64) << 8));
    }
    eat(s.body.gear.owned.len() as u64);
    for slot in crate::equipment::BodySlot::ALL {
        let p = s.body.in_slot(slot);
        eat(match p {
            None => 1,
            Some(Piece::Rod(t)) | Some(Piece::Tackle(_, t)) => 2 + t as u64,
            Some(Piece::Gear(id)) | Some(Piece::Wear(id)) => {
                id.bytes().fold(7u64, |a, b| a.wrapping_mul(131).wrapping_add(b as u64))
            }
        });
    }
    eat(s.body.rods.max_owned as u64);
    for (k, v) in &s.body.wardrobe.loose {
        eat(k.len() as u64 ^ ((*v as u64) << 8));
    }
    for i in crate::tackle::Slot::ALL {
        eat(s.body.tackle.owned(*i) as u64);
    }
    eat(s.acc.bag.len() as u64);
    eat(s.acc.stash.len() as u64);
    eat(s.acc.loose_total());
    eat(s.acc.stash.keys().fold(0u64, |a, k| a.wrapping_add(*k as u64)));
    h
}

/// Fold every store into stacks.
pub fn build(s: &Sources) -> Vec<Stack> {
    let mut out = Vec::new();
    // Fish: one stack per species. The basket is a list of references,
    // so count by pointer in one pass.
    let mut counts: HashMap<usize, (&'static FishDef, u64)> = HashMap::new();
    for f in s.fish {
        counts.entry(*f as *const FishDef as usize).or_insert((*f, 0)).1 += 1;
    }
    for (_, (f, n)) in counts {
        let tab = if f.unique {
            Tab::Quest
        } else if f.joke {
            Tab::Junk
        } else {
            Tab::Fish
        };
        let value = if f.unique { 0 } else { f.sell_price() };
        out.push(Stack::new(Key::Fish(fish_index(f)), f.name.clone(), n, tab, fish_rarity(f), value, f.description.clone()));
    }
    let mut counts: HashMap<usize, (&'static FishDef, u64)> = HashMap::new();
    for f in s.fossils {
        counts.entry(*f as *const FishDef as usize).or_insert((*f, 0)).1 += 1;
    }
    for (_, (f, n)) in counts {
        out.push(Stack::new(Key::Fossil(fish_index(f)), f.name.clone(), n, Tab::Fossils, fish_rarity(f), 0, f.description.clone()));
    }
    let mut items: HashMap<(Category, &str), (u64, &str)> = HashMap::new();
    for it in s.items {
        items.entry((it.category, it.name.as_str())).or_insert((0, it.description.as_str())).0 += 1;
    }
    for ((cat, name), (n, desc)) in items {
        let ore = crate::mining::ore_by_name(name);
        let tab = match cat {
            Category::Fish => Tab::Fish,
            Category::Fossils => Tab::Fossils,
            Category::Plant => Tab::Plants,
            Category::Mineral => Tab::Ore,
            Category::Misc if name == "Shiny Charm" => Tab::Quest,
            Category::Misc => Tab::Junk,
        };
        let rarity = ore.map(|o| o.tier.clamp(1, 5) as u8).unwrap_or(1);
        let value = ore.map(|o| o.value).unwrap_or(0);
        let note = if desc.is_empty() { cat.label().to_string() } else { desc.to_string() };
        out.push(Stack::new(Key::Item(cat, name.to_string()), name.to_string(), n, tab, rarity, value, note));
    }
    if s.wood > 0 {
        out.push(Stack::new(Key::Wood, "wood".into(), s.wood as u64, Tab::Wood, 1, 0, "Logs from felled trees. Hull upgrades and crafting.".into()));
    }
    for (name, n) in s.ingots.iter().filter(|(_, n)| **n > 0) {
        let ore = crate::mining::ore_by_name(name);
        out.push(Stack::new(
            Key::Ingot(name.clone()),
            format!("{name} ingot"),
            *n as u64,
            Tab::Ore,
            ore.map(|o| o.tier.clamp(1, 5) as u8).unwrap_or(1),
            ore.map(|o| o.ingot_value()).unwrap_or(0),
            "Smelted. Forge it into gear or craft with it.".into(),
        ));
    }
    for (id, n) in s.bait.stock.iter().filter(|(_, n)| **n > 0) {
        let d = crate::bait::def_by_id(id);
        let mut note = d.map(|d| d.description.clone()).unwrap_or_default();
        if s.bait.active.as_deref() == Some(id.as_str()) {
            note = format!("[active] {note}");
        }
        out.push(Stack::new(
            Key::Bait(id.clone()),
            d.map(|d| d.name.clone()).unwrap_or_else(|| id.clone()),
            *n as u64,
            Tab::Bait,
            d.map(|d| match d.cost {
                0..=20 => 1,
                21..=100 => 2,
                101..=500 => 3,
                501..=2000 => 4,
                _ => 5,
            })
            .unwrap_or(1),
            0,
            note,
        ));
    }
    for (p, n) in s.body.loose() {
        out.push(Stack::new(Key::Piece(p.clone()), p.name(), n as u64, Tab::Gear, p.rarity(), 0, p.blurb()));
    }
    for (id, n) in &s.acc.stash {
        if let Some(d) = crate::accessories::def(*id) {
            let mut note = d.effect_lines().join("; ");
            if s.acc.bag.contains(id) {
                note = format!("[in bag] {note}");
            }
            out.push(Stack::new(Key::Talisman(*id), d.name.clone(), *n as u64, Tab::Trinkets, d.rarity.tier(), 0, note));
        }
    }
    out
}

/// A filtered, sorted, cached window on storage.
pub struct View {
    pub tab: Tab,
    pub sort: Sort,
    pub filter: String,
    pub cursor: usize,
    pub scroll: usize,
    sig: Option<u64>,
    stacks: Vec<Stack>,
    shown: Vec<u32>,
    shown_for: Option<(u64, Tab, Sort, String)>,
    counts: [usize; 11],
}

impl Default for View {
    fn default() -> Self {
        View::new(Tab::All)
    }
}

impl View {
    pub fn new(tab: Tab) -> View {
        View {
            tab,
            sort: Sort::Name,
            filter: String::new(),
            cursor: 0,
            scroll: 0,
            sig: None,
            stacks: Vec::new(),
            shown: Vec::new(),
            shown_for: None,
            counts: [0; 11],
        }
    }

    /// Bring the cache up to date. Cheap when nothing changed.
    pub fn refresh(&mut self, s: &Sources) {
        let sig = signature(s);
        if self.sig != Some(sig) {
            self.stacks = build(s);
            self.sig = Some(sig);
            self.counts = [0; 11];
            for st in &self.stacks {
                self.counts[st.tab.index()] += 1;
                self.counts[0] += 1;
            }
        }
        let want = (sig, self.tab, self.sort, self.filter.to_lowercase());
        if self.shown_for.as_ref() != Some(&want) {
            let f = want.3.as_str();
            let mut idx: Vec<u32> = self
                .stacks
                .iter()
                .enumerate()
                .filter(|(_, st)| (self.tab == Tab::All || st.tab == self.tab) && st.matches(f))
                .map(|(i, _)| i as u32)
                .collect();
            let st = &self.stacks;
            match self.sort {
                Sort::Name => idx.sort_by(|a, b| st[*a as usize].lname.cmp(&st[*b as usize].lname)),
                Sort::Count => idx.sort_by(|a, b| {
                    st[*b as usize].count.cmp(&st[*a as usize].count).then(st[*a as usize].lname.cmp(&st[*b as usize].lname))
                }),
                Sort::Value => idx.sort_by(|a, b| {
                    st[*b as usize].value.cmp(&st[*a as usize].value).then(st[*a as usize].lname.cmp(&st[*b as usize].lname))
                }),
                Sort::Rarity => idx.sort_by(|a, b| {
                    st[*b as usize].rarity.cmp(&st[*a as usize].rarity).then(st[*a as usize].lname.cmp(&st[*b as usize].lname))
                }),
            }
            self.shown = idx;
            self.shown_for = Some(want);
        }
        if self.cursor >= self.shown.len() {
            self.cursor = self.shown.len().saturating_sub(1);
        }
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn get(&self, i: usize) -> Option<&Stack> {
        self.shown.get(i).map(|&j| &self.stacks[j as usize])
    }

    pub fn selected(&self) -> Option<&Stack> {
        self.get(self.cursor)
    }

    /// Stacks per tab, indexed like `Tab::ALL`.
    pub fn counts(&self) -> &[usize; 11] {
        &self.counts
    }

    /// Keep the cursor inside a window of `rows`.
    pub fn follow(&mut self, rows: usize) {
        if rows == 0 {
            return;
        }
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + rows {
            self.scroll = self.cursor + 1 - rows;
        }
        let max = self.len().saturating_sub(rows);
        self.scroll = self.scroll.min(max);
    }

    pub fn move_by(&mut self, d: i64) {
        if self.shown.is_empty() {
            return;
        }
        let n = self.shown.len() as i64;
        self.cursor = (self.cursor as i64 + d).clamp(0, n - 1) as usize;
    }

    /// Force a rebuild on the next refresh.
    pub fn invalidate(&mut self) {
        self.sig = None;
        self.shown_for = None;
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Fixture {
        pub fish: Vec<&'static FishDef>,
        pub items: Vec<Item>,
        pub ingots: BTreeMap<String, u32>,
        pub bait: crate::bait::BaitStock,
        pub gear: crate::gear::EquippedGear,
        pub tackle: crate::tackle::EquippedTackle,
        pub rods: crate::rod::OwnedRods,
        pub wardrobe: crate::equipment::Wardrobe,
        pub acc: Accessories,
    }

    impl Fixture {
        pub fn new(n_fish: usize, n_talismans: usize) -> Fixture {
            let all = crate::fishlist::fish();
            let fish = (0..n_fish).map(|i| &all[i % all.len().min(97)]).collect();
            let mut acc = Accessories::default();
            for d in crate::accessories::all().iter().take(n_talismans) {
                acc.grant(d.id, 1 + d.id % 3);
            }
            let mut ingots = BTreeMap::new();
            ingots.insert("copper".to_string(), 7);
            let mut bait = crate::bait::BaitStock::default();
            bait.add("earthworm", 12);
            let mut wardrobe = crate::equipment::Wardrobe::default();
            wardrobe.grant("tin-wristwatch", 1);
            Fixture {
                fish,
                items: vec![Item { name: "copper".into(), category: Category::Mineral, description: String::new() }],
                ingots,
                bait,
                gear: Default::default(),
                tackle: Default::default(),
                rods: crate::rod::OwnedRods { max_owned: 3, equipped: 3 },
                wardrobe,
                acc,
            }
        }

        pub fn sources(&self) -> Sources<'_> {
            Sources {
                fish: &self.fish,
                fossils: &[],
                items: &self.items,
                wood: 40,
                ingots: &self.ingots,
                bait: &self.bait,
                body: Body { gear: &self.gear, tackle: &self.tackle, rods: &self.rods, wardrobe: &self.wardrobe },
                acc: &self.acc,
            }
        }
    }

    #[test]
    fn folds_every_store_into_tabs() {
        let fx = Fixture::new(300, 20);
        let mut v = View::new(Tab::All);
        v.refresh(&fx.sources());
        let c = v.counts();
        for t in [Tab::Fish, Tab::Ore, Tab::Wood, Tab::Bait, Tab::Gear, Tab::Trinkets] {
            assert!(c[t.index()] > 0, "{t:?} empty");
        }
        // Fish stack by species.
        v.tab = Tab::Fish;
        v.refresh(&fx.sources());
        let total: u64 = (0..v.len()).map(|i| v.get(i).unwrap().count).sum();
        assert!(total > 0 && (v.len() as u64) < total);
    }

    #[test]
    fn filter_and_sort() {
        let fx = Fixture::new(500, 200);
        let mut v = View::new(Tab::All);
        v.filter = "copper".into();
        v.refresh(&fx.sources());
        assert!(v.len() >= 2);
        for i in 0..v.len() {
            assert!(v.get(i).unwrap().name.to_lowercase().contains("copper"));
        }
        v.filter.clear();
        v.sort = Sort::Count;
        v.refresh(&fx.sources());
        for i in 1..v.len() {
            assert!(v.get(i - 1).unwrap().count >= v.get(i).unwrap().count);
        }
    }

    /// Thousands of stacks: a refresh with nothing changed costs only the
    /// signature, and a full rebuild stays well inside a frame.
    #[test]
    fn stays_fast_with_thousands_of_stacks() {
        let fx = Fixture::new(50_000, 4_000);
        let mut v = View::new(Tab::All);
        let t = std::time::Instant::now();
        v.refresh(&fx.sources());
        let cold = t.elapsed();
        assert!(v.len() > 4_000, "{}", v.len());
        let t = std::time::Instant::now();
        for _ in 0..20 {
            v.refresh(&fx.sources());
        }
        let warm = t.elapsed() / 20;
        eprintln!("inventory: cold {cold:?}, warm {warm:?} for {} stacks", v.len());
        assert!(cold.as_millis() < 250, "cold {cold:?}");
        assert!(warm.as_micros() < 5_000, "warm {warm:?}");
    }
}
