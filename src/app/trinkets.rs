//! App glue for talismans, equipment, the pack menu and the almanac
//! instruments. The systems themselves live in `accessories`, `effects`,
//! `equipment`, `inventory` and `pack`; this is where they meet the
//! game's state.

use super::*;
use crate::accessories::{self, Out, Part, Recipe, TalismanId};
use crate::effects::{self, Ctx, Ev, Instrument, Sky, Stat, Water};
use crate::equipment::{Body, BodyMut, Piece};
use crate::pack::{Action, Data, Mouse, Pack, Page};

/// Save-format version of the equipment and accessory model. Saves
/// without it predate the instruments and are migrated on load.
pub const EQUIPMENT_V: u32 = 1;

impl App {
    // ---- the engine -----------------------------------------------------

    /// The moment, as talisman conditions read it.
    pub(crate) fn tal_ctx(&self) -> Ctx {
        let secs = self.total_play_secs();
        let water = if let Scene::Fishing(_) = &self.scene {
            self.pending_catch_loc.as_ref().and_then(|(_, w)| Water::from_kind(w))
        } else {
            let (x, y) = match &self.cast {
                Some(c) if c.phase != CastPhase::Casting => c.bobber,
                _ => (self.player.x + self.player.facing.0, self.player.y + self.player.facing.1),
            };
            let fishable = matches!(
                self.world.get(x, y),
                Tile::Water | Tile::Dock | Tile::Well | Tile::MineralWater | Tile::DeepWater | Tile::Lava
            );
            if fishable {
                Water::from_kind(water_kind_at(&self.world, x, y))
            } else {
                None
            }
        };
        let surface = matches!(self.world.dim, crate::world::Dimension::Surface);
        Ctx {
            tod: crate::gametime::time_of_day(secs),
            sky: Sky::of(self.current_weather()),
            season: crate::gametime::season(secs),
            biome: self.current_biome,
            water,
            underground: !surface,
            stamina: self.stamina,
            stamina_max: STAMINA_BASE_MAX + self.skill_tree.stamina_max_bonus(),
            on_bridge: surface && crate::world::hydro_at(self.player.x, self.player.y, self.world.seed).deck(),
            on_boat: self.player.on_boat,
            on_dock: matches!(self.world.get(self.player.x, self.player.y), Tile::Dock),
            day_of_month: crate::gametime::day_of_month(secs),
            streak: self.stats.catch_streak.min(u32::MAX as u64) as u32,
            purse: self.player.valu,
            basket: self.player.inventory.len(),
            day: crate::gametime::game_days(secs),
            secs,
        }
    }

    /// Talisman and wear total for one stat right now: percent, or flat
    /// points for flat stats.
    pub(crate) fn tal(&self, stat: Stat) -> f32 {
        self.tal_with(stat, &self.tal_ctx())
    }

    pub(crate) fn tal_with(&self, stat: Stat, ctx: &Ctx) -> f32 {
        let p = &self.player;
        effects::total(stat, ctx, &p.accessories.tracker, p.accessories.active().chain(p.wardrobe.active()))
            + self.finds.boost(stat, ctx.secs)
            + self.camp.boost(stat.key(), ctx.secs)
    }

    /// `1 + tal/100`, floored so a pile of penalties cannot zero a stat.
    pub(crate) fn tal_mult(&self, stat: Stat) -> f32 {
        (1.0 + self.tal(stat) / 100.0).max(0.1)
    }

    /// Every non-zero total, for the pack's summary line.
    /// Every non-zero total the player can see: effects gated on
    /// something they have no instrument for are left out, so the menu
    /// does not give the weather away.
    pub(crate) fn tal_totals(&self, ctx: &Ctx) -> Vec<(Stat, f32)> {
        let knows = self.knows_all();
        let seen = |i: Instrument| match i {
            Instrument::Watch => knows[0],
            Instrument::WeatherGlass => knows[1],
            Instrument::Astrolabe => knows[2],
        };
        let p = &self.player;
        let t = &p.accessories.tracker;
        let mut sums = [0.0f32; 15];
        for (owner, fx) in p.accessories.active().chain(p.wardrobe.active()) {
            for (i, e) in fx.iter().enumerate() {
                let hidden = e.when.iter().filter_map(|c| c.needs()).any(|i| !seen(i));
                if !hidden && effects::live(owner, i, e, ctx, t) {
                    sums[e.stat as usize] += e.amount;
                }
            }
        }
        for s in Stat::ALL {
            sums[s as usize] += self.finds.boost(s, ctx.secs);
            sums[s as usize] += self.camp.boost(s.key(), ctx.secs);
        }
        Stat::ALL.iter().map(|s| (*s, sums[*s as usize])).filter(|(_, v)| v.abs() >= 0.5).collect()
    }

    /// Feed an action to the engine. Sequences that complete are announced.
    pub(crate) fn tal_event(&mut self, ev: Ev) {
        let secs = self.total_play_secs();
        let day = crate::gametime::game_days(secs);
        let crate::accessories::Accessories { bag, tracker, .. } = &mut self.player.accessories;
        let bag_fx = bag.iter().filter_map(|id| accessories::def(*id).map(|d| (*id, d.effects.as_slice())));
        let done = tracker.feed(ev, day, secs, bag_fx.chain(self.player.wardrobe.active()));
        for (owner, idx) in done {
            let (name, e) = match accessories::def(owner) {
                Some(d) => (d.name.clone(), d.effects.get(idx).cloned()),
                None => match crate::equipment::wears().get((owner & 0xFFFF) as usize) {
                    Some(w) => (w.name.to_string(), w.effects.get(idx).cloned()),
                    None => continue,
                },
            };
            if let Some(e) = e {
                let mut what = e.describe();
                if let Some(cut) = what.find(" after you") {
                    what.truncate(cut);
                }
                self.narrator.say(format!("{name} wakes: {what}."));
                self.push_banner(BannerKind::Discovery, format!("{name}: {what}"), 80);
            }
        }
    }

    /// Start of each game day, from the tick.
    pub(crate) fn tick_talisman_day(&mut self) {
        let day = crate::gametime::game_days(self.total_play_secs());
        if day != self.player.accessories.tracker.day {
            self.tal_event(Ev::DayStart);
        }
    }

    // ---- instruments ----------------------------------------------------

    /// Whether the player can read this part of the almanac.
    pub(crate) fn knows(&self, i: Instrument) -> bool {
        match i {
            Instrument::Watch => self.player.wardrobe.reveals(i),
            _ => self.player.accessories.reveals(i),
        }
    }

    pub(crate) fn knows_all(&self) -> [bool; 3] {
        [
            self.knows(Instrument::Watch),
            self.knows(Instrument::WeatherGlass),
            self.knows(Instrument::Astrolabe),
        ]
    }

    /// Saves from before the instruments: the player could already read
    /// the whole almanac, so they keep it. The watch goes on the wrist
    /// (unless something is there) and both instruments into the bag.
    pub(crate) fn migrate_equipment(&mut self, from: u32) {
        if from >= 1 {
            return;
        }
        let w = &mut self.player.wardrobe;
        if w.worn.get("wrist").is_none() {
            w.worn.insert("wrist".into(), "tin-wristwatch".into());
        } else {
            w.grant("tin-wristwatch", 1);
        }
        for id in [accessories::STORM_GLASS, accessories::POCKET_ASTROLABE] {
            if !self.player.accessories.owns(id) {
                self.player.accessories.grant(id, 1);
                let _ = self.player.accessories.bag_in(id);
            }
        }
        self.narrator.say(
            "Your old almanac habits came with you: a tin wristwatch, a storm glass and a pocket astrolabe are in your pack (g gear, t talismans).",
        );
    }

    // ---- finding things -------------------------------------------------

    /// Grant a talisman and say so.
    pub(crate) fn grant_talisman(&mut self, id: TalismanId, from: &str) {
        let Some(d) = accessories::def(id) else { return };
        let first = !self.player.accessories.found.contains(&id);
        self.player.accessories.grant(id, 1);
        let r = d.rarity.label();
        self.narrator.say(format!("{from}: a {r} talisman, the {}. (t)", d.name));
        if first {
            self.push_banner(BannerKind::Discovery, format!("Talisman: {} ({r})", d.name), 100);
        }
    }

    pub(crate) fn grant_wear(&mut self, id: &str, from: &str) {
        let Some(w) = crate::equipment::wear(id) else { return };
        self.player.wardrobe.grant(id, 1);
        self.narrator.say(format!("{from}: {}. Wear it from your gear (g).", w.name));
        self.push_banner(BannerKind::Discovery, format!("Found: {}", w.name), 100);
    }

    /// Quest and script rewards: `tal:<id>` or `wear:<id>`.
    pub(crate) fn grant_reward(&mut self, item: &str, from: &str) {
        if let Some(id) = item.strip_prefix("tal:").and_then(|s| s.parse().ok()) {
            self.grant_talisman(id, from);
        } else if let Some(w) = item.strip_prefix("wear:") {
            self.grant_wear(w, from);
        }
    }

    /// Roll for a talisman with `chance` (scaled by luck). Rarity leans up
    /// by `lean` percent on top of luck. Returns what was found.
    pub(crate) fn find_talisman(
        &mut self,
        chance: f32,
        lean: f32,
        biome: Option<Biome>,
        water: Option<Water>,
        from: &str,
    ) -> Option<TalismanId> {
        let luck = self.tal(Stat::Luck) + self.buffs.luck_bonus * 100.0;
        let chance = chance * (1.0 + luck.max(0.0) / 100.0);
        if crate::fish::next_rand_f32(&mut self.rng_state) >= chance {
            return None;
        }
        let u = crate::fish::next_rand_f32(&mut self.rng_state);
        let rarity = accessories::roll_rarity(u, luck + lean);
        let seed = self.rng_state ^ (self.anim_tick as u32).rotate_left(13);
        let id = accessories::roll_in(biome, water, rarity, seed);
        self.grant_talisman(id, from);
        Some(id)
    }

    /// After a catch: feed the engine and maybe find a talisman on the
    /// line, tied to where the cast landed.
    pub(crate) fn on_catch_talismans(&mut self, f: &'static crate::fish::FishDef) {
        self.tal_event(Ev::Catch);
        if f.joke {
            self.tal_event(Ev::JunkCatch);
        } else if f.difficulty >= 4 {
            self.tal_event(Ev::RareCatch);
        }
        let (biome, water) = match &self.pending_catch_loc {
            Some((b, w)) => (biome_from_label(b).or(self.current_biome), Water::from_kind(w)),
            None => (self.current_biome, None),
        };
        let chance = if f.joke { 0.06 } else { 0.015 };
        self.find_talisman(chance, f.difficulty as f32 * 4.0, biome, water, "Tangled in the line");
    }

    /// One-time search of a curio: a fair chance of a talisman tied to
    /// where it stands.
    pub(crate) fn search_curio(&mut self, x: i32, y: i32) {
        if !self.finds.spent.insert(crate::discoveries::pack(self.world.dim, x, y)) {
            return;
        }
        let biome = matches!(self.world.dim, crate::world::Dimension::Surface).then(|| self.world.biome(x, y));
        if self.find_talisman(0.35, 10.0, biome, None, "Tucked behind it").is_none() {
            self.narrator.say("You feel around it. Nothing loose.");
        }
    }

    // ---- crafting -------------------------------------------------------

    fn has_part(&self, p: &Part) -> bool {
        let pl = &self.player;
        match *p {
            Part::Wood(n) => pl.wood >= n,
            Part::Ingot(i, n) => pl.ingots.get(i).copied().unwrap_or(0) >= n,
            Part::AnyFish(n) => pl.inventory.iter().filter(|f| !f.unique).count() >= n as usize,
            Part::Fish(name, n) => pl.inventory.iter().filter(|f| f.name == name).count() >= n as usize,
            Part::Talisman(id, n) => pl.accessories.loose(id) >= n,
            Part::Bait(b, n) => pl.bait.count(b) >= n,
            Part::Scales(n) => self.scales >= n,
            Part::Valu(n) => pl.valu >= n,
        }
    }

    fn take_part(&mut self, p: &Part) {
        let pl = &mut self.player;
        match *p {
            Part::Wood(n) => pl.wood -= n,
            Part::Ingot(i, n) => {
                if let Some(v) = pl.ingots.get_mut(i) {
                    *v -= n;
                }
            }
            Part::AnyFish(n) => {
                // Cheapest first.
                let mut idx: Vec<usize> = (0..pl.inventory.len()).filter(|i| !pl.inventory[*i].unique).collect();
                idx.sort_by_key(|i| pl.inventory[*i].sell_price());
                let mut drop: Vec<usize> = idx.into_iter().take(n as usize).collect();
                drop.sort_unstable_by(|a, b| b.cmp(a));
                for i in drop {
                    pl.inventory.remove(i);
                }
            }
            Part::Fish(name, n) => {
                let mut left = n;
                pl.inventory.retain(|f| {
                    if left > 0 && f.name == name {
                        left -= 1;
                        false
                    } else {
                        true
                    }
                });
            }
            Part::Talisman(id, n) => {
                pl.accessories.take(id, n);
            }
            Part::Bait(b, n) => {
                if let Some(v) = pl.bait.stock.get_mut(b) {
                    *v -= n;
                }
            }
            Part::Scales(n) => self.scales -= n,
            Part::Valu(n) => pl.valu -= n,
        }
    }

    /// Hand recipes then fuses, each with whether it can be made now.
    pub(crate) fn pack_recipes(&self) -> Vec<(Recipe, bool)> {
        accessories::recipes()
            .iter()
            .cloned()
            .chain(accessories::fuse_recipes(&self.player.accessories))
            .map(|r| {
                let ok = r.parts.iter().all(|p| self.has_part(p));
                (r, ok)
            })
            .collect()
    }

    pub(crate) fn craft(&mut self, r: &Recipe) -> bool {
        if !r.parts.iter().all(|p| self.has_part(p)) {
            let need: Vec<String> = r.parts.iter().filter(|p| !self.has_part(p)).map(|p| p.label()).collect();
            self.narrator.say(format!("Missing: {}.", need.join(", ")));
            return false;
        }
        for p in &r.parts {
            self.take_part(p);
        }
        match r.out {
            Out::Talisman(id) => self.grant_talisman(id, "Crafted"),
            Out::Wear(w) => self.grant_wear(w, "Crafted"),
        }
        true
    }

    // ---- the pack menu --------------------------------------------------

    pub(crate) fn open_pack(&mut self, page: Page) {
        self.scene = Scene::Pack(Box::new(Pack::new(page)));
        self.mode = Mode::Insert;
    }

    fn pack_data<'a>(&'a self, ctx: &'a Ctx, recipes: &'a [(Recipe, bool)], totals: Vec<(Stat, f32)>) -> Data<'a> {
        let p = &self.player;
        Data {
            src: crate::inventory::Sources {
                fish: &p.inventory,
                fossils: &p.fossils,
                items: &p.items,
                wood: p.wood,
                ingots: &p.ingots,
                bait: &p.bait,
                body: Body { gear: &p.gear, tackle: &p.tackle, rods: &p.rods, wardrobe: &p.wardrobe },
                acc: &p.accessories,
            },
            ctx,
            tracker: &p.accessories.tracker,
            knows: self.knows_all(),
            totals,
            recipes,
            finds: &self.finds,
        }
    }

    /// Run `f` with the pack taken out of the scene and its data built.
    fn with_pack<R>(&mut self, f: impl FnOnce(&mut Pack, &Data) -> R) -> Option<R> {
        if !matches!(self.scene, Scene::Pack(_)) {
            return None;
        }
        let Scene::Pack(mut pack) = std::mem::replace(&mut self.scene, Scene::Overworld) else {
            unreachable!()
        };
        let ctx = self.tal_ctx();
        let recipes = if pack.page == Page::Workbench { self.pack_recipes() } else { Vec::new() };
        let totals = self.tal_totals(&ctx);
        let r = {
            let d = self.pack_data(&ctx, &recipes, totals);
            f(&mut pack, &d)
        };
        // An action may have replaced the scene meanwhile; only put the
        // pack back if nothing else took its place.
        if matches!(self.scene, Scene::Overworld) {
            self.scene = Scene::Pack(pack);
        }
        Some(r)
    }

    pub(crate) fn render_pack(&mut self, frame: &mut Frame) {
        let area = super::popup::open(frame, 140, u16::MAX);
        self.with_pack(|p, d| p.render(frame, area, d));
    }

    pub(crate) fn handle_pack_key(&mut self, code: KeyCode) {
        // Quick-cook from storage, as the old inventory had.
        if code == KeyCode::Char('c') {
            if let Scene::Pack(p) = &self.scene {
                if p.page == Page::Inventory && !p.editing {
                    let k = self.is_near_cooking_pot();
                    self.scene = Scene::Overworld;
                    self.open_camp_menu(true, k);
                    return;
                }
            }
        }
        let a = self.with_pack(|p, d| p.key(code, d)).flatten();
        if let Some(a) = a {
            self.apply_pack(a);
        }
    }

    /// A mouse report while the pack is open. True if it needs a redraw.
    pub fn pack_mouse(&mut self, kind: Mouse, col: u16, row: u16) -> bool {
        let Scene::Pack(p) = &mut self.scene else { return false };
        let (a, redraw) = p.mouse(kind, col, row);
        if let Some(a) = a {
            self.apply_pack(a);
        }
        redraw
    }

    pub fn pack_open(&self) -> bool {
        matches!(self.scene, Scene::Pack(_))
    }

    pub(crate) fn apply_pack(&mut self, a: Action) {
        let msg: Option<String> = match a {
            Action::Close => {
                self.scene = Scene::Overworld;
                return;
            }
            Action::Say(s) => Some(s),
            Action::Equip(piece) => {
                let p = &mut self.player;
                let mut body = BodyMut { gear: &mut p.gear, tackle: &mut p.tackle, rods: &mut p.rods, wardrobe: &mut p.wardrobe };
                Some(match body.equip(&piece) {
                    Ok(slot) => format!("{} on your {}.", piece.name(), slot.label()),
                    Err(e) => format!("Can't: {e}."),
                })
            }
            Action::Unequip(slot) => {
                let p = &mut self.player;
                let mut body = BodyMut { gear: &mut p.gear, tackle: &mut p.tackle, rods: &mut p.rods, wardrobe: &mut p.wardrobe };
                Some(match body.unequip(slot) {
                    Ok(piece) => format!("Took off the {}.", piece.name()),
                    Err(e) => format!("Can't: {e}."),
                })
            }
            Action::BagIn(id) => {
                let name = accessories::def(id).map(|d| d.name.clone()).unwrap_or_default();
                Some(match self.player.accessories.bag_in(id) {
                    Ok(()) => format!("{name} is in the bag and active."),
                    Err(e) => format!("{name}: {e}."),
                })
            }
            Action::BagOut(id) => {
                let name = accessories::def(id).map(|d| d.name.clone()).unwrap_or_default();
                self.player.accessories.bag_out(id);
                Some(format!("{name} is back in storage."))
            }
            Action::UseBait(b) => {
                let name = crate::bait::def_by_id(&b).map(|d| d.name.clone()).unwrap_or_else(|| b.clone());
                self.player.bait.active = Some(b);
                Some(format!("Hook baited with {name}."))
            }
            Action::Craft(i) => {
                let recipes = self.pack_recipes();
                match recipes.get(i) {
                    Some((r, _)) => {
                        let r = r.clone();
                        let made = self.craft(&r);
                        Some(if made { format!("Crafted {}.", r.out.name()) } else { "Not enough to make that.".into() })
                    }
                    None => None,
                }
            }
        };
        if let Some(m) = msg {
            self.narrator.say(m.clone());
            if let Scene::Pack(p) = &mut self.scene {
                p.msg = Some(m);
            }
        }
    }
}

fn biome_from_label(l: &str) -> Option<Biome> {
    use crate::world::Biome as B;
    [B::Meadow, B::Forest, B::Rocky, B::Scrub, B::Desert, B::Tundra, B::Swamp]
        .into_iter()
        .find(|b| b.label() == l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bag(app: &mut App, id: TalismanId) {
        app.player.accessories.grant(id, 1);
        app.player.accessories.bag_in(id).unwrap();
    }

    /// Chop through the real minigame path, every swing clean; returns
    /// the wood gained.
    fn chop(app: &mut App) -> u32 {
        let before = app.player.wood;
        let c = crate::chop::Chopping::with(
            crate::chop::TreeLook::plain(crate::chop::Kind::Broadleaf, 1.0),
            app.skills.woodcutting_level(),
            app.tal_mult(Stat::ChopSpeed),
            &mut app.rng_state,
        );
        app.scene = Scene::Chopping(Box::new(c));
        for _ in 0..2000 {
            if let Scene::Chopping(c) = &mut app.scene {
                if c.ready() {
                    c.needle_force(c.zone);
                    app.handle_chop_key(KeyCode::Char(' '));
                }
            } else {
                break;
            }
            app.tick_chop();
        }
        assert!(matches!(app.scene, Scene::Overworld), "chop finished");
        app.player.wood - before
    }

    fn mine(app: &mut App) {
        let ore = crate::mining::ore_by_name("copper").unwrap();
        app.scene = Scene::Mining(crate::mining::Mining::new(3, 3, app.world.dim, ore));
        while let Scene::Mining(m) = &mut app.scene {
            if m.act.done_at.is_some() {
                app.handle_mining_key(KeyCode::Esc);
                break;
            }
            m.act.aim(0.0);
            app.handle_mining_key(KeyCode::Char(' '));
            for _ in 0..crate::mine_action::SWING_TICKS {
                app.tick_mining();
            }
        }
        assert!(matches!(app.scene, Scene::Overworld), "mine finished");
    }

    /// The user's example through the real chop and mine code: a catch,
    /// then a felled tree, then a mined ore arms +15% fishing speed.
    #[test]
    fn catch_chop_mine_in_order_speeds_up_fishing() {
        let mut app = App::fresh();
        bag(&mut app, 300); // Fisher's Rosary
        assert_eq!(app.tal(Stat::FishingSpeed), 0.0);
        let fish = &crate::fishlist::fish()[0];
        app.on_catch_talismans(fish);
        chop(&mut app);
        assert_eq!(app.tal(Stat::FishingSpeed), 0.0, "not yet");
        mine(&mut app);
        assert_eq!(app.tal(Stat::FishingSpeed), 15.0);
    }

    #[test]
    fn sell_value_and_stamina_talismans_move_real_numbers() {
        let mut app = App::fresh();
        let fish = crate::fishlist::fish().iter().find(|f| !f.unique && f.price > 50).unwrap();
        let name = fish.name.clone();
        for _ in 0..10 {
            app.player.inventory.push(fish);
        }
        let base = app.fishmonger_quote(&name, 10);
        let max = app.stamina_max();
        bag(&mut app, 331); // Weighmaster's Seal: sell +12%
        bag(&mut app, 329); // Iron Lung Amulet: +20 max stamina
        let up = app.fishmonger_quote(&name, 10);
        assert!((up as f32 / base as f32 - 1.12).abs() < 0.02, "{base} -> {up}");
        assert_eq!(app.stamina_max(), max + 20.0);
    }

    #[test]
    fn wood_yield_applies_to_the_chop() {
        let mut plain = App::fresh();
        let base = chop(&mut plain);
        let mut app = App::fresh();
        bag(&mut app, 16); // Heartwood Idol: wood +20%, chop +10%
        app.player.wardrobe.worn.insert("hands".into(), "lumber-gloves".into()); // chop +10%, wood +5%
        assert_eq!(app.tal(Stat::ChopSpeed), 20.0);
        let got = chop(&mut app);
        assert_eq!(got, ((base as f32) * 1.25).round() as u32, "base {base}");
    }

    #[test]
    fn a_conditional_talisman_only_fires_when_its_moment_holds() {
        let mut app = App::fresh();
        bag(&mut app, 208); // Exhaustion Idol: +20% fishing speed at 0 stamina
        app.stamina = 50.0;
        assert_eq!(app.tal(Stat::FishingSpeed), 0.0);
        app.stamina = 0.0;
        assert_eq!(app.tal(Stat::FishingSpeed), 20.0);
    }

    #[test]
    fn old_saves_keep_the_almanac_and_new_games_start_without() {
        let mut app = App::fresh();
        assert_eq!(app.knows_all(), [false, false, false]);
        let old = SaveData { name: "old".into(), ..Default::default() };
        app.apply_save(&old);
        assert_eq!(app.knows_all(), [true, true, true]);
        // Saving and loading again does not grant a second set.
        let again = app.current_save();
        assert_eq!(again.equipment_v, EQUIPMENT_V);
        let mut b = App::fresh();
        b.apply_save(&again);
        assert_eq!(b.player.accessories.loose(accessories::STORM_GLASS), 0);
        assert!(b.player.wardrobe.loose.is_empty());
        assert_eq!(b.knows_all(), [true, true, true]);
    }

    #[test]
    fn the_first_village_quests_hand_out_the_instruments() {
        let mut app = App::fresh();
        app.tick_quest_progress("talk", "old-angler", true);
        assert!(app.player.wardrobe.loose.contains_key("tin-wristwatch"));
        for _ in 0..10 {
            app.tick_quest_progress("catch", "any", true);
        }
        assert_eq!(app.player.accessories.loose(accessories::STORM_GLASS), 1);
        for _ in 0..300 {
            app.tick_quest_progress("walk", "any", true);
        }
        assert_eq!(app.player.accessories.loose(accessories::POCKET_ASTROLABE), 1);
        // Through the pack: wear the watch, bag the glass.
        app.apply_pack(Action::Equip(Piece::Wear("tin-wristwatch".into())));
        app.apply_pack(Action::BagIn(accessories::STORM_GLASS));
        assert_eq!(app.knows_all(), [true, true, false]);
    }

    fn text(buf: &ratatui::buffer::Buffer) -> String {
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    }

    #[test]
    fn the_almanac_hides_what_the_player_cannot_read() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let draw = |knows: [bool; 3]| {
            let mut term = Terminal::new(TestBackend::new(80, 12)).unwrap();
            term.draw(|f| {
                render_world_hud(f, f.area(), knows, 3_000_000, crate::world::Dimension::Surface, Biome::Meadow, 7)
            })
            .unwrap();
            text(term.backend().buffer())
        };
        let none = draw([false, false, false]);
        println!("{none}");
        assert_eq!(none.matches("unknown").count(), 5);
        assert!(!none.contains(" Y"), "no date");
        let some = draw([true, false, true]);
        println!("{some}");
        assert_eq!(some.matches("unknown").count(), 1, "only the weather");
        assert!(some.contains("moon"));
    }

    /// The whole pack drawn from a live app, as the game would.
    #[test]
    fn the_pack_renders_from_the_app() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut app = App::fresh();
        app.migrate_equipment(0);
        bag(&mut app, 300);
        app.player.accessories.grant(0x1003_0009, 2);
        for page in Page::ALL {
            app.open_pack(page);
            let mut term = Terminal::new(TestBackend::new(150, 44)).unwrap();
            term.draw(|f| app.render(f)).unwrap();
            let out = text(term.backend().buffer());
            println!("{out}");
            assert!(out.contains(page.label()));
        }
        app.handle_pack_key(KeyCode::Char('q'));
        assert!(matches!(app.scene, Scene::Overworld));
    }

    #[test]
    fn crafting_takes_parts_and_gives_the_piece() {
        let mut app = App::fresh();
        app.player.ingots.insert("iron".into(), 3);
        app.player.valu = 500;
        let i = app.pack_recipes().iter().position(|(r, _)| r.out == Out::Wear("tin-wristwatch")).unwrap();
        assert!(app.pack_recipes()[i].1);
        app.apply_pack(Action::Craft(i));
        assert_eq!(app.player.ingots["iron"], 1);
        assert_eq!(app.player.valu, 380);
        assert!(app.player.wardrobe.loose.contains_key("tin-wristwatch"));
        // Three of a generated talisman fuse into the next rarity.
        let id = accessories::all().iter().find(|d| d.generated && d.rarity == accessories::Rarity::Common).unwrap().id;
        app.player.accessories.grant(id, 3);
        let up = accessories::upgrade_of(id).unwrap();
        let i = app.pack_recipes().iter().position(|(r, _)| r.out == Out::Talisman(up)).unwrap();
        app.apply_pack(Action::Craft(i));
        assert_eq!(app.player.accessories.loose(id), 0);
        assert_eq!(app.player.accessories.loose(up), 1);
    }
}
