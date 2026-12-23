//! The farmers, published with everybody else on `World::people`.
//!
//! Nothing is stepped or saved: where a farmer is and what he is doing
//! is `farms::life::farmer_at` of the farm clock. This only finds the
//! farms round the player and dresses each pose as a `Walker`.

use crate::farms::{self, life, Farm};
use crate::wayfarer::{Kind, Walker};
use crate::world::{Dimension, World};
use std::cell::RefCell;
use std::sync::Arc;

/// How far round the player farmers are put out, in tiles. Past what
/// the renderer draws, as `wayfarer::REACH`.
pub const REACH: i32 = 56;
/// The farm list is gathered again when the player crosses a block
/// this many tiles across.
const BLOCK: i32 = 24;

thread_local! {
    static NEAR: RefCell<Option<((i32, i32, u32), Vec<Arc<Farm>>)>> = const { RefCell::new(None) };
}

/// The farms whose ground is within `REACH` of `me`.
pub fn farms_round(me: (i32, i32), seed: u32) -> Vec<Arc<Farm>> {
    let key = (me.0.div_euclid(BLOCK), me.1.div_euclid(BLOCK), seed);
    NEAR.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((k, v)) = c.as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let _sp = crate::spike::scope("farms round", 2.0);
        let (cx, cy) = (key.0 * BLOCK + BLOCK / 2, key.1 * BLOCK + BLOCK / 2);
        let r = REACH + BLOCK;
        let v = if cy - r > 0 { Vec::new() } else { farms::farms_in(cx - r, cy - r, cx + r, cy + r, seed) };
        *c = Some((key, v.clone()));
        v
    })
}

/// Who farmer `k` of `farm` is, as a party: high bits set so no
/// traveller or villager shares it.
pub fn who(farm: &Farm, k: u8) -> u64 {
    let h = crate::world::hash2(farm.town.0, farm.town.1, 0xFA12_3E00 ^ k as u32) as u64;
    0xFA00_0000_0000_0000 | h << 8 | k as u64
}

/// The farm and the farmer index behind a party, if it is a farmer.
pub fn farm_of(world: &World, w: &Walker) -> Option<(Arc<Farm>, u8)> {
    if w.kind != Kind::Farmer {
        return None;
    }
    let k = (w.who & 0xFF) as u8;
    farms_round(w.tile, world.seed).into_iter().find(|f| who(f, k) == w.who).map(|f| (f, k))
}

/// Every farmer out of doors near `me` at the world's farm clock.
pub fn around(world: &World, me: (i32, i32)) -> Vec<Walker> {
    if world.dim != Dimension::Surface {
        return Vec::new();
    }
    let t = world.farm_clock;
    let mut out = Vec::new();
    for f in farms_round(me, world.seed) {
        for k in 0..f.farmers {
            let Some(p) = life::farmer_at(&f, k, t, world.seed) else { continue };
            if (p.tile.0 - me.0).abs() > REACH || (p.tile.1 - me.1).abs() > REACH {
                continue;
            }
            out.push(Walker {
                who: who(&f, k),
                fig: 0,
                kind: Kind::Farmer,
                tile: p.tile,
                pos: p.pos,
                face: p.face,
                walked: p.walked,
                moving: p.moving,
                home: Some(f.hut.door),
                chore: life::chore(p.act, p.gear),
            });
        }
    }
    out
}

/// The farmers in the hut whose door is `door` at the world's farm
/// clock, for the hut's interior: whoever `farmer_at` has indoors, and
/// asleep in the small hours. Dressed as `around` dresses them.
pub fn at_home(world: &World, door: (i32, i32)) -> Vec<(Walker, bool)> {
    let Some(f) = farms::farm_at(door.0, door.1, world.seed).filter(|f| f.hut.door == door) else {
        return Vec::new();
    };
    let t = world.farm_clock;
    let hour = (t.rem_euclid(life::DAY) / 60.0) as f32;
    let asleep = !(5.5..21.0).contains(&hour);
    (0..f.farmers)
        .filter(|&k| life::farmer_at(&f, k, t, world.seed).is_none())
        .map(|k| {
            let w = Walker {
                who: who(&f, k),
                fig: 0,
                kind: Kind::Farmer,
                tile: (door.0, door.1 + 1),
                pos: (door.0 as f32 + 0.5, door.1 as f32 + 1.5),
                face: (0.0, 1.0),
                walked: 0.0,
                moving: false,
                home: Some(door),
                chore: 0,
            };
            (w, asleep)
        })
        .collect()
}
