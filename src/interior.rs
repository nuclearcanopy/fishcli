//! Building interiors: a deterministic floor plan per building, walked
//! at sub-tile resolution. See `docs/context/interiors.md`.
//!
//! A plan is a grid of `SUB` x `SUB` cells per world tile laid over the
//! building's exact footprint. The outermost ring of the footprint is the
//! outer wall (one cell, a third of a tile, which is a cottage's stone
//! wall), partitions are lines of wall cells with gaps, and furniture is
//! a list of `Item`s with cell footprints. Nothing here draws: the
//! renderer reads the plan (`iso::inside`), the game walks it (`app`).
//!
//! Coordinates: cell `(cx, cy)` covers world tiles
//! `x0 + cx / SUB .. x0 + (cx + 1) / SUB` east and the same south from
//! `y0`, where `(x0, y0)` is the building's north-west corner. Plan-local
//! float coordinates are in tiles from that corner, so cell `(cx, cy)`
//! has its middle at `((cx + 0.5) / SUB, (cy + 0.5) / SUB)`.
//!
//! Each building kind gets a designer (`designer`), a function that
//! partitions the shell into rooms and furnishes them through `Draft`,
//! which refuses any placement that would block a doorway or cut a part
//! of the floor off from the front door.

mod house;
mod sacred;
// ---- sacred ----
pub use sacred::{DAIS_H, ORGAN_TOWN};
// ---- civic and roman ----
mod civic;
mod roman;
// ---- trade ----
pub mod trade;
pub use trade::Trade;
// ---- end trade ----
// ---- farm ----
mod farm;
// ---- fishing trade ----
pub mod fishing;

use crate::world::{Build, BuildKind, Tile, World};
use std::sync::Arc;

/// Cells per tile, on each axis.
pub const SUB: i32 = 3;

/// Heights of the surfaces things are put on, in tiles over the floor.
/// The furniture meshes are built to these.
pub const TABLE_TOP: f32 = 0.46;
pub const STAND_TOP: f32 = 0.34;
pub const BED_TOP: f32 = 0.27;
pub const SEAT: f32 = 0.26;
/// An altar's mensa.
pub const ALTAR_TOP: f32 = 0.58;
/// A tavern's bar, chest high to a drinker.
pub const BAR_TOP: f32 = 0.62;

/// One cell of a plan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    /// Not part of the building (an L's notch).
    Out,
    /// Outer wall or partition.
    Wall,
    /// Floor of room `n`.
    Floor(u8),
    /// A doorway through a wall: the front door or a partition's.
    Gap,
}

/// A compass side. `S` faces the camera.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Side {
    N,
    E,
    S,
    W,
}

impl Side {
    /// Unit step toward this side, in cells (y grows south).
    pub fn step(self) -> (i32, i32) {
        match self {
            Side::N => (0, -1),
            Side::E => (1, 0),
            Side::S => (0, 1),
            Side::W => (-1, 0),
        }
    }
    pub fn back(self) -> Side {
        match self {
            Side::N => Side::S,
            Side::E => Side::W,
            Side::S => Side::N,
            Side::W => Side::E,
        }
    }
    /// Plan direction as a unit vector (x east, z south).
    pub fn dir(self) -> (f32, f32) {
        let (x, y) = self.step();
        (x as f32, y as f32)
    }
}

/// What a room is for. Designers add purposes as they need them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    /// The one room of a small house: hearth, table and bed together.
    Hall,
    Kitchen,
    Bedroom,
    Parlour,
    Pantry,
    // ---- trade and civic kinds add theirs below ----
    // ---- sacred ----
    /// A church's body, where the congregation sits.
    Nave,
    /// The east end round the altar.
    Chancel,
    /// Under the tower: bell ropes, and the vestry kept there.
    TowerBase,
    Porch,
    /// The floor of a shrine round its figure.
    Sanctum,
    // ---- end sacred ----
    // ---- civic and roman ----
    /// A Roman dining room: three couches round a little table.
    Triclinium,
    /// A Roman bedroom.
    Cubiculum,
    /// A store: a warehouse floor, a Roman passage of amphorae.
    Store,
    /// Where the boats are kept.
    Boatshed,
    /// Where the guards sit.
    Guardroom,
    /// A prison's row of cells.
    Cells,
    /// The ground floor of a tower: the watch's room, the keeper's room.
    Watchroom,
    // ---- trade ----
    /// The smith's shop floor: forge, anvil and the work.
    Smithy,
    /// The tavern's public room.
    Taproom,
    /// The mill's ground floor, where the meal comes down.
    MealFloor,
    // ---- end trade ----
    // ---- fishing trade ----
    /// The rod shop's floor, in front of the counter.
    Shop,
    /// The fishing school's hall.
    Classroom,
}

/// What a floor is laid with. The renderer picks the colours, from the
/// building's own palette.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FloorMat {
    /// Sawn boards, laid along x.
    Boards,
    /// Stone flags in a broken bond.
    Flags,
    /// Beaten earth strewn with rushes.
    Earth,
    /// Brick on edge, herringbone.
    Brick,
    // ---- civic and roman ----
    /// Tesserae: a border band round a patterned field.
    Mosaic,
    // ---- trade ----
    /// Beaten earth black with cinders and scale: a smithy's.
    Cinder,
    // ---- end trade ----
}

// Fields and methods here are the model's whole surface: designers for
// the other kinds and the tests read what the houses do not.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Room {
    pub purpose: Purpose,
    /// Inclusive cell bounds.
    pub rect: (i32, i32, i32, i32),
    pub floor: FloorMat,
}

/// A doorway cell and which way it leads out of the room it serves.
#[derive(Clone, Copy, Debug)]
pub struct Opening {
    pub cell: (i32, i32),
    /// Direction of the wall run the gap is cut in: true for a wall
    /// running along x (so the doorway is passed north-south).
    pub along_x: bool,
    pub front: bool,
}

/// A window in an outer wall, matching one the exterior draws.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub side: Side,
    /// Middle cell of the window, which is a wall cell.
    pub cell: (i32, i32),
}

/// Furniture. Grouped by who uses it so designers working in parallel
/// append in different places.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Furn {
    // ---- houses -------------------------------------------------------
    Bed,
    /// A child's or a servant's narrow bed.
    Cot,
    /// A straw pallet on the floor.
    Pallet,
    Table,
    Chair,
    Stool,
    Bench,
    /// Masonry chimney breast with an open hearth on its front.
    Hearth,
    /// A cast-iron stove with a pipe, where there is no chimney.
    Stove,
    /// An open fire on a stone ring, for a hut with a smoke hole.
    FirePit,
    /// Tall cupboard, doors shut.
    Cupboard,
    /// Open-shelved dresser with plates and jugs.
    Dresser,
    /// Wall shelf with crockery, hung above head height.
    Shelf,
    /// Kitchen work table with bowls and a board.
    Counter,
    Barrel,
    Chest,
    Rug,
    SpinningWheel,
    Loom,
    Washtub,
    /// Washstand with a jug and bowl.
    Washstand,
    Plant,
    Candle,
    /// Lantern on a hook.
    Lantern,
    /// Cloth hanging on a wall.
    Hanging,
    /// Herbs and onions drying on a rail.
    Herbs,
    Stairs,
    Basket,
    Sacks,
    Broom,
    /// Nets and floats, a fisher's.
    Nets,
    /// Small table by a bed.
    Nightstand,
    // ---- church ---------------------------------------------------------
    Pew,
    /// Stone altar under a cloth, cross and candlesticks on it.
    Altar,
    /// The raised step of a sanctuary, laid over its floor; any size.
    Dais,
    /// A length of communion rail.
    AltarRail,
    Pulpit,
    /// Lectern with the great book open on it.
    Lectern,
    Font,
    /// Iron pricket stand of votive candles.
    CandleStand,
    /// A bell rope hanging down the tower, its sally striped.
    BellRope,
    /// Ladder up to the ringing chamber.
    Ladder,
    /// Robes and surplices on pegs.
    Vestments,
    /// The vestry desk with the register on it.
    Desk,
    HymnBoard,
    AlmsBox,
    Banner,
    /// Pipe organ: console, bench and a case of pipes.
    Organ,
    Harmonium,
    /// Long runner down an aisle; any length.
    Runner,
    /// Parish notices on a board, in the porch.
    Notices,
    // ---- shrine ---------------------------------------------------------
    /// The figure on its pedestal.
    Idol,
    OfferingTable,
    OfferingBowl,
    /// Incense burner.
    Incense,
    /// Woven mat to kneel on.
    Mat,
    /// Bronze bell hung from the canopy beam.
    ShrineBell,
    /// Frame of votive tablets hung on cords.
    Votives,
    // ---- smithy ---------------------------------------------------------
    /// Brick forge under the stack: raised hearth, glowing coals, a hood.
    Forge,
    /// The great bellows beside the forge, on a rocking lever.
    Bellows,
    /// An anvil on an elm stump.
    Anvil,
    /// Stone quench trough, black water.
    Quench,
    /// Rack of hammers and tongs on the wall.
    Tools,
    /// Bench with a leg vise and files.
    Vise,
    Grindstone,
    CoalBin,
    /// Iron bar stock leaning in a rack.
    BarStock,
    /// Board of finished work: shoes, blades, tools, a shield.
    Ironwork,
    /// A leather apron on a peg.
    Apron,
    /// A swage block on its stand, a cone mandrel beside it.
    Swage,
    /// A cart wheel leaning on the wall, waiting for its tyre.
    Wheel,
    /// A heap of scrap iron kept for the reworking.
    Scrap,
    // ---- tavern ---------------------------------------------------------
    /// A length of the bar counter.
    Bar,
    /// Kegs on a cradle with their taps.
    Taps,
    /// Shelves of bottles and mugs.
    Bottles,
    /// The great hearth with a spit and a cauldron.
    Spit,
    Dartboard,
    /// A pike mounted on a board.
    Trophy,
    /// The musician's corner: a low dais, a stool, a fiddle and a drum.
    Music,
    /// Trapdoor to the cellar.
    Hatch,
    /// Mugs on a table.
    Mugs,
    // ---- mill -----------------------------------------------------------
    /// The stones in their wooden tun, hopper over, spout to a bin.
    Millstones,
    /// The main upright shaft and the great spur wheel overhead.
    Shaft,
    /// The sack hoist: a trap in the floor, a rope down through it.
    SackHoist,
    MillLadder,
    /// Beam scales with their weights.
    Scales,
    /// The bolter: a sieve box on a trestle.
    Sieve,
    /// The miller's desk, a ledger open on it.
    MillDesk,
    /// Sacks of flour, white with it.
    Flour,
    /// Flour fallen on the floor.
    Dust,
    // ---- other trades -------------------------------------------------
    // ---- civic and roman ------------------------------------------------
    // Richer houses.
    /// A framed picture.
    Picture,
    /// Coat pegs with a coat and a hat on them.
    Pegs,
    /// A pair of boots by the door.
    Boots,
    /// Split logs stacked against a wall.
    Woodpile,
    /// A rocking cradle.
    Cradle,
    /// A child's toys on the floor.
    Toys,
    Bookshelf,
    /// Something on a table: a bowl, a jug, sewing, a book.
    Clutter,
    /// A longcase clock.
    Clock,
    /// A high-backed settle by the fire.
    Settle,
    // Roman.
    /// A dining couch with a bolster at its head.
    Couch,
    /// A little round table on three legs.
    Mensa,
    /// A masonry cooking bench with charcoal on it.
    Focus,
    /// A hand mill.
    Quern,
    /// Amphorae leaning on a wall.
    Amphora,
    /// A bronze tripod brazier.
    Brazier,
    /// The household shrine: a painted niche.
    Lararium,
    /// A painted wall panel.
    Fresco,
    // Warehouse.
    /// Crates stacked two or three high.
    Crates,
    /// Heavy shelving to the wall head.
    Rack,
    /// Barrels lying on a gantry.
    Casks,
    /// A windlass and a rope up to a pulley.
    Hoist,
    /// A clerk's sloped desk with a ledger.
    TallyDesk,
    /// A two-wheeled handcart.
    Cart,
    // Boathouse.
    /// A boat on a cradle.
    Boat,
    /// Oars on wall pegs.
    Oars,
    /// A tar pot over a little fire.
    TarPot,
    /// A coil of rope.
    Rope,
    /// A carpenter's bench with a vice.
    Workbench,
    /// A furled sail on brackets.
    Sail,
    // Prison and towers.
    /// Iron bars from floor to wall head.
    Bars,
    /// A barred cell door, standing open.
    CellDoor,
    /// A slop bucket.
    Bucket,
    WeaponRack,
    /// A ring of keys on a hook.
    Keys,
    /// Chains and manacles on the wall.
    Shackles,
    /// A narrow loophole through the wall.
    Slit,
    /// A ladder up through a trap.
    TrapLadder,
    /// A signal horn on a peg.
    Horn,
    /// Sheaves of arrows in a tub.
    Arrows,
    /// A stair winding up round a newel.
    SpiralStair,
    /// A cask of lamp oil.
    OilCask,
    /// A bench of spare lamp parts.
    LampBench,
    /// The keeper's logbook, open.
    Logbook,
    // ---- farm ------------------------------------------------------------
    /// A low basket with a cushion and the farm cat curled in it.
    CatBasket,
    /// Hoe, rake, scythe and spade leaning on the wall, a spare hat on a peg.
    FarmTools,
    /// A butter churn, dasher standing in it.
    Churn,
    // ---- fishing trade ---------------------------------------------------
    /// The rod shop's counter, a till and a reel on it.
    ShopCounter,
    /// Rods standing upright in a floor rack against the wall.
    RodRack,
    /// Tall shelves of reels, floats, line and lure tins.
    TackleShelf,
    /// A glass-topped case of lures and flies.
    LureCase,
    /// A blackboard chalked with knots and casts.
    Chalkboard,
    /// A board of real knots tied in cord, each labelled.
    KnotBoard,
    /// A shallow practice tank with floating target rings.
    CastTank,
    /// The teacher's desk.
    TeachDesk,
}

/// How tall a piece stands, for the placement rules: anything `Tall`
/// only goes against a wall the camera looks at (north or west), or it
/// would hide the room behind it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Height {
    /// On the floor: a rug.
    Flat,
    /// Waist high or lower.
    Low,
    /// Above head height.
    Tall,
    /// Fixed to a wall above the floor: walkable under.
    Wall,
}

impl Furn {
    /// Footprint in cells when facing south: across (x), deep (z).
    pub fn size(self) -> (i32, i32) {
        use Furn::*;
        match self {
            Bed => (3, 4),
            Cot => (2, 3),
            Pallet => (2, 3),
            Table => (3, 2),
            Chair | Stool | Plant | Candle | Lantern | Broom | Basket | Barrel | Nightstand => (1, 1),
            Bench => (3, 1),
            Hearth => (2, 2),
            Stove => (2, 1),
            FirePit => (2, 2),
            Cupboard => (2, 1),
            Dresser => (3, 1),
            Shelf => (2, 1),
            Counter => (3, 1),
            Chest => (2, 1),
            Rug => (3, 3),
            SpinningWheel => (2, 2),
            Loom => (3, 2),
            Washtub => (2, 1),
            Washstand => (1, 1),
            Hanging => (2, 1),
            Herbs => (2, 1),
            Stairs => (2, 5),
            Sacks => (2, 1),
            Nets => (2, 1),
            // ---- sacred ----
            Pew => (3, 1),
            Altar => (3, 1),
            Dais => (2, 3),
            AltarRail | Lectern | CandleStand | BellRope | Ladder | HymnBoard | AlmsBox | Notices | OfferingBowl | Incense | ShrineBell => (1, 1),
            Pulpit => (2, 2),
            Font => (2, 2),
            Vestments | Desk | Harmonium | Banner => (2, 1),
            Organ => (3, 2),
            Runner => (1, 3),
            Idol => (3, 2),
            OfferingTable => (3, 1),
            Mat => (3, 2),
            Votives => (3, 1),
            // ---- civic and roman ----
            Picture | Pegs | Woodpile | Bookshelf => (2, 1),
            Boots | Toys | Clutter | Clock => (1, 1),
            Cradle => (2, 1),
            Settle => (3, 1),
            Couch => (3, 2),
            Mensa | Quern | Amphora | Brazier => (1, 1),
            Focus => (3, 1),
            Lararium => (2, 1),
            Fresco => (3, 1),
            Crates => (2, 2),
            Rack => (3, 1),
            Casks => (3, 1),
            Hoist => (2, 2),
            TallyDesk => (2, 1),
            Cart => (3, 4),
            Boat => (3, 8),
            Oars => (3, 1),
            TarPot | Rope => (1, 1),
            Workbench => (3, 1),
            Sail => (3, 1),
            Bars | CellDoor | Bucket | Keys | Slit | Horn | Arrows | OilCask | Logbook => (1, 1),
            WeaponRack => (2, 1),
            Shackles => (2, 1),
            TrapLadder => (2, 1),
            SpiralStair => (3, 3),
            LampBench => (2, 1),
            // ---- trade ----
            Forge | Spit => (3, 2),
            Bellows | Music | SackHoist | Hatch => (2, 2),
            Anvil | Quench | Tools | Grindstone | CoalBin | Trophy | Bottles | MillLadder | Scales | Sieve | MillDesk | Flour => (2, 1),
            BarStock | Apron | Dartboard | Mugs | Shaft | Swage => (1, 1),
            Wheel | Scrap => (2, 1),
            Vise | Ironwork | Bar | Taps => (3, 1),
            Millstones | Dust => (3, 3),
            // ---- end trade ----
            // ---- farm ----
            CatBasket | Churn => (1, 1),
            FarmTools => (2, 1),
            // ---- fishing trade ----
            ShopCounter | RodRack | Chalkboard | TeachDesk => (3, 1),
            TackleShelf | LureCase | KnotBoard => (2, 1),
            CastTank => (4, 3),
        }
    }

    pub fn height(self) -> Height {
        use Furn::*;
        match self {
            Rug => Height::Flat,
            Cupboard | Dresser | Loom | Stairs => Height::Tall,
            Shelf | Hanging | Herbs | Lantern => Height::Wall,
            Hearth => Height::Tall,
            // ---- sacred ----
            Dais | Runner | Mat => Height::Flat,
            Organ | Ladder | Idol | Votives => Height::Tall,
            BellRope | Vestments | HymnBoard | Banner | Notices | ShrineBell => Height::Wall,
            // ---- civic and roman ----
            Boots | Toys | CellDoor => Height::Flat,
            Picture | Pegs | Lararium | Fresco | Oars | Sail | Keys | Shackles | Slit | Horn => Height::Wall,
            Bookshelf | Clock | Rack | Hoist | WeaponRack | TrapLadder | SpiralStair => Height::Tall,
            // ---- trade ----
            Forge | Taps | Spit | MillLadder => Height::Tall,
            Tools | Ironwork | Apron | Bottles | Dartboard | Trophy => Height::Wall,
            Hatch | Dust => Height::Flat,
            // ---- end trade ----
            // ---- fishing trade ----
            RodRack | TackleShelf => Height::Tall,
            Chalkboard | KnotBoard => Height::Wall,
            _ => Height::Low,
        }
    }

    /// Height of its top, for something stood on it.
    pub fn top(self) -> f32 {
        use Furn::*;
        match self {
            Table | Counter => TABLE_TOP,
            Nightstand => STAND_TOP,
            Washstand => STAND_TOP + 0.07,
            Chest => 0.29,
            Bed | Cot => BED_TOP,
            Bench | Chair | Stool => SEAT,
            Barrel => 0.44,
            // ---- sacred ----
            Altar => ALTAR_TOP,
            Pew => SEAT,
            Desk => TABLE_TOP,
            OfferingTable => 0.30,
            // ---- civic and roman ----
            Workbench | LampBench => TABLE_TOP,
            TallyDesk => 0.50,
            Mensa => 0.36,
            Focus => 0.42,
            Crates => 0.60,
            Settle => SEAT,
            Couch => 0.24,
            // ---- trade ----
            Vise | MillDesk => TABLE_TOP,
            Bar => BAR_TOP,
            Anvil => 0.40,
            Quench => 0.30,
            // ---- end trade ----
            // ---- fishing trade ----
            ShopCounter => fishing::COUNTER_TOP,
            TeachDesk => TABLE_TOP,
            LureCase => 0.44,
            CastTank => 0.24,
            _ => 0.40,
        }
    }

    /// Whether the player can walk through it.
    pub fn solid(self) -> bool {
        !matches!(self.height(), Height::Flat | Height::Wall) && !matches!(self, Furn::Candle)
    }

    /// One line for Inspect.
    pub fn words(self, var: u32) -> &'static str {
        use Furn::*;
        let pick = |v: &'static [&'static str]| v[var as usize % v.len()];
        match self {
            Bed => pick(&["A wide bed under a patched quilt.", "A bed with a straw tick and a wool blanket.", "A box bed, the quilt pulled square."]),
            Cot => pick(&["A narrow cot.", "A child's bed with a rag doll on the pillow."]),
            Pallet => pick(&["A straw pallet on the floor.", "Sacking stuffed with straw. It smells of hay."]),
            Table => pick(&["A scrubbed table, ring-marked from years of mugs.", "A heavy oak table."]),
            Chair => pick(&["A ladder-back chair.", "A rush-seated chair."]),
            Stool => "A three-legged stool.",
            Bench => "A plain bench.",
            Hearth => pick(&["The hearth. A pot hangs over the embers.", "A deep fireplace, black with soot.", "The kitchen fire, banked low."]),
            Stove => "A squat iron stove, warm to the touch.",
            FirePit => "A ring of stones round a smoky fire.",
            Cupboard => "A tall cupboard. Best not to pry.",
            Dresser => pick(&["A dresser of plates and jugs.", "Blue-rimmed plates stand on the dresser."]),
            Shelf => "A shelf of crocks and cups.",
            Counter => pick(&["A work table, flour in the grain.", "A board, a knife and half an onion."]),
            Barrel => pick(&["A water butt.", "A barrel of salt fish.", "A cask of small beer."]),
            Chest => pick(&["A blanket chest, locked.", "An iron-bound chest."]),
            Rug => pick(&["A rag rug.", "A braided rug, worn thin by the door."]),
            SpinningWheel => "A spinning wheel, a hank of wool on the distaff.",
            Loom => "A loom with a half-woven length of cloth.",
            Washtub => "A washtub and a scrubbing board.",
            Washstand => "A washstand with a jug and bowl.",
            Plant => pick(&["A pot of herbs.", "A geranium in a cracked pot."]),
            Candle => "A tallow candle in a dish.",
            Lantern => "A lantern on a hook.",
            Hanging => pick(&["A sampler stitched with the household's names.", "A faded woven hanging."]),
            Herbs => "Bunches of herbs and onions drying on a rail.",
            Stairs => "Stairs up to the loft.",
            Basket => "A basket of kindling.",
            Sacks => "Sacks of meal and potatoes.",
            Broom => "A birch broom.",
            Nets => "Nets and cork floats, hung to dry.",
            Nightstand => "A little table with a candle stub.",
            // ---- sacred ----
            Pew => pick(&["An oak pew, the seat polished by Sundays.", "A pew with a hassock on the ledge.", "A box pew, its little door off the latch."]),
            Altar => pick(&["The altar under its fair linen, the cross between two candles.", "A stone altar, a green frontal hanging to the floor.", "The altar. A plain cross stands on it, as on the steeple."]),
            Dais => "The sanctuary step, worn in the middle.",
            AltarRail => "The communion rail, the kneeler under it stitched with fish.",
            Pulpit => pick(&["The pulpit, six steps up. The sermons here run long.", "A carved pulpit with an hourglass on the ledge."]),
            Lectern => pick(&["A brass eagle lectern, the great book open on its wings.", "The lectern. The book is open at the calming of the storm."]),
            Font => pick(&["The font, older than the walls round it.", "A stone font under a wooden lid, a carved fish on its bowl."]),
            CandleStand => "A stand of votive candles, stubs of wax among them.",
            BellRope => pick(&["A bell rope, its red and white sally looped up.", "A bell rope. The sally is worn smooth with hands."]),
            Ladder => "A ladder up to the ringing chamber.",
            Vestments => "A cassock and a surplice on their pegs.",
            Desk => "The vestry desk: the parish register, a pen, a sand box.",
            HymnBoard => pick(&["The hymn board: 112, 47, 309.", "The hymn board: 8, 260, 33. Someone has hung the 6 upside down.", "The hymn board: 201, 17, 94."]),
            AlmsBox => "An alms box bound in iron, three locks on its lid.",
            Banner => pick(&["A banner of the guild of fishermen, a boat on blue.", "A banner of the mothers' union, gold on red.", "A faded banner, a net and a star."]),
            Organ => "The organ. A case of pipes in tin and oak, the console under a dust sheet of hymn books.",
            Harmonium => "A harmonium, its pedals worn through to the wood.",
            Runner => "A long red runner down the aisle.",
            Notices => "Notices: banns of marriage, the fish supper, a lost dog.",
            Idol => pick(&["A small stone figure, its face smoothed away by hands.", "The sea mother, garlanded with dried flowers and net floats.", "A weathered figure holding a fish to its breast."]),
            OfferingTable => "A low table for offerings.",
            OfferingBowl => pick(&["A bowl of rice.", "A bowl with a dried fish in it.", "A bowl of salt.", "A little bowl of shells."]),
            Incense => "An incense burner, a stick smouldering in the ash.",
            Mat => "A woven mat, worn at the knees.",
            ShrineBell => "A bronze bell under the canopy, green with salt.",
            Votives => "Votive tablets on cords, each with a boat painted on it and a name.",
            // ---- civic and roman ----
            Picture => pick(&["A little painting of a boat in a storm.", "A portrait of someone stern, long dead.", "A framed print of the harbour.", "A pressed-flower picture under glass."]),
            Pegs => pick(&["Coats on pegs, still damp at the hem.", "A shawl and a hat hung by the door."]),
            Boots => pick(&["Muddy boots, left by the door.", "A pair of clogs, toes to the wall."]),
            Woodpile => pick(&["Split logs, stacked to dry.", "Firewood and a hatchet."]),
            Cradle => "A rocking cradle with a knitted blanket.",
            Toys => pick(&["A wooden horse on wheels and some carved animals.", "A rag ball and a whittled boat."]),
            Bookshelf => pick(&["Shelves of books, almanacs and a family bible.", "Books, ledgers and a stuffed bird."]),
            Clutter => pick(&["A bowl of apples.", "A jug and two cups.", "Mending, with the needle left in.", "A book, open face down.", "A pipe and a tobacco jar.", "Bread under a cloth."]),
            Clock => "A longcase clock, ticking. It runs a little slow.",
            Settle => "A high-backed settle, out of the draught.",
            Couch => pick(&["A dining couch, the cushions dented where someone reclined.", "A couch with a bronze-capped headrest and a striped cover."]),
            Mensa => pick(&["A little three-legged table with a bowl of figs.", "A round table, a wine jug and cups on it."]),
            Focus => "The cooking bench: charcoal glowing under a gridiron.",
            Quern => "A hand quern, flour in the groove.",
            Amphora => pick(&["Amphorae of oil, stoppered with clay.", "Wine amphorae, their necks painted with the vintage.", "Amphorae of fish sauce. You can smell it."]),
            Brazier => "A bronze brazier on lion's feet.",
            Lararium => "The household shrine: little bronze gods in a painted niche.",
            Fresco => pick(&["A painted panel: a garden with birds.", "Red panels framed in black, a little landscape in each."]),
            Crates => pick(&["Crates stencilled with a merchant's mark.", "Crates of salt fish, nailed shut.", "Crates of pottery packed in straw."]),
            Rack => pick(&["Racking to the rafters: bolts of cloth and boxed tackle.", "Shelves of crocks, coils and bundles, each tagged."]),
            Casks => pick(&["Casks of oil on a gantry, chalk marks on the heads.", "Barrels on their sides, tapped and chalked."]),
            Hoist => "A windlass and a rope up to a pulley. A bale hangs on the hook.",
            TallyDesk => pick(&["A sloped desk. The ledger is open at today's tally.", "A desk, an inkpot and a ledger of names."]),
            Cart => "A handcart, sacks still in it.",
            Boat => pick(&["A clinker-built boat on a cradle, half re-caulked.", "A rowing boat on its cradle, fresh paint on the strakes."]),
            Oars => "Oars on pegs, the blades worn pale.",
            TarPot => "A pot of tar on a little fire. It smells wonderful.",
            Rope => "A coil of tarred rope.",
            Workbench => pick(&["A bench with a vice, shavings and a plane.", "A bench, a half-shaped thole pin in the vice."]),
            Sail => "A furled sail on brackets, patched in two places.",
            Bars => "Iron bars, cold and flaking.",
            CellDoor => "A barred door, standing open. The cell is empty.",
            Bucket => "A slop bucket. You do not look in.",
            WeaponRack => pick(&["A rack of spears and a crossbow.", "Halberds and a pair of short swords."]),
            Keys => "A great ring of keys on a hook.",
            Shackles => "Chains and manacles, fixed to the wall.",
            Slit => "A loophole, narrow on the outside and splayed in here.",
            TrapLadder => "A ladder up through a trapdoor to the top.",
            Horn => "A signal horn on a peg.",
            Arrows => "Sheaves of arrows in a tub.",
            SpiralStair => "Stone steps winding up round a newel, to the lamp.",
            OilCask => pick(&["A cask of lamp oil.", "A cask of colza oil, a tap in its head."]),
            LampBench => "Spare wicks, chimney glasses and a cleaned brass burner.",
            Logbook => "The keeper's log: wind, weather, ships passed, oil used.",
            // ---- trade ----
            Forge => pick(&["The forge. The coals breathe orange under the hood.", "A brick forge, the firebed heaped with glowing coke."]),
            Bellows => "The great bellows, patched leather on an ash frame. A pull on the lever and the forge roars.",
            Anvil => pick(&["An anvil on an elm stump, its face polished by the hammer.", "A heavy anvil, the horn worn bright."]),
            Quench => "The slack tub: black water, a skin of scale on it. It hisses when the iron goes in.",
            Tools => "Hammers by weight, tongs by the jaw: flat, hoop, bolt and pick-up.",
            Vise => "A bench with a leg vise, files and a half-made hinge in the jaws.",
            Grindstone => "A sandstone wheel in a trough, a treadle under it.",
            CoalBin => "A bin of coal and coke, the shovel left in it.",
            BarStock => "Iron bar stock, flat and round, leaning in the rack.",
            Ironwork => pick(&["Finished work: horseshoes, a pair of blades, hinges, a shield.", "Shoes by the dozen, a billhook, a sickle and a round shield waiting to be collected."]),
            Apron => "A leather apron on a peg, scorched through in places.",
            Swage => "A swage block on an oak stand, a cone mandrel beside it for rings and hoops.",
            Wheel => "A cart wheel waiting for its new tyre.",
            Scrap => "Scrap iron: old shoes, a broken hoe, chain. Nothing is wasted.",
            Bar => pick(&["The bar, oak gone black with elbows and spilt ale.", "A long bar counter, ring-marked and sticky."]),
            Taps => "Casks on a cradle, a brass tap in each: ale, stout and cider.",
            Bottles => "Shelves of bottles, pewter mugs hung by their handles.",
            Spit => pick(&["The great hearth. A joint turns on the spit and the cauldron simmers.", "A fireplace you could stand in, a spit across it, dripping."]),
            Dartboard => "A dartboard of elm, the treble twenty chewed to splinters.",
            Trophy => "A pike as long as a man's arm, mounted. The plate says it was caught by the landlord.",
            Music => "The musician's corner: a fiddle on the stool, a drum beside it.",
            Hatch => "The cellar hatch, iron ringed. Cool air comes up round its edges.",
            Mugs => "Pewter mugs, not quite empty.",
            Millstones => pick(&["The millstones in their tun, the hopper over them full of grain.", "The stones, grinding. The floor hums with them."]),
            Shaft => "The main shaft, an oak trunk turning, the great spur wheel overhead.",
            SackHoist => "The sack trap, its flaps open. The hoist rope runs up through every floor.",
            MillLadder => "A ladder up to the stone floor.",
            Scales => "Beam scales, iron weights stacked beside them.",
            Sieve => "The bolter: a sieve box on a trestle, white with flour.",
            MillDesk => "The miller's desk. The ledger lists every sack, and whose it was.",
            Flour => "Sacks of flour, ready to go out.",
            Dust => "Flour, everywhere. It gets into everything.",
            // ---- end trade ----
            // ---- farm ----
            CatBasket => pick(&["The farm cat, asleep, one eye not quite shut.", "A basket by the fire and a cat who owns it.", "The mouser, curled nose to tail. Mice beware."]),
            FarmTools => pick(&["Hoe, rake, scythe and spade, the handles worn dark.", "The good tools, kept indoors. The spare hat hangs over them."]),
            Churn => pick(&["A butter churn. Somebody's arm aches.", "The churn, still smelling of buttermilk."]),
            // ---- fishing trade ----
            ShopCounter => pick(&["The shop counter: a brass till, a spring balance and a reel half rewound.", "A counter worn pale where the rods are laid out for buyers."]),
            RodRack => pick(&["Rods stood in a rack, butts down, tips nearly to the ceiling.", "A rack of rods, cane and greenheart, each with its price on a tag."]),
            TackleShelf => pick(&["Shelves of reels, floats, spools of line and tins of hooks.", "Tackle to the ceiling: reels in boxes, floats in jars, line on cards."]),
            LureCase => pick(&["A glass case of lures: spoons, plugs and feathered flies.", "Flies pinned in rows under glass, each one tied by hand."]),
            Chalkboard => pick(&["The blackboard: a clinch knot drawn step by step.", "The blackboard: an overhead cast in four chalk figures.", "The blackboard: \"Wet your knot before you pull it tight.\""]),
            KnotBoard => pick(&["A board of knots in real cord: clinch, palomar, blood, bowline.", "Knots tied in cord and tacked to a board, each with its name."]),
            CastTank => pick(&["The practice tank. Rings float on it to cast at.", "A shallow tank of water, cork rings bobbing on it for targets."]),
            TeachDesk => pick(&["The teacher's desk: a register, a reel in pieces, a jar of chalk.", "A desk stacked with copybooks and a tin of spare hooks."]),
        }
    }
}

/// One placed piece.
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub kind: Furn,
    /// Top-left cell and size in cells, as placed (already turned).
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Which way its front faces.
    pub face: Side,
    pub solid: bool,
    /// Height above the floor it stands at: a candle on a table.
    pub lift: f32,
    /// Per-piece roll for the builder.
    pub var: u32,
}

impl Item {
    pub fn covers(&self, c: (i32, i32)) -> bool {
        c.0 >= self.x && c.0 < self.x + self.w && c.1 >= self.y && c.1 < self.y + self.h
    }
    /// Middle of the footprint, plan-local tiles.
    pub fn centre(&self) -> (f32, f32) {
        (
            (self.x as f32 + self.w as f32 * 0.5) / SUB as f32,
            (self.y as f32 + self.h as f32 * 0.5) / SUB as f32,
        )
    }
    pub fn cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (self.y..self.y + self.h).flat_map(move |y| (self.x..self.x + self.w).map(move |x| (x, y)))
    }
}

/// What a person at home is doing at a spot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Sleep,
    Sit,
    Cook,
    Work,
    Stand,
}

/// Somewhere a member of the household is drawn.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub act: Act,
    /// Plan-local position, tiles.
    pub at: (f32, f32),
    pub face: (f32, f32),
    /// The cell the person counts as standing on (for clicks).
    pub cell: (i32, i32),
}

/// What a designer is given about the building.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Input {
    pub build: Build,
    /// Standing over water on posts.
    pub stilt: bool,
    /// Chimney, plan-local tiles, where the exterior draws one.
    pub chimney: Option<(f32, f32)>,
    /// Windows the exterior has: the face and the footprint tile.
    pub windows: Vec<(Side, (i32, i32))>,
    /// Wall height above the floor, world units.
    pub eave: f32,
    /// Where the exterior's upper-storey band runs, if it has one.
    pub band: Option<f32>,
    /// Buildings in the settlement: a hamlet's church has no organ.
    pub town: u32,
    /// People in the household (0 for a building nobody lives in).
    pub household: u32,
    // ---- civic and roman ----
    /// The end a boathouse is open to the water at, as the exterior
    /// settles it.
    pub open_end: Option<Side>,
}

/// A finished interior.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Plan {
    pub kind: BuildKind,
    pub key: u32,
    /// World tile of the footprint's north-west corner.
    pub origin: (i32, i32),
    /// Size in cells.
    pub w: i32,
    pub h: i32,
    pub cells: Vec<Cell>,
    pub rooms: Vec<Room>,
    /// Front door first.
    pub doors: Vec<Opening>,
    pub windows: Vec<Window>,
    pub items: Vec<Item>,
    pub spots: Vec<Spot>,
    pub chimney: Option<(f32, f32)>,
    pub eave: f32,
    pub stilt: bool,
    pub household: u32,
}

#[allow(dead_code)]
impl Plan {
    pub fn at(&self, c: (i32, i32)) -> Cell {
        if c.0 < 0 || c.1 < 0 || c.0 >= self.w || c.1 >= self.h {
            return Cell::Out;
        }
        self.cells[(c.1 * self.w + c.0) as usize]
    }

    pub fn item_at(&self, c: (i32, i32)) -> Option<&Item> {
        // Solid pieces first: a rug under a table is not what was clicked.
        self.items
            .iter()
            .filter(|i| i.covers(c))
            .max_by_key(|i| (i.solid as u8, (i.lift > 0.0) as u8))
    }

    /// Whether a person can stand in a cell.
    pub fn walkable(&self, c: (i32, i32)) -> bool {
        matches!(self.at(c), Cell::Floor(_) | Cell::Gap) && !self.items.iter().any(|i| i.solid && i.covers(c))
    }

    /// The front door's cell, in the outer wall.
    pub fn front(&self) -> (i32, i32) {
        self.doors[0].cell
    }

    /// The overworld tile in front of the door, where leaving puts the
    /// player.
    pub fn doorstep(&self) -> (i32, i32) {
        let f = self.front();
        (self.origin.0 + f.0 / SUB, self.origin.1 + f.1 / SUB + 1)
    }

    /// World tile a cell lies in.
    pub fn tile_of(&self, c: (i32, i32)) -> (i32, i32) {
        (self.origin.0 + c.0.div_euclid(SUB), self.origin.1 + c.1.div_euclid(SUB))
    }

    /// Middle of a cell, plan-local tiles.
    pub fn mid(c: (i32, i32)) -> (f32, f32) {
        ((c.0 as f32 + 0.5) / SUB as f32, (c.1 as f32 + 0.5) / SUB as f32)
    }

    /// Cell under a world point (tiles, absolute).
    pub fn cell_at(&self, x: f32, z: f32) -> (i32, i32) {
        (
            ((x - self.origin.0 as f32) * SUB as f32).floor() as i32,
            ((z - self.origin.1 as f32) * SUB as f32).floor() as i32,
        )
    }

    pub fn room_of(&self, c: (i32, i32)) -> Option<usize> {
        match self.at(c) {
            Cell::Floor(r) => Some(r as usize),
            _ => None,
        }
    }

    /// Shortest walk between two cells, four-way, excluding `from`.
    pub fn route(&self, from: (i32, i32), to: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        if !self.walkable(to) {
            return None;
        }
        if from == to {
            return Some(Vec::new());
        }
        let n = (self.w * self.h) as usize;
        let idx = |c: (i32, i32)| (c.1 * self.w + c.0) as usize;
        let mut prev = vec![u32::MAX; n];
        let mut q = std::collections::VecDeque::new();
        prev[idx(from)] = idx(from) as u32;
        q.push_back(from);
        while let Some(c) = q.pop_front() {
            if c == to {
                let mut out = vec![c];
                let mut k = idx(c);
                while prev[k] as usize != idx(from) {
                    k = prev[k] as usize;
                    out.push(((k as i32) % self.w, (k as i32) / self.w));
                }
                out.reverse();
                return Some(out);
            }
            for s in [Side::N, Side::E, Side::S, Side::W] {
                let (dx, dy) = s.step();
                let nc = (c.0 + dx, c.1 + dy);
                if nc.0 < 0 || nc.1 < 0 || nc.0 >= self.w || nc.1 >= self.h {
                    continue;
                }
                if prev[idx(nc)] == u32::MAX && self.walkable(nc) {
                    prev[idx(nc)] = idx(c) as u32;
                    q.push_back(nc);
                }
            }
        }
        None
    }
}

/// The designer for a kind, if it has one. A kind without one keeps its
/// door shut.
pub fn designer(kind: BuildKind) -> Option<fn(&mut Draft)> {
    use BuildKind::*;
    match kind {
        Cottage => Some(house::cottage),
        LHouse => Some(house::lhouse),
        TwoStorey => Some(house::two_storey),
        DirtHut => Some(house::hut),
        FishersHut => Some(house::fisher),
        // ---- add a kind here: `Church => Some(church::design)` ----
        // ---- sacred ----
        Church => Some(sacred::church),
        Shrine => Some(sacred::shrine),
        // ---- civic and roman ----
        Roman => Some(roman::design),
        Warehouse => Some(civic::warehouse),
        Boathouse => Some(civic::boathouse),
        Prison => Some(civic::prison),
        Watchtower => Some(civic::watchtower),
        Lighthouse => Some(civic::lighthouse),
        // ---- trade ----
        Blacksmith => Some(trade::smithy),
        Tavern => Some(trade::tavern),
        Mill => Some(trade::mill),
        // ---- end trade ----
        // ---- farm ----
        FarmHut => Some(farm::hut),
        // ---- fishing trade ----
        RodShop => Some(fishing::rod_shop),
        FishingSchool => Some(fishing::school),
        _ => None,
    }
}

/// Cells of a building's footprint its exterior leaves as open ground:
/// a church's nave is narrower than its plot, an L has its notch, a
/// Roman house its court, a tower the ground round it. Plan cells there
/// are `Cell::Out`; `Draft::shell` walls round the rest.
pub fn open_ground(b: &Build, c: (i32, i32)) -> bool {
    match b.kind {
        // ---- sacred ----
        BuildKind::Church => !sacred::church_mask(b, c),
        // ---- civic and roman ----
        _ => !in_shell(b, c),
    }
}

/// Whether cell `c` of `b`'s plan is under the building: its tile is one
/// the world builds (not an L's notch, a Roman court or its street
/// gap), and for a tower, inside the tower's own wall.
fn in_shell(b: &Build, c: (i32, i32)) -> bool {
    let (tx, ty) = (c.0.div_euclid(SUB), c.1.div_euclid(SUB));
    if tx < 0 || ty < 0 || tx >= b.w() || ty >= b.h() {
        return false;
    }
    if !matches!(crate::world::build_tile(b, b.x0 + tx, b.y0 + ty), Some(Tile::Wall | Tile::Roof) | Some(Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool)) {
        return false;
    }
    // ---- civic and roman ----
    civic::in_tower(b, c)
}

// ---- civic and roman ----

/// Who works in a building nobody lives in, and what they are called:
/// the guards in a prison, the watch in a tower, the lighthouse keeper.
pub fn staff(kind: BuildKind) -> Option<(u32, &'static str)> {
    match kind {
        BuildKind::Prison => Some((2, "guard")),
        BuildKind::Watchtower => Some((1, "watchman")),
        BuildKind::Lighthouse => Some((1, "keeper")),
        _ => None,
    }
}

/// The staff on duty at `hour`, as walkers to seat at the plan's spots:
/// at night all but one of them asleep.
pub fn staff_now(plan: &Plan, door: (i32, i32), hour: f32) -> Vec<(crate::wayfarer::Walker, bool)> {
    let Some((n, _)) = staff(plan.kind) else { return Vec::new() };
    let night = !(6.0..21.0).contains(&hour);
    (0..n)
        .map(|k| {
            let who = 0x5EA7_0000_0000_0000u64 ^ ((door.0 as u32 as u64) << 20) ^ ((door.1 as u32 as u64) << 40) ^ (k as u64 * 0x9E37_79B9) | 1;
            let w = crate::wayfarer::Walker {
                who,
                fig: 0,
                kind: crate::wayfarer::Kind::Resident,
                tile: (door.0, door.1 + 1),
                pos: (door.0 as f32 + 0.5, door.1 as f32 + 1.5),
                face: (0.0, 1.0),
                walked: 0.0,
                moving: false,
                home: None,
                chore: 0,
            };
            // The keeper sleeps by day: his watch is the night.
            let asleep = if plan.kind == BuildKind::Lighthouse { (9.0..15.0).contains(&hour) } else { night && k > 0 };
            (w, asleep)
        })
        .collect()
}

/// Whether a building can be walked into.
pub fn enterable(b: &Build) -> bool {
    // ---- trade ---- a tavern's rod-shop door opens on the taproom;
    // the rods are sold over its bar (`trade::sells_rods`).
    let door = b.door_tile == Tile::DoorHouse || b.kind == BuildKind::Tavern && b.door_tile == Tile::DoorRod
        // ---- fishing trade ---- the shop and the school walk in; their
        // menus open from the counter and the teacher.
        || fishing::shop(b).is_some();
    door && designer(b.kind).is_some()
}

/// What the plan of `b` is built from: the parts of the exterior it has
/// to agree with, read off the renderer's own rolls.
pub fn input_for(world: &World, b: &Build) -> Input {
    // Over water on posts, by the same test the renderer makes: open
    // water at two of the four corners round the plan.
    let wet = |x: i32, y: i32| {
        matches!(world.get_cached(x, y), Tile::Water | Tile::DeepWater | Tile::MineralWater | Tile::Seabed | Tile::Kelp)
    };
    let seaward = [(b.x0 - 1, b.y0 - 1), (b.x1 + 1, b.y0 - 1), (b.x0 - 1, b.y1 + 1), (b.x1 + 1, b.y1 + 1)]
        .iter()
        .filter(|&&(x, y)| wet(x, y))
        .count();
    let stilt = seaward >= 2 || b.kind == BuildKind::FishersHut;
    let sh = crate::iso::shell(b, stilt);
    Input {
        build: *b,
        stilt,
        chimney: sh.chimney,
        windows: sh.windows,
        eave: sh.eave,
        band: sh.band,
        town: crate::world::settlement_size_at(b.door.0, b.door.1, world.seed),
        household: if crate::villagers::is_home(b.kind) {
            crate::villagers::household_size(world.seed, b.door)
        } else if b.kind == BuildKind::FarmHut {
            // ---- farm ----
            crate::farms::farm_at(b.door.0, b.door.1, world.seed).map_or(1, |f| f.farmers as u32)
        } else {
            // ---- civic and roman ----
            staff(b.kind).map_or(0, |s| s.0)
        },
        // ---- civic and roman ----
        open_end: civic::open_end(world, b),
    }
}

/// The plan of a building, built once and kept. `None` for a kind with
/// no designer.
pub fn plan_for(world: &World, b: &Build) -> Option<Arc<Plan>> {
    designer(b.kind)?;
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<((i32, i32, u32), Arc<Plan>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let key = (b.x0, b.y0, b.key);
    if let Some(p) = CACHE.with(|c| c.borrow().iter().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return Some(p);
    }
    let _sp = crate::spike::scope("interior plan", 1.0);
    let p = Arc::new(plan(&input_for(world, b))?);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.insert(0, (key, p.clone()));
        c.truncate(16);
    });
    Some(p)
}

/// Design an interior from scratch. Deterministic in `inp`.
pub fn plan(inp: &Input) -> Option<Plan> {
    let f = designer(inp.build.kind)?;
    let mut d = Draft::new(inp);
    f(&mut d);
    Some(d.finish())
}

// ---- the drafting table ---------------------------------------------

/// A plan being designed. Designers call the methods here; every
/// placement is checked, so a designer can try things in order of
/// preference and keep what fits.
pub struct Draft<'a> {
    pub inp: &'a Input,
    pub w: i32,
    pub h: i32,
    pub cells: Vec<Cell>,
    pub rooms: Vec<Room>,
    pub doors: Vec<Opening>,
    pub windows: Vec<Window>,
    pub items: Vec<Item>,
    pub spots: Vec<Spot>,
    rolls: u32,
}

/// Where a designer wants a piece.
#[derive(Clone, Copy, Debug)]
pub enum Want {
    /// Back against a wall of the room on this side.
    Wall(Side),
    /// Back against any wall the camera looks at (north or west).
    FarWall,
    /// Back against any wall.
    AnyWall,
    /// Free-standing, nearest the room's middle.
    Middle,
    /// Free-standing, facing this way, nearest a point (in cells).
    Near(f32, f32, Side),
    /// Back against whichever wall is nearest a point (in cells).
    WallNear(f32, f32),
    /// Exactly here (top-left cell), facing this way.
    At(i32, i32, Side),
}

impl<'a> Draft<'a> {
    fn new(inp: &'a Input) -> Self {
        let b = &inp.build;
        let (w, h) = (b.w() * SUB, b.h() * SUB);
        let mut d = Draft {
            inp,
            w,
            h,
            cells: vec![Cell::Out; (w * h) as usize],
            rooms: Vec::new(),
            doors: Vec::new(),
            windows: Vec::new(),
            items: Vec::new(),
            spots: Vec::new(),
            rolls: 0,
        };
        d.shell();
        d
    }

    /// Lay the outer wall round the footprint and the front door in it.
    fn shell(&mut self) {
        let b = self.inp.build;
        // Footprint cells from the world's own mask, so the plan covers
        // exactly what the exterior stands on.
        let foot = |cx: i32, cy: i32| !open_ground(&b, (cx, cy));
        for cy in 0..self.h {
            for cx in 0..self.w {
                if !foot(cx, cy) {
                    continue;
                }
                let edge = (-1..=1).any(|dy| (-1..=1).any(|dx| !foot(cx + dx, cy + dy)));
                self.set((cx, cy), if edge { Cell::Wall } else { Cell::Floor(0) });
            }
        }
        // The front door, in the middle cell of the door tile.
        let dc = ((b.door.0 - b.x0) * SUB + SUB / 2, (b.door.1 - b.y0) * SUB + SUB - 1);
        self.set(dc, Cell::Gap);
        self.doors.push(Opening { cell: dc, along_x: true, front: true });
        // Windows where the exterior has them, on walls that really are
        // outside (an L's inner faces are not).
        for &(side, (tx, ty)) in &self.inp.windows.clone() {
            let c = match side {
                Side::N => (tx * SUB + SUB / 2, ty * SUB),
                Side::S => (tx * SUB + SUB / 2, ty * SUB + SUB - 1),
                Side::W => (tx * SUB, ty * SUB + SUB / 2),
                Side::E => (tx * SUB + SUB - 1, ty * SUB + SUB / 2),
            };
            let (ox, oy) = side.step();
            let (ix, iy) = side.back().step();
            if c == dc
                || self.at(c) != Cell::Wall
                || self.at((c.0 + ox, c.1 + oy)) != Cell::Out
                || !matches!(self.at((c.0 + ix, c.1 + iy)), Cell::Floor(_))
            {
                continue;
            }
            self.windows.push(Window { side, cell: c });
        }
    }

    pub fn at(&self, c: (i32, i32)) -> Cell {
        if c.0 < 0 || c.1 < 0 || c.0 >= self.w || c.1 >= self.h {
            return Cell::Out;
        }
        self.cells[(c.1 * self.w + c.0) as usize]
    }

    pub fn set(&mut self, c: (i32, i32), v: Cell) {
        if c.0 < 0 || c.1 < 0 || c.0 >= self.w || c.1 >= self.h {
            return;
        }
        self.cells[(c.1 * self.w + c.0) as usize] = v;
    }

    /// Deterministic roll in 0..1, fresh each call.
    pub fn roll(&mut self) -> f32 {
        self.rolls += 1;
        let b = &self.inp.build;
        let mut h = b.key ^ self.rolls.wrapping_mul(0x9E37_79B9) ^ (b.x0 as u32).wrapping_mul(0x85EB_CA77) ^ (b.y0 as u32).wrapping_mul(0xC2B2_AE3D);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297A_2D39);
        h ^= h >> 15;
        (h >> 8) as f32 / 16_777_216.0
    }

    /// Floor cells inside the outer wall, as inclusive bounds.
    pub fn inner(&self) -> (i32, i32, i32, i32) {
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for cy in 0..self.h {
            for cx in 0..self.w {
                if matches!(self.at((cx, cy)), Cell::Floor(_)) {
                    x0 = x0.min(cx);
                    y0 = y0.min(cy);
                    x1 = x1.max(cx);
                    y1 = y1.max(cy);
                }
            }
        }
        (x0, y0, x1, y1)
    }

    /// The front door cell.
    pub fn front(&self) -> (i32, i32) {
        self.doors[0].cell
    }

    /// A partition along a column, `y0..=y1`, with a doorway `gap` cells
    /// wide starting at row `door`. Only floor cells are walled.
    pub fn wall_x(&mut self, x: i32, y0: i32, y1: i32, door: i32, gap: i32) {
        for y in y0..=y1 {
            if !matches!(self.at((x, y)), Cell::Floor(_)) {
                continue;
            }
            if (door..door + gap).contains(&y) {
                self.set((x, y), Cell::Gap);
                self.doors.push(Opening { cell: (x, y), along_x: false, front: false });
            } else {
                self.set((x, y), Cell::Wall);
            }
        }
    }

    /// A partition along a row; see `wall_x`.
    pub fn wall_y(&mut self, y: i32, x0: i32, x1: i32, door: i32, gap: i32) {
        for x in x0..=x1 {
            if !matches!(self.at((x, y)), Cell::Floor(_)) {
                continue;
            }
            if (door..door + gap).contains(&x) {
                self.set((x, y), Cell::Gap);
                self.doors.push(Opening { cell: (x, y), along_x: true, front: false });
            } else {
                self.set((x, y), Cell::Wall);
            }
        }
    }

    /// Make the floor cells of `rect` room `n` and record it.
    pub fn room(&mut self, rect: (i32, i32, i32, i32), purpose: Purpose, floor: FloorMat) -> usize {
        let n = self.rooms.len();
        for y in rect.1..=rect.3 {
            for x in rect.0..=rect.2 {
                if matches!(self.at((x, y)), Cell::Floor(_)) {
                    self.set((x, y), Cell::Floor(n as u8));
                }
            }
        }
        self.rooms.push(Room { purpose, rect, floor });
        n
    }

    /// Windows on the walls of a room, as their middle cells.
    pub fn windows_of(&self, room: usize) -> Vec<Window> {
        let r = self.rooms[room].rect;
        self.windows
            .iter()
            .copied()
            .filter(|w| {
                let (dx, dy) = w.side.back().step();
                let c = (w.cell.0 + dx, w.cell.1 + dy);
                c.0 >= r.0 && c.0 <= r.2 && c.1 >= r.1 && c.1 <= r.3
            })
            .collect()
    }

    /// Cells that have to stay clear: each doorway, and the cell on
    /// either side of it a person walks through.
    fn kept_clear(&self) -> Vec<(i32, i32)> {
        let mut v = Vec::new();
        for o in &self.doors {
            v.push(o.cell);
            let (a, b) = if o.along_x { ((0, -1), (0, 1)) } else { ((-1, 0), (1, 0)) };
            for (dx, dy) in [a, b] {
                let c = (o.cell.0 + dx, o.cell.1 + dy);
                v.push(c);
                // Doorways are a cell wide; the walk through them is
                // easier with the neighbour along the wall clear too.
                if o.front {
                    let (ex, ey) = if o.along_x { (1, 0) } else { (0, 1) };
                    v.push((c.0 + ex, c.1 + ey));
                    v.push((c.0 - ex, c.1 - ey));
                }
            }
        }
        // ---- trade ---- where the trades stand to work stays clear.
        if matches!(self.inp.build.kind, BuildKind::Blacksmith | BuildKind::Tavern | BuildKind::Mill | BuildKind::RodShop | BuildKind::FishingSchool) {
            v.extend(self.spots.iter().filter(|s| s.act != Act::Sit).map(|s| s.cell));
        }
        v
    }

    fn walkable(&self, c: (i32, i32)) -> bool {
        matches!(self.at(c), Cell::Floor(_) | Cell::Gap) && !self.items.iter().any(|i| i.solid && i.covers(c))
    }

    /// Every walkable cell reachable from the front door, and every
    /// solid piece with a free cell beside it.
    fn connected(&self) -> bool {
        let n = (self.w * self.h) as usize;
        let mut seen = vec![false; n];
        let idx = |c: (i32, i32)| (c.1 * self.w + c.0) as usize;
        let start = self.front();
        let mut q = vec![start];
        seen[idx(start)] = true;
        while let Some(c) = q.pop() {
            for s in [Side::N, Side::E, Side::S, Side::W] {
                let (dx, dy) = s.step();
                let nc = (c.0 + dx, c.1 + dy);
                if nc.0 < 0 || nc.1 < 0 || nc.0 >= self.w || nc.1 >= self.h || seen[idx(nc)] {
                    continue;
                }
                if self.walkable(nc) {
                    seen[idx(nc)] = true;
                    q.push(nc);
                }
            }
        }
        for cy in 0..self.h {
            for cx in 0..self.w {
                if self.walkable((cx, cy)) && !seen[idx((cx, cy))] {
                    return false;
                }
            }
        }
        // Every solid piece can be walked up to.
        self.items.iter().filter(|i| i.solid).all(|i| {
            i.cells().any(|c| {
                [Side::N, Side::E, Side::S, Side::W].iter().any(|s| {
                    let (dx, dy) = s.step();
                    let nc = (c.0 + dx, c.1 + dy);
                    !i.covers(nc) && nc.0 >= 0 && nc.1 >= 0 && nc.0 < self.w && nc.1 < self.h && seen[idx(nc)]
                })
            })
        })
    }

    /// Whether a piece could go here, without placing it.
    pub fn fits(&self, it: &Item, room: Option<usize>) -> bool {
        let clear = self.kept_clear();
        for c in it.cells() {
            let ok = match self.at(c) {
                Cell::Floor(r) => room.is_none_or(|n| n == r as usize),
                _ => false,
            };
            if !ok {
                return false;
            }
            if it.solid && clear.contains(&c) {
                return false;
            }
            let ht = it.kind.height();
            for o in self.items.iter().filter(|o| o.covers(c) && o.lift == 0.0) {
                let oh = o.kind.height();
                // Pieces at different layers share a cell: a table on a
                // rug, a shelf over a counter.
                let clash = match (ht, oh) {
                    (Height::Flat, Height::Flat) => true,
                    (Height::Flat, _) | (_, Height::Flat) => false,
                    (Height::Wall, Height::Wall) => true,
                    (Height::Wall, Height::Low) | (Height::Low, Height::Wall) => false,
                    _ => true,
                };
                if clash {
                    return false;
                }
            }
        }
        // Tall pieces and wall hangings never stand in front of a window.
        if matches!(it.kind.height(), Height::Tall | Height::Wall) {
            for w in &self.windows {
                let (dx, dy) = w.side.back().step();
                let inside = (w.cell.0 + dx, w.cell.1 + dy);
                for k in -1..=1 {
                    let c = if w.side == Side::N || w.side == Side::S { (inside.0 + k, inside.1) } else { (inside.0, inside.1 + k) };
                    if it.covers(c) {
                        return false;
                    }
                }
            }
        }
        // ---- placement sense ----
        self.sensible(it)
    }

    // ---- placement sense ----

    /// The purpose of the room a piece stands in.
    fn purpose_of(&self, it: &Item) -> Option<Purpose> {
        it.cells().find_map(|c| match self.at(c) {
            Cell::Floor(r) => Some(self.rooms[r as usize].purpose),
            _ => None,
        })
    }

    /// Whether a piece makes sense where it would go, for every designer
    /// (it is checked in `fits`): in a room with a use for it (`room_allows`),
    /// coat pegs and boots by the front door, firewood by a fire or in a
    /// store, nothing hung over a bed, a fire or a tall piece or on a
    /// doorway, no two hung pieces on one stretch of wall, a fire's mouth
    /// clear, and a seat facing into the room.
    fn sensible(&self, it: &Item) -> bool {
        let Some(purpose) = self.purpose_of(it) else { return true };
        if !room_allows(it.kind, purpose) {
            return false;
        }
        let hung = it.kind.height() == Height::Wall;
        // Kept by the front door, in the rooms people come in by.
        if matches!(it.kind, Furn::Pegs | Furn::Boots) && matches!(purpose, Purpose::Hall | Purpose::Kitchen | Purpose::Parlour) {
            let f = self.front();
            if !it.cells().any(|c| (c.0 - f.0).abs() + (c.1 - f.1).abs() <= 6) {
                return false;
            }
        }
        if it.kind == Furn::Woodpile && !matches!(purpose, Purpose::Pantry | Purpose::Store | Purpose::Boatshed) {
            let by_fire = self.items.iter().any(|o| is_fire(o.kind) && o.lift == 0.0 && gap_between(o, it) <= 3);
            if !by_fire {
                return false;
            }
        }
        // Hung on solid wall: every cell along its back is wall, not a
        // doorway or a window.
        // (Bell ropes and a shrine's bell hang from above, not on a wall.)
        if hung && !matches!(it.kind, Furn::BellRope | Furn::ShrineBell) {
            let (bx, by) = it.face.back().step();
            for c in it.cells() {
                let b = (c.0 + bx, c.1 + by);
                if it.covers(b) {
                    continue;
                }
                if self.at(b) != Cell::Wall || self.windows.iter().any(|w| w.cell == b) {
                    return false;
                }
            }
        }
        for o in &self.items {
            if o.lift != 0.0 {
                continue;
            }
            if it.cells().any(|c| o.covers(c)) {
                if hung && !hangs_over(it.kind, o.kind) {
                    return false;
                }
                if o.kind.height() == Height::Wall && !hangs_over(o.kind, it.kind) {
                    return false;
                }
            }
            // Two cells in front of a fire stay clear of anything solid
            // but a seat drawn up to it.
            if it.solid && !is_seat(it.kind) && is_fire(o.kind) && mouth(o).iter().any(|c| it.covers(*c)) {
                return false;
            }
            if o.solid && !is_seat(o.kind) && is_fire(it.kind) && mouth(it).iter().any(|c| o.covers(*c)) {
                return false;
            }
        }
        // A seat looks into the room, not at a wall a cell away.
        if is_seat(it.kind) {
            let (fx, fy) = it.face.step();
            let front: Vec<(i32, i32)> = it.cells().map(|c| (c.0 + fx, c.1 + fy)).filter(|c| !it.covers(*c)).collect();
            if front.iter().all(|c| !matches!(self.at(*c), Cell::Floor(_) | Cell::Gap)) {
                return false;
            }
        }
        true
    }

    /// Place a piece if it fits and leaves the house walkable.
    pub fn put(&mut self, it: Item, room: Option<usize>) -> bool {
        if !self.fits(&it, room) {
            return false;
        }
        self.items.push(it);
        if it.solid && !self.connected() {
            self.items.pop();
            return false;
        }
        true
    }

    /// An item of `kind` facing `face` with its top-left at `(x, y)`.
    pub fn item(&mut self, kind: Furn, x: i32, y: i32, face: Side) -> Item {
        let (a, d) = kind.size();
        let (w, h) = if matches!(face, Side::N | Side::S) { (a, d) } else { (d, a) };
        let var = (self.roll() * 65536.0) as u32;
        Item { kind, x, y, w, h, face, solid: kind.solid(), lift: 0.0, var }
    }

    /// Candidate placements for `want` in `room`, best first.
    fn candidates(&mut self, kind: Furn, room: usize, want: Want) -> Vec<Item> {
        let r = self.rooms[room].rect;
        let (a, d) = kind.size();
        let mut out: Vec<Item> = Vec::new();
        let along = |me: &mut Self, side: Side, out: &mut Vec<Item>| {
            let face = side.back();
            let (w, h) = if matches!(face, Side::N | Side::S) { (a, d) } else { (d, a) };
            // Every position whose back is against a wall cell on `side`.
            let mut v = Vec::new();
            for y in r.1..=r.3 - h + 1 {
                for x in r.0..=r.2 - w + 1 {
                    let backed = match side {
                        Side::N => (x..x + w).all(|cx| me.at((cx, y - 1)) == Cell::Wall),
                        Side::S => (x..x + w).all(|cx| me.at((cx, y + h)) == Cell::Wall),
                        Side::W => (y..y + h).all(|cy| me.at((x - 1, cy)) == Cell::Wall),
                        Side::E => (y..y + h).all(|cy| me.at((x + w, cy)) == Cell::Wall),
                    };
                    if backed {
                        v.push((x, y));
                    }
                }
            }
            // Shuffled by the house's own roll so two cottages differ.
            let k = v.len();
            for i in (1..k).rev() {
                let j = (me.roll() * (i + 1) as f32) as usize;
                v.swap(i, j.min(i));
            }
            for (x, y) in v {
                let mut it = me.item(kind, x, y, face);
                it.w = w;
                it.h = h;
                out.push(it);
            }
        };
        match want {
            Want::Wall(s) => along(self, s, &mut out),
            Want::FarWall => {
                let first = if self.roll() < 0.5 { [Side::N, Side::W] } else { [Side::W, Side::N] };
                for s in first {
                    along(self, s, &mut out);
                }
            }
            Want::AnyWall => {
                for s in [Side::N, Side::W, Side::E, Side::S] {
                    along(self, s, &mut out);
                }
            }
            Want::Middle => {
                let (w, h) = (a, d);
                let (mx, my) = ((r.0 + r.2) as f32 * 0.5, (r.1 + r.3) as f32 * 0.5);
                let mut v = Vec::new();
                for y in r.1..=r.3 - h + 1 {
                    for x in r.0..=r.2 - w + 1 {
                        let (cx, cy) = (x as f32 + (w - 1) as f32 * 0.5, y as f32 + (h - 1) as f32 * 0.5);
                        v.push(((cx - mx).abs() + (cy - my).abs(), x, y));
                    }
                }
                v.sort_by(|p, q| p.0.total_cmp(&q.0));
                for (_, x, y) in v {
                    out.push(self.item(kind, x, y, Side::S));
                }
            }
            Want::Near(px, py, f) => {
                let (w, h) = if matches!(f, Side::N | Side::S) { (a, d) } else { (d, a) };
                let mut v = Vec::new();
                for y in r.1..=r.3 - h + 1 {
                    for x in r.0..=r.2 - w + 1 {
                        let (cx, cy) = (x as f32 + w as f32 * 0.5, y as f32 + h as f32 * 0.5);
                        v.push(((cx - px).powi(2) + (cy - py).powi(2), x, y));
                    }
                }
                v.sort_by(|p, q| p.0.total_cmp(&q.0));
                for (_, x, y) in v {
                    let mut it = self.item(kind, x, y, f);
                    it.w = w;
                    it.h = h;
                    out.push(it);
                }
            }
            Want::WallNear(px, py) => {
                let mut all = Vec::new();
                for s in [Side::N, Side::W, Side::E, Side::S] {
                    along(self, s, &mut all);
                }
                let dist = |it: &Item| {
                    let (cx, cy) = (it.x as f32 + it.w as f32 * 0.5, it.y as f32 + it.h as f32 * 0.5);
                    (cx - px).powi(2) + (cy - py).powi(2)
                };
                all.sort_by(|p, q| dist(p).total_cmp(&dist(q)));
                out = all;
            }
            Want::At(x, y, f) => out.push(self.item(kind, x, y, f)),
        }
        out
    }

    /// Place `kind` in `room` where `want` says, the first candidate
    /// that fits. Returns its index in `items`.
    pub fn place(&mut self, kind: Furn, room: usize, want: Want) -> Option<usize> {
        let tall = matches!(kind.height(), Height::Tall | Height::Wall);
        for it in self.candidates(kind, room, want) {
            // Tall pieces only against a wall the camera looks at, or
            // the room behind them is hidden; anything hung, only where
            // the wall is not cut away.
            if tall && !matches!(it.face, Side::S | Side::E) {
                continue;
            }
            if self.put(it, Some(room)) {
                return Some(self.items.len() - 1);
            }
        }
        None
    }

    /// Place, trying each want in turn.
    pub fn place_any(&mut self, kind: Furn, room: usize, wants: &[Want]) -> Option<usize> {
        wants.iter().find_map(|&w| self.place(kind, room, w))
    }

    /// Something standing on another piece: a candle on a table.
    pub fn on(&mut self, kind: Furn, under: usize, at: (i32, i32)) {
        let lift = self.items[under].kind.top();
        let mut it = self.item(kind, at.0, at.1, self.items[under].face);
        it.w = 1;
        it.h = 1;
        it.solid = false;
        it.lift = lift;
        self.items.push(it);
    }

    /// A spot for a person.
    pub fn spot(&mut self, act: Act, at: (f32, f32), face: (f32, f32)) {
        let cell = ((at.0 * SUB as f32).floor() as i32, (at.1 * SUB as f32).floor() as i32);
        self.spots.push(Spot { act, at, face, cell });
    }

    fn finish(self) -> Plan {
        let b = self.inp.build;
        Plan {
            kind: b.kind,
            key: b.key,
            origin: (b.x0, b.y0),
            w: self.w,
            h: self.h,
            cells: self.cells,
            rooms: self.rooms,
            doors: self.doors,
            windows: self.windows,
            items: self.items,
            spots: self.spots,
            chimney: self.inp.chimney,
            eave: self.inp.eave,
            stilt: self.inp.stilt,
            household: self.inp.household,
        }
    }
}

#[cfg(test)]
mod tests;

// ---- placement sense ----

/// Which rooms a piece belongs in. Anything not named goes anywhere.
pub fn room_allows(k: Furn, p: Purpose) -> bool {
    use Purpose::*;
    match k {
        // Coats, boots and toys are not kept where people sleep, cradles
        // and toys are not under the cook's feet.
        Furn::Pegs | Furn::Boots => !matches!(p, Bedroom | Cubiculum | Cells | Triclinium),
        Furn::Washstand | Furn::Nightstand => matches!(p, Bedroom | Cubiculum | Hall),
        Furn::Cradle | Furn::Toys => matches!(p, Bedroom | Hall | Parlour | Cubiculum),
        Furn::Herbs => matches!(p, Kitchen | Hall | Pantry | Store | Guardroom | Watchroom),
        Furn::Bed => !matches!(p, Kitchen | Pantry | Parlour | Store),
        _ => true,
    }
}

/// Something with a fire in it.
pub fn is_fire(k: Furn) -> bool {
    matches!(k, Furn::Hearth | Furn::Stove | Furn::FirePit | Furn::Focus | Furn::Brazier)
}

fn is_seat(k: Furn) -> bool {
    matches!(k, Furn::Chair | Furn::Stool | Furn::Bench | Furn::Settle)
}

fn sleeps(k: Furn) -> bool {
    matches!(k, Furn::Bed | Furn::Cot | Furn::Pallet | Furn::Couch | Furn::Cradle)
}

/// Whether hung piece `hung` may share cells with `under`: over a table,
/// a counter or a chest, but never over a bed, a seat with a back, a
/// fire (herbs over the range excepted) or anything tall.
pub fn hangs_over(hung: Furn, under: Furn) -> bool {
    match under.height() {
        Height::Flat => true,
        Height::Wall | Height::Tall => false,
        Height::Low => {
            if sleeps(under) || under == Furn::Settle {
                false
            } else if is_fire(under) {
                // The Roman household shrine is kept over the cooking
                // bench.
                matches!(hung, Furn::Herbs | Furn::Lararium)
            } else {
                true
            }
        }
    }
}

/// The two rows of cells in front of a fire, across its width.
fn mouth(f: &Item) -> Vec<(i32, i32)> {
    if !matches!(f.kind, Furn::Hearth | Furn::Stove | Furn::Focus) {
        return Vec::new();
    }
    let (fx, fy) = f.face.step();
    let mut v = Vec::new();
    for c in f.cells() {
        for k in 1..=2 {
            let m = (c.0 + fx * k, c.1 + fy * k);
            if !f.covers(m) {
                v.push(m);
            }
        }
    }
    v
}

/// Cells between two pieces' footprints (0 if they touch).
fn gap_between(a: &Item, b: &Item) -> i32 {
    let dx = (b.x - (a.x + a.w - 1)).max(a.x - (b.x + b.w - 1)).max(0);
    let dy = (b.y - (a.y + a.h - 1)).max(a.y - (b.y + b.h - 1)).max(0);
    dx.max(dy)
}
