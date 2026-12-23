//! Woodcutting: a swing meter against the trunk.
//!
//! A needle sweeps a power bar. Space (or f, Enter, a click) swings the
//! axe where the needle stands: in the bright core of the sweet zone the
//! blade bites deep, in the zone it bites, outside it glances off the
//! bark. Bites open the face notch on the felling side first, then the
//! back cut from the other side; when the back cut meets the hinge the
//! tree creaks, leans and falls. Notes: docs/context/woodcutting.md.

use crate::fish::next_rand_f32;

/// Seconds from the key to the blade meeting the bark: the wind-up
/// (anticipation) then the strike.
pub const WINDUP: f32 = 0.22;
pub const STRIKE: f32 = 0.07;
pub const IMPACT: f32 = WINDUP + STRIKE;
/// Follow-through and recovery after a bite, at chop speed 1.
pub const RECOVER: f32 = 0.34;
/// Extra recoil when the blade glances off.
pub const RECOIL: f32 = 0.26;
/// Share of the work that goes into the face notch.
pub const FACE_SHARE: f32 = 0.4;
const CREAK: f32 = 0.85;
/// Seconds the felled tree lies there before the screen closes itself.
const REST: f32 = 2.4;

/// Which model the overworld draws for this tree (see `iso::tree_kind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Conifer,
    Broadleaf,
    Birch,
    Dead,
    Palm,
    Bush,
    /// Scots-type pine: bare trunk, umbrella crown.
    Pine,
    Mangrove,
    Cypress,
    /// Cherry or apple in flower.
    Blossom,
    Baobab,
    Acacia,
    Joshua,
}

/// The tree being cut, as the overworld shows it.
#[derive(Clone, Copy, Debug)]
pub struct TreeLook {
    pub kind: Kind,
    pub bark: [f32; 3],
    pub leaf: [f32; 3],
    /// Tundra: boughs carry snow.
    pub snow: bool,
    /// Cold ground (mountain side): firs.
    pub cold: bool,
    pub seed: u32,
    /// The world's yield multiplier for this tree, 0.5 (bush) to 2.5
    /// (big oak). Drives girth and work.
    pub size: f32,
    /// Species name from the overworld stand ("Maple", "Taiga spruce"),
    /// empty to name it from the kind.
    pub label: &'static str,
}

impl TreeLook {
    pub fn plain(kind: Kind, size: f32) -> Self {
        let bark = match kind {
            Kind::Birch => [0.80, 0.75, 0.63],
            Kind::Dead => [0.37, 0.31, 0.25],
            Kind::Palm => [0.48, 0.37, 0.24],
            Kind::Baobab => [0.56, 0.48, 0.42],
            _ => [0.33, 0.23, 0.15],
        };
        let leaf = match kind {
            Kind::Conifer => [0.11, 0.27, 0.14],
            Kind::Birch => [0.27, 0.45, 0.17],
            Kind::Palm => [0.22, 0.43, 0.17],
            Kind::Blossom => [0.88, 0.58, 0.68],
            Kind::Cypress | Kind::Acacia => [0.30, 0.40, 0.16],
            Kind::Joshua => [0.36, 0.46, 0.22],
            _ => [0.16, 0.36, 0.15],
        };
        Self { kind, bark, leaf, snow: false, cold: false, seed: 0x5eed, size, label: "" }
    }

    pub fn name(&self) -> &'static str {
        if !self.label.is_empty() {
            return self.label;
        }
        match self.kind {
            Kind::Conifer if self.snow => "Snow spruce",
            Kind::Conifer if self.cold => "Mountain fir",
            Kind::Conifer if self.size >= 2.0 => "Tall pine",
            Kind::Conifer => "Pine",
            Kind::Broadleaf if self.size >= 2.0 => "Great oak",
            Kind::Broadleaf if self.leaf[0] > self.leaf[1] * 0.75 => "Beech",
            Kind::Broadleaf => "Oak",
            Kind::Birch => "Birch",
            Kind::Dead => "Dead snag",
            Kind::Palm => "Palm",
            Kind::Bush => "Hazel",
            Kind::Pine => "Scots pine",
            Kind::Mangrove => "Mangrove",
            Kind::Cypress => "Bald cypress",
            Kind::Blossom => "Cherry",
            Kind::Baobab => "Baobab",
            Kind::Acacia => "Acacia",
            Kind::Joshua => "Joshua tree",
        }
    }

    /// Relative wood hardness: 1 is an ordinary oak.
    pub fn hardness(&self) -> f32 {
        match self.kind {
            Kind::Conifer => 0.75,
            Kind::Broadleaf => 1.15,
            Kind::Birch => 0.95,
            Kind::Dead => 0.85,
            Kind::Palm => 0.6,
            Kind::Bush => 0.55,
            Kind::Pine => 0.7,
            Kind::Mangrove => 1.1,
            Kind::Cypress => 0.8,
            Kind::Blossom => 1.0,
            Kind::Baobab => 0.45,
            Kind::Acacia => 1.25,
            Kind::Joshua => 0.4,
        }
    }

    pub fn hardness_label(&self) -> &'static str {
        match self.hardness() {
            h if h < 0.65 => "soft",
            h if h < 0.9 => "light",
            h if h < 1.05 => "firm",
            _ => "hard",
        }
    }

    /// Trunk girth factor, 0.85 for a bush to 1.45 for a great oak; a
    /// baobab half as thick again.
    pub fn girth(&self) -> f32 {
        let g = 0.7 + 0.3 * self.size.clamp(0.5, 2.5);
        if self.kind == Kind::Baobab { g * 1.5 } else { g }
    }
}

/// The axe in hand. There is no axe item: the woodsman's axe keeps pace
/// with the woodcutting level.
#[derive(Clone, Copy, Debug)]
pub struct Axe {
    pub tier: u8,
    pub name: &'static str,
    /// Work one perfect bite does.
    pub bite: f32,
    /// Head colour for the scene.
    pub head: [f32; 3],
}

pub fn axe_for(level: u32) -> Axe {
    let (tier, name, bite, head) = match level {
        0..=9 => (0, "Flint hatchet", 1.0, [0.36, 0.36, 0.40]),
        10..=24 => (1, "Iron axe", 1.2, [0.52, 0.53, 0.56]),
        25..=49 => (2, "Steel axe", 1.45, [0.66, 0.68, 0.72]),
        50..=99 => (3, "Bearded axe", 1.75, [0.62, 0.66, 0.74]),
        _ => (4, "Felling axe", 2.1, [0.80, 0.70, 0.42]),
    };
    Axe { tier, name, bite, head }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Perfect,
    Good,
    Glance,
}

impl Hit {
    /// Share of a full bite this lands.
    pub fn depth(self) -> f32 {
        match self {
            Hit::Perfect => 1.0,
            Hit::Good => 0.55,
            Hit::Glance => 0.0,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Hit::Perfect => "CLEAN BITE",
            Hit::Good => "bite",
            Hit::Glance => "glanced off",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Cutting,
    /// Back cut through: the hinge groans before it lets go.
    Creak,
    Falling,
    Down,
}

#[derive(Clone, Copy, Debug)]
pub struct Swing {
    /// Seconds since the key.
    pub t: f32,
    pub hit: Hit,
    /// Into the face notch (false: the back cut).
    pub face: bool,
    pub landed: bool,
}

/// A flying wood chip, bark flake, spark or leaf, in scene units (y up,
/// trunk axis at the origin).
#[derive(Clone, Copy, Debug)]
pub struct Chip {
    pub p: [f32; 3],
    pub v: [f32; 3],
    pub life: f32,
    pub spin: f32,
    pub size: f32,
    pub kind: ChipKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChipKind {
    Wood,
    Bark,
    Spark,
    Leaf,
    Dust,
}

pub enum Event {
    Impact(Hit),
    /// The back cut is through: grant the wood now.
    Felled,
}

#[derive(Clone)]
pub struct Chopping {
    pub tree: TreeLook,
    pub axe: Axe,
    pub level: u32,
    /// Chop speed multiplier (talismans, wardrobe).
    pub speed: f32,
    /// Scene clock, seconds.
    pub t: f32,
    needle_t: f32,
    /// Sweet zone centre and half width on the 0..1 bar, and the half
    /// width of its bright core.
    pub zone: f32,
    pub half: f32,
    pub core: f32,
    /// Work done and work the whole fell needs.
    pub cut: f32,
    pub work: f32,
    pub swing: Option<Swing>,
    /// Last landed swing: what it was, scene time, needle position.
    pub last: Option<(Hit, f32, f32)>,
    pub swings: u32,
    pub perfects: u32,
    pub glances: u32,
    pub streak: u32,
    pub chips: Vec<Chip>,
    pub phase: Phase,
    pub phase_t: f32,
    /// Fall angle in radians (0 upright) and its rate.
    pub fall: f32,
    fall_v: f32,
    bounced: bool,
    /// Impact shake, decays to 0.
    pub shake: f32,
    /// Base wood before species and talismans: 3 + level/5, max 12.
    pub wood_yield: u32,
    /// What the player got, set by the app when the tree goes.
    pub granted: Option<(u32, u64)>,
    rng: u32,
}

impl Chopping {
    /// A plain oak at chop speed 1, for menus and tests.
    pub fn new(woodcutting_level: u32, rng_state: &mut u32) -> Self {
        Self::with(TreeLook::plain(Kind::Broadleaf, 1.0), woodcutting_level, 1.0, rng_state)
    }

    pub fn with(tree: TreeLook, level: u32, speed: f32, rng_state: &mut u32) -> Self {
        let axe = axe_for(level);
        let r = next_rand_f32(rng_state);
        let mut c = Self {
            tree,
            axe,
            level,
            speed: speed.max(0.5),
            t: 0.0,
            needle_t: r * 0.4,
            zone: 0.6,
            half: 0.1,
            core: 0.04,
            cut: 0.0,
            work: 7.0 * tree.hardness() * tree.girth(),
            swing: None,
            last: None,
            swings: 0,
            perfects: 0,
            glances: 0,
            streak: 0,
            chips: Vec::new(),
            phase: Phase::Cutting,
            phase_t: 0.0,
            fall: 0.0,
            fall_v: 0.0,
            bounced: false,
            shake: 0.0,
            wood_yield: (3 + level / 5).min(12),
            granted: None,
            rng: (*rng_state ^ 0x9E37_79B9) | 1,
        };
        c.new_zone();
        c
    }

    fn rand(&mut self) -> f32 {
        next_rand_f32(&mut self.rng)
    }

    /// Sweet zone half width: wider with skill and a better axe.
    pub fn zone_half(&self) -> f32 {
        (0.075 + 0.012 * self.axe.tier as f32 + 0.0006 * self.level.min(150) as f32).min(0.19)
    }

    fn new_zone(&mut self) {
        self.half = self.zone_half();
        self.core = self.half * 0.4;
        let lo = 0.25 + self.half;
        let hi = 0.97 - self.half;
        self.zone = lo + (hi - lo) * self.rand();
    }

    /// Seconds for the needle's full sweep up and back: harder wood
    /// swings a faster needle.
    pub fn period(&self) -> f32 {
        1.35 / (0.8 + 0.35 * self.tree.hardness())
    }

    /// Needle position on the bar, 0..1, a triangle wave.
    pub fn needle(&self) -> f32 {
        let f = (self.needle_t / self.period()).fract();
        if f < 0.5 { f * 2.0 } else { 2.0 - f * 2.0 }
    }

    pub fn judge(&self, x: f32) -> Hit {
        let e = (x - self.zone).abs();
        if e <= self.core {
            Hit::Perfect
        } else if e <= self.half {
            Hit::Good
        } else {
            Hit::Glance
        }
    }

    pub fn ready(&self) -> bool {
        self.phase == Phase::Cutting && self.swing.is_none()
    }

    /// Notch depth, 0..1 of a full face notch.
    pub fn face(&self) -> f32 {
        (self.cut / (self.work * FACE_SHARE)).clamp(0.0, 1.0)
    }

    /// Back cut, 0..1 of the way to the hinge.
    pub fn back(&self) -> f32 {
        ((self.cut - self.work * FACE_SHARE) / (self.work * (1.0 - FACE_SHARE))).clamp(0.0, 1.0)
    }

    pub fn progress(&self) -> f32 {
        (self.cut / self.work).clamp(0.0, 1.0)
    }

    /// Work a landed hit does.
    pub fn bite(&self, hit: Hit) -> f32 {
        let skill = 1.0 + (self.level.min(200) as f32 / 120.0);
        hit.depth() * self.axe.bite * skill * self.speed
    }

    /// Perfect bites left to fell it.
    pub fn bites_left(&self) -> u32 {
        ((self.work - self.cut).max(0.0) / self.bite(Hit::Perfect)).ceil() as u32
    }

    /// Swing where the needle stands. None while a swing is in flight or
    /// the tree is already going.
    pub fn swing(&mut self) -> Option<Hit> {
        if !self.ready() {
            return None;
        }
        let hit = self.judge(self.needle());
        self.swing = Some(Swing { t: 0.0, hit, face: self.face() < 1.0, landed: false });
        self.swings += 1;
        Some(hit)
    }

    /// Recovery after the blade lands, scaled by chop speed.
    fn recover(&self, hit: Hit) -> f32 {
        let r = RECOVER / self.speed.sqrt();
        if hit == Hit::Glance { r + RECOIL } else { r }
    }

    /// Wood the run has earned before species and talismans: a glance
    /// costs 15%, never below half.
    pub fn final_yield(&self) -> u32 {
        let k = (1.0 - 0.15 * self.glances as f32).max(0.5);
        ((self.wood_yield as f32 * k).round() as u32).max(1)
    }

    /// The screen has played out and can close.
    pub fn done(&self) -> bool {
        self.phase == Phase::Down && self.phase_t > REST
    }

    /// Put the needle on `x`, moving up.
    #[cfg(test)]
    pub fn needle_force(&mut self, x: f32) {
        self.needle_t = x * 0.5 * self.period();
    }

    /// Hurry the ending (a key after the tree is down).
    pub fn skip(&mut self) {
        if self.phase == Phase::Down {
            self.phase_t = REST + 1.0;
        }
    }

    pub fn tick(&mut self, dt: f32) -> Option<Event> {
        self.t += dt;
        self.phase_t += dt;
        self.shake = (self.shake - dt * 5.0).max(0.0);
        self.step_chips(dt);
        if self.swing.is_none() && self.phase == Phase::Cutting {
            self.needle_t += dt;
        }
        let mut ev = None;
        if let Some(mut s) = self.swing {
            s.t += dt;
            if !s.landed && s.t >= IMPACT {
                s.landed = true;
                ev = Some(self.land(s));
            }
            let end = IMPACT + self.recover(s.hit);
            self.swing = if s.t >= end { None } else { Some(s) };
            if self.swing.is_none() {
                self.new_zone();
            }
        }
        match self.phase {
            Phase::Creak if self.phase_t >= CREAK => {
                self.phase = Phase::Falling;
                self.phase_t = 0.0;
                self.fall_v = 0.25;
            }
            Phase::Falling => self.step_fall(dt),
            _ => {}
        }
        ev
    }

    fn land(&mut self, s: Swing) -> Event {
        let hit = s.hit;
        self.last = Some((hit, self.t, self.needle()));
        match hit {
            Hit::Glance => {
                self.glances += 1;
                self.streak = 0;
                self.shake = 0.35;
                self.burst(s.face, 5, ChipKind::Bark);
                self.burst(s.face, 3, ChipKind::Spark);
            }
            _ => {
                if hit == Hit::Perfect {
                    self.perfects += 1;
                    self.streak += 1;
                } else {
                    self.streak = 0;
                }
                self.cut = (self.cut + self.bite(hit)).min(self.work);
                self.shake = if hit == Hit::Perfect { 1.0 } else { 0.6 };
                let n = if hit == Hit::Perfect { 12 } else { 7 };
                self.burst(s.face, n, ChipKind::Wood);
                self.burst(s.face, 3, ChipKind::Bark);
                if self.tree.kind != Kind::Dead {
                    self.leaves(2);
                }
            }
        }
        if self.cut >= self.work - 1e-4 && self.phase == Phase::Cutting {
            self.phase = Phase::Creak;
            self.phase_t = 0.0;
            self.leaves(6);
            return Event::Felled;
        }
        Event::Impact(hit)
    }

    /// Where the blade meets the trunk, in scene units.
    pub fn strike_point(&self, face: bool) -> [f32; 3] {
        let (fx, fz) = crate::chop::FELL;
        let r = 0.30 * self.tree.girth();
        let s = if face { 1.0 } else { -1.0 };
        [fx * r * s, CUT_H + if face { 0.06 } else { 0.03 }, fz * r * s]
    }

    fn burst(&mut self, face: bool, n: usize, kind: ChipKind) {
        let p = self.strike_point(face);
        let (fx, fz) = FELL;
        let s = if face { 1.0 } else { -1.0 };
        for _ in 0..n {
            let (a, b, c, d) = (self.rand(), self.rand(), self.rand(), self.rand());
            let out = 1.2 + 2.2 * a;
            let side = (b - 0.5) * 2.4;
            let v = [
                fx * s * out - fz * side,
                1.0 + 2.6 * c,
                fz * s * out + fx * side,
            ];
            let (life, size) = match kind {
                ChipKind::Wood => (1.6 + d, 0.035 + 0.035 * a),
                ChipKind::Bark => (1.4 + d, 0.03 + 0.03 * b),
                ChipKind::Spark => (0.25 + 0.2 * d, 0.02),
                _ => (1.0, 0.03),
            };
            self.chips.push(Chip { p, v, life, spin: d * 20.0, size, kind });
        }
    }

    fn leaves(&mut self, n: usize) {
        let top = 1.9 * self.tree.girth().sqrt();
        for _ in 0..n {
            let (a, b, c) = (self.rand(), self.rand(), self.rand());
            let p = [(a - 0.5) * 1.4, top + b * 0.6, (c - 0.5) * 1.4];
            let v = [(b - 0.5) * 0.4, -0.2, (a - 0.5) * 0.4];
            self.chips.push(Chip { p, v, life: 3.0 + c, spin: a * 6.0, size: 0.05, kind: ChipKind::Leaf });
        }
    }

    fn step_chips(&mut self, dt: f32) {
        for c in &mut self.chips {
            let (g, drag) = match c.kind {
                ChipKind::Leaf => (1.2, 2.5),
                ChipKind::Dust => (-0.2, 1.6),
                ChipKind::Spark => (6.0, 0.5),
                _ => (9.0, 0.3),
            };
            c.v[1] -= g * dt;
            let k = (1.0 - drag * dt).max(0.0);
            c.v[0] *= k;
            c.v[2] *= k;
            if c.kind == ChipKind::Leaf {
                c.v[1] = c.v[1].max(-0.45);
                c.p[0] += (c.spin + self.t * 3.0).sin() * 0.3 * dt;
            }
            for k in 0..3 {
                c.p[k] += c.v[k] * dt;
            }
            if c.p[1] < 0.01 && c.kind != ChipKind::Dust {
                c.p[1] = 0.01;
                c.v[1] = -c.v[1] * 0.25;
                c.v[0] *= 0.5;
                c.v[2] *= 0.5;
                c.spin *= 0.5;
            }
            c.life -= dt;
        }
        self.chips.retain(|c| c.life > 0.0);
        if self.chips.len() > 160 {
            let extra = self.chips.len() - 160;
            self.chips.drain(..extra);
        }
    }

    fn step_fall(&mut self, dt: f32) {
        // A hinged pole: the further it leans, the harder it goes.
        let lim = std::f32::consts::FRAC_PI_2 - 0.06;
        self.fall_v += 7.5 * (self.fall + 0.05).sin() * dt;
        self.fall += self.fall_v * dt;
        if self.fall >= lim {
            self.fall = lim;
            if !self.bounced {
                self.bounced = true;
                self.fall_v = -self.fall_v * 0.16;
                self.shake = 1.0;
                self.dust();
            } else {
                self.fall_v = 0.0;
                self.phase = Phase::Down;
                self.phase_t = 0.0;
            }
        }
    }

    fn dust(&mut self) {
        let (fx, fz) = FELL;
        let len = self.fall_len();
        for i in 0..18 {
            let f = 0.2 + 0.8 * i as f32 / 18.0;
            let (a, b) = (self.rand(), self.rand());
            let p = [fx * len * f + (a - 0.5) * 0.5, 0.05, fz * len * f + (b - 0.5) * 0.5];
            let v = [(a - 0.5) * 1.2, 0.3 + 0.4 * b, (b - 0.5) * 1.2];
            self.chips.push(Chip { p, v, life: 0.9 + a, spin: 0.0, size: 0.10 + 0.08 * b, kind: ChipKind::Dust });
        }
        self.leaves(8);
    }

    /// How far along the ground the felled tree reaches.
    pub fn fall_len(&self) -> f32 {
        2.4 * self.tree.girth().sqrt()
    }

    /// Lean in radians as drawn: a shiver while it creaks, then the fall.
    pub fn lean(&self) -> f32 {
        match self.phase {
            Phase::Cutting => 0.0,
            Phase::Creak => {
                let f = (self.phase_t / CREAK).min(1.0);
                0.05 * f * f + 0.006 * (self.phase_t * 38.0).sin() * (1.0 - f)
            }
            _ => self.fall + 0.05,
        }
    }

    /// Axe pose for the scene: (swing angle 0 rest .. 1 at the bark,
    /// negative wound back), and recoil for a glance.
    pub fn axe_pose(&self) -> (f32, f32) {
        let Some(s) = self.swing else {
            // At rest: held back a little, breathing.
            let idle = if self.phase == Phase::Cutting { -0.18 + 0.03 * (self.t * 2.4).sin() } else { -0.5 };
            return (idle, 0.0);
        };
        let ease = |x: f32| x * x * (3.0 - 2.0 * x);
        if s.t < WINDUP {
            // Anticipation: pull back, slowing into the top.
            let f = s.t / WINDUP;
            (-0.18 - 0.82 * (1.0 - (1.0 - f) * (1.0 - f)), 0.0)
        } else if s.t < IMPACT {
            // The strike: fast, accelerating.
            let f = (s.t - WINDUP) / STRIKE;
            (-1.0 + 2.0 * f * f, 0.0)
        } else {
            let f = ((s.t - IMPACT) / self.recover(s.hit)).min(1.0);
            if s.hit == Hit::Glance {
                // Bounce off and back to rest.
                let r = (f * std::f32::consts::PI).sin() * 0.9 * (1.0 - f * 0.5);
                (1.0 - (1.18 * ease(f)), r)
            } else {
                // Stick, a short follow-through, then draw back.
                let hold = (f / 0.35).min(1.0);
                let back = ((f - 0.35) / 0.65).max(0.0);
                (1.0 + 0.04 * (hold * std::f32::consts::PI).sin() - 1.18 * ease(back), 0.0)
            }
        }
    }
}

/// Felling direction on the ground plane (x east, z south): toward the
/// viewer's right and a little toward the viewer, so the notch faces
/// the camera and the tree falls across the picture.
pub const FELL: (f32, f32) = (1.0, 0.0);
/// Height of the cut above the ground, scene units.
pub const CUT_H: f32 = 0.32;

#[cfg(test)]
mod tests {
    use super::*;

    fn run(c: &mut Chopping, secs: f32) -> Vec<Event> {
        let mut out = Vec::new();
        let n = (secs / 0.05).ceil() as usize;
        for _ in 0..n {
            if let Some(e) = c.tick(0.05) {
                out.push(e);
            }
        }
        out
    }

    fn aim(c: &mut Chopping, x: f32) {
        c.needle_force(x);
    }

    #[test]
    fn chop_clean_hits_deepen_the_notch() {
        let mut r = 7;
        let mut c = Chopping::new(1, &mut r);
        assert_eq!(c.face(), 0.0);
        let mut prev = 0.0;
        for _ in 0..3 {
            let z = c.zone;
            aim(&mut c, z);
            assert_eq!(c.swing(), Some(Hit::Perfect));
            assert!(c.swing().is_none(), "no second swing in flight");
            run(&mut c, 1.0);
            assert!(c.face() > prev, "notch {} after {}", c.face(), prev);
            prev = c.face();
        }
    }

    #[test]
    fn chop_glances_do_not_cut() {
        let mut r = 9;
        let mut c = Chopping::new(25, &mut r);
        let off = if c.zone > 0.5 { 0.02 } else { 0.98 };
        aim(&mut c, off);
        assert_eq!(c.swing(), Some(Hit::Glance));
        run(&mut c, 1.2);
        assert_eq!(c.cut, 0.0);
        assert_eq!(c.glances, 1);
        assert!(c.final_yield() < c.wood_yield);
    }

    #[test]
    fn chop_good_cuts_less_than_perfect() {
        let mut r = 3;
        let c = Chopping::new(10, &mut r);
        assert!(c.bite(Hit::Good) < c.bite(Hit::Perfect));
        assert!(c.bite(Hit::Good) > 0.0);
        assert_eq!(c.judge(c.zone + c.core * 0.5), Hit::Perfect);
        assert_eq!(c.judge(c.zone + (c.core + c.half) * 0.5), Hit::Good);
    }

    #[test]
    fn chop_notch_comes_before_back_cut_and_completion_fells() {
        let mut r = 11;
        let mut c = Chopping::new(1, &mut r);
        let mut felled = false;
        for _ in 0..60 {
            if c.phase != Phase::Cutting {
                break;
            }
            let z = c.zone;
            aim(&mut c, z);
            c.swing();
            for e in run(&mut c, 0.8) {
                if matches!(e, Event::Felled) {
                    felled = true;
                }
            }
            assert!(c.back() == 0.0 || c.face() == 1.0, "back cut before the notch");
        }
        assert!(felled);
        assert_eq!(c.final_yield(), c.wood_yield, "a clean run keeps it all");
        run(&mut c, 6.0);
        assert_eq!(c.phase, Phase::Down);
        assert!(c.lean() > 1.3, "lies on the ground: {}", c.lean());
        assert!(c.done());
    }

    #[test]
    fn chop_skill_and_axe_help() {
        let mut r = 5;
        let lo = Chopping::new(1, &mut r);
        let hi = Chopping::new(120, &mut r);
        assert!(hi.zone_half() > lo.zone_half());
        assert!(hi.bites_left() < lo.bites_left());
        let fast = Chopping::with(lo.tree, 1, 1.25, &mut r);
        assert!(fast.bite(Hit::Perfect) > lo.bite(Hit::Perfect));
        let oak = TreeLook::plain(Kind::Broadleaf, 2.5);
        let bush = TreeLook::plain(Kind::Bush, 0.5);
        assert!(Chopping::with(oak, 1, 1.0, &mut r).work > Chopping::with(bush, 1, 1.0, &mut r).work);
    }

    #[test]
    fn chop_axe_swing_anticipates_then_strikes() {
        let mut r = 5;
        let mut c = Chopping::new(1, &mut r);
        let z = c.zone;
            aim(&mut c, z);
        c.swing();
        let mut poses = Vec::new();
        for _ in 0..16 {
            c.tick(0.025);
            poses.push(c.axe_pose().0);
        }
        let low = poses.iter().cloned().fold(f32::MAX, f32::min);
        assert!(low < -0.9, "winds up: {low}");
        assert!(poses.iter().any(|&p| p >= 0.99), "reaches the bark: {poses:?}");
    }
}
