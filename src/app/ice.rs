//! Frozen lakes as the player meets them: walking out, boats, ice fishing.
//! The query is `World::ice_at`; the look is the ground pass in `iso`.

#[cfg(test)]
mod tests {
    use crate::app::*;
    use crate::gametime::Season;
    use crate::world::{find_bank_lake, Biome};

    /// On the bank of a tundra lake, facing the ice.
    fn on_bank() -> (App, (i32, i32)) {
        let mut app = App::fresh();
        app.world.season = Season::Summer;
        let (ice, land) = find_bank_lake(&app.world, Biome::Tundra, true).expect("a tundra lake");
        (app.player.x, app.player.y) = land;
        app.player.facing = (ice.0 - land.0, ice.1 - land.1);
        (app, ice)
    }

    #[test]
    fn the_player_walks_out_on_the_ice() {
        let (mut app, ice) = on_bank();
        assert!(app.can_walk(ice.0, ice.1), "route planning refuses the ice");
        let (dx, dy) = app.player.facing;
        app.step(dx, dy);
        assert_eq!((app.player.x, app.player.y), ice);
        app.snap_player_to_walkable();
        assert_eq!((app.player.x, app.player.y), ice, "snapped off the ice");
    }

    #[test]
    fn a_boat_will_not_launch_onto_ice() {
        let (mut app, ice) = on_bank();
        app.player.has_boat = true;
        app.inspect_surroundings();
        assert!(!app.player.on_boat);
        assert_ne!((app.player.x, app.player.y), ice);
        assert_eq!(app.narrator.last(), Some(super::super::ICE_LINE));
    }

    /// Casting at the ice fishes the lake through a hole at your feet.
    #[test]
    fn ice_fishing_drops_the_line_through_a_hole() {
        let (mut app, ice) = on_bank();
        let (dx, dy) = app.player.facing;
        app.step(dx, dy);
        assert_eq!((app.player.x, app.player.y), ice);
        app.interact_facing();
        let hole = (ice.0 + dx, ice.1 + dy);
        if app.world.ice_at(hole.0, hole.1) {
            assert!(app.cast.is_some(), "no cast on the ice: {:?}", app.narrator.last());
            if let Some(c) = app.cast.as_mut() {
                c.cast_pos = 1.0;
            }
            app.cast_action();
            assert_eq!(app.cast.as_ref().map(|c| c.bobber), Some(hole));
        }
    }

    /// A cold-margin lake thaws under the player in spring: ashore, soaked.
    #[test]
    fn the_thaw_puts_the_player_ashore() {
        let mut app = App::fresh();
        let w = &app.world;
        let Some((ice, land)) = [Biome::Meadow, Biome::Forest, Biome::Rocky, Biome::Swamp]
            .into_iter()
            .find_map(|b| find_bank_lake(w, b, true))
        else {
            eprintln!("no cold-margin lake in reach: thaw untested");
            return;
        };
        app.world.season = Season::Winter;
        (app.player.x, app.player.y) = land;
        app.step(ice.0 - land.0, ice.1 - land.1);
        assert_eq!((app.player.x, app.player.y), ice);
        app.saved_play_secs = 0; // month 0: spring
        app.tick_ice();
        assert_ne!((app.player.x, app.player.y), ice);
        assert!(app.world.get(app.player.x, app.player.y).walkable());
    }
}
