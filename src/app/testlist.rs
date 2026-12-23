//! The playtest checklist: a rail on the right of the world view listing
//! what was added and not yet tried, with what to look for. Ticks are
//! kept beside the save, not in it.
//!
//! F9 hides or shows it, F7/F8 or the wheel move, F10 or a click on an
//! entry's own line ticks. F11 or a click on the `[go]` line runs the
//! entry's test jump (`testjump`); Shift+F11 goes back.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::theme;

/// (id, section, what to try, what to look for). Ids are what the tick
/// file stores, so reword freely but never reuse one.
const ITEMS: &[(&str, &str, &str, &str)] = &[
    ("ppl-look", "People", "New chibi people", "Big heads, small bodies, eyes when facing you. Do they read well at normal zoom? Too boxy?"),
    ("ppl-dress", "People", "Dress by trade", "Smith apron, cook toque, miner helm and pick, guards in helm and tabard, merchants with packs. Hats and hair varied?"),
    ("ppl-me", "People", "Your own figure", "Red coat, teal bucket hat, mustard scarf, pack. Easy to pick out of a crowd?"),
    ("ppl-walk", "People", "Calm walk", "Walk on grass, on a road and indoors: about two strides a second, no bob, no shimmer, legs ease in and out at start and stop. Still vibrating anywhere?"),
    ("ppl-click", "People", "Click people to talk", "Villagers, guards, named NPCs: does a click land on the new shape and open talk?"),
    ("ppl-homes", "People", "Villagers live in houses", "3 to 4 per house at most, out by day, home at night. Any crowd standing about with nothing to do?"),
    ("ppl-road", "People", "Travellers on roads", "Merchants and others walking the roads and crossing bridges, not loitering. Click one: trinkets, trades, shop menu."),
    ("in-enter", "Interiors", "Walk into a house", "Cottage, L-house, two-storey, dirt hut, fisher hut. No teleport: roof lifts, camera zooms, outside blurs. Any hitch or snap?"),
    ("in-move", "Interiors", "Move about inside", "Keys and clicks, a third of a tile a step. Walls and furniture block. Can you get stuck? Is leaving by the door smooth?"),
    ("in-design", "Interiors", "Rooms and furniture", "Kitchen with hearth, bedroom, pantry, stairs. Floors and walls match the outside? Too sparse? Anything floating or clipped?"),
    ("in-use", "Interiors", "Inspect and use", "x inspects and f uses furniture; clicking a piece walks you beside it."),
    ("in-folk", "Interiors", "People at home", "Household indoors: in bed at night, at the table at mealtimes, by the hearth otherwise. Click to talk."),
    ("in-night", "Interiors", "Inside at night", "Candles, lanterns and the fire should light the room. Too dark, too flat?"),
    ("in-blur", "Interiors", "The blurred outside", "Is the dither blur heavy enough, and the zoom about right? Other houses' doors still say nobody answers (in progress)."),
    ("in-church", "Interiors", "Inside a church", "Pews, aisle runner, altar, pulpit, font, bell ropes in the tower, coloured window light. Pipe organ in towns of 14+ buildings, harmonium from 6. Priest and a congregation at 8 to 10."),
    ("in-shrine", "Interiors", "Inside a shrine", "Open pavilion: idol, offering table, incense, mat, bell, votive tablets. Does it read as a shrine?"),
    ("in-roman", "Interiors", "Inside a Roman house", "Rooms round an open court with a pool: couches round a little table on a mosaic, a kitchen with the household shrine, a bedroom of couch beds, side passages of amphorae. Can you see into the court? Passages only one cell wide."),
    ("in-warehouse", "Interiors", "Inside a warehouse", "Wide cart door, a cart inside it, aisles of crates, casks and sacks, racks to the rafters, a hoist, the tally desk. Can you walk every aisle?"),
    ("in-boathouse", "Interiors", "Inside a boathouse", "Boat on the floor aimed at the open end, oars and sail on the walls, nets, workbench, tar pot. Known rough: sparse and brown, the open end hard to read from inside."),
    ("in-prison", "Interiors", "Inside a prison", "Guard room, an office with keys and weapons in bigger ones, barred cells with cot, bucket and chains. Two guards, one asleep at night: are they drawn and seated? Staff never checked in the game."),
    ("in-tower", "Interiors", "Inside a watchtower", "Small stone room: ladder up, weapon rack, cot, brazier, arrows, slits. A watchman should be there. Room may be a little bigger than the tower outside."),
    ("in-lighthouse", "Interiors", "Inside a lighthouse", "Round room, spiral stair, oil casks, keeper's bunk and desk with the log. The keeper sleeps by day (9 to 15). Furniture sits on a grid inside the round wall: any gaps or clipping?"),
    ("in-house-vary", "Interiors", "Houses differ", "Cottages, L-houses and two-storeys each have four layouts (open hall, back bedroom, store room, parlour, study, downstairs bedroom). Bigger towns are richer: clocks, books, pictures; small ones get pallets and shelves. Do neighbours look different?"),
    ("in-house-dress", "Interiors", "Lived-in clutter", "Coats on pegs and boots by the door, firewood and a settle by the fire, things left on tables, cradles and toys in big families. Anything floating or on the wrong wall?"),
    // ---- trade ----
    ("in-smithy", "Interiors", "Inside a smithy", "Forge glowing under the outside stack, bellows, anvil on a stump, quench, tool rack, vise, grindstone, coal, bar stock, finished work, apron, counter by the door. Smith hammers at the anvil 7 to 19, a striker at the bellows. At night the forge should light the room. Known rough: bellows read as a dark box."),
    ("in-tavern", "Interiors", "Inside a tavern", "Every tavern door now walks in. Bar with casks and bottles behind (L-shaped when the hearth splits the back wall), spit hearth, tables, fiddler's corner, darts, pike trophy, cellar hatch, kitchen. Use the bar or talk to the keeper: the rod shop opens, as the old door did. Patrons fill up in the evening. Known rough: drinkers on stools hide the bar."),
    ("in-mill", "Interiors", "Inside a mill", "Round meal floor: millstones with hoppers, the shaft and spur wheel turning, sack hoist and trap, ladder, scales, bolter, desk with a ledger, flour on the floor. The miller (blue smock) at the stones, at his desk at noon and after 17. Known rough: gearing not synced to the sails; plot corners outside the plinth show bare ground."),
    // ---- end trade ----
    // ---- fishing trade ----
    ("in-rodshop", "Interiors", "Inside the rod shop", "The rod shop walks in now. Counter across the back with the shopkeeper (green apron) behind it and tackle shelved to the ceiling, rods racked up the west wall, a glass case of lures, the pike trophy, a bench by the door. Talk to him or use the counter, a rack or the case: the rod shop menu opens, and closing it keeps you inside. At night the counter still serves."),
    ("in-school", "Interiors", "Inside the fishing school", "The school walks in now. Teacher behind his desk under a chalked blackboard (knots or a cast), benches of pupils 9 to 16, a casting tank with rings, rod racks, the knot board. Talk to the teacher or use the desk, board or knot board: the school menu opens and closing it keeps you inside."),
    ("in-sense", "Interiors", "Things where they belong", "Coat pegs and boots only by the front door, never in a bedroom. Nothing hung over a bed, a fire or a tall cupboard, or on a window. Firewood by the fire, washstands in bedrooms, cradles not in the kitchen. Anything still silly?"),
    ("in-floors", "Interiors", "Calm floors", "Boards are long planks with thin seams, flagstones big slabs with mortar lines, brick in a running bond, earth softly mottled. No dotted grid or speckle, day and night?"),
    ("in-lights", "Interiors", "Lamps and sill plants", "Lanterns and candles glow warm from dusk, with light on the wall; sill plants are small pots of green, a couple a room. Any pink or flat bright rectangles left?"),
    ("in-highlight", "Interiors", "What you are pointing at", "Indoors the piece or person under the mouse is outlined grey, the cell a click walks to is ringed, and what x and f would act on is outlined yellow. Does it follow the mouse without lag in kitty? Never tried in a live terminal."),
    ("rd-sparse", "Roads", "Fewer roads", "The screen should no longer be flooded with roads. Too few now? Any settlement cut off?"),
    ("rd-follow", "Roads", "Road following", "Stand on a road, click far along it: you should keep to the road. Any snap back of the view when re-clicking?"),
    ("rd-speed", "Roads", "Road speed boost", "A small boost on roads (about 15%). Noticeable, too much, too little?"),
    ("rd-lake", "Roads", "Lake villages reachable", "A causeway of planks should lead out to every lake village. Walk one."),
    ("rd-dry", "Roads", "Roads keep off the water", "No road half in a lake or river, none crossing water without a bridge, a strip of grass between road and shore. Roads come onto bridges in line, no right-angle turn at the end, no stray stub beside them. Any notch where two roads meet?"),
    ("rd-walk-centre", "Roads", "Walk down the middle", "Click far along a road, straight, diagonal and round a bend, and through a fork: you should walk the crown, not the edge, with no zig-zag on a diagonal, facing along the road. Joining and leaving the road should ease, not jump. Any camera jitter?"),
    ("w-pyramid", "World", "The pyramid", "Even courses all the way up and a gold capstone. Nearest: 1207,-1011."),
    ("w-rare", "World", "Rare mines and portals", "You should walk a long way between them. Are mines now too rare?"),
    ("w-apart", "World", "Structures keep apart", "No two wells (or mines, portals) near each other."),
    ("w-church", "World", "One church per town", "Never two churches, never several shrines in a hamlet."),
    ("w-dry", "World", "No water inside villages", "No lake or pond inside a land village, no water house on dry streets."),
    ("w-roofs", "World", "Roofs one colour", "No two-toned roofs at the bend. Domes may now look like bell-curved hips: acceptable?"),
    ("w-tundra", "World", "The tundra", "Snowy stands of trees, cairns, ice, reindeer and foxes. Still empty or ugly anywhere?"),
    ("w-shore", "World", "Smooth shores", "Lake and sea edges should curve and slope gently down to the water; rivers should have a clean vertical bank, no stair steps. Docks and bridge ends still meet the bank?"),
    ("w-mill", "World", "Windmill pop-in", "Buildings and their shadows should slide on screen without a flicker. Sails may still shimmer a little."),
    ("w-bridge-style", "World", "Bridges look like their village", "Hamlet: log planks on poles. Palisade town: braced, railed timber (truss if long). Stone town: rubble arch. Castle town: arches, lamps, statues, toll booth. Lake village: plank walk on piles. Far from anyone: plain timber. Desert: stone slabs. Each by day and night."),
    ("w-fence-join", "World", "Fences join up", "Roadside rail fences: one unbroken line post to post, even on slopes and bends? Hamlet palisades by day: no bright window-like patches along the middle of a run."),
    ("an-shadow", "Animals", "Animal shadows", "Every animal casts one by day, flying birds a displaced one, none at night."),
    ("an-birds", "Animals", "High birds", "The V of birds should cross the world at a steady speed whichever way you walk."),
    ("an-pop", "Animals", "No popping in or out", "Rabbits bolt down holes, deer and foxes run off and walk back, flocks fly away and return. Anything still blinking?"),
    ("c-craft", "Camping", "Craft the camp set", "At a village kitchen (the cooking pot): 150$V, 12 wood, 6 pebbles. c opens the camp menu anywhere."),
    ("c-place", "Camping", "Pitch a camp in the wild", "At least 24 tiles from any settlement, on dry open ground. Is each refusal reason clear?"),
    ("c-build", "Camping", "Build by tapping A, S, D", "Tap in rhythm: steady taps speed him up, stopping slows him to a halt, holding the key is mediocre. Does the pace feel right? Is the HUD readable?"),
    ("c-pack", "Camping", "Pack the camp up", "Same in reverse and quicker. A half-built piece should stay half-built if you walk off."),
    ("c-sleep", "Camping", "Sleep and weather", "Hay bed in fair weather only, tent in rain, reinforced tent in storms. A storm above your tier douses the fire."),
    ("c-pds", "Camping", "P.D.S. storage", "Pouch, barrel, chest. Contents travel with the packed camp and only open when it is set up."),
    ("c-up", "Camping", "Upgrade the parts", "Bought from the camp menu while that part is packed. Are the prices fair?"),
    ("c-look", "Camping", "How the camp looks", "Tent, fire glow at night, pot, chest. Small on screen: is it cosy or too tiny to read?"),
    ("c-zoom", "Camping", "Camera zooms in on a build", "Building or packing eases the camera in on that piece; Esc or finishing eases it back out. Smooth? Do clicks still land on the tile under the pointer?"),
    ("k-roast", "Cooking", "Roast a fish at the fire", "Turn it, lift it before it burns, fan the fire. Satisfying?"),
    ("k-chop", "Cooking", "Chop and stir (pot)", "Click to chop, circle the mouse round the pot to stir: not too slow, not too fast. Does stirring register well?"),
    ("k-zoom", "Cooking", "Camera closes in on the fire", "Cooking zooms in closer on the kitchen and dims the surroundings. Is the pot readable? Does stirring still circle the pot you see?"),
    ("k-keys", "Cooking", "Stir with the keyboard", "Tap A and D (or left and right) in turn: each switch is a quarter turn, about 3 to 6 taps a second is the sweet spot."),
    ("k-flow", "Cooking", "Steps flow together", "Flip, season, mash, knead, bake at higher tiers. No menus between steps, then a reveal with a grade."),
    ("k-grade", "Cooking", "Grades and meals", "Scorched to Masterwork scale the boost. Meals are now timed boosts, one at a time, not permanent."),
    ("k-book", "Cooking", "The cookbook", "61 recipes by kitchen tier, locked tiers greyed. Crop recipes take crops from a town crop store."),
    ("fm-find", "Farms", "Find a town farm", "Walk out of a town gate: a big fenced farm with a yard, thatched hut and an open crop store on a track to the gate. Most towns have one, hamlets about half. Any farm cut by a road, river or trees?"),
    ("fm-rows", "Farms", "Rows and crops", "Fields in furrowed rows, each a different crop: grain, beans on poles, roots, cabbages, vines, sunflowers, paddies in wet country. Sown, sprouting, growing, ripe, stubble, fallow clover. Do the stages read? Dotty rather than rows anywhere?"),
    ("fm-day", "Farms", "The farmer's day", "Watch a farmer from dawn: feed the beasts, fetch tools from the rack, work a field, midday rest on the bench, more work, evening feed, an hour on the bench, then in. Hat, smock, can, seed bag, basket: does each job read close up?"),
    ("fm-plough", "Farms", "Ploughing with the ox", "On a ploughing day the ox walks ahead in the furrow with the plough between them. Ox ever off the field or through the fence?"),
    ("fm-water", "Farms", "Sowing and watering", "Broadcast seed flies off his hand; the can tips and sprays, he refills at the water butt; wet soil darkens. Not on rainy days."),
    ("fm-rain", "Farms", "Rain keeps him in", "Heavy rain or a storm: the farmer stays indoors except for urgent jobs."),
    ("fm-hut", "Farms", "Inside the farm hut", "Walk in: bed and cot, hearth, table and bench, seed sacks, tools on the wall with a spare hat, boots, herbs, churn, the cat in its basket. Farmers asleep at night, at home in a storm."),
    ("fm-store", "Farms", "The crop store fills", "Over the days the open shed fills with crates, sacks and baskets as the harvest comes in, and empties as you take."),
    ("fm-join", "Farms", "Join, pay, take, sell", "Click the store: join for a weekly fee, Enter takes 1, t takes 10, s and S sell back. The allowance resets each week. Fees fair for what you get?"),
    ("fm-cap", "Farms", "Five memberships at most", "Join five stores, then try a sixth: refused. The 4th and 5th cost more."),
    ("fm-lapse", "Farms", "A membership lapses", "Skip a week's fee: a notice when it falls due, then the membership lapses."),
    ("fm-cook", "Farms", "Crops in recipes", "Take potatoes, oats, eggs or milk from a store and cook a recipe that needs them; a camp cannot be pitched on a farm."),
    ("fm-rough", "Farms", "Known rough", "Blocky hay ricks, flat cart wheels, gates are gaps, the ox is not drawn harrowing, birds only when shooed, talk goes to the narrator. Which matter most?"),
    ("mn-popup", "Menus", "Menus float over the world", "Open any shop, the pack, quests, stats, the map. Each is a centred panel with the world still drawn round it, never the whole screen. Any edge where text or the picture looks torn?"),
    ("mn-live", "Menus", "The world keeps going", "With a menu up, people keep walking, water moves, the clock and weather run. Your own walk stops and a cast line holds."),
    ("mn-keys", "Menus", "A key per menu", "No modes: i pack, g gear, t talismans, r journal, q quests, p stats, v achievements, e fishdex, b cookbook, c camp, m map, n notes, o or esc settings, ? keys. The same key closes it."),
    ("mn-palette", "Menus", "The command palette", "Press : or / for a one-line prompt in the middle, type a command (w, chop, feed 2), enter runs it, esc closes."),
    ("mn-mouse", "Menus", "Mouse on menus", "A click outside a menu closes it and never walks you; the wheel scrolls lists. Minigame panels ignore stray clicks."),
    ("mn-talk", "Menus", "Talking at the bottom", "Talk to anyone: their words type out in a box on the bottom edge, your replies to its right. 1-9, j/k and enter, or click. Shopkeepers offer their shop, a rod tavern keeper the rods, a farmer talks about the work; staff indoors answer there too."),
    ("mn-small", "Menus", "Small windows", "Shrink the terminal to its minimum: menus fill more of it but still fit, and scroll."),
    ("m-click", "Other", "Click hints", "Hints should say click, not press f, wherever the thing is clicked."),
    ("m-debug", "Other", "Debug menu", "Press : and type supersecretdebugmenu to visit the other dimensions."),
    ("m-lag", "Other", "Lag spikes", "Play a while, walk far, quit normally. Then say so: the spike log names what stalled."),
];

pub struct TestList {
    done: std::collections::BTreeSet<String>,
    hidden: bool,
    cur: usize,
    /// Where the panel and each item's rows were last drawn, for clicks:
    /// (row, item, what the row is).
    rect: Rect,
    rows: Vec<(u16, usize, Row)>,
    /// Which of the selected entry's jump variants runs next.
    variant: usize,
    /// The `[go]` line was clicked: the app runs the jump next tick.
    go: bool,
}

/// What a drawn row of an entry is, for clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    /// The checkbox and name: a click ticks.
    Title,
    Detail,
    /// The jump line: a click runs it.
    Go,
}

fn path() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    dirs::data_dir().map(|d| d.join("fishcli").join("testlist.txt"))
}

impl Default for TestList {
    fn default() -> Self {
        let mut t = TestList { done: Default::default(), hidden: false, cur: 0, rect: Rect::default(), rows: Vec::new(), variant: 0, go: false };
        if let Some(s) = path().and_then(|p| std::fs::read_to_string(p).ok()) {
            for l in s.lines().map(str::trim).filter(|l| !l.is_empty()) {
                match l {
                    "hidden" => t.hidden = true,
                    id => {
                        t.done.insert(id.to_string());
                    }
                }
            }
        }
        t.cur = ITEMS.iter().position(|i| !t.done.contains(i.0)).unwrap_or(0);
        // Demo builds never show the rail.
        t.hidden |= cfg!(feature = "demo");
        t
    }
}

impl TestList {
    fn store(&self) {
        let Some(p) = path() else { return };
        let mut s = String::new();
        if self.hidden {
            s.push_str("hidden\n");
        }
        for id in &self.done {
            s.push_str(id);
            s.push('\n');
        }
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, s);
    }

    fn tick(&mut self, i: usize) {
        let id = ITEMS[i].0;
        if !self.done.remove(id) {
            self.done.insert(id.to_string());
        }
        self.set_cur(i);
        self.store();
    }

    fn step(&mut self, by: i32) {
        self.set_cur((self.cur as i32 + by).clamp(0, ITEMS.len() as i32 - 1) as usize);
    }

    fn set_cur(&mut self, i: usize) {
        if i != self.cur {
            self.variant = 0;
        }
        self.cur = i;
    }

    // ---- test-jump hooks (see `testjump`) ----

    /// The rail is up.
    pub(super) fn shown(&self) -> bool {
        !self.hidden
    }

    /// The selected entry's id and section, and its next jump variant.
    pub(super) fn selected(&self) -> (&'static str, &'static str, usize) {
        let it = ITEMS[self.cur.min(ITEMS.len() - 1)];
        (it.0, it.1, self.variant)
    }

    /// After a jump ran: the next press runs the next of `n` variants.
    pub(super) fn next_variant(&mut self, n: usize) {
        self.variant = (self.variant + 1) % n.max(1);
    }

    /// Select an entry by id. False when there is none.
    pub(super) fn select(&mut self, id: &str) -> bool {
        match ITEMS.iter().position(|i| i.0 == id) {
            Some(i) => {
                self.set_cur(i);
                true
            }
            None => false,
        }
    }

    /// Every entry: (id, section, what to try, what to look for).
    #[cfg(test)]
    pub(super) fn all() -> &'static [(&'static str, &'static str, &'static str, &'static str)] {
        ITEMS
    }

    /// A click on the `[go]` line since the last call.
    pub(super) fn take_go(&mut self) -> bool {
        std::mem::take(&mut self.go)
    }

    /// True when the key was the list's.
    pub fn key(&mut self, code: crossterm::event::KeyCode) -> bool {
        use crossterm::event::KeyCode::F;
        match code {
            F(9) if cfg!(feature = "demo") => return false,
            F(9) => {
                self.hidden = !self.hidden;
                self.store();
            }
            _ if self.hidden => return false,
            F(7) => self.step(-1),
            F(8) => self.step(1),
            F(10) => {
                let i = self.cur;
                self.tick(i);
                if self.done.contains(ITEMS[i].0) {
                    self.step(1);
                }
            }
            _ => return false,
        }
        true
    }

    fn over(&self, col: u16, row: u16) -> bool {
        let r = self.rect;
        !self.hidden && r.width > 0 && col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
    }

    /// A press at a text cell. True when it landed on the panel.
    pub fn press(&mut self, col: u16, row: u16) -> bool {
        if !self.over(col, row) {
            return false;
        }
        if let Some(&(_, i, what)) = self.rows.iter().find(|r| r.0 == row) {
            match what {
                Row::Go if i == self.cur => self.go = true,
                Row::Title if i == self.cur || self.done.contains(ITEMS[i].0) => self.tick(i),
                _ => self.set_cur(i),
            }
        }
        true
    }

    /// The wheel over the panel. True when it was used.
    pub fn wheel(&mut self, col: u16, row: u16, by: i32) -> bool {
        if !self.over(col, row) {
            return false;
        }
        self.step(by);
        true
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, top: u16) {
        self.rect = Rect::default();
        self.rows.clear();
        if self.hidden || area.width < 60 || area.height < top + 10 {
            return;
        }
        let w = 44u16.min(area.width / 2);
        let rect = Rect { x: area.x + area.width - w - 1, y: area.y + top, width: w, height: area.height - top - 1 };
        let left = ITEMS.len() - ITEMS.iter().filter(|i| self.done.contains(i.0)).count();
        let block = theme::frame().title(Line::from(vec![
            Span::raw(" "),
            Span::styled(format!(" to test: {left} left "), Style::default().fg(theme::GOLD).bg(theme::BG_HEAD)),
            Span::raw(" "),
        ]));
        let inner = block.inner(rect);
        let iw = inner.width as usize;
        let dim = Style::default().fg(theme::DIM);

        // Every line with the item it belongs to, then a window round
        // the cursor's own lines.
        let mut lines: Vec<(Line, Option<(usize, Row)>)> = Vec::new();
        let mut at = (0usize, 0usize);
        let mut sect = "";
        for (i, it) in ITEMS.iter().enumerate() {
            if it.1 != sect {
                sect = it.1;
                lines.push((Line::from(Span::styled(sect.to_uppercase(), Style::default().fg(theme::ACCENT).add_modifier(Modifier::BOLD))), None));
            }
            let done = self.done.contains(it.0);
            let here = i == self.cur;
            let mut st = if done { dim.add_modifier(Modifier::CROSSED_OUT) } else { Style::default().fg(theme::TEXT) };
            if here {
                st = st.bg(theme::BG_SEL).add_modifier(Modifier::BOLD);
            }
            let mark = if done { "[x] " } else { "[ ] " };
            let name: String = it.2.chars().take(iw.saturating_sub(4)).collect();
            let start = lines.len();
            lines.push((Line::from(vec![Span::styled(mark, if done { dim } else { Style::default().fg(theme::GOLD) }), Span::styled(name, st)]), Some((i, Row::Title))));
            if here {
                let mut row = String::new();
                for word in it.3.split(' ') {
                    if !row.is_empty() && row.chars().count() + 1 + word.chars().count() > iw.saturating_sub(4) {
                        lines.push((Line::from(Span::styled(format!("    {row}"), dim)), Some((i, Row::Detail))));
                        row.clear();
                    }
                    if !row.is_empty() {
                        row.push(' ');
                    }
                    row.push_str(word);
                }
                lines.push((Line::from(Span::styled(format!("    {row}"), dim)), Some((i, Row::Detail))));
                // test-jump hook: the entry's jump, one clickable line.
                let go: String = super::testjump::hint(it.0, it.1, self.variant).chars().take(iw.saturating_sub(2)).collect();
                lines.push((Line::from(Span::styled(format!("  {go}"), Style::default().fg(theme::ACCENT))), Some((i, Row::Go))));
                at = (start, lines.len());
            }
        }
        let room = (inner.height as usize).saturating_sub(2);
        let mut first = at.0.saturating_sub(room / 3);
        if first + room > lines.len() {
            first = lines.len().saturating_sub(room);
        }
        if at.1 > first + room {
            first = at.1 - room;
        }
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        let mut out = Vec::new();
        for (k, (line, item)) in lines.into_iter().skip(first).take(room).enumerate() {
            if let Some((i, what)) = item {
                self.rows.push((inner.y + k as u16, i, what));
            }
            out.push(line);
        }
        frame.render_widget(Paragraph::new(out), Rect { height: room as u16, ..inner });
        let keys = vec![
            Line::from(Span::styled("F7/F8 move  F10/click name: tick", dim)),
            Line::from(Span::styled("F11/[go]: set up  S-F11 back  F9 hide", dim)),
        ];
        frame.render_widget(Paragraph::new(keys), Rect { y: inner.y + room as u16, height: 2, ..inner });
        self.rect = rect;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_ticks_toggle() {
        let mut seen = std::collections::BTreeSet::new();
        assert!(ITEMS.iter().all(|i| seen.insert(i.0)), "a repeated id");
        let mut t = TestList::default();
        assert!(t.key(crossterm::event::KeyCode::F(10)));
        assert!(t.done.contains(ITEMS[0].0) && t.cur == 1);
        t.tick(0);
        assert!(!t.done.contains(ITEMS[0].0));
        assert!(t.key(crossterm::event::KeyCode::F(9)) && !t.key(crossterm::event::KeyCode::F(8)));
    }

    /// The `[go]` line and the entry's own line are different targets:
    /// one runs the jump, the other ticks, and F11 is not a tick key.
    #[test]
    fn go_and_tick_are_distinct_targets() {
        let mut t = TestList::default();
        t.hidden = false;
        t.cur = 0;
        let backend = ratatui::backend::TestBackend::new(120, 50);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| t.render(f, f.area(), 2)).unwrap();
        let row_of = |t: &TestList, what: Row| t.rows.iter().find(|r| r.1 == t.cur && r.2 == what).map(|r| r.0).unwrap();
        let (go, title) = (row_of(&t, Row::Go), row_of(&t, Row::Title));
        assert_ne!(go, title);
        let col = t.rect.x + 3;
        assert!(t.press(col, go));
        assert!(t.take_go() && !t.done.contains(ITEMS[0].0), "the go line ticked");
        assert!(!t.take_go());
        assert!(t.press(col, title));
        assert!(t.done.contains(ITEMS[0].0) && !t.take_go(), "the title did not tick");
        assert!(!t.key(crossterm::event::KeyCode::F(11)), "F11 is the app's, not a tick");
    }
}
