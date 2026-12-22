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
        _ => masses.push(base),
    }
    if let Some(st) = standing {
        let roll = roof_roll(st, kx, kz);
        for m in masses.iter_mut() {
            roll.apply(m);
        }
    }
    let m0 = masses[0];
    let chimney = masses.iter().find_map(|m| chimney_spot(m, kx + m.salt, kz + m.salt * 7));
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
