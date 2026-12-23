//! The parts of a house's exterior its interior has to agree with: wall
//! colour and height, where the chimney stands and which bays have a
//! window. Worked out with the building pass's own masses and rolls
//! (`roof_roll`, `chimney_spot`), so the hearth inside sits under the
//! stack outside.
//!
//! Only the kinds with an interior designer that need it are mirrored
//! here: the plain houses. A designer for another kind either adds its
//! masses below, copied from the building pass, or does without.

use super::*;
use crate::interior::Side;
use crate::world::Build;

/// What the inside of a house takes from its outside. Plan-local tile
/// coordinates: x east and z south of the building's north-west corner.
#[derive(Clone, Debug)]
pub(crate) struct Shell {
    /// Wall head above the floor.
    pub eave: f32,
    /// The string course between storeys, above the floor.
    pub band: Option<f32>,
    pub wall: [f32; 3],
    /// Sawn boards rather than masonry.
    pub timber: bool,
    pub chimney: Option<(f32, f32)>,
    /// Each window as the face it is in and the footprint tile it
    /// belongs to.
    pub windows: Vec<(Side, (i32, i32))>,
    /// Brick of the chimney stack, which the breast inside is built of.
    pub brick: [f32; 3],
}

pub(crate) fn shell(b: &Build, stilt: bool) -> Shell {
    let (kx, kz) = (b.x0, b.y0);
    let (w, h) = (b.w(), b.h());
    let (bw, bd) = (w as f32, h as f32);
    let stone = jit([0.60, 0.55, 0.47], kx, kz, 0x9101, 0.07);
    let plank = jit([0.47, 0.33, 0.21], kx, kz, 0x9102, 0.07);
    let daub = jit([0.52, 0.44, 0.33], kx, kz, 0x9109, 0.09);
    let base = Mass {
        r: (0.0, 0.0, bw, bd),
        tr: (0, 0, w - 1, h - 1),
        floor: 0.0,
        foot: 0.0,
        eave: 1.48,
        roof: Roof::Pitch { along_x: bw >= bd, slope: 0.66, over: 0.26 },
        open: Open::Tiles,
        wall: stone,
        roofc: [0.0; 3],
        skin: Skin::Tile,
        timber: false,
        band: None,
        stack: true,
        salt: 0,
    };
    let mut masses: Vec<Mass> = Vec::new();
    let standing = match b.kind {
        BuildKind::DirtHut => Some(0),
        BuildKind::Cottage | BuildKind::LHouse | BuildKind::FishersHut => Some(if stilt { 0 } else { 1 }),
        BuildKind::TwoStorey | BuildKind::Tavern => Some(2),
        BuildKind::Warehouse | BuildKind::Boathouse => Some(3),
        _ => None,
    };
    match b.kind {
        BuildKind::Cottage | BuildKind::FishersHut => masses.push(Mass {
            eave: if stilt { 1.34 } else { 1.48 },
            wall: if stilt { plank } else { stone },
            timber: stilt,
            stack: !stilt,
            roof: Roof::Pitch { along_x: bw >= bd, slope: if stilt { 0.78 } else { 0.66 }, over: 0.26 },
            ..base
        }),
        BuildKind::DirtHut => masses.push(Mass {
            eave: 1.12,
            wall: daub,
            stack: false,
            open: Open::Door,
            roof: Roof::Pitch { along_x: bw >= bd, slope: 0.92, over: 0.38 },
            ..base
        }),
        BuildKind::TwoStorey => masses.push(Mass {
            eave: 2.42,
            band: Some(1.28),
            roof: Roof::Pitch { along_x: bw >= bd, slope: 0.92, over: 0.24 },
            ..base
        }),
        BuildKind::LHouse => {
            let (nx0, _, nx1, ny1) = crate::world::l_notch(b).unwrap_or((0, 0, 0, 0));
            let west = nx0 == 0;
            let (sx0, sx1) = if west { ((nx1 + 1) as f32, bw) } else { (0.0, nx0 as f32) };
            let foot_z = (ny1 + 1) as f32;
            masses.push(Mass {
                r: (sx0, 0.0, sx1, bd),
                tr: (sx0 as i32, 0, sx1 as i32 - 1, h - 1),
                roof: Roof::Pitch { along_x: false, slope: 0.70, over: 0.24 },
                ..base
            });
            let (fx0, fx1) = if west { (0.0, sx0) } else { (sx1, bw) };
            masses.push(Mass {
                r: (fx0, foot_z, fx1, bd),
                tr: (fx0 as i32, foot_z as i32, fx1 as i32 - 1, h - 1),
                roof: Roof::Pitch { along_x: true, slope: 0.70, over: 0.24 },
                stack: false,
                salt: 1,
                ..base
            });
        }
        // ---- sacred ----
        // The nave is the mass whose wall the inside stands to; the plan
        // itself (tower, chancel, porch) is `church` below.
        BuildKind::Church => {
            let ch = church(b);
            masses.push(Mass { r: ch.nave, eave: ch.nave_eave, wall: jit([0.66, 0.65, 0.61], kx, kz, 0x910A, 0.05), stack: false, open: Open::Lancet, ..base });
        }
        // A plinth under a canopy on four posts: the "wall" is the
        // plinth's kerb and the eave the canopy's.
        BuildKind::Shrine => masses.push(Mass { eave: 1.72, wall: [0.60, 0.57, 0.51], stack: false, open: Open::Door, ..base }),
        // ---- end sacred ----
        // ---- civic and roman ----
        // Copied from the building pass. Only the masses that carry
        // windows matter for a Roman house: its side ranges are blind.
        BuildKind::Roman => {
            let low = 0.92;
            let rp = Roof::Pitch { along_x: true, slope: 0.44, over: 0.22 };
            masses.push(Mass { r: (0.0, 0.0, bw, 2.0), tr: (0, 0, w - 1, 1), eave: low + 0.76, roof: rp, stack: false, ..base });
            masses.push(Mass { r: (0.0, bd - 1.0, bw, bd), tr: (0, h - 1, w - 1, h - 1), eave: low, roof: rp, stack: false, salt: 1, ..base });
        }
        BuildKind::Warehouse => masses.push(Mass {
            eave: 1.94,
            wall: plank,
            timber: true,
            open: Open::Cart,
            stack: false,
            roof: Roof::Pitch { along_x: bw >= bd, slope: 0.56, over: 0.30 },
            ..base
        }),
        BuildKind::Boathouse => masses.push(Mass {
            eave: 1.62,
            wall: plank,
            timber: true,
            open: Open::Blind,
            stack: false,
            roof: Roof::Pitch { along_x: bw >= bd, slope: 0.72, over: 0.28 },
            ..base
        }),
        BuildKind::Prison => masses.push(Mass {
            eave: 2.64,
            band: Some(1.52),
            wall: [stone[0] * 0.86, stone[1] * 0.88, stone[2] * 0.92],
            open: Open::Slits,
            stack: false,
            roof: Roof::Hip { slope: 0.34, over: 0.14 },
            ..base
        }),
        // The towers' ground floors: the room stops at the first floor's
        // joists, well under the tower's head.
        BuildKind::Watchtower => masses.push(Mass {
            eave: 4.0,
            band: Some(1.52),
            wall: [stone[0] * 0.92, stone[1] * 0.94, stone[2] * 0.98],
            open: Open::Slits,
            stack: false,
            roof: Roof::Bare,
            ..base
        }),
        BuildKind::Lighthouse => masses.push(Mass {
            eave: 5.1,
            band: Some(1.52),
            wall: [0.80, 0.78, 0.74],
            open: Open::Blind,
            stack: false,
            roof: Roof::Bare,
            ..base
        }),
        // ---- trade ----
        // The smithy: brick to a flat deck. Its stack is the forge's,
        // placed below rather than rolled.
        BuildKind::Blacksmith => masses.push(Mass {
            eave: 1.86,
            wall: jit([0.52, 0.31, 0.25], kx, kz, 0x910B, 0.07),
            roof: Roof::Flat { parapet: 0.30 },
            stack: false,
            ..base
        }),
        // The tavern: a stone ground floor under a jettied timber
        // storey, whose roof carries the chimney. Only the ground
        // floor's windows are the taproom's.
        BuildKind::Tavern => {
            masses.push(Mass {
                eave: 1.44,
                band: Some(1.34),
                wall: [stone[0] * 0.94, stone[1] * 0.92, stone[2] * 0.9],
                roof: Roof::Bare,
                stack: false,
                ..base
            });
            masses.push(Mass {
                r: (0.0, 0.0, bw + 0.24, bd + 0.24),
                floor: 1.40,
                eave: 2.74,
                wall: plank,
                timber: true,
                band: Some(1.42),
                salt: 1,
                open: Open::Blind,
                roof: Roof::Pitch { along_x: bw >= bd, slope: 0.80, over: 0.26 },
                ..base
            });
        }
        // The mill: a round stone tower with no windows at the meal
        // floor, its first floor joists overhead.
        BuildKind::Mill => masses.push(Mass {
            eave: 1.92,
            band: Some(1.82),
            stack: false,
            open: Open::Blind,
            ..base
        }),
        // ---- end trade ----
        // ---- fishing trade ----
        // The rod shop: built like the tavern, a stone shop floor under a
        // jettied timber storey. The school: one tall limewashed hall.
        BuildKind::RodShop => {
            masses.push(Mass { eave: 1.40, wall: [stone[0] * 0.96, stone[1] * 0.94, stone[2] * 0.92], roof: Roof::Bare, stack: false, ..base });
            masses.push(Mass {
                r: (0.0, 0.0, bw + 0.22, bd + 0.22),
                floor: 1.36,
                foot: 1.22,
                eave: 2.56,
                wall: plank,
                timber: true,
                band: Some(1.38),
                salt: 1,
                open: Open::Blind,
                roof: Roof::Pitch { along_x: bw >= bd, slope: 0.78, over: 0.28 },
                ..base
            });
        }
        BuildKind::FishingSchool => masses.push(Mass {
            eave: 1.90,
            wall: jit([0.74, 0.73, 0.68], kx, kz, 0x910E, 0.04),
            band: Some(1.12),
            stack: false,
            roof: Roof::Hip { slope: 0.74, over: 0.30 },
            ..base
        }),
        _ => masses.push(base),
    }
    if let Some(st) = standing {
        let roll = roof_roll(st, kx, kz);
        for m in masses.iter_mut() {
            roll.apply(m);
        }
    }
    let m0 = masses[0];
    let mut chimney = masses.iter().find_map(|m| chimney_spot(m, kx + m.salt, kz + m.salt * 7));
    // ---- trade ----
    if b.kind == BuildKind::Blacksmith {
        // The forge stack, where the building pass stands it.
        chimney = Some((bw * 0.28, bd * 0.32));
    }
    // ---- end trade ----
    let mut windows = Vec::new();
    for m in &masses {
        if m.open != Open::Tiles {
            continue;
        }
        let (kx, kz) = (kx + m.salt, kz + m.salt * 7);
        let (tx0, tz0, tx1, tz1) = m.tr;
        let door = (b.door.0 - b.x0, b.door.1 - b.y0);
        // The two faces the camera sees, as the wall builder rolls them.
        for k in 0..(tx1 - tx0 + 1).min(8) {
            let t = (tx0 + k, tz1);
            if t != door && r01(kx * 5 + k, kz * 5, 0x9122) < 0.70 {
                windows.push((Side::S, t));
            }
        }
        for k in 0..(tz1 - tz0 + 1).min(8) {
            let t = (tx1, tz0 + k);
            if t != door && r01(kx * 5 + k, kz * 5 + 1, 0x9122) < 0.70 {
                windows.push((Side::E, t));
            }
        }
        // And the two facing away, as their light at night rolls them.
        for k in 0..(tz1 - tz0 + 1).clamp(1, 8) {
            let t = (tx0, tz0 + k);
            if t != door && r01(kx * 5 + k, kz * 5 + 3, 0x9122) < 0.70 {
                windows.push((Side::W, t));
            }
        }
        for k in 0..(tx1 - tx0 + 1).clamp(1, 8) {
            let t = (tx0 + k, tz0);
            if t != door && r01(kx * 5 + k, kz * 5 + 2, 0x9122) < 0.70 {
                windows.push((Side::N, t));
            }
        }
    }
    Shell {
        eave: m0.eave,
        band: m0.band,
        wall: m0.wall,
        timber: m0.timber,
        chimney,
        windows,
        brick: jit([0.44, 0.33, 0.28], kx, kz, 0x7202, 0.10),
    }
}

// ---- sacred -----------------------------------------------------------

/// A church's masses as the building pass lays them out (`church_plan`),
/// in plan-local tiles, so the inside has the same tower, nave, chancel
/// and porch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Church {
    pub nave: (f32, f32, f32, f32),
    pub chancel: Option<(f32, f32, f32, f32)>,
    pub porch: Option<(f32, f32, f32, f32)>,
    pub tower: (f32, f32, f32, f32),
    /// The nave runs along x.
    pub along: bool,
    pub nave_eave: f32,
}

pub(crate) fn church(b: &Build) -> Church {
    let (bw, bd) = (b.w() as f32, b.h() as f32);
    let door = ((b.door.0 - b.x0) as f32 + 0.5, (b.door.1 - b.y0) as f32 + 0.5);
    let cp = church_plan((0.0, 0.0, bw, bd), 0.0, b.var, door);
    Church { nave: cp.nave, chancel: cp.chancel, porch: cp.porch, tower: cp.tower, along: cp.along, nave_eave: cp.nave_eave }
}

/// Lancets of a church, as the wall builder puts them: one in every
/// tile bay of each face of the nave and the chancel. Each is the face
/// and the point along it (plan-local tiles) at the bay's middle.
pub(crate) fn lancets(b: &Build) -> Vec<(Side, (f32, f32))> {
    let ch = church(b);
    let mut out = Vec::new();
    let (w, h) = (b.w(), b.h());
    let tr = |r: (f32, f32, f32, f32)| {
        let c = |a: f32, hi: i32| (a.floor() as i32).clamp(0, hi);
        (c(r.0 + 0.001, w - 1), c(r.1 + 0.001, h - 1), c(r.2 - 0.001, w - 1), c(r.3 - 0.001, h - 1))
    };
    for r in [Some(ch.nave), ch.chancel].into_iter().flatten() {
        let (tx0, tz0, tx1, tz1) = tr(r);
        let nx = (tx1 - tx0 + 1).clamp(1, 8);
        let nz = (tz1 - tz0 + 1).clamp(1, 8);
        for k in 0..nx {
            let u = r.0 + (r.2 - r.0) * (k as f32 + 0.5) / nx as f32;
            out.push((Side::N, (u, r.1)));
            out.push((Side::S, (u, r.3)));
        }
        for k in 0..nz {
            let v = r.1 + (r.3 - r.1) * (k as f32 + 0.5) / nz as f32;
            out.push((Side::W, (r.0, v)));
            out.push((Side::E, (r.2, v)));
        }
    }
    out
}
// ---- end sacred ---------------------------------------------------------
