//! Mines lighting. See docs/context/mine-lighting.md.

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::world::{Dimension, Tile, World};

    fn mines() -> World {
        let mut w = World::new(0xDEAD_BEEF);
        w.dim = Dimension::Mines;
        w
    }

    /// A floor cell with a mix of rock and passage round it.
    fn spot(w: &World, near: (i32, i32)) -> (i32, i32) {
        let wall = |x, y| matches!(w.get(x, y), Tile::CaveWall | Tile::OreRock | Tile::Stalactite);
        (0..60i32)
            .flat_map(|r| (-r..=r).flat_map(move |i| [(near.0 + i, near.1 - r), (near.0 + i, near.1 + r), (near.0 - r, near.1 + i), (near.0 + r, near.1 + i)]))
            .find(|&(x, y)| {
                w.get(x, y) == Tile::CaveFloor && {
                    let n = (-4..=4).flat_map(|j| (-4..=4).map(move |i| (i, j))).filter(|&(i, j)| wall(x + i, y + j)).count();
                    (28..=45).contains(&n)
                }
            })
            .expect("a mixed patch of mine")
    }

    fn ppm(path: &str, w: i32, h: i32, px: &[u8]) {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in px.chunks_exact(4) {
            out.extend_from_slice(&p[..3]);
        }
        std::fs::write(path, out).unwrap();
    }

    /// Stills of a mine gallery: `FISHCLI_DUMP/mine-light-<k>.ppm`.
    #[test]
    #[ignore]
    fn dump_mine_light() {
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let w = mines();
        let (sw, sh) = (1500, 1000);
        for (k, near) in [(0, (40, 30)), (1, (-60, 80)), (2, (120, -50))] {
            let me = spot(&w, near);
            println!("mine-light-{k} at {me:?}");
            let c = render(&w, me, sw, sh, (1.0, 1.0, 1.0), 13.0, 40.0 + k as f64 * 3.0, Air::wind(0.2), Marks::default());
            ppm(&format!("{dir}/mine-light-{k}.ppm"), sw, sh, &c.px);
        }
    }

    /// Mean frame time in the Mines, after warm-up. Run in release with
    /// `--ignored --nocapture bench_mine_light`.
    #[test]
    #[ignore]
    fn bench_mine_light() {
        let w = mines();
        let (sw, sh) = (2560, 1600);
        let me = spot(&w, (40, 30));
        let mut px = vec![0u8; (sw * sh * 4) as usize];
        let mut total = 0.0;
        let n = 40;
        for i in 0..n + 10 {
            let t0 = std::time::Instant::now();
            render_into(&mut px, &w, me, sw, sh, (1.0, 1.0, 1.0), 13.0, i as f64 * 0.37, Air::wind(0.2), Marks::default());
            if i >= 10 {
                total += t0.elapsed().as_secs_f64() * 1000.0;
            }
        }
        println!("mines {sw}x{sh}: {:.2} ms/frame over {n}", total / n as f64);
    }
}
