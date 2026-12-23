//! App glue for the people met on the roads: stepping them, finding one
//! on a tile, and what dealing with one does. Where they walk lives in
//! `wayfarer`; what they say lives with the other NPCs in
//! `assets/npcs.json`, one template per kind.

use super::*;
use crate::discoveries::Reward;
use crate::wayfarer::{Kind, Walker};

/// Ticks a hailed party waits for the player to come up: ten seconds,
/// which is a long walk at the player's pace.
const HAIL: u64 = 200;

/// What a party offers, once.
enum Deal {
    /// Given for nothing.
    Gift(Reward),
    /// Given in return for valu.
    ForValu(u64, Reward),
    /// Given in return for wood.
    ForWood(u32, Reward),
}

/// What a party's one offer is, for the dialogue's wording: `Some(true)`
/// a gift, `Some(false)` a trade, `None` nothing (merchants, villagers).
pub(super) fn offer_is_gift(w: &Walker) -> Option<bool> {
    deal(w).map(|d| matches!(d, Deal::Gift(_)))
}

fn h(who: u64, salt: u64) -> u64 {
    let mut z = who ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^ (z >> 29)
}

/// What one party has to offer. Fixed by who they are, so the offer is
/// the same each time they are met.
fn deal(w: &Walker) -> Option<Deal> {
    Some(match w.kind {
        Kind::Merchant | Kind::Resident | Kind::Farmer => return None,
        // A token from a shrine: the one trinket on the road given away.
        Kind::Pilgrim => Deal::Gift(Reward::Talisman(10.0)),
        Kind::Courier => Deal::Gift(Reward::Coins(30 + h(w.who, 1) % 90)),
        Kind::Angler => {
            const BAITS: [&str; 4] = ["earthworm", "minnow", "cricket", "shrimp"];
            Deal::Gift(Reward::Bait(BAITS[(h(w.who, 2) % 4) as usize].to_string(), 3 + (h(w.who, 3) % 4) as u32))
        }
        Kind::Tinker => Deal::ForWood(5 + (h(w.who, 4) % 4) as u32, Reward::Talisman(20.0)),
        Kind::Peddler => Deal::ForValu(60 + h(w.who, 5) % 140, Reward::Talisman(30.0)),
    })
}

impl App {
    /// Move the road people on a tick and publish them on the world, which
    /// is what the renderer and the pick both read.
    pub(crate) fn tick_people(&mut self) {
        let now = self.anim_tick;
        // A party the player is dealing with stays put: while a menu it
        // opened is up, and while the player is walking over to it.
        if let Some((who, until)) = self.wf_hail {
            let busy = !matches!(self.scene, Scene::Overworld)
                || self.interact_at.is_some_and(|t| self.world.person_on(t.0, t.1).is_some_and(|w| w.who == who));
            if busy {
                self.wf_hail = Some((who, until.max(now + 20)));
            } else if until <= now {
                self.wf_hail = None;
                if self.wf_offer == Some(who) {
                    self.wf_offer = None;
                }
            }
        }
        let held = self.wf_hail.map(|h| h.0);
        let me = (self.player.x, self.player.y);
        self.wayfarers.step(&self.world, me, now, |w| Some(w) == held, |x, y| (x, y) == me);
        // The hour at any tick near this one, off the game clock.
        let secs = self.total_play_secs() as i64;
        let hour_at = |t: u64| crate::gametime::hour_f((secs + (t as i64 - now as i64) / 20).max(0) as u64);
        self.villagers.step(&self.world, me, now, &hour_at, |w| Some(w) == held, |x, y| (x, y) == me);
        // Farmers are a function of the farm clock (`farmers`).
        self.world.farm_clock = self.farm_clock();
        {
            let _sp = crate::spike::scope("tick: farm_ledger", 4.0);
            self.tick_farm_ledger();
            let (seen, takes) = (&self.world.farm_taken, &self.farm_ledger.takes);
            if seen.len() != takes.len() || seen.last().map(|e| (e.1, e.2)) != takes.last().map(|t| (t.at, t.qty)) {
                self.world.farm_taken = std::sync::Arc::new(self.farm_ledger.takes.iter().map(|t| (t.town, t.at, t.qty)).collect());
            }
        }
        let farmers = {
            let _sp = crate::spike::scope("tick: farmers", 4.0);
            crate::farmers::around(&self.world, me)
        };
        if !self.wayfarers.now.is_empty() || !self.villagers.now.is_empty() || !farmers.is_empty() || !self.world.people.is_empty() {
            let mut all = self.wayfarers.now.clone();
            all.extend_from_slice(&self.villagers.now);
            all.extend(farmers);
            self.world.people = std::sync::Arc::new(all);
        }
    }

    /// The person on a tile who is not on the roster: a wayfarer.
    pub(crate) fn walker_at(&self, x: i32, y: i32) -> Option<Walker> {
        if self.world.dim != crate::world::Dimension::Surface {
            return None;
        }
        self.world.person_on(x, y)
    }

    /// Anyone standing on a tile who can be talked to: a roster NPC or a
    /// wayfarer, as the template that speaks for their kind.
    pub(crate) fn person_at(&self, x: i32, y: i32) -> Option<&'static Npc> {
        npc::npc_at_dim(x, y, self.world.dim, self.world.seed).or_else(|| self.walker_at(x, y).map(|w| w.kind.npc()))
    }

    /// The player has picked a wayfarer to go and see: they wait.
    pub(crate) fn hail_at(&mut self, tile: (i32, i32)) {
        if let Some(w) = self.walker_at(tile.0, tile.1) {
            self.wf_hail = Some((w.who, self.anim_tick + HAIL));
        }
    }

    /// Plain conversation with a wayfarer.
    pub(crate) fn talk_walker(&mut self, w: Walker) {
        if w.kind == Kind::Farmer {
            self.talk_farmer(w);
            return;
        }
        self.wf_hail = Some((w.who, self.anim_tick + HAIL));
        let npc = w.kind.npc();
        match w.home {
            Some(door) => {
                let at = crate::villagers::house_words(&self.world, door);
                self.narrator.say(format!("You greet a villager. They live in {at}."));
            }
            None => self.narrator.say(format!("You greet the {}.", npc.name.to_lowercase())),
        }
        self.scene = Scene::Dialogue { npc, line: 0 };
        self.begin_talk(super::dialogue::Who::Walker(w));
        self.quest_progress("talk", &npc.id);
        self.stats.npcs_talked += 1;
    }

    /// Use a wayfarer: the merchant opens their pack, the rest make their
    /// one offer, and anyone who has already made it just talks.
    pub(crate) fn meet_walker(&mut self, w: Walker) {
        self.wf_hail = Some((w.who, self.anim_tick + HAIL));
        let npc = w.kind.npc();
        if w.kind == Kind::Resident {
            self.talk_walker(w);
            return;
        }
        if w.kind == Kind::Farmer {
            self.talk_farmer(w);
            return;
        }
        if w.kind == Kind::Merchant {
            self.narrator.say(npc.response("open", &[]));
            self.scene = Scene::BaitShop { cursor: 0, from: Some(w.who) };
            self.mode = Mode::Insert;
            self.stats.npcs_talked += 1;
            return;
        }
        let Some(deal) = deal(&w) else { return };
        if self.wf_dealt.contains(&w.who) {
            self.narrator.say(npc.response("after", &[]));
            return;
        }
        let biome = Some(self.world.biome(w.tile.0, w.tile.1));
        let (reward, opening) = match deal {
            Deal::Gift(r) => (r, npc.response("gift", &[])),
            Deal::ForValu(cost, r) => {
                if self.wf_offer != Some(w.who) {
                    self.wf_offer = Some(w.who);
                    self.narrator.say(npc.response("offer", &[("cost", format!("{cost} valu"))]));
                    return;
                }
                if self.player.valu < cost {
                    self.narrator.say(npc.response("short", &[("cost", format!("{cost} valu"))]));
                    return;
                }
                self.player.valu -= cost;
                (r, npc.response("deal", &[("cost", format!("{cost} valu"))]))
            }
            Deal::ForWood(n, r) => {
                if self.wf_offer != Some(w.who) {
                    self.wf_offer = Some(w.who);
                    self.narrator.say(npc.response("offer", &[("cost", format!("{n} wood"))]));
                    return;
                }
                if self.player.wood < n {
                    self.narrator.say(npc.response("short", &[("cost", format!("{n} wood"))]));
                    return;
                }
                self.player.wood -= n;
                (r, npc.response("deal", &[("cost", format!("{n} wood"))]))
            }
        };
        self.wf_offer = None;
        self.wf_dealt.insert(w.who);
        let got = self.grant_find_reward(&reward, &npc.name, &opening, 0.0, biome, None, w.tile);
        self.narrator.say(match got {
            Some(g) => format!("{opening} ({g})"),
            None => opening,
        });
        self.quest_progress("talk", &npc.id);
        self.stats.npcs_talked += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Play the roads on with the player standing at `at` until somebody
    /// who does the talking is out, then stand a few tiles south of them.
    fn meet(app: &mut App) -> (Walker, (i32, i32)) {
        // Gathered in step, so the first tick already has the roads.
        app.wayfarers = Default::default();
        app.villagers = Default::default();
        // Halfway along the first long road north of home.
        let mut ways = crate::roads::ways_near(-400, -500, 400, -20, app.world.seed);
        ways.sort_by_key(|w| w.id);
        let w = ways.iter().find(|w| w.pts.len() >= 60).expect("a road north of home");
        let p = w.pts[w.pts.len() / 2];
        let at = (p.0.round() as i32, p.1.round() as i32);
        (app.player.x, app.player.y) = at;
        for _ in 0..400_000 {
            app.anim_tick += 1;
            app.tick_people();
            // Not one crossing a bridge: the deck stands above the ground
            // the chest probe below is measured from.
            let seed = app.world.seed;
            if let Some(w) = app.world.people.iter().find(|w| w.fig == 0 && !crate::world::hydro_at(w.tile.0, w.tile.1, seed).deck()) {
                let me = (w.tile.0, w.tile.1 + 4);
                (app.player.x, app.player.y) = me;
                return (*w, me);
            }
        }
        panic!("nobody came along the roads near {at:?}");
    }

    /// Put somebody of `kind` on the tile east of the player, as the
    /// app would publish them.
    fn beside(app: &mut App, kind: Kind, who: u64) -> Walker {
        let t = (app.player.x + 1, app.player.y);
        let w = Walker {
            who,
            fig: 0,
            kind,
            tile: t,
            pos: (t.0 as f32 + 0.5, t.1 as f32 + 0.5),
            face: (-1.0, 0.0),
            walked: 0.0,
            moving: true,
            home: None,
            chore: 0,
        };
        app.world.people = std::sync::Arc::new(vec![w]);
        w
    }

    /// Click somebody next to the player, the way the mouse does.
    fn click(app: &mut App, w: &Walker) {
        app.left_click(w.tile);
        app.resolve_click();
    }

    /// The figure the renderer draws on a tile is the one the app finds
    /// there: pointing at it picks its tile, and that tile answers with
    /// the same party, at the same tick.
    #[test]
    fn a_wayfarer_drawn_at_a_tile_is_the_one_found_there() {
        let mut app = App::fresh();
        let (w, at) = meet(&mut app);
        let (sw, sh) = (1184, 752);
        let shot = |world: &World| {
            crate::iso::render(world, at, sw, sh, (1.0, 1.0, 1.0), 13.0, app.anim_tick as f64, crate::iso::Air::wind(0.3), Default::default()).px
        };
        let with = shot(&app.world);
        let mut empty = app.world.snapshot();
        empty.people = Default::default();
        let without = shot(&empty);
        // The ground under them, as the pick reads it, then their chest.
        let gy = (0..60)
            .map(|i| i as f32 * 0.05)
            .find(|&y| {
                let p = (w.tile.0 as f32 + 0.5, y, w.tile.1 as f32 + 0.5);
                let (px, py) = crate::iso::screen_of(&app.world, at, sw, sh, (0.0, 0.0), p);
                crate::iso::pick(&app.world, at, sw, sh, (0.0, 0.0), px, py) == w.tile
            })
            .unwrap_or(0.6);
        let (px, py) = crate::iso::screen_of(&app.world, at, sw, sh, (0.0, 0.0), (w.pos.0, gy + 0.55, w.pos.1));
        let i = ((py as i32 * sw + px as i32) * 4) as usize;
        assert_ne!(with[i..i + 3], without[i..i + 3], "{w:?} is not drawn where the camera puts them");
        let got = app.pick(at, sw, sh, (0.0, 0.0), px, py);
        assert_eq!(got, w.tile, "pointing at {w:?} picked {got:?}");
        assert!(app.has_object(got.0, got.1));
        assert_eq!(app.walker_at(got.0, got.1).map(|f| f.who), Some(w.who));
        assert_eq!(app.person_at(got.0, got.1).map(|n| n.id.as_str()), Some(w.kind.npc_id()));
        // A click stops them where they stand, so the walk up finds them.
        app.left_click(got);
        for _ in 0..40 {
            app.anim_tick += 1;
            app.tick_people();
        }
        assert_eq!(app.walker_at(got.0, got.1).map(|f| f.who), Some(w.who), "walked off after being hailed");
    }

    /// A gift is given once. Walking away and coming back, or saving and
    /// loading, meets the same person, who remembers.
    #[test]
    fn a_once_only_gift_cannot_be_taken_twice() {
        let mut app = App::fresh();
        let who = 0x5EED_0001_u64;
        let w = beside(&mut app, Kind::Pilgrim, who);
        let before = app.player.accessories.loose_total();
        click(&mut app, &w);
        assert_eq!(app.player.accessories.loose_total(), before + 1, "no gift");
        assert!(app.wf_dealt.contains(&who));
        click(&mut app, &w);
        assert_eq!(app.player.accessories.loose_total(), before + 1, "a second gift");
        // Through a save, as a reload would.
        let data = app.current_save();
        let mut back = App::fresh();
        back.apply_save(&data);
        (back.player.x, back.player.y) = (app.player.x, app.player.y);
        let w = beside(&mut back, Kind::Pilgrim, who);
        let before = back.player.accessories.loose_total();
        click(&mut back, &w);
        assert_eq!(back.player.accessories.loose_total(), before, "a gift again after a reload");
        // A courier pays once too.
        let w = beside(&mut back, Kind::Courier, 0x5EED_0002);
        let v = back.player.valu;
        click(&mut back, &w);
        let paid = back.player.valu - v;
        assert!(paid > 0);
        click(&mut back, &w);
        assert_eq!(back.player.valu - v, paid);
    }

    /// A trade is put first and only made on the second click, and only
    /// once.
    #[test]
    fn a_trade_is_offered_then_made_once() {
        let mut app = App::fresh();
        app.player.valu = 10_000;
        let w = beside(&mut app, Kind::Peddler, 0x5EED_0003);
        let before = app.player.accessories.loose_total();
        click(&mut app, &w);
        assert_eq!((app.player.valu, app.player.accessories.loose_total()), (10_000, before), "traded unasked");
        click(&mut app, &w);
        assert!(app.player.valu < 10_000);
        assert_eq!(app.player.accessories.loose_total(), before + 1);
        let v = app.player.valu;
        click(&mut app, &w);
        click(&mut app, &w);
        assert_eq!((app.player.valu, app.player.accessories.loose_total()), (v, before + 1), "traded twice");
    }

    /// The merchant opens a real shop, and what it sells can be bought.
    #[test]
    fn the_merchant_sells_from_a_pack() {
        let mut app = App::fresh();
        app.player.valu = 100_000;
        app.player.rods.max_owned = 200;
        let w = beside(&mut app, Kind::Merchant, 0x5EED_0004);
        click(&mut app, &w);
        assert!(matches!(app.scene, Scene::BaitShop { from: Some(_), .. }), "no shop");
        let rows = crate::wayfarer::wares(w.who);
        assert!(rows.len() >= 4 && rows.iter().any(|(d, _)| crate::bait::is_wild(&d.id)), "{} wares", rows.len());
        let (d, price) = rows[0];
        app.handle_bait_key(KeyCode::Enter);
        assert_eq!(app.player.bait.count(&d.id), 1);
        assert_eq!(app.player.valu, 100_000 - price.unwrap());
    }
}
