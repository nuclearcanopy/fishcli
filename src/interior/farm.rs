//! The farm hut: one room under the thatch where a farm's farmers live.
//! A bed and a cot by the far wall, the hearth under the stack, the
//! table, seed sacks and baskets, the good tools, boots by the door,
//! herbs drying from the beam, a churn, and the cat's basket by the fire.

use super::*;
use super::house::spots;

pub fn hut(d: &mut Draft) {
    let r = d.inner();
    let h = d.room(r, Purpose::Hall, FloorMat::Earth);
    let door = d.front();
    let (mx, my) = ((r.0 + r.2) as f32 * 0.5 - 0.5, (r.1 + r.3) as f32 * 0.5 - 0.5);
    // The fire under the stack if the roof has one, else a stove.
    let fire = match d.inp.chimney {
        Some((x, z)) => {
            let c = ((x * SUB as f32 - 1.0).round() as i32, (z * SUB as f32 - 1.0).round() as i32);
            d.hearth(h, (c.0.clamp(r.0, r.2 - 1), c.1.clamp(r.1, r.3 - 1)))
        }
        None => None,
    }
    .or_else(|| d.place_any(Furn::Stove, h, &[Want::Wall(Side::N), Want::FarWall]));
    // `centre` is in tiles; `Want::Near` takes cells.
    let cell = |c: (f32, f32)| (c.0 * SUB as f32 - 0.5, c.1 * SUB as f32 - 0.5);
    let fc = fire.map(|i| cell(d.items[i].centre())).unwrap_or((mx, my));
    // The good tools leaning on a wall, before the beds take them all.
    d.place_any(Furn::FarmTools, h, &[Want::Wall(Side::N), Want::Wall(Side::W), Want::AnyWall]);
    // Beds at the far wall, away from the door.
    d.place_any(Furn::Bed, h, &[Want::Wall(Side::W), Want::FarWall, Want::AnyWall]);
    if d.inp.household != 1 {
        d.place_any(Furn::Cot, h, &[Want::FarWall, Want::AnyWall]);
    }
    // The table in the middle with a bench and a stool to it.
    if let Some(t) = d.place_any(Furn::Table, h, &[Want::Near(mx, my, Side::S), Want::Middle]) {
        let it = d.items[t];
        let (tx, ty) = cell(it.centre());
        d.place_any(Furn::Bench, h, &[Want::Near(tx, ty + 1.5, Side::N), Want::Near(tx, ty - 1.5, Side::S)]);
        d.place(Furn::Stool, h, Want::Near(tx + 2.0, ty, Side::W));
        d.on(Furn::Candle, t, (it.x, it.y));
    }
    d.place(Furn::CatBasket, h, Want::Near(fc.0 + 1.5, fc.1 + 1.0, Side::S));
    d.place(Furn::Boots, h, Want::Near(door.0 as f32 + 1.5, door.1 as f32 - 1.0, Side::S));
    for k in [Furn::Sacks, Furn::Sacks, Furn::Basket, Furn::Churn, Furn::Barrel, Furn::Chest] {
        d.place(k, h, Want::AnyWall);
    }
    d.place(Furn::Herbs, h, Want::FarWall);
    d.place(Furn::Herbs, h, Want::Wall(Side::W));
    d.place(Furn::Lantern, h, Want::WallNear(door.0 as f32, door.1 as f32));
    spots(d);
}
