//! App glue for discoveries: finding one at a cell, its conditions, the
//! take and the reward. The catalog and placement live in `discoveries`.

use super::*;
use crate::discoveries::{self, Entry, Gate, Reward, Spot};
use crate::effects::{Ev, Stat};

impl App {
    /// An untaken discovery at a cell of this dimension.
    pub(crate) fn find_at(&self, x: i32, y: i32) -> Option<Spot> {
        let s = discoveries::spot_at(&self.world, x, y)?;
        (!self.finds.is_spent(self.world.dim, x, y)).then_some(s)
    }

    /// What the player would get here: a begun two-visit spot keeps its
    /// entry, otherwise the freshest one for this spot.
    fn find_entry(&self, s: &Spot) -> Option<Entry> {
        let key = discoveries::pack(self.world.dim, s.x, s.y);
        let id = match self.finds.waiting.get(&key) {
            Some(&(id, _)) => id,
            None => discoveries::resolve(s, &self.finds.found),
        };
        discoveries::entry(id)
    }

    pub(crate) fn find_name(&self, x: i32, y: i32) -> String {
        self.find_at(x, y)
            .and_then(|s| self.find_entry(&s))
            .map(|e| e.arch.name.clone())
            .unwrap_or_default()
    }

    /// One line for Inspect: what it is, and that it can be dealt with.
    pub(crate) fn find_look(&self, x: i32, y: i32) -> Option<String> {
        let s = self.find_at(x, y)?;
        let e = self.find_entry(&s)?;
        let key = discoveries::pack(self.world.dim, x, y);
        let tail = if self.finds.waiting.contains_key(&key) {
            "You have been here before. Click it to see how it has done."
        } else {
            "Something to look at closely: click it."
        };
        Some(format!("{}. {tail}", e.arch.name))
    }

    /// Deal with the discovery at a cell, if there is one. True if there
    /// was, whatever came of it.
    pub(crate) fn try_find_at(&mut self, x: i32, y: i32) -> bool {
        let Some(spot) = self.find_at(x, y) else { return false };
        let Some(e) = self.find_entry(&spot) else { return false };
        let key = discoveries::pack(self.world.dim, x, y);
        let secs = self.total_play_secs();
        let day = crate::gametime::game_days(secs);
        let mut opening = e.act.to_string();
        match &e.arch.gate {
            None => {}
            Some(Gate::When(conds)) => {
                let ctx = self.tal_ctx();
                let t = &self.player.accessories.tracker;
                if !conds.iter().any(|c| c.holds(&ctx, t)) {
                    self.narrator.say(e.arch.hint.clone());
                    return true;
                }
            }
            Some(Gate::Rod(n)) => {
                if self.player.rods.max_owned < *n {
                    self.narrator.say(format!("{} (Needs rod tier {n}.)", e.arch.hint));
                    return true;
                }
            }
            Some(Gate::FeedBait(b)) => {
                if self.player.bait.count(b) == 0 {
                    let name = crate::bait::def_by_id(b).map(|d| d.name.clone()).unwrap_or_else(|| b.clone());
                    self.narrator.say(format!("{} (Needs one {name}.)", e.arch.hint));
                    return true;
                }
                if let Some(v) = self.player.bait.stock.get_mut(b) {
                    *v -= 1;
                }
            }
            Some(Gate::FeedWood(n)) => {
                if self.player.wood < *n {
                    self.narrator.say(format!("{} (Needs {n} wood.)", e.arch.hint));
                    return true;
                }
                self.player.wood -= n;
            }
            Some(Gate::Wait(first)) => match self.finds.waiting.get(&key) {
                None => {
                    self.narrator.say(format!("{} {first}", e.act));
                    self.narrator.say("Come back another day.");
                    self.finds.waiting.insert(key, (e.id, day));
                    return true;
                }
                Some(&(_, begun)) if begun >= day => {
                    self.narrator.say(format!("{}: not yet. Give it until tomorrow.", e.arch.name));
                    return true;
                }
                Some(_) => {
                    self.finds.waiting.remove(&key);
                    opening = format!("You come back to the {}.", e.arch.name.to_lowercase());
                }
            },
        }
        self.finds.spent.insert(key);
        let first = self.finds.found.insert(e.id);
        discoveries::publish(&self.finds);
        let got = self.grant_find(&e, &spot);
        let line = match got {
            Some(g) => format!("{opening} {} ({g})", e.text),
            None => format!("{opening} {}", e.text),
        };
        self.narrator.say(line);
        if first && e.arch.rarity >= 3 {
            self.push_banner(BannerKind::Discovery, format!("Found: {}", e.arch.name), 100);
        }
        self.tal_event(Ev::Forage);
        true
    }

    /// Hand over what an entry gives. Returns a short tally for the line,
    /// or `None` when the reward announces itself (talismans, wear) or
    /// there is nothing.
    fn grant_find(&mut self, e: &Entry, spot: &Spot) -> Option<String> {
        let reward = e.reward.clone();
        let lean = (e.arch.rarity as f32 - 1.0) * 12.0;
        let biome = spot.site.water().is_none().then(|| self.world.biome(spot.x, spot.y));
        self.grant_find_reward(&reward, &e.arch.name, &e.text, lean, biome, spot.site.water(), (spot.x, spot.y))
    }

    /// Hand over one reward from `from`. `note` is a keepsake's
    /// description, `lean` extra rarity for a talisman, which is rolled
    /// for `biome` and `water` and salted with the cell it came from.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn grant_find_reward(
        &mut self,
        reward: &Reward,
        from: &str,
        note: &str,
        lean: f32,
        biome: Option<crate::world::Biome>,
        water: Option<crate::effects::Water>,
        at: (i32, i32),
    ) -> Option<String> {
        match reward {
            Reward::Talisman(base) => {
                let luck = self.tal(Stat::Luck) + self.buffs.luck_bonus * 100.0;
                let u = crate::fish::next_rand_f32(&mut self.rng_state);
                let rarity = crate::accessories::roll_rarity(u, luck + base + lean);
                let seed = self.rng_state ^ (at.0 as u32).rotate_left(7) ^ (at.1 as u32).rotate_left(19);
                let id = crate::accessories::roll_in(biome, water, rarity, seed);
                self.grant_talisman(id, from);
                None
            }
            Reward::Wear(id) => {
                self.grant_wear(id, from);
                None
            }
            Reward::Keep(name) => {
                self.player.items.push(Item {
                    name: name.clone(),
                    category: Category::Keepsake,
                    description: note.to_string(),
                });
                Some(format!("kept: {name}"))
            }
            Reward::Bait(id, n) => {
                self.player.bait.add(id, *n);
                let name = crate::bait::def_by_id(id).map(|d| d.name.clone()).unwrap_or_else(|| id.clone());
                Some(format!("+{n} {name}"))
            }
            Reward::Coins(n) => {
                self.player.valu = self.player.valu.saturating_add(*n);
                Some(format!("+{n} valu"))
            }
            Reward::Wood(n) => {
                self.player.wood = self.player.wood.saturating_add(*n);
                Some(format!("+{n} wood"))
            }
            Reward::Boost(stat, pct, mins) => {
                let secs = self.total_play_secs();
                self.finds.boosts.retain(|b| b.until > secs);
                self.finds.boosts.push(discoveries::Boost {
                    stat: stat.key().to_string(),
                    pct: *pct,
                    until: secs + *mins as u64 * 60,
                });
                Some(format!("{} +{pct:.0}% for {mins} min", stat.label()))
            }
            Reward::Lore => Some("in the journal".to_string()),
            Reward::Nothing => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spots with an open cell to stand on south of them.
    fn spots(app: &App, n: usize, want: impl Fn(&Entry) -> bool) -> Vec<(Spot, Entry)> {
        let mut out = Vec::new();
        'outer: for y in -900..-80 {
            for x in -400..400 {
                let Some(s) = app.find_at(x, y) else { continue };
                if !app.world.get(x, y + 1).walkable() {
                    continue;
                }
                let Some(e) = app.find_entry(&s) else { continue };
                if want(&e) {
                    out.push((s, e));
                    if out.len() >= n {
                        break 'outer;
                    }
                }
            }
        }
        out
    }

    fn stand_south_of(app: &mut App, s: &Spot) {
        app.player.x = s.x;
        app.player.y = s.y + 1;
        app.player.facing = (0, -1);
        app.player.on_boat = false;
    }

    /// Taking one through the real key path marks the cell, records the
    /// entry and hands over what the entry says.
    #[test]
    fn taking_marks_it_used_and_grants_the_reward() {
        let mut app = App::fresh();
        let picks = spots(&app, 40, |e| e.arch.gate.is_none());
        assert!(picks.len() >= 20, "only {} spots", picks.len());
        let mut kinds = std::collections::HashSet::new();
        for (s, _) in picks {
            // Resolved now: an earlier take may have used this one's text.
            let e = app.find_entry(&s).unwrap();
            if e.arch.gate.is_some() {
                continue;
            }
            stand_south_of(&mut app, &s);
            let p = &app.player;
            let before = (
                p.valu,
                p.wood,
                p.items.len(),
                p.bait.stock.values().sum::<u32>(),
                p.accessories.loose_total(),
                p.wardrobe.loose.values().sum::<u32>(),
                app.finds.boosts.len(),
            );
            assert!(app.interactable_at(s.x, s.y));
            app.handle_overworld(KeyCode::Char('f'));
            assert!(app.finds.is_spent(app.world.dim, s.x, s.y), "not spent at {},{}", s.x, s.y);
            assert!(app.finds.found.contains(&e.id));
            assert!(app.find_at(s.x, s.y).is_none());
            let p = &app.player;
            kinds.insert(std::mem::discriminant(e.reward));
            match e.reward {
                Reward::Coins(n) => assert_eq!(p.valu, before.0 + n),
                Reward::Wood(n) => assert_eq!(p.wood, before.1 + n),
                Reward::Keep(name) => {
                    assert_eq!(p.items.len(), before.2 + 1);
                    let it = p.items.last().unwrap();
                    assert_eq!(&it.name, name);
                    assert_eq!(it.category, Category::Keepsake);
                }
                Reward::Bait(_, n) => assert_eq!(p.bait.stock.values().sum::<u32>(), before.3 + n),
                Reward::Talisman(_) => assert_eq!(p.accessories.loose_total(), before.4 + 1),
                Reward::Wear(_) => assert_eq!(p.wardrobe.loose.values().sum::<u32>(), before.5 + 1),
                Reward::Boost(stat, pct, _) => {
                    assert_eq!(app.finds.boosts.len(), before.6 + 1);
                    assert!(app.finds.boost(*stat, app.total_play_secs()) >= *pct);
                }
                Reward::Lore | Reward::Nothing => {}
            }
            // Once, forever: a second go does not pay again.
            let v = app.player.valu;
            app.handle_overworld(KeyCode::Char('f'));
            assert_eq!(app.player.valu, v);
        }
        assert!(kinds.len() >= 4, "only {} reward kinds in the sample", kinds.len());
    }

    /// A two-visit find waits a day, and a fed one costs its bait.
    #[test]
    fn conditions_hold_it_back() {
        let mut app = App::fresh();
        let (s, e) = spots(&app, 1, |e| matches!(e.arch.gate, Some(Gate::Wait(_))))
            .pop()
            .expect("no two-visit find in the sample");
        stand_south_of(&mut app, &s);
        app.handle_overworld(KeyCode::Char('f'));
        let key = discoveries::pack(app.world.dim, s.x, s.y);
        assert!(!app.finds.is_spent(app.world.dim, s.x, s.y));
        assert_eq!(app.finds.waiting.get(&key).map(|w| w.0), Some(e.id));
        app.handle_overworld(KeyCode::Char('f'));
        assert!(!app.finds.is_spent(app.world.dim, s.x, s.y), "came good the same day");
        app.saved_play_secs += 3 * 24 * 3600;
        app.handle_overworld(KeyCode::Char('f'));
        assert!(app.finds.is_spent(app.world.dim, s.x, s.y));
        assert!(app.finds.found.contains(&e.id));
        assert!(app.finds.waiting.is_empty());

        let (s, e) = spots(&app, 1, |e| matches!(e.arch.gate, Some(Gate::FeedBait(_))))
            .pop()
            .expect("no fed find in the sample");
        let Some(Gate::FeedBait(b)) = &e.arch.gate else { unreachable!() };
        stand_south_of(&mut app, &s);
        app.player.bait.stock.remove(b);
        app.handle_overworld(KeyCode::Char('f'));
        assert!(!app.finds.is_spent(app.world.dim, s.x, s.y), "taken without the bait");
        app.player.bait.add(b, 2);
        app.handle_overworld(KeyCode::Char('f'));
        assert!(app.finds.is_spent(app.world.dim, s.x, s.y));
        let paid = match e.reward {
            Reward::Bait(r, n) if r == b => *n,
            _ => 0,
        };
        assert_eq!(app.player.bait.count(b), 1 + paid);
    }

    /// The ledger survives the save, and an old save's searched curios
    /// land in it.
    #[test]
    fn ledger_round_trips_through_the_save() {
        let mut app = App::fresh();
        let (s, _) = spots(&app, 1, |e| e.arch.gate.is_none()).pop().unwrap();
        stand_south_of(&mut app, &s);
        app.handle_overworld(KeyCode::Char('f'));
        app.finds.waiting.insert(discoveries::pack(app.world.dim, 5, 6), (7, 8));
        app.finds.boosts.push(discoveries::Boost { stat: "luck".into(), pct: 5.0, until: 999_999 });
        let data = app.current_save();
        let json = serde_json::to_string(&data).unwrap();
        assert!(!json.contains("curios_searched"));
        let back: SaveData = serde_json::from_str(&json).unwrap();
        let mut b = App::fresh();
        b.apply_save(&back);
        assert_eq!(b.finds, app.finds);
        assert!(b.find_at(s.x, s.y).is_none());

        let mut v = serde_json::to_value(&data).unwrap();
        v.as_object_mut().unwrap().remove("discoveries");
        v["curios_searched"] = serde_json::json!([["Mines", 3, -7]]);
        let old: SaveData = serde_json::from_value(v).unwrap();
        let mut c = App::fresh();
        c.apply_save(&old);
        assert!(c.finds.is_spent(crate::world::Dimension::Mines, 3, -7));
        assert!(c.finds.found.is_empty());
    }
}
