//! The strike at an ore rock. A marker sweeps the swing gauge; the weak
//! point (where the face is cracking) sits somewhere on it. Strike while
//! the marker is over it: good hits crack the face deeper, a dead-centre
//! hit is perfect, anything else jars the arms. Pickaxe tier and mining
//! level widen the window and slow the marker; harder ore does the
//! opposite. Pure rules, ticked at 20Hz; the picture is `mine_action_art`.

use crate::mining::{OreDef, ORES};

/// Ticks a swing takes from release back to raised; presses inside it are
/// ignored, which is the pickaxe's weight.
pub const SWING_TICKS: u32 = 7;
/// Ticks into a swing at which the head meets the rock.
pub const IMPACT_TICK: u32 = 2;
/// Ticks the nugget takes to pop out once the vein gives.
pub const POP_TICKS: u32 = 26;
/// Stamina a jarred strike costs on top of the mine's own.
pub const JAR_STAMINA: f32 = 0.3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Perfect,
    Good,
    Jar,
}

/// One landed strike: what it was, where on the gauge (0..1, which is
/// also across the rock face), and on which tick.
#[derive(Clone, Copy, Debug)]
pub struct Blow {
    pub hit: Hit,
    pub at: f32,
    pub tick: u32,
    /// Face chunks broken loose by the time this blow landed.
    pub chunks: u32,
    /// Crack depth fraction once this blow landed.
    pub frac: f32,
}

pub struct Strike {
    pub seed: u32,
    /// Ore tier, 1..5.
    pub hardness: u32,
    pub pick_tier: u32,
    pub level: u32,
    /// Depth the face must be cracked to free the ore, and how far it is.
    pub need: f32,
    pub depth: f32,
    /// Gauge marker, 0..1, and its phase (ping-pong over 0..2).
    pub marker: f32,
    phase: f32,
    /// Gauge widths per second.
    pub speed: f32,
    /// Centre and half-widths of the weak point.
    pub crack: f32,
    pub window: f32,
    pub core: f32,
    /// Depth one good hit adds; a perfect adds 1.6 of it.
    pub power: f32,
    pub blows: Vec<Blow>,
    pub perfects: u32,
    pub jars: u32,
    pub combo: u32,
    /// Ticks alive.
    pub t: u32,
    /// Tick the vein gave, once it has.
    pub done_at: Option<u32>,
    /// Extra ore from perfect strikes, and a gem a perfect knocked loose.
    pub bonus: u32,
    pub gem: Option<&'static OreDef>,
    rng: u32,
}

fn next(r: &mut u32) -> f32 {
    *r ^= *r << 13;
    *r ^= *r >> 17;
    *r ^= *r << 5;
    (*r >> 8) as f32 / (1u32 << 24) as f32
}

/// Ore names that are stones rather than metals: they glow, metals shine.
pub fn is_gem(ore: &OreDef) -> bool {
    matches!(ore.name, "turquoise" | "amethyst" | "ruby" | "sapphire" | "emerald" | "diamond")
}

pub fn hardness_name(tier: u32) -> &'static str {
    match tier {
        0 | 1 => "soft",
        2 => "firm",
        3 => "hard",
        4 => "very hard",
        _ => "adamant",
    }
}

/// Perfect strikes needed for the bonus ore.
pub const BONUS_PERFECTS: u32 = 2;
/// Chance a perfect strike knocks a gem loose.
pub const GEM_CHANCE: f32 = 0.12;

impl Strike {
    pub fn new(seed: u32, ore: &OreDef, pick_tier: u32, level: u32) -> Self {
        let hardness = ore.tier.max(1);
        let edge = pick_tier.saturating_sub(ore.min_pickaxe_tier) as f32;
        let lvl = level.min(60) as f32;
        let window = (0.075 + 0.016 * edge + 0.0015 * lvl).min(0.17);
        let speed = (0.55 + 0.11 * hardness as f32 - 0.05 * edge - 0.004 * lvl).clamp(0.38, 1.3);
        let mut s = Self {
            seed,
            hardness,
            pick_tier,
            level,
            need: 3.0 + 0.8 * hardness as f32,
            depth: 0.0,
            marker: 0.0,
            phase: 0.0,
            speed,
            crack: 0.5,
            window,
            core: window * 0.3,
            power: 1.0 + 0.25 * edge,
            blows: Vec::new(),
            perfects: 0,
            jars: 0,
            combo: 0,
            t: 0,
            done_at: None,
            bonus: 0,
            gem: None,
            rng: seed | 1,
        };
        s.crack = 0.25 + 0.5 * next(&mut s.rng);
        s
    }

    /// Start part-way cracked (ring perk, mine-speed talismans).
    pub fn head_start(&mut self, frac: f32) {
        self.depth = (self.need * frac.clamp(0.0, 0.8)).min(self.need - 0.5).max(0.0);
    }

    pub fn frac(&self) -> f32 {
        (self.depth / self.need).clamp(0.0, 1.0)
    }

    /// Ticks since the last blow landed, if one has.
    pub fn since_blow(&self) -> Option<u32> {
        self.blows.last().map(|b| self.t - b.tick)
    }

    pub fn swinging(&self) -> bool {
        self.since_blow().is_some_and(|s| s < SWING_TICKS)
    }

    /// Face chunks broken loose so far: one per good-hit's worth of depth
    /// past the first.
    pub fn chunks(&self) -> u32 {
        (self.frac() * 6.0).floor() as u32
    }

    pub fn tick(&mut self) {
        self.t += 1;
        if self.done_at.is_some() {
            return;
        }
        self.phase = (self.phase + self.speed / 20.0) % 2.0;
        self.marker = if self.phase < 1.0 { self.phase } else { 2.0 - self.phase };
    }

    /// How a strike at the marker would land now.
    pub fn judge(&self) -> Hit {
        let d = (self.marker - self.crack).abs();
        if d <= self.core {
            Hit::Perfect
        } else if d <= self.window {
            Hit::Good
        } else {
            Hit::Jar
        }
    }

    /// Swing. None while the last swing is still coming round or the vein
    /// has already given.
    pub fn strike(&mut self) -> Option<Hit> {
        if self.done_at.is_some() || self.swinging() {
            return None;
        }
        let hit = self.judge();
        match hit {
            Hit::Perfect | Hit::Good => {
                let perfect = hit == Hit::Perfect;
                self.combo += 1;
                let streak = 1.0 + 0.1 * (self.combo.min(4) - 1) as f32;
                self.depth += self.power * streak * if perfect { 1.6 } else { 1.0 };
                if perfect {
                    self.perfects += 1;
                    if self.gem.is_none() && next(&mut self.rng) < GEM_CHANCE {
                        self.gem = Some(gem_for(self.pick_tier, &mut self.rng));
                    }
                }
                // The face splits somewhere new along the vein.
                let old = self.crack;
                for _ in 0..8 {
                    self.crack = 0.12 + 0.76 * next(&mut self.rng);
                    if (self.crack - old).abs() > 0.22 {
                        break;
                    }
                }
            }
            Hit::Jar => {
                self.jars += 1;
                self.combo = 0;
            }
        }
        let chunks = self.chunks();
        let frac = self.frac();
        self.blows.push(Blow { hit, at: self.marker, tick: self.t, chunks, frac });
        if self.depth >= self.need {
            self.done_at = Some(self.t);
            self.bonus = u32::from(self.perfects >= BONUS_PERFECTS);
        }
        Some(hit)
    }

    /// Ore the vein gives on completion, counting the bonus.
    pub fn ore_count(&self) -> u32 {
        1 + self.bonus
    }

    /// The pop animation has run its course.
    pub fn finished(&self) -> bool {
        self.done_at.is_some_and(|d| self.t >= d + POP_TICKS)
    }

    /// Put the marker on the weak point's centre (tests).
    #[cfg(test)]
    pub fn aim(&mut self, off: f32) {
        self.marker = (self.crack + off).clamp(0.0, 1.0);
    }
}

/// A gem a perfect strike can free: one the pickaxe could mine.
fn gem_for(pick_tier: u32, rng: &mut u32) -> &'static OreDef {
    let pool: Vec<&'static OreDef> =
        ORES.iter().filter(|o| is_gem(o) && o.min_pickaxe_tier <= pick_tier.max(1)).collect();
    pool[((next(rng) * pool.len() as f32) as usize).min(pool.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mining::ore_by_name;

    fn copper() -> Strike {
        Strike::new(42, ore_by_name("copper").unwrap(), 1, 1)
    }

    fn settle(s: &mut Strike) {
        for _ in 0..SWING_TICKS {
            s.tick();
        }
    }

    #[test]
    fn good_hits_crack_deeper_and_jars_do_not() {
        let mut s = copper();
        s.aim(s.window * 0.8);
        assert_eq!(s.strike(), Some(Hit::Good));
        let d = s.depth;
        assert!(d > 0.9);
        settle(&mut s);
        s.aim(0.5);
        if (s.marker - s.crack).abs() <= s.window {
            s.marker = if s.crack > 0.5 { 0.0 } else { 1.0 };
        }
        assert_eq!(s.strike(), Some(Hit::Jar));
        assert_eq!(s.depth, d);
        assert_eq!((s.jars, s.combo), (1, 0));
    }

    #[test]
    fn a_swing_has_weight() {
        let mut s = copper();
        s.aim(0.0);
        assert!(s.strike().is_some());
        s.aim(0.0);
        assert_eq!(s.strike(), None, "still swinging");
        settle(&mut s);
        s.aim(0.0);
        assert!(s.strike().is_some());
    }

    #[test]
    fn perfect_strikes_finish_sooner_and_pay_a_bonus() {
        let mut good = copper();
        let mut n_good = 0;
        while good.done_at.is_none() {
            good.aim(good.window * 0.9);
            good.strike();
            settle(&mut good);
            n_good += 1;
        }
        let mut perf = copper();
        let mut n_perf = 0;
        while perf.done_at.is_none() {
            perf.aim(0.0);
            perf.strike();
            settle(&mut perf);
            n_perf += 1;
        }
        assert!(n_perf < n_good, "{n_perf} vs {n_good}");
        assert_eq!(good.ore_count(), 1);
        assert_eq!(perf.ore_count(), 2);
    }

    #[test]
    fn better_picks_and_levels_ease_hard_ore() {
        let gold = ore_by_name("gold").unwrap();
        let base = Strike::new(1, gold, 3, 1);
        let up = Strike::new(1, gold, 5, 30);
        assert!(up.window > base.window && up.speed < base.speed && up.power > base.power);
        let cu = copper();
        assert!(base.need > cu.need && base.speed > cu.speed);
    }

    #[test]
    fn marker_sweeps_the_whole_gauge() {
        let mut s = copper();
        let (mut lo, mut hi) = (1.0f32, 0.0f32);
        for _ in 0..400 {
            s.tick();
            lo = lo.min(s.marker);
            hi = hi.max(s.marker);
        }
        assert!(lo < 0.05 && hi > 0.95, "{lo}..{hi}");
    }

    #[test]
    fn the_pop_runs_out() {
        let mut s = copper();
        s.head_start(0.8);
        s.aim(0.0);
        s.strike();
        assert!(s.done_at.is_some() && !s.finished());
        for _ in 0..POP_TICKS {
            s.tick();
        }
        assert!(s.finished());
    }
}
