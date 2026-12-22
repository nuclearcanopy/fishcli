//! The player's camp: every tier of the shelter, kitchen and P.D.S., the
//! stages they go up in, and the cooking at the fire.
//!
//! Everything here reads `World::camp` (`crate::camp::Show`), which the
//! app publishes each tick. A piece is drawn from its own tile, turned
//! to face the camp centre where the player works, so the camera (from
//! the south-east) sees its front.

use super::*;
use crate::camp::{Cook, Part, PieceShow, Pose, Show, Vessel};

const WOOD: [f32; 3] = [0.47, 0.32, 0.19];
const DARKWOOD: [f32; 3] = [0.30, 0.20, 0.12];
const ROPE: [f32; 3] = [0.78, 0.70, 0.50];
const CANVAS: [f32; 3] = [0.88, 0.82, 0.66];
const OILCLOTH: [f32; 3] = [0.34, 0.44, 0.28];
const HAY: [f32; 3] = [0.80, 0.62, 0.26];
const BLANKET: [f32; 3] = [0.66, 0.20, 0.18];
const STRIPE: [f32; 3] = [0.90, 0.80, 0.52];
const STONE: [f32; 3] = [0.64, 0.62, 0.58];
const IRON: [f32; 3] = [0.20, 0.20, 0.22];
const BRASS: [f32; 3] = [0.88, 0.68, 0.28];
const CLAY: [f32; 3] = [0.72, 0.44, 0.30];
const ASH: [f32; 3] = [0.16, 0.14, 0.13];
/// The P.D.S.'s faint and frankly unlicensed glow.
const WEIRD: [f32; 3] = [0.72, 0.56, 1.0];

/// Where the field kitchen's pan sits: on the ring stones at the fire's
/// right, the one side the player and the tripod legs leave clear.
const PAN: (f32, f32) = (0.34, 0.10);

/// How far into phase `k` a piece is, 0..1.
fn st(b: f32, k: usize) -> f32 {
    (b - k as f32).clamp(0.0, 1.0)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn sc(c: [f32; 3], s: f32) -> [f32; 3] {
    [c[0] * s, c[1] * s, c[2] * s]
}

/// Raw food browning to golden, then to charcoal.
fn browned(raw: [f32; 3], d: f32) -> [f32; 3] {
    let gold = [0.82, 0.54, 0.22];
    if d <= 0.9 {
        mix(raw, gold, d / 0.9)
    } else {
        mix(gold, [0.12, 0.08, 0.06], (d - 0.9) / 0.4)
    }
}

/// Which way each part faces: at the camp centre.
pub(super) fn facing(p: Part) -> (f32, f32) {
    let (dx, dy) = p.offset();
    let (fx, fz) = (-dx as f32, -dy as f32);
    let l = (fx * fx + fz * fz).sqrt().max(1e-3);
    (fx / l, fz / l)
}

/// Camp zoom hook: the lens the app publishes while a build or cooking
/// run is on, as (magnification, eye offset in tiles from the player).
/// `View::zoomed` applies it, so the frame, `pick` and `screen_at` all
/// go through the same camera. (1, 0) off the surface or with no lens.
pub(crate) fn lens(world: &World) -> (f32, (f32, f32)) {
    let s = &world.camp;
    if world.dim != crate::world::Dimension::Surface || s.zoom <= 1.0 {
        return (1.0, (0.0, 0.0));
    }
    (s.zoom, s.focus)
}

/// The camp's box for the cooking defocus, in coordinates local to the
/// player: x0, z0, x1, z1, with the strength. None when not cooking.
pub(super) fn defocus_box(world: &World, player: (i32, i32)) -> Option<((f32, f32, f32, f32), f32)> {
    let s = &world.camp;
    let (cx, cy) = s.at?;
    if s.blur <= 0.01 || world.dim != crate::world::Dimension::Surface {
        return None;
    }
    let (x0, z0) = ((cx - 2 - player.0) as f32, (cy - 3 - player.1) as f32);
    Some(((x0, z0, x0 + 4.0, z0 + 5.0), s.blur.min(1.0)))
}

/// The player's work pose, if he is at the camp centre doing something:
/// the kit, its work phase and the way he faces. `// camp hook` in the
/// player's figure reads this.
pub(super) fn player_pose(world: &World, at: (i32, i32)) -> Option<(Kit, f32, (f32, f32))> {
    let s = &world.camp;
    if s.at != Some(at) || s.pose == Pose::Idle {
        return None;
    }
    let kit = match s.pose {
        Pose::Idle => return None,
        // Blows (pegs, flint, knife, masher, dough) rise and fall; a
        // held-out arm is the spit or the pour; reaching out and back is
        // fanning, shaking or a flip; only the stir circles.
        Pose::Hammer | Pose::Strike | Pose::Chop | Pose::Mash | Pose::Knead => Kit::Hammer,
        Pose::Haul => Kit::Load,
        Pose::Roast | Pose::Pour => Kit::Rod,
        Pose::Shake | Pose::Fan | Pose::Flip => Kit::Wares,
        Pose::Crouch | Pose::Stir => Kit::Ladle,
    };
    let (fx, fz) = s.face;
    let l = (fx * fx + fz * fz).sqrt();
    let face = if l > 1e-3 { (fx / l, fz / l) } else { (0.0, -1.0) };
    Some((kit, s.work, face))
}

/// Output pixel of a tile-space point `at` (tile coords, .5 is a
/// centre) raised `y` above the walkable surface, through the same
/// camera the frame is drawn with. The inverse of `pick` on flat ground.
pub fn screen_at(world: &World, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), at: (f32, f32), y: f32) -> (f32, f32) {
    let view = View::new(world, player, w, h, slide);
    let gy = walk_h(world, at.0.floor() as i32, at.1.floor() as i32);
    let (lx, ly, _) = view.cam.project(V3::new(at.0 - player.0 as f32, gy + y, at.1 - player.1 as f32));
    view.to_out(lx, ly)
}

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// One camp piece on its tile.
    pub(super) fn camp(&self, t: &mut Mesh, sh: &mut Mesh, part: Part, p: PieceShow, show: &Show) {
        let (fx, fz) = facing(part);
        let s = self.facing(fx, fz);
        match part {
            Part::Shelter => match p.tier {
                1 => s.hay_bed(t, sh, p.built),
                2 => s.tent(t, sh, p.built, false, show.wind),
                _ => s.tent(t, sh, p.built, true, show.wind),
            },
            Part::Kitchen => s.kitchen(t, sh, p, show),
            Part::Storage => match p.tier {
                1 => s.pouch(t, sh, p.built),
                2 => s.barrel(t, sh, p.built),
                _ => s.big_chest(t, sh, p.built),
            },
        }
        if p.busy > 0.0 && p.built < p.phases as f32 {
            s.dust(t, p);
        }
    }

    /// Kicked-up dust round a piece going up, and a builder's chips.
    fn dust(&self, t: &mut Mesh, p: PieceShow) {
        for k in 0..5u32 {
            let ph = (self.wave * 0.9 + k as f32 * 0.21 + self.r(0xC0D0 + k)) % 1.0;
            let a = TAU * (k as f32 / 5.0 + self.r(0xC0D8));
            let r = 0.18 + 0.30 * ph;
            let alpha = (1.0 - ph) * 0.40 * p.busy;
            self.glow(t, a.cos() * r, 0.04 + 0.18 * ph, 0.25 + a.sin() * r * 0.6, 0.05 + 0.05 * ph, [0.80, 0.72, 0.58], alpha);
        }
    }

    /// A vertical drum, camera-facing sides only.
    #[allow(clippy::too_many_arguments)]
    fn drum(&self, t: &mut Mesh, x: f32, z: f32, r0: f32, r1: f32, y0: f32, y1: f32, n: usize, col: [f32; 3]) {
        for k in 0..n {
            let a0 = TAU * k as f32 / n as f32;
            let a1 = TAU * (k + 1) as f32 / n as f32;
            let am = (a0 + a1) * 0.5;
            let c = if k % 2 == 0 { col } else { [col[0] * 0.93, col[1] * 0.93, col[2] * 0.93] };
            self.face(
                t,
                [
                    [x + a0.cos() * r1, y1, z + a0.sin() * r1],
                    [x + a1.cos() * r1, y1, z + a1.sin() * r1],
                    [x + a1.cos() * r0, y0, z + a1.sin() * r0],
                    [x + a0.cos() * r0, y0, z + a0.sin() * r0],
                ],
                V3::new(am.cos(), ((r0 - r1) / (y1 - y0).max(1e-3)).clamp(-1.0, 1.0) * 0.5, am.sin()).norm(),
                c,
                true,
            );
        }
    }

    /// A short peg driven into the ground, `f` of the way out of the
    /// mallet's reach.
    fn peg(&self, t: &mut Mesh, x: f32, z: f32, h: f32, f: f32) {
        if f <= 0.0 {
            return;
        }
        let g = self.g(x, z);
        self.pole(t, [x, g, z], [x, g + h * f, z], Self::THIN * 1.3, Self::THIN, DARKWOOD);
    }

    // ---- shelter ---------------------------------------------------

    fn hay_bed(&self, t: &mut Mesh, sh: &mut Mesh, b: f32) {
        let (hw, hd) = (0.30, 0.44);
        // Four short pegs mark the corners; no frame, so the heap that
        // goes on them reads as straw and not as a mattress.
        let stakes = st(b, 0);
        for (k, (sx, sz)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
            self.peg(t, sx * (hw + 0.06), sz * (hd + 0.06), 0.09, (stakes * 4.0 - k as f32).clamp(0.0, 1.0));
        }
        let hay = st(b, 1);
        let h = 0.10 * hay;
        if hay > 0.0 {
            let k = hay.max(0.4);
            // A low bed of straw, then lumps forked over it and past its
            // edges, so the outline is ragged.
            self.bx(t, [-hw * 0.8, 0.0, -hd * 0.85 * k], [hw * 0.8, h, hd * 0.85 * k], jit(HAY, self.wx, self.wy, 0xCA01, 0.05));
            for i in 0..9u32 {
                let (col, row) = ((i % 3) as f32 - 1.0, (i / 3) as f32 - 1.0);
                let x = col * hw * 0.62 + (self.r(0xCA02 + i) - 0.5) * 0.08;
                let z = row * hd * 0.62 * k + (self.r(0xCA05 + i) - 0.5) * 0.08;
                let shade = jit([0.86, 0.68, 0.30], i as i32, self.wy, 0xCA03, 0.08);
                self.stone_at(t, x, h * 0.5, z, 0.15 + 0.04 * self.r(0xCA06 + i), 0.10 * hay, 0.15, shade, 0xCA04 + i);
            }
            // Straw sticking out every way, pale against the heap.
            for i in 0..14u32 {
                let a = TAU * self.r(0xCA10 + i);
                let (x, z) = (a.cos() * hw * (0.7 + 0.4 * self.r(0xCA20 + i)), a.sin() * hd * (0.7 + 0.3 * self.r(0xCA28 + i)) * k);
                let (ox, oz) = (a.cos() * 0.10, a.sin() * 0.10);
                self.pole(t, [x, h * 0.6, z], [x + ox, h * 0.6 + 0.05 * hay, z + oz], Self::THIN, Self::THIN, [0.98, 0.90, 0.56]);
            }
            self.lozenge(sh, 0.0, 0.0, 0.36, h + 0.10, 0.25, 0.6);
        }
        let blanket = st(b, 2);
        if blanket > 0.0 {
            // Thrown over the foot of the heap, a stripe across it, the
            // top edge turned back; hay shows round it on every side.
            let top = h + 0.09;
            let (x0, x1) = (-hw * 0.72, hw * 0.72);
            let z0 = -0.06;
            let z1 = z0 + (hd * 0.80 - z0) * blanket;
            self.bx(t, [x0, top - 0.035, z0], [x1, top, z1], BLANKET);
            // The sides hang over the straw.
            self.bx(t, [x0 - 0.02, h * 0.6, z0 + 0.02], [x0 + 0.01, top - 0.01, z1 - 0.02], sc(BLANKET, 0.82));
            self.bx(t, [x1 - 0.01, h * 0.6, z0 + 0.02], [x1 + 0.02, top - 0.01, z1 - 0.02], sc(BLANKET, 0.82));
            if blanket > 0.5 {
                let zs = z0 + (z1 - z0) * 0.62;
                self.bx(t, [x0 - 0.021, top - 0.03, zs - 0.035], [x1 + 0.021, top + 0.004, zs + 0.035], STRIPE);
            }
            self.bx(t, [x0 - 0.01, top - 0.01, z0 - 0.05], [x1 + 0.01, top + 0.025, z0 + 0.03], [0.94, 0.90, 0.82]);
            // A rolled-cloth pillow on the bare hay at the head.
            if blanket >= 1.0 {
                self.bx(t, [-hw * 0.45, h + 0.02, -hd * 0.78], [hw * 0.45, h + 0.10, -hd * 0.50], [0.92, 0.90, 0.84]);
            }
        }
    }

    /// Tent and reinforced tent. The reinforced one adds storm stakes,
    /// guy lines and a second, oiled fly over the first.
    fn tent(&self, t: &mut Mesh, sh: &mut Mesh, b: f32, storm: bool, wind: f32) {
        let (hw, hd, top) = (0.48, 0.56, 0.86);
        // 0: pegs and a groundsheet.
        let pegs = st(b, 0);
        if pegs > 0.0 {
            self.bx(t, [-hw, 0.0, -hd], [hw, 0.012, -hd + 2.0 * hd * pegs], [0.36, 0.38, 0.30]);
            for (k, (sx, sz)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
                self.peg(t, sx * (hw + 0.06), sz * (hd + 0.02), 0.08, (pegs * 4.0 - k as f32).clamp(0.0, 1.0));
            }
        }
        // 1: the two poles, then the ridge between them.
        let poles = st(b, 1);
        let ph = top * poles.min(0.75) / 0.75;
        if poles > 0.0 {
            for z in [-hd, hd] {
                self.pole(t, [0.0, 0.0, z], [0.0, ph, z], Self::THIN * 1.4, Self::THIN * 1.2, WOOD);
            }
            if poles > 0.75 {
                let k = (poles - 0.75) / 0.25;
                self.pole(t, [0.0, top, -hd], [0.0, top, -hd + 2.0 * hd * k], Self::THIN * 1.2, Self::THIN * 1.2, WOOD);
            }
        }
        // 2: canvas hauled from the ridge down to the eaves.
        let can = st(b, 2);
        let col = if storm { mix(CANVAS, [0.80, 0.74, 0.58], 0.4) } else { CANVAS };
        if can > 0.0 {
            self.canvas(t, top, hw * can, top - (top - 0.04) * can, hd, col, if can >= 1.0 { 0.0 } else { 0.03 });
            self.lozenge(sh, 0.0, 0.0, 0.6, top * can, 0.5, 1.0);
        }
        // 3: skirt pegs (tent) or storm stakes (reinforced), with the
        // guy lines off the ridge ends.
        let skirt = st(b, 3);
        if skirt > 0.0 {
            let n = if storm { 4 } else { 2 };
            for k in 0..n {
                let sz = if k % 2 == 0 { -1.0 } else { 1.0 };
                let sx = if k < 2 { 0.0 } else if k == 2 { -1.0 } else { 1.0 };
                let (px, pz) = (sx * (hw + 0.34), sz * (hd + 0.30));
                let f = (skirt * n as f32 - k as f32).clamp(0.0, 1.0);
                self.peg(t, px, pz, if storm { 0.11 } else { 0.07 }, f);
                if !storm && f >= 1.0 {
                    self.limb(t, [0.0, top, sz * hd], [px, self.g(px, pz) + 0.05, pz], 0.5, ROPE);
                }
            }
        }
        if !storm {
            return;
        }
        // 4: guy lines out to every stake.
        let guys = st(b, 4);
        if guys > 0.0 {
            let lines = [
                ([0.0, top, -hd], (0.0, -hd - 0.30)),
                ([0.0, top, hd], (0.0, hd + 0.30)),
                ([-hw * 0.6, top * 0.45, 0.0], (-hw - 0.34, hd + 0.30)),
                ([hw * 0.6, top * 0.45, 0.0], (hw + 0.34, hd + 0.30)),
                ([-hw * 0.6, top * 0.45, -hd * 0.6], (-hw - 0.34, -hd - 0.30)),
                ([hw * 0.6, top * 0.45, -hd * 0.6], (hw + 0.34, -hd - 0.30)),
            ];
            let n = lines.len();
            for (k, (from, (px, pz))) in lines.into_iter().enumerate() {
                let f = (guys * n as f32 - k as f32).clamp(0.0, 1.0);
                if f <= 0.0 {
                    continue;
                }
                let to = [px, self.g(px, pz) + 0.06, pz];
                let end = mix(from, to, f);
                self.limb(t, from, end, 0.5, [0.50, 0.46, 0.36]);
                if f >= 1.0 && k >= 2 {
                    self.peg(t, px, pz, 0.08, 1.0);
                }
            }
        }
        // 5: the oiled fly and the storm flaps, which shake in a wind.
        let fly = st(b, 5);
        if fly > 0.0 {
            let shake = (self.wave * 9.0).sin() * 0.035 * wind;
            self.canvas(t, top + 0.06, (hw + 0.08) * fly, (top + 0.06) - (top - 0.02) * fly, hd + 0.06, OILCLOTH, shake.abs());
            // Flaps over the door, tied back at the corners.
            let fz = hd + 0.07;
            for sx in [-1.0, 1.0] {
                let tip = [sx * (0.20 + shake), 0.10, fz + 0.04 + shake.abs()];
                self.face(
                    t,
                    [[0.0, top + 0.04, fz], [sx * 0.04, top * 0.55, fz + 0.01], tip, [sx * 0.30, 0.10, fz]],
                    V3::new(0.0, 0.3, 1.0).norm(),
                    [OILCLOTH[0] * 0.85, OILCLOTH[1] * 0.85, OILCLOTH[2] * 0.85],
                    false,
                );
            }
            self.limb(t, [-0.26, 0.20, fz + 0.02], [0.26, 0.20, fz + 0.02], 0.5, BRASS);
        }
    }

    /// An A-frame of canvas from a ridge at `top` to eaves `ew` either
    /// side at height `ey`, `hd` deep, with a door in the front gable.
    #[allow(clippy::too_many_arguments)]
    fn canvas(&self, t: &mut Mesh, top: f32, ew: f32, ey: f32, hd: f32, col: [f32; 3], sag: f32) {
        for sx in [-1.0f32, 1.0] {
            let n = V3::new(sx * (top - ey), ew.max(0.05), 0.0).norm();
            let shade = if sx > 0.0 { col } else { [col[0] * 0.90, col[1] * 0.90, col[2] * 0.92] };
            // Two strips so a sag in the middle can show.
            let mid = (top + ey) * 0.5 - sag;
            self.face(t, [[0.0, top, -hd], [0.0, top, hd], [sx * ew * 0.5, mid, hd], [sx * ew * 0.5, mid, -hd]], n, shade, false);
            self.face(t, [[sx * ew * 0.5, mid, -hd], [sx * ew * 0.5, mid, hd], [sx * ew, ey, hd], [sx * ew, ey, -hd]], n, shade, false);
        }
        // Gables. The back one is closed; the front has the door.
        let front = [col[0] * 0.96, col[1] * 0.94, col[2] * 0.90];
        for z in [-hd, hd] {
            self.face(t, [[-ew, ey, z], [ew, ey, z], [0.0, top, z], [0.0, top, z]], V3::new(0.0, 0.2, z.signum()).norm(), front, false);
        }
        if ew > 0.25 {
            let dz = hd + 0.004;
            let dh = (top - ey) * 0.72 + ey;
            self.face(t, [[-ew * 0.34, ey, dz], [ew * 0.34, ey, dz], [0.0, dh, dz], [0.0, dh, dz]], V3::new(0.0, 0.0, 1.0), [0.20, 0.15, 0.12], false);
        }
    }

    // ---- kitchen ---------------------------------------------------

    fn kitchen(&self, t: &mut Mesh, sh: &mut Mesh, p: PieceShow, show: &Show) {
        let s = self.firelit();
        let b = p.built;
        let fire = st(b, 2) * show.fire;
        let heat = show.cook.map(|c| c.heat).unwrap_or(0.8).max(0.3);
        s.fire_ring(t, sh, b, fire * heat, p);
        let cook = show.cook;
        let vessel = cook.map(|c| c.vessel).unwrap_or(Vessel::None);
        // Tier 2 and up: the tripod and the pot.
        if p.tier >= 2 {
            let legs = st(b, 3);
            for k in 0..3 {
                let a = TAU * k as f32 / 3.0 + std::f32::consts::FRAC_PI_2;
                let foot = [a.cos() * 0.36, 0.0, a.sin() * 0.36];
                let apex = [0.0, 0.76, 0.0];
                let f = (legs * 3.0 - k as f32).clamp(0.0, 1.0);
                if f > 0.0 {
                    // Past the apex a little, the way lashed poles cross.
                    let tip = if f >= 1.0 { [-a.cos() * 0.06, 0.84, -a.sin() * 0.06] } else { mix(foot, apex, f) };
                    s.pole(t, foot, tip, Self::THIN * 1.4, Self::THIN * 1.1, [0.42, 0.28, 0.16]);
                }
            }
            if legs >= 1.0 {
                s.drum(t, 0.0, 0.0, 0.035, 0.035, 0.72, 0.78, 6, ROPE);
            }
            let hang = st(b, 4);
            if hang > 0.0 {
                let drop = (1.0 - hang) * 0.22;
                s.limb(t, [0.0, 0.74, 0.0], [0.0, 0.46 + drop, 0.0], 0.5, IRON);
                let c = cook.filter(|c| matches!(c.vessel, Vessel::Pot));
                s.pot(t, 0.34 + drop, c);
            }
        }
        // Tier 3: the bench, then the griddle and the spice box.
        if p.tier >= 3 {
            s.bench(t, sh, st(b, 5));
            let grid = st(b, 6);
            if grid > 0.0 {
                let y = 0.12 + (1.0 - grid) * 0.15;
                let (px, pz) = PAN;
                s.disc(t, px, 0.014, pz, 0.15, 8, [0.60, 0.22, 0.08], 1.0);
                s.drum(t, px, pz, 0.15, 0.17, y - 0.01, y + 0.04, 9, [0.16, 0.16, 0.17]);
                s.disc(t, px, y + 0.005, pz, 0.15, 9, [0.32, 0.32, 0.34], 1.0);
                s.pole(t, [px, y + 0.03, pz + 0.17], [px, y + 0.08, pz + 0.40], Self::THIN * 1.4, Self::THIN * 1.4, DARKWOOD);
                if let Some(c) = cook.filter(|c| matches!(c.vessel, Vessel::Pan)) {
                    s.pan_food(t, y + 0.02, c);
                }
            }
        }
        // Tier 4: the clay dome and its smoke shelf.
        if p.tier >= 4 {
            s.oven(t, sh, st(b, 7), st(b, 8), cook.filter(|c| matches!(c.vessel, Vessel::Oven)));
        }
        if let Some(c) = cook {
            match c.vessel {
                Vessel::Spit => s.spit(t, c, p.tier >= 2 && st(b, 4) > 0.0),
                Vessel::Board => s.board(t, c, p.tier >= 3),
                Vessel::Pan if p.tier < 3 => s.spit(t, c, true),
                _ => {}
            }
            if let Some((rgb, k)) = c.drop {
                let k = k.clamp(0.0, 1.0);
                let y = 0.95 - 0.55 * k;
                s.glow(t, 0.0, y, 0.0, 0.05, rgb, 0.95 * (1.0 - k * 0.5));
            }
            if let Some((rgb, k)) = c.reveal {
                s.reveal(t, rgb, k);
            }
        }
        let _ = vessel;
    }

    /// Pit, ring stones and the fire, with sparks while it is struck.
    fn fire_ring(&self, t: &mut Mesh, sh: &mut Mesh, b: f32, fire: f32, p: PieceShow) {
        let pit = st(b, 0);
        if pit > 0.0 {
            self.disc(t, 0.0, 0.012, 0.0, 0.25 * pit, 10, [0.30, 0.24, 0.18], 1.0);
            self.disc(t, 0.0, 0.016, 0.0, 0.15 * pit, 8, ASH, 1.0);
        }
        let ring = st(b, 1);
        let n = 10u32;
        let shown = (ring * n as f32).ceil() as u32;
        for k in 0..shown.min(n) {
            let a = TAU * k as f32 / n as f32 + 0.2;
            let col = jit(STONE, self.wx + k as i32, self.wy, 0xCA40, 0.10);
            self.stone(t, a.cos() * 0.27, a.sin() * 0.27, 0.065, 0.075, 0.4, col, 0xCA50 + k);
        }
        let logs = st(b, 2);
        if logs > 0.0 {
            for k in 0..4 {
                let a = TAU * k as f32 / 4.0 + 0.4;
                let foot = [a.cos() * 0.15, 0.02, a.sin() * 0.15];
                let tip = [0.0, 0.02 + 0.17 * logs, 0.0];
                self.pole(t, foot, tip, 0.026, 0.018, if fire > 0.0 { [0.36, 0.22, 0.12] } else { [0.24, 0.18, 0.14] });
            }
        }
        if fire > 0.02 {
            let lick = 0.5 + 0.5 * (self.wave * 2.3 + self.r(0xCA60) * 6.0).sin();
            let lick2 = 0.5 + 0.5 * (self.wave * 3.1 + 1.3).sin();
            let f = fire.min(1.0);
            self.glow(t, 0.0, 0.06, 0.0, 0.17 * f, [1.0, 0.36, 0.10], 0.80);
            self.glow(t, 0.02 * lick, 0.15 + 0.04 * lick, 0.0, (0.09 + 0.03 * lick) * f, [1.0, 0.62, 0.18], 0.90);
            self.glow(t, -0.03 * lick2, 0.24 + 0.06 * lick2, 0.01, 0.05 * f, [1.0, 0.88, 0.46], 0.85);
            self.flame(t, 0.0, 0.30, 0.0, FIRE_LIGHT, 1.2 + 2.8 * f);
            let hung = p.tier >= 2 && b >= 4.0;
            if !hung {
                self.plume(t, 0.0, 0.48, 0.0, 3, 1.1, [0.56, 0.56, 0.58], 0.18 * f, 0xCA61);
            }
            // Embers drifting up.
            for k in 0..3u32 {
                let ph = (self.wave * 0.6 + k as f32 / 3.0 + self.r(0xCA62 + k)) % 1.0;
                let x = (ph * 9.0 + k as f32).sin() * 0.08;
                self.glow(t, x, 0.25 + ph * 0.7, 0.0, 0.018, [1.0, 0.70, 0.30], (1.0 - ph) * 0.9 * f);
            }
        }
        // Striking: sparks off the flint, in bursts.
        let striking = p.busy > 0.0 && (2.0..3.0).contains(&b);
        if striking {
            for k in 0..5u32 {
                let ph = (self.wave * 2.5 + k as f32 * 0.19) % 1.0;
                let a = TAU * self.r(0xCA70 + k) + ph;
                self.glow(t, a.cos() * 0.15 * ph, 0.06 + 0.20 * ph, 0.10 + a.sin() * 0.10 * ph, 0.022, [1.0, 0.86, 0.40], (1.0 - ph) * p.busy);
            }
        }
        if pit > 0.0 {
            self.lozenge(sh, 0.0, 0.0, 0.32, 0.12, 0.2, 0.5);
        }
    }

    fn pot(&self, t: &mut Mesh, y: f32, c: Option<Cook>) {
        // A round belly: two drums, wider at the waist.
        self.drum(t, 0.0, 0.0, 0.14, 0.23, y - 0.14, y - 0.04, 9, IRON);
        self.drum(t, 0.0, 0.0, 0.23, 0.20, y - 0.04, y + 0.06, 9, [0.24, 0.24, 0.26]);
        self.disc(t, 0.0, y + 0.06, 0.0, 0.21, 10, [0.56, 0.56, 0.58], 1.0);
        // Two lugs and the bail the chain hangs it by.
        for sx in [-1.0f32, 1.0] {
            self.bx(t, [sx * 0.22 - 0.02, y + 0.02, -0.02], [sx * 0.22 + 0.02, y + 0.07, 0.02], IRON);
        }
        self.limb(t, [-0.22, y + 0.07, 0.0], [0.0, y + 0.13, 0.0], 0.5, IRON);
        self.limb(t, [0.22, y + 0.07, 0.0], [0.0, y + 0.13, 0.0], 0.5, IRON);
        let (food, level, swirl, steam) = match c {
            Some(c) => (c.food, c.level, c.swirl, c.steam),
            None => ([0.42, 0.34, 0.20], 0.5, 0.0, 0.25),
        };
        let fy = y - 0.04 + 0.095 * level.clamp(0.0, 1.0);
        self.disc(t, 0.0, fy, 0.0, 0.19, 10, food, 1.0);
        if c.is_some() {
            // The spoon's wake going round with the stirring.
            let (sx, sz) = (swirl.cos() * 0.08, swirl.sin() * 0.08);
            self.disc(t, sx, fy + 0.004, sz, 0.045, 6, mix(food, [1.0, 1.0, 0.95], 0.35), 1.0);
            self.pole(t, [sx, fy, sz], [sx * 2.2 + 0.05, fy + 0.30, sz * 2.2 + 0.08], Self::THIN, Self::THIN, WOOD);
        }
        // Above the rim, thin: steam in front of the pot hid it.
        self.plume(t, 0.0, y + 0.30, 0.0, 2 + (steam * 2.0) as u32, 0.7, [0.92, 0.92, 0.90], 0.10 + 0.18 * steam, 0xCA80);
    }

    fn bench(&self, t: &mut Mesh, sh: &mut Mesh, f: f32) {
        if f <= 0.0 {
            return;
        }
        let (x0, x1, z0, z1) = (0.46, 0.86, -0.18, 0.30);
        let top = 0.30;
        // Legs first, then the top lashed on, then the spice box.
        for (lx, lz) in [(x0 + 0.03, z0 + 0.03), (x1 - 0.03, z0 + 0.03), (x0 + 0.03, z1 - 0.03), (x1 - 0.03, z1 - 0.03)] {
            self.pole(t, [lx, 0.0, lz], [lx, top * f.min(0.5) * 2.0, lz], Self::THIN * 1.3, Self::THIN * 1.3, DARKWOOD);
        }
        if f > 0.5 {
            let k = (f - 0.5) * 2.0;
            for (i, pz) in [z0, (z0 + z1) * 0.5, z1 - 0.17].into_iter().enumerate() {
                if k * 3.0 > i as f32 {
                    let c = jit(WOOD, self.wx + i as i32, self.wy, 0xCA90, 0.08);
                    self.bx(t, [x0, top - 0.03, pz], [x1, top, (pz + 0.17).min(z1)], c);
                }
            }
            if k >= 1.0 {
                self.limb(t, [x0 + 0.02, top - 0.03, z1 - 0.02], [x0 + 0.02, top - 0.10, z1 - 0.02], 0.5, ROPE);
                // The spice box: an open tray of jars, red, yellow and
                // green, corked, so it reads as spices from above.
                self.bx(t, [x1 - 0.26, top, z0 + 0.01], [x1 - 0.01, top + 0.04, z0 + 0.15], [0.58, 0.38, 0.22]);
                for (k, col) in [[0.86, 0.28, 0.12], [0.94, 0.78, 0.20], [0.42, 0.64, 0.26]].into_iter().enumerate() {
                    let x = x1 - 0.215 + k as f32 * 0.08;
                    self.drum(t, x, z0 + 0.08, 0.032, 0.032, top + 0.03, top + 0.11, 6, col);
                    self.disc(t, x, top + 0.11, z0 + 0.08, 0.032, 6, mix(col, [1.0, 1.0, 1.0], 0.25), 1.0);
                    self.disc(t, x, top + 0.125, z0 + 0.08, 0.018, 5, [0.72, 0.56, 0.36], 1.0);
                }
            }
            self.slab_shadow(sh, x0, z0, x1, z1, top);
        }
    }

    fn pan_food(&self, t: &mut Mesh, y: f32, c: Cook) {
        let (px, pz) = PAN;
        let n = 3;
        for k in 0..n {
            let x = px - 0.11 + k as f32 * 0.078;
            let d = if k % 2 == 0 { c.done } else { c.done2.max(c.done * 0.8) };
            let col = browned(c.food, d);
            let lift = (c.turn.sin().abs()) * 0.06 * (k == 1) as i32 as f32;
            self.bx(t, [x, y + lift, pz - 0.08], [x + 0.065, y + 0.045 + lift, pz + 0.08], col);
        }
        if c.heat > 0.3 {
            self.plume(t, px, y + 0.20, pz, 2, 0.4, [0.90, 0.90, 0.88], 0.15, 0xCAA0);
        }
    }

    fn oven(&self, t: &mut Mesh, sh: &mut Mesh, dome: f32, fired: f32, c: Option<Cook>) {
        if dome <= 0.0 {
            return;
        }
        let (ox, oz) = (0.58, -0.58);
        // Courses of clay laid in rings, each narrower than the last.
        let courses = 5;
        let up = (dome * courses as f32).ceil() as usize;
        for k in 0..up.min(courses) {
            let f0 = k as f32 / courses as f32;
            let f1 = (k + 1) as f32 / courses as f32;
            let r = |f: f32| 0.36 * (1.0 - f * f).sqrt().max(0.25);
            let col = jit(CLAY, self.wx + k as i32, self.wy, 0xCAB0, 0.06);
            self.drum(t, ox, oz, r(f0), r(f1), f0 * 0.50, f1 * 0.50, 9, col);
        }
        if dome >= 1.0 {
            self.disc(t, ox, 0.50, oz, 0.09, 7, mix(CLAY, [0.3, 0.2, 0.15], 0.3), 1.0);
        }
        // The mouth, toward the fire and the camera.
        let mz = oz + 0.33;
        let glow = if fired > 0.0 {
            let d = c.map(|c| c.done).unwrap_or(0.0);
            (0.5 + 0.5 * fired) * (0.7 + 0.3 * (self.wave * 2.0).sin().abs()) + d * 0.2
        } else {
            0.0
        };
        if dome >= 0.6 {
            self.face(t, [[ox - 0.09, 0.0, mz], [ox + 0.09, 0.0, mz], [ox + 0.07, 0.16, mz], [ox - 0.07, 0.16, mz]], V3::new(0.0, 0.0, 1.0), mix([0.10, 0.07, 0.06], [1.0, 0.52, 0.16], glow), false);
            if let Some(c) = c {
                self.bx(t, [ox - 0.05, 0.02, mz - 0.01], [ox + 0.05, 0.07, mz + 0.012], browned(c.food, c.done));
            }
        }
        if fired > 0.0 {
            self.glow(t, ox, 0.08, mz + 0.03, 0.10, [1.0, 0.50, 0.16], 0.45 * glow);
            self.flame(t, ox, 0.12, mz + 0.05, FIRE_LIGHT, 1.6 * fired);
            self.plume(t, ox, 0.46, oz, 3, 1.0, [0.52, 0.52, 0.54], 0.25 * fired, 0xCAB8);
            // Smoke shelf: a rail on two posts with fish hung on it.
            let (sx0, sx1, sz) = (ox - 0.20, ox + 0.20, oz - 0.40);
            for x in [sx0, sx1] {
                self.pole(t, [x, 0.0, sz], [x, 0.54, sz], Self::THIN * 1.2, Self::THIN * 1.2, DARKWOOD);
            }
            self.pole(t, [sx0 - 0.03, 0.54, sz], [sx1 + 0.03, 0.54, sz], Self::THIN, Self::THIN, DARKWOOD);
            for k in 0..4 {
                let x = sx0 + 0.06 + k as f32 * 0.09;
                let fish = [0.86, 0.62, 0.32];
                self.bx(t, [x - 0.025, 0.36, sz - 0.015], [x + 0.025, 0.50, sz + 0.015], fish);
                self.face(t, [[x, 0.36, sz + 0.016], [x + 0.04, 0.31, sz + 0.016], [x - 0.04, 0.31, sz + 0.016], [x, 0.36, sz + 0.016]], V3::new(0.0, 0.0, 1.0), sc(fish, 0.85), false);
            }
        }
        self.lozenge(sh, ox, oz, 0.32, 0.42 * dome, 0.25, 1.0);
    }

    /// A fish on a green stick, between two forked uprights.
    fn spit(&self, t: &mut Mesh, c: Cook, low: bool) {
        let (y, z) = if low { (0.20, 0.13) } else { (0.30, 0.0) };
        for x in [-0.26f32, 0.26] {
            self.pole(t, [x, 0.0, z], [x, y + 0.03, z], Self::THIN * 1.2, Self::THIN, WOOD);
            self.pole(t, [x, y + 0.03, z], [x * 1.15, y + 0.08, z], Self::THIN, Self::THIN, WOOD);
        }
        self.pole(t, [-0.30, y, z], [0.30, y, z], Self::THIN, Self::THIN, [0.42, 0.54, 0.26]);
        // Which side is up follows the turn: the browned side shows
        // when the turn brings it round.
        let up_side = if c.turn.cos() >= 0.0 { c.done2 } else { c.done };
        let dn_side = if c.turn.cos() >= 0.0 { c.done } else { c.done2 };
        let roll = c.turn.sin() * 0.03;
        let (top, bot) = (browned(c.food, up_side), browned(c.food, dn_side));
        self.bx(t, [-0.15, y, z - 0.035 + roll], [0.12, y + 0.05, z + 0.035 + roll], top);
        self.bx(t, [-0.15, y - 0.045, z - 0.03 - roll], [0.12, y, z + 0.03 - roll], bot);
        // Tail.
        self.face(t, [[0.12, y, z], [0.20, y + 0.06, z], [0.20, y - 0.05, z], [0.12, y, z]], V3::new(0.0, 0.2, 1.0).norm(), top, false);
        if up_side.max(dn_side) > 1.1 {
            self.plume(t, 0.0, y + 0.06, z, 2, 0.5, [0.30, 0.28, 0.28], 0.4, 0xCAC0);
        }
    }

    /// The chopping board: on the bench at tier 3, else a flat stone.
    fn board(&self, t: &mut Mesh, c: Cook, bench: bool) {
        let (x, y, z) = if bench { (0.62, 0.30, 0.12) } else { (0.30, 0.0, 0.26) };
        let base = if bench { [0.88, 0.74, 0.52] } else { [0.74, 0.72, 0.68] };
        self.bx(t, [x - 0.16, y, z - 0.10], [x + 0.16, y + 0.035, z + 0.10], base);
        self.bx(t, [x - 0.16, y, z + 0.09], [x + 0.16, y + 0.036, z + 0.10], sc(base, 0.78));
        let n = c.cuts as usize + 1;
        let span = 0.20;
        let w = span / n as f32;
        for k in 0..n {
            let gap = if k > 0 { 0.008 * k as f32 } else { 0.0 };
            let x0 = x - span * 0.5 + k as f32 * w + gap;
            self.bx(t, [x0, y + 0.035, z - 0.05], [x0 + w - 0.008, y + 0.095, z + 0.05], c.food);
        }
        // The knife, resting beside the cuts.
        self.bx(t, [x + 0.12, y + 0.035, z - 0.08], [x + 0.14, y + 0.045, z + 0.02], [0.90, 0.92, 0.94]);
        self.bx(t, [x + 0.115, y + 0.035, z + 0.02], [x + 0.145, y + 0.055, z + 0.08], DARKWOOD);
    }

    /// The finished dish held up: a plate rising, glowing gold.
    fn reveal(&self, t: &mut Mesh, rgb: [f32; 3], k: f32) {
        let ease = 1.0 - (1.0 - k).powi(3);
        let y = 0.45 + 0.60 * ease;
        let z = 0.45;
        self.glow(t, 0.0, y + 0.06, z, 0.20 + 0.06 * (self.wave * 4.0).sin().abs(), [1.0, 0.86, 0.42], 0.35 * (1.0 - k * 0.4));
        self.disc(t, 0.0, y, z, 0.19, 10, [0.96, 0.94, 0.90], 1.0);
        self.disc(t, 0.0, y + 0.015, z, 0.14, 8, [0.80, 0.76, 0.72], 1.0);
        self.stone_at(t, 0.0, y + 0.015, z, 0.11, 0.09, 0.1, rgb, 0xCAC8);
        for k2 in 0..4u32 {
            let ph = (self.wave * 0.8 + k2 as f32 * 0.25) % 1.0;
            let a = TAU * (k2 as f32 * 0.25 + self.wave * 0.1);
            self.glow(t, a.cos() * 0.18, y + 0.05 + ph * 0.25, z + a.sin() * 0.10, 0.02, [1.0, 0.95, 0.70], (1.0 - ph) * 0.9);
        }
    }

    // ---- storage ---------------------------------------------------

    fn shimmer(&self, t: &mut Mesh, x: f32, y: f32, z: f32, s: f32) {
        let ph = (self.wave * 0.35 + self.r(0xCAD0)) % 1.0;
        let a = 0.16 + 0.22 * (ph * TAU).sin().abs();
        self.glow(t, x, y, z, 0.05 * s, WEIRD, a);
    }

    fn pouch(&self, t: &mut Mesh, sh: &mut Mesh, b: f32) {
        let stake = st(b, 0);
        self.peg(t, 0.28, 0.14, 0.16, stake);
        if stake >= 1.0 {
            self.limb(t, [0.28, 0.14, 0.14], [0.10, 0.08, 0.06], 0.5, ROPE);
        }
        let open = st(b, 1);
        let leather = [0.50, 0.32, 0.18];
        if open > 0.0 {
            let h = 0.08 + 0.34 * open;
            self.drum(t, 0.0, 0.0, 0.22, 0.27, 0.0, h * 0.55, 9, leather);
            self.drum(t, 0.0, 0.0, 0.27, 0.12, h * 0.55, h, 9, mix(leather, [0.70, 0.50, 0.30], 0.45));
            self.disc(t, 0.0, h, 0.0, 0.10, 8, [0.12, 0.08, 0.10], 1.0);
            self.lozenge(sh, 0.0, 0.0, 0.24, h, 0.15, 0.8);
            if open >= 1.0 {
                self.shimmer(t, 0.0, h + 0.03, 0.0, 1.0);
            }
        }
        let tie = st(b, 2);
        if tie > 0.0 {
            let h = 0.42;
            self.drum(t, 0.0, 0.0, 0.13, 0.11, h - 0.06, h - 0.01, 6, ROPE);
            // The label, on a string: "P.D.S. (do not climb in)".
            self.limb(t, [0.07, h - 0.02, 0.02], [0.13, h - 0.08 * tie, 0.10], 0.5, ROPE);
            self.bx(t, [0.11, h - 0.13 * tie, 0.09], [0.17, h - 0.08 * tie, 0.11], [0.96, 0.94, 0.86]);
        }
    }

    fn barrel(&self, t: &mut Mesh, sh: &mut Mesh, b: f32) {
        let h = 0.58;
        let oak = [0.70, 0.48, 0.28];
        let hoops = st(b, 0);
        let up = st(b, 1);
        if hoops > 0.0 && up <= 0.0 {
            // Staves standing in a ring, hoops going on.
            self.drum(t, 0.0, 0.0, 0.20, 0.20, 0.0, h * 0.7 * hoops.max(0.3), 10, oak);
            self.drum(t, 0.0, 0.0, 0.206, 0.206, 0.04, 0.08, 10, IRON);
            return;
        }
        if up > 0.0 {
            let hh = h * (0.7 + 0.3 * up);
            self.drum(t, 0.0, 0.0, 0.19, 0.23, 0.0, hh * 0.5, 10, oak);
            self.drum(t, 0.0, 0.0, 0.23, 0.19, hh * 0.5, hh, 10, mix(oak, [0.78, 0.56, 0.34], 0.4));
            for yy in [0.05, hh * 0.5 - 0.02, hh - 0.06] {
                let r = 0.19 + 0.04 * (1.0 - ((yy / hh) - 0.5).abs() * 2.0) + 0.008;
                self.drum(t, 0.0, 0.0, r, r, yy, yy + 0.03, 10, IRON);
            }
            self.lozenge(sh, 0.0, 0.0, 0.20, hh, 0.18, 1.0);
            let lid = st(b, 2);
            if lid > 0.0 {
                let ly = hh + (1.0 - lid) * 0.12;
                self.disc(t, 0.0, ly, 0.0, 0.19, 10, [0.74, 0.56, 0.36], 1.0);
                self.disc(t, 0.0, ly + 0.002, 0.0, 0.12, 8, [0.66, 0.48, 0.30], 1.0);
            } else {
                self.disc(t, 0.0, hh - 0.01, 0.0, 0.18, 10, [0.10, 0.07, 0.09], 1.0);
            }
            let bung = st(b, 3);
            if bung > 0.0 {
                self.disc_v(t, [0.0, hh * 0.5, 0.235], 0.035 * bung, DARKWOOD);
                if bung >= 1.0 {
                    self.shimmer(t, 0.0, hh + 0.05, 0.0, 1.0);
                    // Stencilled across the front, deadpan.
                    self.bx(t, [-0.10, hh * 0.64, 0.19], [0.10, hh * 0.74, 0.215], [0.92, 0.90, 0.82]);
                }
            }
        }
    }

    fn big_chest(&self, t: &mut Mesh, sh: &mut Mesh, b: f32) {
        let (hw, hd, h) = (0.38, 0.24, 0.34);
        let plinth = st(b, 0);
        if plinth > 0.0 {
            self.bx(t, [-hw - 0.05, 0.0, -hd - 0.05], [hw + 0.05, 0.05 * plinth, hd + 0.05], jit(STONE, self.wx, self.wy, 0xCAE0, 0.06));
        }
        let body = st(b, 1);
        let oak = [0.52, 0.34, 0.20];
        if body > 0.0 {
            let lift = (1.0 - body) * 0.25;
            self.bx(t, [-hw, 0.05 + lift, -hd], [hw, 0.05 + h + lift, hd], oak);
            self.slab_shadow(sh, -hw, -hd, hw, hd, h + 0.05);
        }
        if body < 1.0 {
            return;
        }
        let bolts = st(b, 2);
        if bolts > 0.0 {
            for (k, (sx, sz)) in [(-1.0, 1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].into_iter().enumerate() {
                if bolts * 4.0 > k as f32 {
                    let (cx, cz) = (sx * hw, sz * hd);
                    self.bx(t, [cx - 0.035, 0.05, cz - 0.035], [cx + 0.035, 0.05 + h + 0.01, cz + 0.035], BRASS);
                }
            }
        }
        let bands = st(b, 3);
        if bands > 0.0 {
            for (k, x) in [-hw * 0.5, hw * 0.5].into_iter().enumerate() {
                if bands * 2.0 > k as f32 {
                    self.bx(t, [x - 0.025, 0.05, -hd - 0.006], [x + 0.025, 0.05 + h + 0.006, hd + 0.006], IRON);
                }
            }
        }
        // The lid swings up and stays open on a little prop: inside, a
        // theoretical cubic league, glowing slightly.
        let lid = st(b, 4);
        let y0 = 0.05 + h;
        if lid > 0.0 {
            self.disc(t, 0.0, y0 - 0.005, 0.0, hd * 0.9, 8, [0.22, 0.14, 0.30], 1.0);
            self.glow(t, 0.0, y0 + 0.02, 0.0, 0.18, WEIRD, 0.30 * lid);
            self.shimmer(t, 0.08, y0 + 0.10, -0.02, 1.4);
        }
        let ang = lid * 1.25;
        let (c, s) = (ang.cos(), ang.sin());
        let hinge = (-hd, y0);
        let p = |z: f32, y: f32| {
            let (dz, dy) = (z - hinge.0, y - hinge.1);
            (hinge.0 + dz * c - dy * s, hinge.1 + dz * s + dy * c)
        };
        let (az, ay) = p(hd, y0);
        let (bz, by) = p(hd, y0 + 0.08);
        let (cz, cy) = p(-hd, y0 + 0.08);
        let lidc = mix(oak, [0.60, 0.40, 0.24], 0.3);
        self.face(t, [[-hw, cy, cz], [hw, cy, cz], [hw, by, bz], [-hw, by, bz]], V3::new(0.0, c, -s).norm(), lidc, false);
        self.face(t, [[-hw, by, bz], [hw, by, bz], [hw, ay, az], [-hw, ay, az]], V3::new(0.0, s, c).norm(), [lidc[0] * 0.9, lidc[1] * 0.9, lidc[2] * 0.9], false);
        self.limb(t, [-hw, by, bz], [hw, by, bz], 0.5, BRASS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camp::Show;

    fn open_meadow(world: &World) -> (i32, i32) {
        // Spiral out from far east of home, away from villages.
        for r in 0..400i32 {
            for i in -r..=r {
                for (x, y) in [(300 + i, -r), (300 + i, r), (300 - r, i), (300 + r, i)] {
                    let ok = (-4..=3).all(|dy| {
                        (-4..=3).all(|dx| {
                            world.get(x + dx, y + dy) == Tile::Grass && crate::discoveries::spot_at(world, x + dx, y + dy).is_none()
                        })
                    });
                    if ok && crate::world::settlements_near(x, y, 30, world.seed).is_empty() {
                        return (x, y);
                    }
                }
            }
        }
        panic!("no meadow")
    }

    #[test]
    fn screen_of_inverts_pick() {
        let world = World::new(0xDEAD_BEEF);
        let me = open_meadow(&world);
        let (w, h) = (900, 600);
        for (dx, dy) in [(0, 0), (-1, -1), (2, 1), (-3, 2), (0, -2)] {
            let tile = (me.0 + dx, me.1 + dy);
            let (px, py) = screen_at(&world, me, w, h, (0.0, 0.0), (tile.0 as f32 + 0.5, tile.1 as f32 + 0.5), 0.0);
            assert_eq!(pick(&world, me, w, h, (0.0, 0.0), px, py), tile, "{dx},{dy} -> {px},{py}");
        }
    }

    /// Under the build and cooking lens, mid-walk too, a click on the
    /// point `screen_at` gives still lands on that tile, and the camp is
    /// drawn that much bigger.
    #[test]
    fn screen_at_inverts_pick_under_the_camp_lens() {
        let mut world = World::new(0xDEAD_BEEF);
        let me = open_meadow(&world);
        let (w, h) = (900, 600);
        let span = |world: &World, slide| {
            let a = screen_at(world, me, w, h, slide, (me.0 as f32 + 0.5, me.1 as f32 + 0.5), 0.0);
            let b = screen_at(world, me, w, h, slide, (me.0 as f32 + 1.5, me.1 as f32 + 0.5), 0.0);
            ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
        };
        let flat = span(&world, (0.0, 0.0));
        for (zoom, focus) in [(2.5, (-0.5, -1.0)), (3.0, (0.0, -0.7)), (1.6, (0.3, 0.2))] {
            world.camp = std::sync::Arc::new(Show { at: Some(me), zoom, focus, ..Default::default() });
            assert_eq!(lens(&world), (zoom, focus));
            for slide in [(0.0, 0.0), (0.35, 0.0), (0.0, -0.6)] {
                for (dx, dy) in [(0, 0), (-1, -2), (0, -1), (-1, 0), (1, 1), (-2, -3)] {
                    let tile = (me.0 + dx, me.1 + dy);
                    let (px, py) = screen_at(&world, me, w, h, slide, (tile.0 as f32 + 0.5, tile.1 as f32 + 0.5), 0.0);
                    assert!(px > 0.0 && py > 0.0 && px < w as f32 && py < h as f32, "{zoom} {dx},{dy} off screen at {px},{py}");
                    assert_eq!(pick(&world, me, w, h, slide, px, py), tile, "zoom {zoom} slide {slide:?} {dx},{dy} -> {px},{py}");
                }
            }
            let r = span(&world, (0.0, 0.0)) / flat;
            assert!((r - zoom).abs() < 0.05, "tile drawn {r}x, lens {zoom}x");
        }
        // Off the surface there is no lens.
        world.dim = crate::world::Dimension::Mines;
        assert_eq!(lens(&world), (1.0, (0.0, 0.0)));
    }

    fn pose_of(s: &str) -> Pose {
        match s {
            "hammer" => Pose::Hammer,
            "haul" => Pose::Haul,
            "crouch" => Pose::Crouch,
            "strike" => Pose::Strike,
            "roast" => Pose::Roast,
            "stir" => Pose::Stir,
            "chop" => Pose::Chop,
            "fan" => Pose::Fan,
            _ => Pose::Idle,
        }
    }

    /// FISHCLI_CAMP="shelter,kitchen,storage,built,pose,vessel[,reveal]"
    /// with tiers 0..4, `built` 0..1 of every piece (1 complete), a
    /// pose name and a vessel (none spit pot pan board oven). Hour from
    /// FISHCLI_HOUR, rain from FISHCLI_WET. Writes FISHCLI_DUMP/NAME.ppm
    /// cropped round the camp.
    #[test]
    #[ignore]
    fn dump_camp() {
        let mut world = World::new(0xDEAD_BEEF);
        let at = open_meadow(&world);
        let spec = std::env::var("FISHCLI_CAMP").unwrap_or_else(|_| "3,4,3,1,idle,none".into());
        let v: Vec<&str> = spec.split(',').collect();
        let tier = |i: usize| v.get(i).and_then(|s| s.parse::<u8>().ok()).unwrap_or(1);
        let frac: f32 = v.get(3).and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let pose = pose_of(v.get(4).copied().unwrap_or("idle"));
        let vessel = match v.get(5).copied().unwrap_or("none") {
            "spit" => Vessel::Spit,
            "pot" => Vessel::Pot,
            "pan" => Vessel::Pan,
            "board" => Vessel::Board,
            "oven" => Vessel::Oven,
            _ => Vessel::None,
        };
        let phase: f64 = std::env::var("FISHCLI_PHASE").ok().and_then(|s| s.parse().ok()).unwrap_or(7.25);
        let mut show = Show { at: Some(at), fire: 1.0, pose, work: (phase as f32 * 6.0) % TAU, face: (0.0, -1.0), wind: 0.6, ..Default::default() };
        for p in Part::ALL {
            let t = tier(p.idx());
            let n = p.tier(t).map(|x| x.phases.len()).unwrap_or(0) as u8;
            show.pieces[p.idx()] = PieceShow { tier: t, built: n as f32 * frac, phases: n, busy: if frac < 1.0 { 1.0 } else { 0.0 } };
        }
        if vessel != Vessel::None {
            let reveal = v.get(6).and_then(|s| s.parse::<f32>().ok());
            show.cook = Some(Cook {
                vessel,
                food: [0.86, 0.66, 0.44],
                done: 0.8,
                done2: 0.4,
                turn: 0.4,
                level: 0.6,
                swirl: phase as f32 * 3.0,
                steam: 0.7,
                heat: 0.9,
                drop: Some(([0.40, 0.60, 0.26], 0.5)),
                cuts: 3,
                reveal: reveal.map(|k| ([0.86, 0.56, 0.26], k)),
            });
        }
        // FISHCLI_LENS="zoom,fx,fy,blur": the camp lens, as the app
        // eases it in for building or cooking.
        if let Ok(l) = std::env::var("FISHCLI_LENS") {
            let l: Vec<f32> = l.split(',').filter_map(|v| v.parse().ok()).collect();
            show.zoom = l.first().copied().unwrap_or(1.0);
            show.focus = (l.get(1).copied().unwrap_or(0.0), l.get(2).copied().unwrap_or(0.0));
            show.blur = l.get(3).copied().unwrap_or(0.0);
        }
        world.camp = std::sync::Arc::new(show);
        let hour: f32 = std::env::var("FISHCLI_HOUR").ok().and_then(|s| s.parse().ok()).unwrap_or(13.0);
        let wet: f32 = std::env::var("FISHCLI_WET").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let secs = (hour.rem_euclid(24.0) * 360.0) as u64;
        let (c, a, g) = crate::gametime::sun_light(secs);
        let ch = |c: u8| (255.0 + (c as f32 - 255.0) * a.clamp(0.0, 1.0)) / 255.0 * g.clamp(0.05, 2.0);
        let sun = (ch(c.0), ch(c.1), ch(c.2));
        let (w, h) = (1500, 1000);
        let air = Air { wet, rain: wet * 0.8, ..Air::wind(0.4 + wet * 0.5) };
        // FISHCLI_AWAY=1 stands the player off to the side, to see the
        // pieces whole.
        let me = if std::env::var_os("FISHCLI_AWAY").is_some() { (at.0 + 2, at.1 + 3) } else { at };
        let c = render(&world, me, w, h, sun, hour, phase, air, Marks::default());
        // Crop round the camp centre.
        // Under a lens the eye's point is the frame's centre.
        let (cx, cy) = if world.camp.zoom > 1.0 {
            (w as f32 * 0.5, h as f32 * 0.5)
        } else {
            screen_at(&world, me, w, h, (0.0, 0.0), (at.0 as f32, at.1 as f32), 0.3)
        };
        let crop: Vec<i32> = std::env::var("FISHCLI_CROP").unwrap_or_else(|_| "180,120".into()).split(',').filter_map(|v| v.parse().ok()).collect();
        let (cw, chh) = (crop[0], crop[1]);
        let x0 = (cx as i32 - cw / 2).clamp(0, w - cw);
        let y0 = (cy as i32 - chh / 2).clamp(0, h - chh);
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let name = std::env::var("FISHCLI_NAME").unwrap_or_else(|_| "camp".into());
        let mut out = format!("P6\n{cw} {chh}\n255\n").into_bytes();
        for y in y0..y0 + chh {
            for x in x0..x0 + cw {
                let i = ((y * w + x) * 4) as usize;
                out.extend_from_slice(&c.px[i..i + 3]);
            }
        }
        std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
    }
}
