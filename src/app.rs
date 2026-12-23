use crate::fishdex::Fishdex;
use crate::fishing::{Fishing, FishingResult};
use crate::fishlist;
use crate::item::{Category, Item};
use crate::narrator::Narrator;
use crate::notes;
use crate::npc::{self, Npc};
use crate::player::Player;
use crate::quest;
use crate::save::{self, SaveData};
use crate::stats::{fish_catch_xp, Skills, Stats};
use crate::world::{biome_at, Biome, Tile, World};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod camp;
mod dialogue;
mod finds;
mod indoors;
mod keys;
#[cfg(test)]
mod menus_test;
pub(crate) mod popup;
pub(crate) mod preview;
pub use indoors::{Frame as IndoorFrame, Press as IndoorPress};
mod testlist;
// test-jump hook: checklist jumps and debug commands.
mod testjump;
// ---- sacred ----
#[cfg(test)]
pub(crate) use indoors::sacred_folk;
mod trinkets;
mod wayfarers;
mod farms;
mod ice;

/// A headline event surfaced at the top of the viewport. Each kind picks
/// its own border colour and prefix; the body is a plain string the
/// caller controls. Many banners can coexist · they stack vertically in
/// the order they were pushed.
#[derive(Clone)]
pub enum BannerKind {
    Discovery,
    Recipe,
    Achievement,
    Xp { level: u32, total_xp: u64 },
}

#[derive(Clone)]
pub struct Banner {
    pub kind: BannerKind,
    pub line: String,
    pub ttl_ticks: u32,
}

/// Reward awarded once when an encyclopedia's running counter crosses
/// `threshold`. Stacks with achievement chain rewards.
struct EncyclopediaMilestone {
    threshold: u32,
    label: &'static str,
    valu: u64,
    skill_points: u32,
    /// Persistent buff string (see `buffs::apply_effect`). None = no buff.
    permanent_effect: Option<&'static str>,
}

const FISHDEX_MILES: &[EncyclopediaMilestone] = &[
    EncyclopediaMilestone {
        threshold: 25,
        label: "Apprentice Naturalist",
        valu: 500,
        skill_points: 1,
        permanent_effect: None,
    },
    EncyclopediaMilestone {
        threshold: 50,
        label: "Field Cataloguer",
        valu: 2_000,
        skill_points: 1,
        permanent_effect: Some("luck:0.01"),
    },
    EncyclopediaMilestone {
        threshold: 100,
        label: "Hundred Hands",
        valu: 5_000,
        skill_points: 2,
        permanent_effect: Some("price_mult:0.02"),
    },
    EncyclopediaMilestone {
        threshold: 200,
        label: "Bestiary Keeper",
        valu: 15_000,
        skill_points: 3,
        permanent_effect: Some("luck:0.03"),
    },
    EncyclopediaMilestone {
        threshold: 350,
        label: "Living Library",
        valu: 60_000,
        skill_points: 5,
        permanent_effect: Some("price_mult:0.05"),
    },
    EncyclopediaMilestone {
        threshold: 500,
        label: "World Compendium",
        valu: 250_000,
        skill_points: 8,
        permanent_effect: Some("price_mult:0.08"),
    },
    EncyclopediaMilestone {
        threshold: 700,
        label: "All Things That Swim",
        valu: 1_200_000,
        skill_points: 15,
        permanent_effect: Some("price_mult:0.15"),
    },
    // post-700 long-tail rewards. each tier compounds the prior price/luck
    // buffs so a player who's chased every species sees their valu/hour
    // climb meaningfully even past the base fishdex.
    EncyclopediaMilestone {
        threshold: 900,
        label: "Cartographer of Scales",
        valu: 3_000_000,
        skill_points: 20,
        permanent_effect: Some("price_mult:0.10"),
    },
    EncyclopediaMilestone {
        threshold: 1100,
        label: "Shoalwarden",
        valu: 6_000_000,
        skill_points: 25,
        permanent_effect: Some("luck:0.05"),
    },
    EncyclopediaMilestone {
        threshold: 1300,
        label: "Codex Eternal",
        valu: 12_000_000,
        skill_points: 30,
        permanent_effect: Some("price_mult:0.12"),
    },
    EncyclopediaMilestone {
        threshold: 1500,
        label: "Many-Gilled God",
        valu: 30_000_000,
        skill_points: 50,
        permanent_effect: Some("price_mult:0.20"),
    },
];

const COOKBOOK_MILES: &[EncyclopediaMilestone] = &[
    EncyclopediaMilestone {
        threshold: 1,
        label: "First Mastery",
        valu: 500,
        skill_points: 1,
        permanent_effect: None,
    },
    EncyclopediaMilestone {
        threshold: 3,
        label: "Apprentice Cook",
        valu: 2_000,
        skill_points: 1,
        permanent_effect: Some("price_mult:0.01"),
    },
    EncyclopediaMilestone {
        threshold: 6,
        label: "Journeyman Cook",
        valu: 8_000,
        skill_points: 2,
        permanent_effect: Some("wait_mult:-0.01"),
    },
    EncyclopediaMilestone {
        threshold: 10,
        label: "Master Cook",
        valu: 30_000,
        skill_points: 3,
        permanent_effect: Some("price_mult:0.03"),
    },
    EncyclopediaMilestone {
        threshold: 15,
        label: "Grand Chef",
        valu: 100_000,
        skill_points: 5,
        permanent_effect: Some("walk_speed:0.02"),
    },
    EncyclopediaMilestone {
        threshold: 20,
        label: "Pantheon Palate",
        valu: 500_000,
        skill_points: 10,
        permanent_effect: Some("price_mult:0.10"),
    },
    // post-20 milestones reward true cookbook completionists. Total
    // recipes will keep growing as the game adds more · these scale
    // alongside without requiring fresh code per tier.
    EncyclopediaMilestone {
        threshold: 30,
        label: "Iron Spatula",
        valu: 1_500_000,
        skill_points: 15,
        permanent_effect: Some("xp_mult:0.05"),
    },
    EncyclopediaMilestone {
        threshold: 50,
        label: "Hearth Sovereign",
        valu: 5_000_000,
        skill_points: 25,
        permanent_effect: Some("price_mult:0.15"),
    },
    EncyclopediaMilestone {
        threshold: 80,
        label: "Last Course",
        valu: 15_000_000,
        skill_points: 40,
        permanent_effect: Some("global_xp_mult:0.10"),
    },
];

/// Something the object menu can do. Append new ones here and in
/// `ObjAction::label` / `App::object_actions` / `App::choose`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ObjAction {
    Interact,
    TalkTo,
    Inspect,
}

impl ObjAction {
    pub fn label(self) -> &'static str {
        match self {
            ObjAction::Interact => "Interact",
            ObjAction::TalkTo => "Talk to",
            ObjAction::Inspect => "Inspect",
        }
    }
}

/// The right-click menu on an object: where it was opened (cells), what
/// it offers, which row is lit, and where it was drawn (for clicks).
#[derive(Clone, Debug)]
pub struct ObjMenu {
    pub tile: (i32, i32),
    pub title: String,
    pub at: (u16, u16),
    pub items: Vec<ObjAction>,
    pub sel: usize,
    pub rect: Option<Rect>,
}

pub enum Scene {
    Overworld,
    RodShop {
        cursor: u32,
    },
    FishingSchool {
        cursor: usize,
        tab: usize,
    },
    Fishing(Fishing),
    Fishdex(Fishdex),
    NamePrompt(String),
    Dialogue {
        npc: &'static Npc,
        line: usize,
    },
    Notes(NotesBuf),
    /// The pack: equipment on a drawn body, the accessory bag, storage
    /// in category tabs and the workbench (`pack.rs`).
    Pack(Box<crate::pack::Pack>),
    Help(HelpTopic),
    Stats,
    Settings,
    Quests {
        cursor: usize,
    },
    /// The 3D relief map (`iso::relief`).
    Map {
        cam: crate::iso::relief::MapCam,
    },
    /// Hidden developer console. Only reachable via a SHA-512 gated command.
    /// Cursor selects an editable field or action; h/l adjust by step,
    /// H/L by big step, enter triggers actions.
    Debug {
        cursor: usize,
    },
    /// The Rod's loot-pool selector. Pressing `k` while in overworld with
    /// tier 202 equipped opens this. Picking a pool sets
    /// `current_pool_override` and lets the player fish anywhere.
    LootPool {
        cursor: usize,
    },
    /// Fishmonger sell flow: pick which fish (j/k navigate, enter),
    /// then how many (All / One / Custom X), then sell.
    Fishmonger {
        cursor: usize,
        step: FishmongerStep,
    },
    /// Type-the-ore minigame. Each keypress advances if it matches the
    /// next expected character of the ore's name; wrong keys are ignored.
    /// Completing the name grants the ore and consumes a vein charge.
    Mining(crate::mining::Mining),
    /// Tackle shop: 4 slot tabs (hat/vest/line/lure). h/l switch tab,
    /// j/k navigate tiers, enter buys the next tier of the active slot.
    TackleShop {
        slot_idx: usize,
        cursor: usize,
    },
    /// Bait shop: list of baits with current stock; enter buys 1, B equips
    /// the active bait. q/esc leaves.
    /// A town's crop store: memberships, the weekly share, selling
    /// produce back (`app::farms`).
    CropStore {
        town: (i32, i32),
        cursor: usize,
    },
    BaitShop {
        cursor: usize,
        /// A travelling merchant's pack rather than the village shop:
        /// the party selling, whose wares are `wayfarer::wares`.
        from: Option<u64>,
    },
    /// Shipwright hull-upgrade menu: cursor over the next available tier.
    /// Enter pays valu + wood, bumps `hull_tier` (and grants `has_boat` on
    /// the first build). q/esc leaves.
    Shipwright {
        cursor: usize,
    },
    /// Lumberjacking minigame: type the displayed F/G/H/J sequence to
    /// chop the tree. Wrong key locks input for 3s and halves the yield.
    Chopping(crate::chop::Chopping),
    /// Achievements menu: shows active (next-unmet) tier per chain plus
    /// completed-tier history at the bottom. q/esc leaves.
    Achievements {
        cursor: usize,
    },
    /// Boss fishing fight: two fish and two bars, F/V drive the left bar
    /// and J/N drive the right.
    Boss(crate::boss::Boss),
    /// Bug-net micro-game. The player faced a bug tile and pressed `f`.
    /// Space attempts the catch when the cursor is inside the target zone.
    BugCatch(crate::bug_catch::BugCatch),
    /// Scales spend menu. j/k pick an axis, enter spends 1 scale.
    Scales {
        cursor: usize,
    },
    /// Lure-bench crafting menu. j/k pick a recipe, enter crafts (consumes
    /// bait inputs + valu, writes to BaitStock).
    LureBench {
        cursor: usize,
    },
    /// Per-frame perf instrumentation viewer. esc/q leaves.
    Perf,
    /// Blacksmith menu. Reached by pressing `f` on a Blacksmith NPC.
    /// Branches to Smelt / Forge / sell-ore / sell-gear / leave.
    Blacksmith {
        cursor: u8,
    },
    /// Forged-gear sell picker. Lists every piece in `owned`; Enter sells
    /// the cursor row at (sum of ingot value in its recipe) * 1.10.
    SellGear {
        cursor: usize,
    },
    /// Blacksmith smelt UI. Lists every ore the player has at least
    /// `ore_per_ingot` of; cursor picks which row. Typing "smelt" once
    /// consumes that ore stack and produces one ingot of the same type.
    Smelt {
        cursor: usize,
        typed: String,
    },
    /// Blacksmith forge UI. Lists every gear def the player meets the
    /// blacksmithing-level + ingot + valu requirements for. Cursor picks
    /// a row; typing the gear's name forges it (consumes ingots + valu).
    Forge {
        cursor: usize,
        typed: String,
    },
}

#[derive(Clone, Debug)]
pub enum FishmongerStep {
    /// Browsing the basket · pick which fish type to sell.
    PickFish,
    /// A fish is chosen (`picked_name` + max available). Pick a quantity option.
    PickQuantity { picked: String, max: u64 },
    /// Custom quantity input · typed digits into `buf`.
    EnterQuantity {
        picked: String,
        max: u64,
        buf: String,
    },
    /// Final confirmation before money changes hands. Shows the total
    /// payout for transparency; y/Enter confirms, n/Esc cancels.
    Confirm {
        picked: String,
        qty: u64,
        total: u64,
    },
}

#[derive(Clone, Copy)]
pub enum HelpTopic {
    Controls,
    Commands,
}

pub struct NotesBuf {
    /// each line as its own String
    pub lines: Vec<String>,
    pub cursor_row: usize,
    pub cursor_col: usize,
}

impl NotesBuf {
    pub fn from_text(t: &str) -> Self {
        let lines: Vec<String> = if t.is_empty() {
            vec![String::new()]
        } else {
            t.split('\n').map(String::from).collect()
        };
        let last_row = lines.len().saturating_sub(1);
        let last_col = lines[last_row].chars().count();
        Self {
            lines,
            cursor_row: last_row,
            cursor_col: last_col,
        }
    }

    pub fn to_text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Input state. There are no play/normal modes any more: `Insert` is
/// the game (the name is kept so callers need not change) and `Command`
/// is the command palette popup, open while it holds the typed line.
pub enum Mode {
    Insert,
    Command(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CastPhase {
    Casting,
    Waiting,
    Biting,
}

pub struct CastState {
    pub phase: CastPhase,
    pub fish: &'static crate::fish::FishDef,
    pub bobber: (i32, i32),
    pub cast_pos: f32,
    pub cast_vel: f32,
    pub cast_strength: f32,
    pub wait_ticks_left: u32,
    pub bite_ticks_left: u32,
    /// `anim_tick` the line was released on, and the one the fish took
    /// the bait on. The renderer animates the throw and the bite mark
    /// off these; it has a continuous clock in the same units, so a
    /// stamp is all it needs and the animation is not a second clock.
    pub flew_at: u64,
    pub bit_at: u64,
    /// True when the bobber landed inside an active hotspot patch.
    /// Boosts catch speed and zeroes out the trash gate.
    pub hotspot: bool,
}

/// A step on a made road takes this much of the time of one off it.
const ROAD_STEP: f32 = 0.85;

/// Forced game viewport. Terminals smaller than (MIN_W, MIN_H) get an
/// apologetic "make the window bigger" message. Terminals at or beyond
/// (MAX_W, MAX_H) get blank letterbox padding around a viewport capped
/// at MAX_*. Anything in between renders at the real terminal size.
pub const MIN_W: u16 = 140;
pub const MIN_H: u16 = 30;
pub const MAX_W: u16 = 150;
pub const MAX_H: u16 = 50;

/// Computes the centered viewport rect inside the terminal area. Width
/// stretches between MIN_W and MAX_W; height between MIN_H and MAX_H.
pub fn viewport(frame: &ratatui::Frame) -> Rect {
    let full = frame.area();
    let w = full.width.min(MAX_W);
    let h = full.height.min(MAX_H);
    let x = full.x + full.width.saturating_sub(w) / 2;
    let y = full.y + full.height.saturating_sub(h) / 2;
    // The bottom row belongs to the status bar, so panels keep their own
    // bottom border (and the key hints welded into it) instead of having
    // the mode line painted over them.
    Rect {
        x,
        y,
        width: w,
        height: h.saturating_sub(STATUS_H),
    }
}

/// Height of the always-on status bar under the viewport.
pub const STATUS_H: u16 = 1;

/// The one-row strip directly beneath `viewport`.
pub fn status_area(frame: &ratatui::Frame) -> Rect {
    let v = viewport(frame);
    Rect {
        x: v.x,
        y: v.y + v.height,
        width: v.width,
        height: STATUS_H,
    }
}

fn render_too_small(frame: &mut ratatui::Frame, area: Rect) {
    let msg = format!(
        "Please lower the font size or stretch your terminal. (need {}x{}, have {}x{})",
        MIN_W, MIN_H, area.width, area.height,
    );
    let para = ratatui::widgets::Paragraph::new(msg)
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(ratatui::widgets::Wrap { trim: true });
    // center vertically too: use a 1-row band in the middle.
    let mid_y = area.y + area.height / 2;
    let band = Rect {
        x: area.x,
        y: mid_y,
        width: area.width,
        height: 3.min(area.bottom() - mid_y),
    };
    frame.render_widget(ratatui::widgets::Clear, area);
    frame.render_widget(para, band);
}

pub struct App {
    pub world: World,
    pub player: Player,
    pub scene: Scene,
    pub mode: Mode,
    /// Popup UI state: free scroll for text popups, the open dialogue.
    pub pop: popup::PopState,
    pub running: bool,
    pub anim_tick: u64,
    /// Purse attention flash. Armed whenever the balance moves, so money
    /// landing is visible without the player watching the corner.
    pub valu_flash: crate::theme::Flash,
    pub valu_flash_gain: bool,
    pub last_seen_valu: u64,
    pub rng_state: u32,
    pub caught: Vec<bool>,
    /// First-catch location per fish index (biome label, water type).
    /// `None` if never caught yet (or caught before tracking existed).
    pub caught_at: Vec<Option<(String, String)>>,
    /// First-catch context (time-of-day label, weather label, season label).
    pub caught_context: Vec<Option<(String, String, String)>>,
    /// Set when a cast becomes a hooked fight; consumed on catch to record
    /// the first-catch location for that species.
    pub pending_catch_loc: Option<(String, String)>,
    pub narrator: Narrator,
    /// quest id -> progress count
    pub quest_progress: HashMap<String, u32>,
    /// quest ids that have been completed and rewarded
    pub quest_done: Vec<String>,
    /// most recent biome the player stepped into
    pub current_biome: Option<Biome>,
    /// label currently shown in the location popup (village name or biome)
    pub current_location: Option<String>,
    /// shown when location changes, ticks down to 0
    pub biome_popup_ticks: u32,
    /// Active banner stack · discoveries, achievements, xp gains and any
    /// other "headline" event share this queue and render top-down so a
    /// burst of events doesn't have one obscure another.
    pub banners: Vec<Banner>,
    /// total valu earned lifetime (sum of quest rewards + sales)
    pub lifetime_valu: u64,
    /// time when this session started (for play-time stat)
    pub session_start: std::time::Instant,
    /// Tick of the last accepted step in the overworld and indoors, and
    /// how long that step takes in ticks. Caps the movement rate, and
    /// times the slide: both on the simulation clock, so the slide ends
    /// as the next step fires.
    step_tick: Option<u64>,
    step_ticks: f32,
    /// How far into the step the walk already was when it fired, in
    /// ticks. A step on a road takes a fraction of a tick less than one
    /// off it, and steps only fire on whole ticks, so the leftover is
    /// carried: the slide starts this far along, and has already begun
    /// toward the next tile when the step is due inside a tick.
    step_lead: f32,
    /// The player's stride, carried across steps, tiles and doors.
    pub(crate) walk_clock: crate::iso::WalkClock,
    /// When the current tick began, for the fraction of a tick elapsed.
    tick_at: std::time::Instant,
    /// Tile the player stepped off on the last accepted step; the view
    /// slides from it to the current tile.
    pub step_from: Option<(i32, i32)>,
    /// Road glide (see `road_glide`): how fully the tile stepped off and
    /// the tile stood on pull the drawn figure onto a road's centre
    /// line, each 0 to 1. Set on every step of a click-walk.
    glide_w: (f32, f32),
    /// Overworld tile under the mouse cursor, for the hover outline.
    pub hover_tile: Option<(i32, i32)>,
    /// Tile the player clicked and is walking toward, and the remaining
    /// route to it. The route is consumed one tile per tick by `tick`;
    /// `step_dispatch`'s own cooldown sets the pace, so a clicked walk
    /// moves at exactly the speed a held key would.
    pub walk_to: Option<(i32, i32)>,
    pub walk_path: std::collections::VecDeque<(i32, i32)>,
    /// Something right-clicked to be used: the walk goes to a tile beside
    /// it and, on arrival, the player turns to it and interacts.
    pub interact_at: Option<(i32, i32)>,
    /// The last tile right-clicked since the previous tick. Clicks only
    /// record and show the target; the route is planned once per tick,
    /// for whichever click came last, so mashing the button costs one
    /// search a tick rather than one a click (`resolve_click`).
    pending_click: Option<(i32, i32)>,
    /// What to do on arriving at `interact_at`.
    use_kind: ObjAction,
    /// The open right-click menu, if any.
    pub menu: Option<ObjMenu>,
    /// The weather as drawn, eased toward `current_weather` a tick at a
    /// time (`step_air`). `None` until the first tick, which takes the
    /// weather as it stands so a game loaded in a storm opens in one.
    pub air: Option<crate::iso::Air>,
    /// Ticks since nothing was falling, for the lull between one kind
    /// of weather and the next.
    air_rest: u32,
    /// Ticks spent failing to make progress along `walk_path`. Something
    /// can move into the route after it is planned (an NPC, the tide), so
    /// a walk that stops getting anywhere is abandoned rather than
    /// retried forever.
    pub walk_stall: u32,
    /// play time loaded from save (excluding this session)
    pub saved_play_secs: u64,
    /// id of the quest currently pinned to the top-left tracker
    pub pinned_quest: Option<String>,
    /// coarse map cells (each 4w x 2h world cells) the player has explored
    /// Per-dimension fog of war. Each dim keeps its own discovered tiles so
    /// surface exploration doesn't reveal the mines, and vice versa.
    pub seen_cells:
        std::collections::HashMap<crate::world::Dimension, std::collections::HashSet<(i32, i32)>>,
    pub stats: Stats,
    pub skills: Skills,
    pub buffs: crate::buffs::Buffs,
    pub skill_tree: crate::skill_tree::SkillTree,
    /// Node last learned in the school and the anim tick it happened on,
    /// for the unlock animation. Not saved.
    pub skill_flash: Option<(String, u64)>,
    /// Per-species catch count (parallel to `caught`). Mastery milestones
    /// at 1/5/10/25/50/100 each grant a skill point and a small permanent
    /// sale-value bonus for that species.
    pub mastery: Vec<u32>,
    /// Per-recipe cook count, parallel to `cooking::RECIPES`. Mastery
    /// milestones at 5/25/100 boost the dish's effect magnitude (additive
    /// to the buff's `magnitude` param). Length is auto-extended on load.
    pub cooking_mastery: Vec<u32>,
    /// Per-bug-species catch count, parallel to `bugs::defs()`. Append-only;
    /// length is zero-extended on load to match the current bug count.
    pub bugs_caught: Vec<u32>,
    /// Cells where a bug was picked today, keyed by (dim, x, y). Suppresses
    /// the bug glyph for the rest of the day so the same bug can't be
    /// caught twice. Cleared when `bugs_picked_day_id` falls behind the
    /// current game day.
    pub bugs_picked_today: std::collections::HashSet<(crate::world::Dimension, i32, i32)>,
    /// In-game day-id the picked set was last populated for. On day rollover
    /// the set is dropped and rebuilt.
    pub bugs_picked_day_id: u64,
    /// Cells where a soil patch was dug today. Shares the day-rollover with
    /// `bugs_picked_today`.
    pub soil_dug_today: std::collections::HashSet<(crate::world::Dimension, i32, i32)>,
    /// Wall-clock cooldown per foraged cell: keyed by (dim, x, y), value is
    /// the unix-seconds timestamp when the cell becomes searchable again.
    /// 30 minutes per harvest. Survives day rollover · the cooldown is the
    /// only gate, since a daily-only lock made the world feel barren.
    pub foraged_cooldown: std::collections::HashMap<(crate::world::Dimension, i32, i32), u64>,
    /// When the recent forages happened (wall-clock seconds), for the
    /// diminishing return in `try_forage_at`. Not saved: it only spans
    /// a couple of minutes.
    forage_recent: std::collections::VecDeque<u64>,
    /// Scales: persistent token currency. Drops at ~5% per fish catch.
    pub scales: u64,
    /// Per-axis token spend. Read via `scales_bonus(axis)` and applied
    /// additively in the appropriate stat path.
    pub scales_spent: std::collections::BTreeMap<String, u32>,
    /// Times the player has prestiged. +5% global xp_mult per stack.
    pub prestige_count: u32,
    /// Landmark capes the player has already unlocked. Read on tick to
    /// decide which `landmarks::landmarks()` entries still need firing.
    pub landmarks_unlocked: Vec<String>,
    /// Per-species shiny catch count, parallel to `caught`. Length is
    /// auto-extended on load.
    pub shiny_per_species: Vec<u32>,
    /// Tree anchor coords for the in-progress chopping minigame. Consumed
    /// (and cleared) on chop completion to mark exactly one tree as cut.
    pub pending_chop_anchor: Option<(i32, i32)>,
    /// Per-recipe "discovered" flag (parallel to `cooking::RECIPES`).
    /// Discovery happens automatically the moment the player catches any
    /// fish whose name appears in the recipe's ingredient list. Discovered
    /// recipes show up in the cookbook; undiscovered ones stay hidden.
    pub recipe_discovered: Vec<bool>,
    /// Highest fishdex milestone index already paid out (so the same
    /// reward isn't re-granted across saves). Indexes into FISHDEX_MILES.
    pub fishdex_milestones_granted: u32,
    /// Highest cookbook milestone index already paid out · indexes into
    /// COOKBOOK_MILES.
    pub cookbook_milestones_granted: u32,
    /// Total mastery milestones earned across all species (sum, not per-fish).
    /// Used to track skill-point granting so we never double-count.
    pub mastery_milestones: u32,
    /// Lifetime achievement progress (unlocked ids + total points granted).
    pub achievements: crate::achievements::AchievementProgress,
    /// Per-dimension first-visit flags. Persisted in save.
    pub visited_mines: bool,
    pub visited_atlantis: bool,
    pub visited_inferno: bool,
    /// When set, all future casts ignore biome/water and pull from this
    /// named loot pool ("cosmic", "infernal", "angelic", "mineral", ...).
    /// Only settable by The Rod's k-menu and cleared by selecting Default.
    pub current_pool_override: Option<String>,
    /// background autosave channel - thread coalesces and writes.
    autosave_tx: mpsc::Sender<SaveData>,
    last_autosave_at: Instant,
    last_autosave_hash: u64,
    pub cast: Option<CastState>,
    held_dir: Option<(i32, i32)>,
    held_until_tick: u64,
    /// Walking about inside a house (see `indoors`), and the zoom
    /// easing in or out of one.
    indoors: Option<indoors::Inside>,
    fade: Option<indoors::Fade>,
    /// The household at home, where the hour has them.
    indoor_folk: Vec<crate::iso::Indoor>,
    /// What the pointer is over indoors, for the highlight.
    indoor_hover: Option<indoors::Hit>,
    last_step_tick: u64,
    /// Vein cooldown / charge tracking. Keyed by (dim, x, y).
    pub veins: crate::mining::VeinMap,
    /// Bait consumed at cast time; applied (and cleared) on the next catch.
    /// Tuple is (effect_id, magnitude).
    pub bait_pending: Option<(String, f32)>,
    /// Fraction subtracted from this cast's wait time, derived from the
    /// bait's `bite_speed` axis at cast time. Cleared on cast end.
    pub bait_pending_bite_speed: f32,
    /// Pool the active bait pulls toward, with its weight multiplier. Read
    /// during fish selection; cleared on cast end.
    pub bait_pending_pool_pull: Option<(String, f32)>,
    /// Wandering faceless figures in the Mines. Empty when not in Mines or
    /// not yet spawned. Movement ticked in `tick`. NOT persisted.
    pub faceless: Vec<(i32, i32)>,
    /// Unix-secs timestamp at which the Mining XP boost (from a blessing)
    /// expires. 0 = no boost.
    pub mining_boost_until: u64,
    /// When set, the game will save+quit at this anim_tick. Used by the
    /// faceless-curse event to flush a few seconds of cursed log before
    /// kicking the player out.
    pub pending_quit_at: Option<u64>,
    /// Daily quest state. `day_id` is the UTC date when progress started;
    /// if today's date differs, progress resets and `completed` is cleared.
    pub daily_day_id: String,
    pub daily_progress: u32,
    pub daily_completed: bool,
    /// Bonus skill points granted by daily-quest completions across all
    /// days. Feeds skill_tree.available().
    pub daily_bonus_points: u32,
    /// Per-fish mastery challenge progress (challenge id -> current count).
    pub challenge_progress: std::collections::BTreeMap<String, u32>,
    /// Completed challenge ids · guarantees one-time reward.
    pub challenge_done: Vec<String>,
    /// Total skill points awarded by completed challenges (sum). Feeds
    /// `skill_tree.available`.
    pub challenge_bonus_points: u32,
    /// Last species caught (for streak detection). None at fresh start
    /// or after a non-matching catch.
    pub streak_species: Option<String>,
    pub streak_count: u32,
    /// Inverted stamina: walking/mining/interacting drain it, fishing
    /// restores it. Floor 0 (player must fish to act again).
    pub stamina: f32,
    /// Persisted user prefs (autosave interval, log lines, contrast).
    pub settings: Settings,
    /// Cursor for the settings menu.
    pub settings_cursor: usize,
    /// Currently active rolled bounty (None = no quest accepted). Player
    /// can hold at most one bounty at a time; complete or abandon to roll
    /// a fresh one.
    pub bounty: Option<crate::procedural_quests::ProceduralQuest>,
    /// Tutorial progress index. Each step fires a one-time hint then
    /// advances. Stops contributing chatter past TUTORIAL_STEPS.
    pub tutorial_step: u32,
    /// In-game month-id at which the cape last paid out. Updated by
    /// `tick_cape_payout` once per month rollover. Persisted.
    pub last_cape_payout_month: u64,
    /// Daily merchant counters. Reset when `last_market_day` changes.
    pub fish_sold_today: u32,
    pub ore_sold_today: u32,
    pub last_market_day: u64,
    /// Random countdown of steps before the next stamina drain event.
    /// Rerolled to 5..=20 every time it fires. NOT persisted (ephemeral
    /// per session is fine · at worst you get a slightly easy first walk).
    steps_until_drain: u32,
    /// Stamina bar ghost: where the fill was before the last spend, and
    /// the ticks it holds before easing down. Not persisted.
    stamina_trail: f32,
    stamina_trail_hold: u8,
    /// Discoveries taken, found and begun; also the curios searched.
    pub finds: crate::discoveries::Ledger,
    /// People on the roads and in the villages: see `wayfarer`.
    pub wayfarers: crate::wayfarer::Wayfarers,
    /// The people who live in the settlements: see `villagers`.
    pub villagers: crate::villagers::Villagers,
    /// The party the player has hailed and until which tick it waits.
    wf_hail: Option<(u64, u64)>,
    /// A trade put to the player and not yet taken: who offered it.
    wf_offer: Option<u64>,
    /// Parties that have given their gift or made their trade. Saved.
    pub wf_dealt: std::collections::BTreeSet<u64>,
    /// The playtest checklist rail: see `testlist`.
    pub testlist: testlist::TestList,
    /// test-jump hook: debug session state, never saved (`testjump`).
    pub(crate) jump: testjump::State,
    /// The camp set, saved (`camp`), and its live menu and minigames.
    pub(crate) camp: crate::camp::Camp,
    pub(crate) camp_rt: camp::Rt,
    /// Crop store memberships and takings. Saved (`farms::ledger`).
    pub farm_ledger: crate::farms::ledger::Ledger,
}

pub const TUTORIAL_STEPS: u32 = 10;

/// Baseline maximum stamina before Iron Lungs ranks.
pub const STAMINA_BASE_MAX: f32 = 100.0;

/// FNV-1a hash of the player's name. Used to seed the world so each name
/// produces a unique-but-deterministic map. Two players who pick the
/// same name will see the same world · that's the design intent (the
/// name *is* the seed; pick a different name for a different world).
pub fn seed_from_name(name: &str) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for b in name.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// User-tweakable preferences. Persisted in the save.
///
/// `#[serde(default)]` is on the container, not the fields: a save
/// written before any one of these existed simply takes it from
/// `Default`, and the same holds for whatever is added next.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub autosave_interval_secs: u32,
    pub log_lines: u16,
    pub high_contrast: bool,
    /// Redraw rate for the overworld, in Hz. Zero means uncapped: redraw
    /// as fast as the frame can be built. This is presentation only - the
    /// simulation stays on its own fixed tick, because the game's rules
    /// are written in ticks.
    pub refresh_hz: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autosave_interval_secs: 5,
            log_lines: 10,
            high_contrast: false,
            refresh_hz: 60,
        }
    }
}

/// Offered refresh rates, slowest first. Zero is uncapped.
pub const REFRESH_RATES: [u16; 8] = [30, 45, 60, 120, 144, 165, 240, 0];

impl Settings {
    /// Minimum wall time between redraws.
    pub fn frame_interval(&self) -> std::time::Duration {
        match self.refresh_hz {
            0 => std::time::Duration::ZERO,
            hz => std::time::Duration::from_secs_f64(1.0 / hz as f64),
        }
    }

    pub fn refresh_label(&self) -> String {
        match self.refresh_hz {
            0 => "max".to_string(),
            hz => format!("{hz}"),
        }
    }
}

impl App {
    pub fn new() -> Self {
        let mut app = Self::fresh();
        if let Some(data) = save::load_from_disk() {
            app.apply_save(&data);
            app.world.season = crate::gametime::season(app.total_play_secs());
            // If a dim's generator changed since the save was written
            // (e.g. labyrinth refactor moved walls around), the player's
            // saved coords might now be a wall. Sweep them onto the
            // nearest walkable cell before handing control back.
            app.snap_player_to_walkable();
            let who = if app.player.name.is_empty() {
                "angler".to_string()
            } else {
                app.player.name.clone()
            };
            app.narrator.say(format!("Welcome back, {who}."));
        } else {
            app.scene = Scene::NamePrompt(String::new());
            app.narrator.say("No save found - pick a name to begin.");
            app.narrator
                .say("Click to walk. i pack, q quests, m map, ? every key, : a command.");
        }
        app
    }

    fn fresh() -> Self {
        let mut narrator = Narrator::new();
        narrator.say("You arrive at the village.");
        narrator.say("Yellow D west = rod shop. Pink D east = fishing school. Dock is south.");
        narrator.say("click the ground: walk    f: interact    x: inspect    e: fishdex    ?: keys");
        Self {
            world: World::new(0xDEAD_BEEF),
            player: Player::spawn(),
            scene: Scene::Overworld,
            mode: Mode::Insert,
            pop: popup::PopState::default(),
            running: true,
            anim_tick: 0,
            valu_flash: crate::theme::Flash::default(),
            valu_flash_gain: true,
            last_seen_valu: 0,
            rng_state: 0xC0FF_EE42,
            caught: vec![false; fishlist::fish().len()],
            caught_at: vec![None; fishlist::fish().len()],
            caught_context: vec![None; fishlist::fish().len()],
            mastery: vec![0; fishlist::fish().len()],
            cooking_mastery: vec![0; crate::cooking::RECIPES.len()],
            bugs_caught: vec![0; crate::bugs::defs().len()],
            bugs_picked_today: std::collections::HashSet::new(),
            bugs_picked_day_id: 0,
            soil_dug_today: std::collections::HashSet::new(),
            foraged_cooldown: std::collections::HashMap::new(),
            forage_recent: std::collections::VecDeque::new(),
            scales: 0,
            scales_spent: std::collections::BTreeMap::new(),
            prestige_count: 0,
            landmarks_unlocked: Vec::new(),
            shiny_per_species: vec![0; fishlist::fish().len()],
            pending_chop_anchor: None,
            recipe_discovered: vec![false; crate::cooking::RECIPES.len()],
            banners: Vec::new(),
            fishdex_milestones_granted: 0,
            cookbook_milestones_granted: 0,
            mastery_milestones: 0,
            achievements: crate::achievements::AchievementProgress::default(),
            visited_mines: false,
            visited_atlantis: false,
            visited_inferno: false,
            pending_catch_loc: None,
            narrator,
            quest_progress: HashMap::new(),
            quest_done: Vec::new(),
            current_biome: None,
            current_location: None,
            biome_popup_ticks: 0,
            lifetime_valu: 0,
            session_start: std::time::Instant::now(),
            step_tick: None,
            step_ticks: 1.0,
            step_lead: 0.0,
            walk_clock: crate::iso::WalkClock::default(),
            tick_at: std::time::Instant::now(),
            step_from: None,
            glide_w: (0.0, 0.0),
            hover_tile: None,
            walk_to: None,
            walk_path: std::collections::VecDeque::new(),
            interact_at: None,
            pending_click: None,
            use_kind: ObjAction::Interact,
            menu: None,
            air: None,
            air_rest: 0,
            walk_stall: 0,
            saved_play_secs: 0,
            pinned_quest: None,
            seen_cells: std::collections::HashMap::new(),
            stats: Stats::default(),
            skills: Skills::default(),
            buffs: crate::buffs::Buffs::default(),
            skill_tree: crate::skill_tree::SkillTree::default(),
            skill_flash: None,
            current_pool_override: None,
            autosave_tx: spawn_autosaver(),
            last_autosave_at: Instant::now(),
            last_autosave_hash: 0,
            cast: None,
            held_dir: None,
            held_until_tick: 0,
            indoors: None,
            fade: None,
            indoor_folk: Vec::new(),
            indoor_hover: None,
            last_step_tick: 0,
            veins: crate::mining::VeinMap::new(),
            bait_pending: None,
            bait_pending_bite_speed: 0.0,
            bait_pending_pool_pull: None,
            faceless: Vec::new(),
            mining_boost_until: 0,
            pending_quit_at: None,
            daily_day_id: String::new(),
            daily_progress: 0,
            daily_completed: false,
            daily_bonus_points: 0,
            challenge_progress: std::collections::BTreeMap::new(),
            challenge_done: Vec::new(),
            challenge_bonus_points: 0,
            streak_species: None,
            streak_count: 0,
            stamina: STAMINA_BASE_MAX,
            settings: Settings::default(),
            settings_cursor: 0,
            bounty: None,
            tutorial_step: 0,
            last_cape_payout_month: 0,
            fish_sold_today: 0,
            ore_sold_today: 0,
            last_market_day: 0,
            steps_until_drain: 10,
            stamina_trail: STAMINA_BASE_MAX,
            stamina_trail_hold: TRAIL_IDLE,
            finds: Default::default(),
            wayfarers: crate::wayfarer::Wayfarers::behind(),
            villagers: crate::villagers::Villagers::behind(),
            wf_hail: None,
            wf_offer: None,
            wf_dealt: Default::default(),
            testlist: Default::default(),
            jump: Default::default(),
            camp: Default::default(),
            camp_rt: Default::default(),
            farm_ledger: Default::default(),
        }
    }

    pub fn total_play_secs(&self) -> u64 {
        self.saved_play_secs + self.session_start.elapsed().as_secs()
    }

    fn quest_progress(&mut self, kind: &str, target: &str) {
        self.tick_quest_progress(kind, target, false);
        self.tick_daily_progress(kind, target);
    }

    fn quest_progress_silent(&mut self, kind: &str, target: &str) {
        self.tick_quest_progress(kind, target, true);
        self.tick_daily_progress(kind, target);
    }

    fn refresh_daily(&mut self) {
        let today = crate::daily::today_id();
        if today != self.daily_day_id {
            self.daily_day_id = today;
            self.daily_progress = 0;
            self.daily_completed = false;
            if let Some(def) = crate::daily::today_def() {
                self.narrator.say(format!("Today's daily: {}", def.title));
            }
        }
    }

    fn tick_daily_progress(&mut self, kind: &str, target: &str) {
        if self.daily_completed {
            return;
        }
        self.refresh_daily();
        let Some(def) = crate::daily::today_def() else {
            return;
        };
        if def.kind != kind {
            return;
        }
        // "any" target matches anything of the right kind.
        if def.target != "any" && !def.target.eq_ignore_ascii_case(target) {
            return;
        }
        self.daily_progress = self.daily_progress.saturating_add(1);
        if self.daily_progress >= def.count {
            self.daily_completed = true;
            self.player.valu = self.player.valu.saturating_add(def.reward_valu);
            self.lifetime_valu = self.lifetime_valu.saturating_add(def.reward_valu);
            self.stats.valu_earned = self.stats.valu_earned.saturating_add(def.reward_valu);
            self.daily_bonus_points = self.daily_bonus_points.saturating_add(def.reward_points);
            self.narrator.say(format!(
                "*** Daily complete: {} (+{}$V, +{} skill point{}). ***",
                def.title,
                def.reward_valu,
                def.reward_points,
                if def.reward_points == 1 { "" } else { "s" }
            ));
        }
    }

    fn tick_quest_progress(&mut self, kind: &str, target: &str, silent: bool) {
        for q in quest::quests() {
            if self.quest_done.contains(&q.id) {
                continue;
            }
            if q.objective.kind != kind || q.objective.target != target {
                continue;
            }
            let entry = self.quest_progress.entry(q.id.clone()).or_insert(0);
            *entry += 1;
            let cur = *entry;
            if cur >= q.objective.count {
                self.player.valu = self.player.valu.saturating_add(q.reward.valu);
                self.lifetime_valu = self.lifetime_valu.saturating_add(q.reward.valu);
                self.stats.valu_earned = self.stats.valu_earned.saturating_add(q.reward.valu);
                self.stats.quests_completed += 1;
                self.quest_done.push(q.id.clone());
                self.narrator
                    .say(format!("Task complete: {} (+{}$V)", q.title, q.reward.valu));
                for item in &q.reward.items {
                    self.grant_reward(item, &q.title);
                }
            } else if !silent {
                self.narrator
                    .say(format!("{}: {}/{}", q.title, cur, q.objective.count));
            }
        }
    }

    fn apply_save(&mut self, data: &SaveData) {
        self.player.x = data.player_x;
        self.player.y = data.player_y;
        self.player.name = data.name.clone();
        self.player.valu = data.valu;
        self.player.inventory = data
            .inventory
            .iter()
            .filter_map(|n| fishlist::fish().iter().find(|f| &f.name == n))
            .collect();
        self.player.fossils = data
            .fossils
            .iter()
            .filter_map(|n| fishlist::fish().iter().find(|f| &f.name == n))
            .collect();
        if data.caught.len() == self.caught.len() {
            self.caught = data.caught.clone();
        } else {
            for (i, &c) in data.caught.iter().enumerate() {
                if let Some(slot) = self.caught.get_mut(i) {
                    *slot = c;
                }
            }
        }
        for (i, loc) in data.caught_at.iter().enumerate() {
            if let Some(slot) = self.caught_at.get_mut(i) {
                if slot.is_none() {
                    *slot = loc.clone();
                }
            }
        }
        for (i, ctx) in data.caught_context.iter().enumerate() {
            if let Some(slot) = self.caught_context.get_mut(i) {
                if slot.is_none() {
                    *slot = ctx.clone();
                }
            }
        }
        self.world = World::new(data.world_seed);
        self.world.dim = data.dim;
        kick_off_pregen(data.world_seed);
        if data.rng_state != 0 {
            self.rng_state = data.rng_state;
        }
        self.quest_progress = data.quest_progress.iter().cloned().collect();
        self.quest_done = data.quest_done.clone();
        self.player.items = data.items.clone();
        self.lifetime_valu = data.lifetime_valu_earned;
        self.saved_play_secs = data.play_time_secs;
        self.pinned_quest = data.pinned_quest.clone();
        // Backcompat: old saves wrote a flat seen_cells (surface only). New
        // saves use seen_by_dim with the dimension stored per-cell.
        self.seen_cells.clear();
        let surface_set = self
            .seen_cells
            .entry(crate::world::Dimension::Surface)
            .or_default();
        for &(x, y) in &data.seen_cells {
            surface_set.insert((x, y));
        }
        for &(dim, x, y) in &data.seen_by_dim {
            self.seen_cells.entry(dim).or_default().insert((x, y));
        }
        self.stats = data.stats.clone();
        self.skills = data.skills.clone();
        self.buffs = data.buffs.clone();
        self.skill_tree = data.skill_tree.clone();
        self.skill_tree.migrate();
        self.player.has_boat = data.has_boat;
        self.player.has_pickaxe = data.has_pickaxe;
        self.player.has_bug_net = data.has_bug_net;
        // Bugs caught: zero-extend to current bug count so JSON appends
        // don't shift old saves' mastery counts onto the wrong species.
        let nb = crate::bugs::defs().len();
        self.bugs_caught = data.bugs_caught.clone();
        self.bugs_caught.resize(nb, 0);
        // Picked-today set survives a reload within the same in-game day.
        // On day rollover we drop it so today's bugs spawn fresh.
        let today = crate::gametime::game_days(data.play_time_secs);
        if data.bugs_picked_day_id == today {
            self.bugs_picked_today = data.bugs_picked.iter().copied().collect();
            self.bugs_picked_day_id = today;
            self.soil_dug_today = data.soil_dug.iter().copied().collect();
        } else {
            self.bugs_picked_today.clear();
            self.soil_dug_today.clear();
            self.bugs_picked_day_id = today;
        }
        // Forage cooldowns survive day rollover; they're wall-clock 30-min
        // timers, not per-day locks.
        self.foraged_cooldown = data
            .foraged_cooldowns
            .iter()
            .map(|&(d, x, y, ready)| ((d, x, y), ready))
            .collect();
        self.scales = data.scales;
        self.scales_spent = data.scales_spent.clone();
        self.prestige_count = data.prestige_count;
        self.landmarks_unlocked = data.landmarks_unlocked.clone();
        // Shiny counts: zero-extend to current fish count so JSON appends
        // don't shift old saves' counts onto the wrong species.
        let nf = fishlist::fish().len();
        self.shiny_per_species = data.shiny_per_species.clone();
        self.shiny_per_species.resize(nf, 0);
        self.player.has_shiny_charm = data.has_shiny_charm;
        if !data.mastery.is_empty() {
            let n = self.mastery.len();
            for (i, &v) in data.mastery.iter().enumerate().take(n) {
                self.mastery[i] = v;
            }
        }
        self.mastery_milestones = data.mastery_milestones;
        self.achievements = data.achievements.clone();
        self.visited_mines = data.visited_mines;
        self.visited_atlantis = data.visited_atlantis;
        self.visited_inferno = data.visited_inferno;
        self.player.tackle = data.tackle.clone();
        self.player.bait = data.bait.clone();
        self.player.gear = data.gear.clone();
        self.player.ingots = data.ingots.clone();
        self.last_cape_payout_month = data.last_cape_payout_month;
        self.fish_sold_today = data.fish_sold_today;
        self.ore_sold_today = data.ore_sold_today;
        self.last_market_day = data.last_market_day;
        self.player.hull_tier = data.hull_tier;
        self.player.crew_hunger = data.crew_hunger;
        self.player.biofuel = data.biofuel;
        self.player.wood = data.wood;
        // Cooking mastery array: zero-extend or truncate to match the
        // current recipe count so JSON additions don't break old saves.
        let n = crate::cooking::RECIPES.len();
        self.cooking_mastery = data.cooking_mastery.clone();
        self.cooking_mastery.resize(n, 0);
        // Recipe discovery is derived from caught[] · every recipe whose
        // ingredient list mentions any fish the player has already caught
        // is auto-discovered on load. Cheap and avoids a new save field.
        self.recipe_discovered = vec![false; n];
        let caught: Vec<&crate::fish::FishDef> = fishlist::fish()
            .iter()
            .enumerate()
            .filter(|(i, _)| self.caught.get(*i).copied().unwrap_or(false))
            .map(|(_, f)| f)
            .collect();
        for (ri, r) in crate::cooking::RECIPES.iter().enumerate() {
            let cooked = self.cooking_mastery.get(ri).copied().unwrap_or(0) > 0;
            if cooked || caught.iter().any(|f| crate::cooking::names_fish(r, f)) {
                self.recipe_discovered[ri] = true;
            }
        }
        self.fishdex_milestones_granted = data.fishdex_milestones_granted;
        self.cookbook_milestones_granted = data.cookbook_milestones_granted;
        self.world.chopped.clear();
        for &(x, y, t) in &data.chopped_trees {
            self.world.chopped.insert((x, y), t);
        }
        self.world.prune_chopped();
        self.world.opened_chests.clear();
        for &xy in &data.opened_chests {
            self.world.opened_chests.insert(xy);
        }
        self.player.accessories = data.accessories.clone();
        self.player.wardrobe = data.wardrobe.clone();
        self.finds = data.discoveries.clone();
        self.wf_dealt = data.wayfarers_dealt.iter().copied().collect();
        self.camp = data.camp.clone();
        self.farm_ledger = data.farms.clone();
        let seed = self.world.seed;
        for name in self.farm_ledger.drop_missing(|t| crate::farms::farm_of_town(t, seed).is_some()) {
            self.narrator.say(format!("{name} is gone from the map; its crop store membership was dropped."));
        }
        self.roll_up_lost_camp();
        for &(dim, x, y) in &data.curios_searched {
            self.finds.spent.insert(crate::discoveries::pack(dim, x, y));
        }
        crate::discoveries::publish(&self.finds);
        self.migrate_equipment(data.equipment_v);
        // Legacy save with `has_boat=true` but no hull tier? Treat it as
        // tier 1 with a fresh tank so the player keeps the boat they paid for.
        if self.player.has_boat && self.player.hull_tier == 0 {
            self.player.hull_tier = 1;
            self.player.biofuel = self.player.biofuel.max(50);
        }
        self.daily_day_id = data.daily_day_id.clone();
        self.daily_progress = data.daily_progress;
        self.daily_completed = data.daily_completed;
        self.daily_bonus_points = data.daily_bonus_points;
        self.challenge_progress = data.challenge_progress.clone();
        self.challenge_done = data.challenge_done.clone();
        self.challenge_bonus_points = data.challenge_bonus_points;
        self.streak_species = data.streak_species.clone();
        self.streak_count = data.streak_count;
        self.mining_boost_until = data.mining_boost_until;
        self.stamina = data.stamina.clamp(0.0, self.stamina_max());
        self.stamina_trail = self.stamina;
        self.stamina_trail_hold = TRAIL_IDLE;
        self.settings = data.settings.clone();
        self.bounty = data.bounty.clone();
        self.tutorial_step = data.tutorial_step;
        self.veins = data
            .veins
            .iter()
            .map(|&(dim, x, y, charges, ready)| {
                (
                    (dim, x, y),
                    crate::mining::VeinState {
                        charges_used: charges,
                        ready_at_secs: ready,
                    },
                )
            })
            .collect();
        self.show_veins();
        self.player.rods = if data.rods.max_owned == 0 {
            crate::rod::OwnedRods {
                max_owned: 1,
                equipped: 1,
            }
        } else {
            data.rods
        };
        if self.world.dim == crate::world::Dimension::Surface {
            self.snap_player_to_open_ground();
        }
    }

    fn current_save(&self) -> SaveData {
        SaveData {
            name: self.player.name.clone(),
            // Indoors is not saved: a save made in a house wakes on
            // its doorstep.
            player_x: self.indoors.as_ref().map_or(self.player.x, |i| i.plan.doorstep().0),
            player_y: self.indoors.as_ref().map_or(self.player.y, |i| i.plan.doorstep().1),
            valu: self.player.valu,
            inventory: self
                .player
                .inventory
                .iter()
                .map(|f| f.name.to_string())
                .collect(),
            fossils: self
                .player
                .fossils
                .iter()
                .map(|f| f.name.to_string())
                .collect(),
            caught: self.caught.clone(),
            world_seed: self.world.seed,
            rng_state: self.rng_state,
            play_time_secs: self.total_play_secs(),
            lifetime_valu_earned: self.lifetime_valu,
            quest_progress: self
                .quest_progress
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            quest_done: self.quest_done.clone(),
            items: self.player.items.clone(),
            pinned_quest: self.pinned_quest.clone(),
            // legacy field · surface tiles only, written for old loaders
            seen_cells: self
                .seen_cells
                .get(&crate::world::Dimension::Surface)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default(),
            seen_by_dim: self
                .seen_cells
                .iter()
                .flat_map(|(d, set)| set.iter().map(move |(x, y)| (*d, *x, *y)))
                .collect(),
            stats: self.stats.clone(),
            skills: self.skills.clone(),
            rods: self.player.rods,
            caught_at: self.caught_at.clone(),
            caught_context: self.caught_context.clone(),
            buffs: self.buffs.clone(),
            skill_tree: self.skill_tree.clone(),
            has_boat: self.player.has_boat,
            has_pickaxe: self.player.has_pickaxe,
            dim: self.world.dim,
            mastery: self.mastery.clone(),
            mastery_milestones: self.mastery_milestones,
            achievements: self.achievements.clone(),
            visited_mines: self.visited_mines,
            visited_atlantis: self.visited_atlantis,
            visited_inferno: self.visited_inferno,
            tackle: self.player.tackle.clone(),
            bait: self.player.bait.clone(),
            daily_day_id: self.daily_day_id.clone(),
            daily_progress: self.daily_progress,
            daily_completed: self.daily_completed,
            daily_bonus_points: self.daily_bonus_points,
            challenge_progress: self.challenge_progress.clone(),
            challenge_done: self.challenge_done.clone(),
            challenge_bonus_points: self.challenge_bonus_points,
            streak_species: self.streak_species.clone(),
            streak_count: self.streak_count,
            mining_boost_until: self.mining_boost_until,
            veins: self
                .veins
                .iter()
                .map(|(&(dim, x, y), v)| (dim, x, y, v.charges_used, v.ready_at_secs))
                .collect(),
            stamina: self.stamina,
            settings: self.settings.clone(),
            bounty: self.bounty.clone(),
            tutorial_step: self.tutorial_step,
            gear: self.player.gear.clone(),
            ingots: self.player.ingots.clone(),
            last_cape_payout_month: self.last_cape_payout_month,
            fish_sold_today: self.fish_sold_today,
            ore_sold_today: self.ore_sold_today,
            last_market_day: self.last_market_day,
            hull_tier: self.player.hull_tier,
            crew_hunger: self.player.crew_hunger,
            biofuel: self.player.biofuel,
            wood: self.player.wood,
            cooking_mastery: self.cooking_mastery.clone(),
            fishdex_milestones_granted: self.fishdex_milestones_granted,
            cookbook_milestones_granted: self.cookbook_milestones_granted,
            chopped_trees: self
                .world
                .chopped
                .iter()
                .map(|(&(x, y), &t)| (x, y, t))
                .collect(),
            opened_chests: self.world.opened_chests.iter().copied().collect(),
            bugs_caught: self.bugs_caught.clone(),
            has_bug_net: self.player.has_bug_net,
            bugs_picked: self.bugs_picked_today.iter().copied().collect(),
            bugs_picked_day_id: self.bugs_picked_day_id,
            soil_dug: self.soil_dug_today.iter().copied().collect(),
            foraged: Vec::new(),
            foraged_cooldowns: self
                .foraged_cooldown
                .iter()
                .map(|(&(d, x, y), &ready)| (d, x, y, ready))
                .collect(),
            scales: self.scales,
            scales_spent: self.scales_spent.clone(),
            prestige_count: self.prestige_count,
            landmarks_unlocked: self.landmarks_unlocked.clone(),
            shiny_per_species: self.shiny_per_species.clone(),
            has_shiny_charm: self.player.has_shiny_charm,
            accessories: self.player.accessories.clone(),
            wardrobe: self.player.wardrobe.clone(),
            equipment_v: trinkets::EQUIPMENT_V,
            discoveries: self.finds.clone(),
            curios_searched: Vec::new(),
            wayfarers_dealt: self.wf_dealt.iter().copied().collect(),
            camp: self.camp.clone(),
            farms: self.farm_ledger.clone(),
        }
    }

    /// Consume one fish of the given species from inventory, restore some
    /// stamina (difficulty * 5), and grant a small permanent buff scaled
    /// to the species's difficulty. Unique fish (Fish, Five Elders) can't
    /// be cooked.
    /// Sum the landmark-reward bonus for an axis across every unlocked cape.
    pub fn landmark_bonus(&self, axis: &str) -> f32 {
        let mut acc = 0.0f32;
        for id in &self.landmarks_unlocked {
            if let Some(l) = crate::landmarks::def_by_id(id) {
                acc += match axis {
                    "xp_mult" => l.reward.xp_mult,
                    "valu_mult" => l.reward.valu_mult,
                    "rare_chance" => l.reward.rare_chance,
                    _ => 0.0,
                };
            }
        }
        acc
    }

    /// Per-tick landmark check. Fires any unmet landmark whose criteria now
    /// hold, narrates the unlock, and records the id so it stays unlocked.
    fn check_landmarks(&mut self) {
        let total = fishlist::fish()
            .iter()
            .filter(|f| !f.unique && !f.joke)
            .count()
            .max(1);
        let caught = fishlist::fish()
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.unique && !f.joke)
            .filter(|(i, _)| self.caught.get(*i).copied().unwrap_or(false))
            .count();
        let pct = ((caught as f32) / (total as f32) * 100.0) as u8;
        let mut visited: Vec<&'static str> = Vec::new();
        if self.visited_atlantis {
            visited.push("Atlantis");
        }
        if self.visited_inferno {
            visited.push("Inferno");
        }
        if self.visited_mines {
            visited.push("Mines");
        }
        // Surface dims with sentinel-string match by current/visited dim.
        // For "All Blue" we treat the lifetime visit as "have we ever been".
        // No dedicated flag yet, so derive from current dim:
        if matches!(self.world.dim, crate::world::Dimension::AllBlue) {
            visited.push("All Blue");
        }
        let snap = crate::landmarks::Snapshot {
            catches: self.stats.fish_caught,
            fishdex_pct: pct,
            rod_tier: self.player.rods.max_owned,
            bugs_caught: self.bugs_caught.iter().map(|&c| c as u64).sum(),
            play_hours: self.total_play_secs() / 3600,
            visited_dim_labels: visited,
        };
        for l in crate::landmarks::landmarks() {
            if self.landmarks_unlocked.iter().any(|id| id == &l.id) {
                continue;
            }
            if crate::landmarks::criteria_met(&l.criteria, &snap) {
                self.landmarks_unlocked.push(l.id.clone());
                self.narrator.say(format!(
                    "*** Landmark: {} unlocked. (+{:.0}% xp, +{:.0}% valu, +{:.0}% rare) ***",
                    l.name,
                    l.reward.xp_mult * 100.0,
                    l.reward.valu_mult * 100.0,
                    l.reward.rare_chance * 100.0,
                ));
            }
        }
    }

    /// Prestige: the fishdex threshold scales DOWN with stacks so the
    /// re-grind shrinks each loop. First prestige asks for 95% completion;
    /// after that the bar drops by 3% per existing stack, floored at 70%.
    /// On commit, resets skill-tree allocations and bumps the prestige
    /// counter (each stack grants +5% global xp_mult).
    fn prestige_required_pct(&self) -> f32 {
        let dropped = self.prestige_count.min(8) as f32 * 0.03;
        (0.95 - dropped).max(0.70)
    }

    /// Prestige keeps every form of knowledge: the fishdex `caught` flags,
    /// per-species mastery, bug mastery, recipe_discovered, cooking_mastery,
    /// achievements, encyclopedia milestones already granted, lifetime
    /// stats, skill xp totals, inventory (basket, fossils, items, bait,
    /// rods, gear, tackle), valu, wood, hull tier, landmarks_unlocked,
    /// pickaxe / boat / bug-net possession.
    ///
    /// Only skill_tree allocations are reset (so the player can re-pick a
    /// build with the +5% xp_mult bonus). When `regen_map` is true we also
    /// pick a fresh world seed and wipe coord-tied caches (seen tiles,
    /// chopped trees, forage cooldowns, vein cooldowns, faceless, bugs/
    /// soil tracked today).
    fn do_prestige(&mut self, regen_map: bool) {
        let total = fishlist::fish()
            .iter()
            .filter(|f| !f.unique && !f.joke)
            .count() as u32;
        let caught: u32 = fishlist::fish()
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.unique && !f.joke)
            .filter(|(i, _)| self.caught.get(*i).copied().unwrap_or(false))
            .count() as u32;
        if total == 0 {
            self.narrator.say("No fish defined.".to_string());
            return;
        }
        let pct = (caught as f32) / (total as f32);
        let need = self.prestige_required_pct();
        if pct < need {
            self.narrator.say(format!(
                "Prestige requires {:.0}% fishdex: {caught}/{total} ({:.0}%).",
                need * 100.0,
                pct * 100.0
            ));
            return;
        }
        self.skill_tree = crate::skill_tree::SkillTree::default();
        self.prestige_count = self.prestige_count.saturating_add(1);
        if regen_map {
            // Derive a fresh seed from the player name AND the new stack
            // count so each prestige loop produces a different world.
            let base = seed_from_name(&self.player.name);
            let new_seed = base
                .wrapping_mul(2_654_435_761)
                .wrapping_add(self.prestige_count.wrapping_mul(0xC0FF_EE17));
            let new_seed = if new_seed == 0 { 1 } else { new_seed };
            self.world = World::new(new_seed);
            self.rng_state = new_seed ^ 0xC0FF_EE42;
            // wipe everything tied to specific world coordinates
            self.seen_cells.clear();
            self.foraged_cooldown.clear();
            self.bugs_picked_today.clear();
            self.soil_dug_today.clear();
            self.veins.clear();
            self.faceless.clear();
            self.player.x = 0;
            self.player.y = 2;
            kick_off_pregen(new_seed);
            self.narrator.say(format!(
                "*** PRESTIGE {}. Skill tree reset. Map reborn. +5% global xp permanent. ***",
                self.prestige_count
            ));
        } else {
            self.narrator.say(format!(
                "*** PRESTIGE {}. Skill tree reset; +5% global xp permanent. ***",
                self.prestige_count
            ));
        }
    }

    /// Permanent global xp mult from prestige stacks. +5% per stack.
    pub fn prestige_xp_mult(&self) -> f32 {
        1.0 + (self.prestige_count as f32) * 0.05
    }

    /// Craft a lure at the bait bench. Consumes inputs + valu, writes the
    /// output bait id to the player's stock. Refuses gracefully if any
    /// input is short or the player can't afford the valu cost.
    fn craft_lure(&mut self, idx: usize) {
        let recipes = crate::lure_recipes::recipes();
        let Some(r) = recipes.get(idx) else { return };
        if self.player.valu < r.valu_cost {
            self.narrator.say(format!(
                "Need {}$V for {} · have {}$V.",
                r.valu_cost, r.name, self.player.valu
            ));
            return;
        }
        for inp in &r.inputs {
            let have = self.player.bait.count(&inp.bait_id);
            if have < inp.count {
                let label = crate::bait::def_by_id(&inp.bait_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| inp.bait_id.clone());
                self.narrator
                    .say(format!("Need {} {} (have {}).", inp.count, label, have));
                return;
            }
        }
        // Commit.
        for inp in &r.inputs {
            let entry = self
                .player
                .bait
                .stock
                .entry(inp.bait_id.clone())
                .or_insert(0);
            *entry = entry.saturating_sub(inp.count);
        }
        self.player.valu = self.player.valu.saturating_sub(r.valu_cost);
        self.player.bait.add(&r.output_bait_id, r.output_count);
        let out_label = crate::bait::def_by_id(&r.output_bait_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| r.output_bait_id.clone());
        self.narrator
            .say(format!("Crafted {}x {}.", r.output_count, out_label));
    }

    /// Permanent additive bonus for a scales-spendable axis. 0.0005 per
    /// token spent on the matching axis, capped at 1000 tokens per axis
    /// (i.e. max +50% per axis).
    pub fn scales_bonus(&self, axis: &str) -> f32 {
        let spent = self.scales_spent.get(axis).copied().unwrap_or(0).min(1000);
        (spent as f32) * 0.0005
    }

    /// Axes the player can spend scales on.
    pub const SCALES_AXES: &'static [&'static str] = &[
        "rare_chance",
        "catch_speed",
        "valu_mult",
        "xp_mult",
        "bite_speed",
    ];

    /// Total mastery (catches) across all non-unique, non-joke fish of the
    /// given difficulty band. Used by the rod-mastery gate.
    fn mastery_count_at_difficulty(&self, diff: u8) -> u32 {
        fishlist::fish()
            .iter()
            .enumerate()
            .filter(|(_, f)| f.difficulty == diff && !f.unique && !f.joke)
            .map(|(i, _)| self.mastery.get(i).copied().unwrap_or(0))
            .sum()
    }

    /// True when the player has cleared the mastery gate for a rod tier.
    fn mastery_gate_met(&self, gate: (u8, u32)) -> bool {
        let (diff, count) = gate;
        self.mastery_count_at_difficulty(diff) >= count
    }

    /// Process up to `count` fish of `name` into bait chunks. Each fish
    /// yields `1 + difficulty/3` chunks, tagged `fish:<slug>` so the bait
    /// shop and consume path see it. Unique / joke fish are refused.
    /// Convert raw ore items into ore-bait stock so the player can equip
    /// them. One ore item -> one ore-bait charge. `arg` is the ore name
    /// ("ruby", "emerald", ...) or the special token "all-ore" which
    /// burns every ore item in the inventory.
    fn do_process_ore(&mut self, arg: &str) {
        let arg = arg.trim();
        if arg.is_empty() {
            self.narrator
                .say("usage: :process <ore-name> | :process all-ore".to_string());
            return;
        }
        let convert_one = |app: &mut App, name: &str| -> u32 {
            let mut count = 0u32;
            loop {
                let pos = app.player.items.iter().position(|it| {
                    it.category == crate::item::Category::Mineral
                        && it.name.eq_ignore_ascii_case(name)
                });
                match pos {
                    Some(i) => {
                        app.player.items.remove(i);
                        app.player.bait.add(&format!("ore:{name}"), 1);
                        count += 1;
                    }
                    None => break count,
                }
            }
        };
        if arg.eq_ignore_ascii_case("all-ore") {
            let mut total = 0u32;
            for ore in crate::mining::ORES {
                let n = convert_one(self, ore.name);
                total = total.saturating_add(n);
            }
            if total == 0 {
                self.narrator
                    .say("No ore in inventory to process.".to_string());
            } else {
                self.narrator
                    .say(format!("Processed {total} ore -> bait charges."));
            }
            return;
        }
        let Some(ore) = crate::mining::ore_by_name(arg) else {
            self.narrator
                .say(format!("{arg}? That's not an ore I recognise."));
            return;
        };
        let n = convert_one(self, ore.name);
        if n == 0 {
            self.narrator
                .say(format!("No {} in inventory to process.", ore.name));
        } else {
            self.narrator.say(format!(
                "Processed {n}x {} -> +{n} ore-bait charge(s).",
                ore.name
            ));
        }
    }

    fn do_process_fish(&mut self, arg: &str) {
        // Parse "<count> <name>" or just "<name>" (default count=1).
        let arg = arg.trim();
        if arg.is_empty() {
            self.narrator
                .say("usage: :process <fish-name> [count].".to_string());
            return;
        }
        let (count, name) = if let Some((head, rest)) = arg.split_once(' ') {
            if let Ok(n) = head.parse::<u32>() {
                (n.max(1), rest.trim())
            } else {
                (1u32, arg)
            }
        } else {
            (1u32, arg)
        };
        // Find the first matching fish by case-insensitive name.
        let mut processed = 0u32;
        let mut yielded = 0u32;
        let mut last_slug = String::new();
        let mut last_diff = 0u8;
        while processed < count {
            let idx = self
                .player
                .inventory
                .iter()
                .position(|f| f.name.eq_ignore_ascii_case(name));
            let Some(i) = idx else { break };
            let f = self.player.inventory[i];
            if f.unique || f.joke {
                self.narrator.say(format!("{} can't be processed.", f.name));
                return;
            }
            let yield_ = 1 + (f.difficulty as u32) / 3;
            let slug = crate::bait::fish_slug(&f.name);
            let bait_id = format!("fish:{slug}");
            self.player.inventory.remove(i);
            self.player.bait.add(&bait_id, yield_);
            processed += 1;
            yielded += yield_;
            last_slug = slug;
            last_diff = f.difficulty;
        }
        if processed == 0 {
            self.narrator
                .say(format!("No {name} in the basket to process."));
            return;
        }
        let _ = last_slug;
        let _ = last_diff;
        self.narrator.say(format!(
            "Processed {processed}x {name} -> +{yielded} bait chunk(s).",
        ));
    }

    /// Feed `n` fish from the basket to the crew. Each fish drops crew
    /// hunger by 3 (saturating at 0). Pulls from the front of the basket
    /// so the player can chain feedings without picking a species. Unique
    /// fish are skipped · sacrificing the deity is a war crime.
    fn do_feed_crew(&mut self, n: u32) {
        if self.player.hull_tier == 0 {
            self.narrator
                .say("No boat. The Shipwright builds the first hull.");
            return;
        }
        if self.player.crew_hunger == 0 {
            self.narrator.say("The crew isn't hungry.");
            return;
        }
        let mut fed = 0u32;
        while fed < n && self.player.crew_hunger > 0 {
            let idx = self.player.inventory.iter().position(|f| !f.unique);
            let Some(i) = idx else {
                break;
            };
            let f = self.player.inventory.remove(i);
            self.player.crew_hunger = self.player.crew_hunger.saturating_sub(3);
            fed += 1;
            self.narrator
                .say(format!("The crew rips into the {}. (-3 hunger)", f.name));
        }
        if fed == 0 {
            self.narrator
                .say("No non-unique fish in the basket to feed them.");
        } else {
            self.narrator.say(format!(
                "Fed {fed} fish to the crew. Hunger: {}/100.",
                self.player.crew_hunger
            ));
        }
    }

    /// Burn `n` fish to fill the biofuel tank. Each fish contributes
    /// `5 * difficulty` units (bigger catch = more oil). Cap at 200.
    fn do_burn_biofuel(&mut self, n: u32) {
        if self.player.hull_tier == 0 {
            self.narrator
                .say("No boat. The Shipwright builds the first hull.");
            return;
        }
        let mut burned = 0u32;
        let mut gained = 0u32;
        while burned < n {
            let idx = self.player.inventory.iter().position(|f| !f.unique);
            let Some(i) = idx else { break };
            let f = self.player.inventory.remove(i);
            let units = (5u32).saturating_mul(f.difficulty as u32).max(5);
            self.player.biofuel = (self.player.biofuel.saturating_add(units)).min(200);
            self.narrator.say(format!(
                "Rendered the {} into oil. +{units} biofuel.",
                f.name
            ));
            burned += 1;
            gained += units;
        }
        if burned == 0 {
            self.narrator
                .say("No non-unique fish in the basket to burn.");
        } else {
            self.narrator.say(format!(
                "Burned {burned} fish for {gained} biofuel. Tank: {}/200.",
                self.player.biofuel
            ));
        }
    }

    /// Begin the chopping minigame on the tree the player is facing.
    /// The actual yield + xp grant happens inside the Chopping scene's
    /// completion path; the world's tree anchor is recorded here so the
    /// completion path can mark it chopped (with a respawn timer).
    fn do_chop(&mut self) {
        let (dx, dy) = self.player.facing;
        let tx = self.player.x + dx;
        let ty = self.player.y + dy;
        let t = self.world.get(tx, ty);
        if !matches!(
            t,
            crate::world::Tile::TreeTrunk | crate::world::Tile::TreeCanopy
        ) {
            self.narrator
                .say("Nothing to chop. Face a tree and `:chop` again.");
            return;
        }
        if self.stamina <= 0.0 && !self.skill_tree.stamina_second_wind() {
            self.narrator.say("Too tired to swing. Fish first.");
            return;
        }
        // Resolve which anchor this trunk/canopy belongs to so the chop
        // can mark exactly one tree as cut down. Village oaks are static
        // (no anchor in the proc system), so they fall back to (tx, ty)
        // as a pseudo-anchor · chopping a village oak still removes its
        // canopy via the chopped-map lookup on that cell.
        let anchor =
            crate::world::find_tree_anchor_pub(tx, ty, self.world.seed).unwrap_or((tx, ty));
        self.pending_chop_anchor = Some(anchor);
        let lvl = self.skills.woodcutting_level();
        let mut c = crate::chop::Chopping::new(lvl, &mut self.rng_state);
        // Chop speed trims the sequence, never below three keys.
        let keep = (c.sequence.len() as f32 / self.tal_mult(crate::effects::Stat::ChopSpeed)).round() as usize;
        c.sequence.truncate(keep.clamp(3.min(c.sequence.len()), c.sequence.len()));
        self.scene = Scene::Chopping(c);
        self.mode = Mode::Insert;
        self.narrator
            .say("Chopping. Type the F/G/H/J sequence. Wrong key → 3s lockout.".to_string());
        self.tutorial_advance(5);
    }

    fn handle_chop_key(&mut self, code: KeyCode) {
        let tick = self.anim_tick;
        let completed = match (&mut self.scene, code) {
            (_, KeyCode::Esc) => {
                self.scene = Scene::Overworld;
                return;
            }
            (Scene::Chopping(c), KeyCode::Char(ch)) => c.type_char(ch, tick),
            _ => false,
        };
        if completed {
            // Pull yield first; the borrow ends before we mutate xp/stamina.
            let base_yield = match &self.scene {
                Scene::Chopping(c) => c.wood_yield,
                _ => 0,
            };
            // Species multiplier: pine > round > bush; village oaks = 2x.
            let species_mult = self
                .pending_chop_anchor
                .map(|(ax, ay)| crate::world::tree_yield_mult_at(ax, ay, self.world.seed))
                .unwrap_or(1.0);
            let yield_ = ((base_yield as f32
                * species_mult
                * self.tal_mult(crate::effects::Stat::WoodYield))
            .round() as u32)
                .max(1);
            self.spend_stamina(2.0);
            self.player.wood = self.player.wood.saturating_add(yield_);
            let lvl = self.skills.woodcutting_level();
            let xp = ((5 + (lvl as u64) / 3) as f32 * self.tal_mult(crate::effects::Stat::XpGain)) as u64;
            self.skills.woodcutting_xp += xp;
            let after = self.skills.woodcutting_level();
            self.show_xp_gain("Woodcutting", xp, self.skills.woodcutting_xp, after);
            self.narrator.say(format!(
                "*thunk* +{yield_} wood. (Stash: {})",
                self.player.wood
            ));
            if after > lvl {
                self.narrator
                    .say(format!("Woodcutting level up! Now level {after}."));
            }
            // Mark the felled tree gone. Respawn in 10 real-time minutes
            // mirrors the vein-cooldown cadence; keeps clearings sparse
            // without making the world feel deforested forever.
            if let Some(anchor) = self.pending_chop_anchor.take() {
                self.world.chop_tree(anchor.0, anchor.1, 10 * 60);
            }
            // Counters for achievement chains (forester / lumberjack-tier).
            self.stats.wood_chopped = self.stats.wood_chopped.saturating_add(yield_ as u64);
            self.stats.trees_felled = self.stats.trees_felled.saturating_add(1);
            self.quest_progress_silent("chop", "any");
            self.scene = Scene::Overworld;
            self.tal_event(crate::effects::Ev::Chop);
            let biome = self.current_biome;
            self.find_talisman(0.01, 0.0, biome, None, "Something falls out of the branches");
        }
    }

    /// Open the shipwright upgrade menu · switches to Scene::Shipwright
    /// with the cursor on the cheapest available hull upgrade.
    fn do_open_shipwright(&mut self) {
        self.scene = Scene::Shipwright { cursor: 0 };
        self.mode = Mode::Insert;
        self.tutorial_advance(7);
    }

    fn handle_shipwright_key(&mut self, code: KeyCode) {
        let Scene::Shipwright { cursor } = &mut self.scene else {
            return;
        };
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
            KeyCode::Char('j') | KeyCode::Down => *cursor = (*cursor + 1).min(5),
            KeyCode::Char('k') | KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char(' ') => {
                let target_from = *cursor as u32;
                // Only allow buying the *next* tier · older tiers are
                // already owned, deeper tiers are out of reach.
                if target_from != self.player.hull_tier {
                    self.narrator.say(format!(
                        "That's not the next tier. You're at hull {}.",
                        self.player.hull_tier
                    ));
                    return;
                }
                let Some((valu, wood)) = crate::player::hull_upgrade_cost(self.player.hull_tier)
                else {
                    self.narrator.say("Hull is already at max tier.");
                    return;
                };
                if self.player.valu < valu {
                    self.narrator
                        .say(format!("Need {valu} valu. You have {}.", self.player.valu));
                    return;
                }
                if self.player.wood < wood {
                    self.narrator
                        .say(format!("Need {wood} wood. You have {}.", self.player.wood));
                    return;
                }
                self.player.valu -= valu;
                self.player.wood -= wood;
                self.player.hull_tier += 1;
                // First build also grants the legacy `has_boat` flag and
                // tops off the biofuel tank so the player can sail away.
                if !self.player.has_boat {
                    self.player.has_boat = true;
                    self.player.biofuel = self.player.biofuel.max(50);
                }
                let new_tier = self.player.hull_tier;
                self.narrator.say(format!(
                    "*** Shipwright completes the {}. Hull tier {}. ***",
                    crate::player::hull_label(new_tier),
                    new_tier
                ));
            }
            _ => {}
        }
    }

    /// Push a banner onto the active stack. Caller picks the kind, body
    /// line and lifetime. Banners render top-down in insertion order.
    pub fn push_banner(&mut self, kind: BannerKind, line: String, ttl_ticks: u32) {
        self.banners.push(Banner {
            kind,
            line,
            ttl_ticks,
        });
    }

    /// Enqueue a discovery banner: a fish or recipe is being seen for the
    /// first time. Grants Encyclopedia xp scaled by `xp` and stacks the
    /// banner under any earlier popups still on screen.
    fn register_discovery(&mut self, label: String, xp: u64, is_recipe: bool) {
        let before = self.skills.encyclopedia_level();
        self.skills.encyclopedia_xp = self.skills.encyclopedia_xp.saturating_add(xp);
        let after = self.skills.encyclopedia_level();
        let kind = if is_recipe {
            BannerKind::Recipe
        } else {
            BannerKind::Discovery
        };
        self.push_banner(kind, format!("{label}   +{xp} encyclopedia xp"), 80);
        if after > before {
            self.narrator
                .say(format!("Encyclopedia level up! Now level {after}."));
        }
    }

    /// Fish-discovery side effects: enqueue the fish banner and
    /// auto-unlock every recipe whose ingredient list mentions this fish.
    /// Each newly-discovered recipe gets its own banner + xp drop.
    fn on_fish_first_discovered(&mut self, fish_idx: usize) {
        let fish = match crate::fishlist::fish().get(fish_idx) {
            Some(f) => f,
            None => return,
        };
        let diff = fish.difficulty.max(1) as u64;
        let xp = 10 + diff * 5;
        self.register_discovery(format!("Fish: {}", fish.name), xp, false);
        let recs = crate::cooking::RECIPES;
        for (ri, r) in recs.iter().enumerate() {
            let already = self.recipe_discovered.get(ri).copied().unwrap_or(false);
            if already {
                continue;
            }
            let referenced = crate::cooking::names_fish(r, fish);
            if !referenced {
                continue;
            }
            if let Some(slot) = self.recipe_discovered.get_mut(ri) {
                *slot = true;
            }
            let rxp = 15 + 10 * r.tier as u64;
            self.register_discovery(format!("Recipe: {}", r.name), rxp, true);
        }
    }

    /// Decrement each banner's TTL and drop expired ones. Banners with
    /// independent timers means a long burst clears in roughly the time
    /// the longest-lived banner was scheduled for, not serial playback.
    fn tick_banners(&mut self) {
        for b in self.banners.iter_mut() {
            b.ttl_ticks = b.ttl_ticks.saturating_sub(1);
        }
        self.banners.retain(|b| b.ttl_ticks > 0);
    }

    /// Run after every catch + after every cook: pays out fishdex/cookbook
    /// milestone rewards as the running totals cross each threshold.
    fn check_encyclopedia_milestones(&mut self) {
        let unique_caught = self.caught.iter().filter(|c| **c).count() as u32;
        while (self.fishdex_milestones_granted as usize) < FISHDEX_MILES.len() {
            let next = &FISHDEX_MILES[self.fishdex_milestones_granted as usize];
            if unique_caught < next.threshold {
                break;
            }
            self.grant_milestone_reward("Fishdex", next);
            self.fishdex_milestones_granted += 1;
        }
        let mastered_recipes = self.cooking_mastery.iter().filter(|m| **m >= 5).count() as u32;
        while (self.cookbook_milestones_granted as usize) < COOKBOOK_MILES.len() {
            let next = &COOKBOOK_MILES[self.cookbook_milestones_granted as usize];
            if mastered_recipes < next.threshold {
                break;
            }
            self.grant_milestone_reward("Cookbook", next);
            self.cookbook_milestones_granted += 1;
        }
    }

    fn grant_milestone_reward(&mut self, label: &str, m: &EncyclopediaMilestone) {
        self.player.valu = self.player.valu.saturating_add(m.valu);
        self.lifetime_valu = self.lifetime_valu.saturating_add(m.valu);
        if m.skill_points > 0 {
            self.mastery_milestones = self.mastery_milestones.saturating_add(m.skill_points);
        }
        if let Some(eff) = m.permanent_effect {
            if let Some((msg, _)) = crate::buffs::apply_effect(&mut self.buffs, eff) {
                self.narrator.say(format!("*** {msg} ***"));
            }
        }
        self.narrator.say(format!(
            "*** {label} milestone: {} ({} unique). +{}$V{}{} ***",
            m.label,
            m.threshold,
            m.valu,
            if m.skill_points > 0 {
                format!(", +{} skill point(s)", m.skill_points)
            } else {
                String::new()
            },
            if m.permanent_effect.is_some() {
                ", permanent buff"
            } else {
                ""
            },
        ));
    }

    fn do_cook(&mut self, name: &str) {
        if !self.is_near_cooking_pot() {
            self.narrator
                .say("You need to be at a cooking pot. Find the Chef's pot in the village.");
            return;
        }
        let key = name.to_ascii_lowercase();
        let idx = self
            .player
            .inventory
            .iter()
            .position(|f| f.name.to_ascii_lowercase() == key && !f.unique);
        let Some(idx) = idx else {
            self.narrator.say(format!("No {name} in your basket."));
            return;
        };
        let f = self.player.inventory.remove(idx);
        let diff = f.difficulty as f32;
        self.grant_stamina(diff * 5.0);
        // Tiny permanent buff: 0.5% per difficulty point in sell price.
        let bonus = 0.005 * diff;
        self.buffs.price_mult_bonus += bonus;
        self.narrator.say(format!(
            "You cook the {}. +{:.0} stamina, +{:.1}% lifetime sell price.",
            f.name,
            diff * 5.0,
            bonus * 100.0,
        ));
    }

    /// Advance the tutorial to `target_step` if not already past it, and
    /// emit the matching one-time hint line.
    fn tutorial_advance(&mut self, target_step: u32) {
        if self.tutorial_step > target_step || target_step >= TUTORIAL_STEPS {
            return;
        }
        self.tutorial_step = target_step + 1;
        let hint = match target_step {
            0 => "Tutorial: click a tile to walk there. Try the pier, south.",
            1 => "Tutorial: face water and press f to cast. Yank when the line tugs.",
            2 => "Tutorial: keep the fish inside the rectangle. j/k, w/s, or arrows move you.",
            3 => "Tutorial: press i to view your basket. Find a fishmonger to sell.",
            4 => "Tutorial: try e for the fishdex, p for stats, m for the map. ? lists every key.",
            5 => "Tutorial: face a tree and run :chop (: opens the palette). The Lumberjack (west of the well) explains.",
            6 => "Tutorial: b opens the cookbook. Recipes unlock as you catch their ingredients.",
            7 => "Tutorial: when you have a boat, talk to the Shipwright (south pier) to upgrade hulls.",
            8 => "Tutorial: aboard the boat, :feed and :burn convert fish to crew/fuel.",
            9 => "Tutorial complete. Press ? for every key, : for a command.",
            _ => "",
        };
        if !hint.is_empty() {
            self.narrator.say(hint.to_string());
        }
    }

    fn open_ocean_chest(&mut self, x: i32, y: i32) {
        if self.world.opened_chests.contains(&(x, y)) {
            self.narrator.say("Empty chest. Already cracked open.");
            return;
        }
        let h = ((x as u32).wrapping_mul(0x9E37_79B1))
            .wrapping_add((y as u32).wrapping_mul(0x85EB_CA77))
            .wrapping_add(self.world.seed.wrapping_mul(0xC2B2_AE35));
        let valu = 80u64 + (h % 520) as u64;
        const TRINKETS: &[(&str, &str)] = &[
            ("brass key", "A pitted brass key. Fits no lock you know of."),
            (
                "sea glass",
                "Surf-tumbled glass, the color of shallow water.",
            ),
            ("silver coin", "A foreign coin. Heavy for its size."),
            ("glass float", "A hollow glass orb. Once buoyed a net."),
            ("river pearl", "Small, off-round, faintly iridescent."),
            ("smoked stone", "Black quartz, polished smooth by tides."),
            (
                "captain's button",
                "A tarnished brass button. Anchor stamped on the face.",
            ),
            (
                "faded chart",
                "A salt-stained scrap of map. The names are gone.",
            ),
        ];
        let (tname, tdesc) = TRINKETS[(h as usize >> 8) % TRINKETS.len()];
        self.player.valu = self.player.valu.saturating_add(valu);
        self.lifetime_valu = self.lifetime_valu.saturating_add(valu);
        self.stats.valu_earned = self.stats.valu_earned.saturating_add(valu);
        self.player.items.push(crate::item::Item {
            name: tname.to_string(),
            category: crate::item::Category::Misc,
            description: tdesc.to_string(),
        });
        self.world.open_chest(x, y);
        self.narrator
            .say(format!("*** Chest! +{valu}$V and a {tname}. ***"));
        self.tal_event(crate::effects::Ev::Chest);
        let biome = self.current_biome;
        self.find_talisman(1.0, 25.0, biome, Some(crate::effects::Water::Ocean), "Under the coins");
        if crate::fish::next_rand_f32(&mut self.rng_state) < 0.2 {
            let w = crate::equipment::wears();
            let pick = &w[(h as usize >> 4) % w.len()];
            self.grant_wear(pick.id, "Wrapped in oilcloth at the bottom");
        }
    }

    fn tick_bounty(&mut self, fish_name: &str) {
        let done = if let Some(b) = self.bounty.as_mut() {
            if b.fish_name == fish_name {
                b.progress = b.progress.saturating_add(1);
                b.progress >= b.count
            } else {
                false
            }
        } else {
            false
        };
        if done {
            if let Some(b) = self.bounty.take() {
                self.player.valu = self.player.valu.saturating_add(b.reward_valu);
                self.lifetime_valu = self.lifetime_valu.saturating_add(b.reward_valu);
                self.stats.valu_earned = self.stats.valu_earned.saturating_add(b.reward_valu);
                self.challenge_bonus_points =
                    self.challenge_bonus_points.saturating_add(b.reward_points);
                self.narrator.say(format!(
                    "*** Bounty complete: {}! +{}$V, +{} skill point(s). ***",
                    b.title(),
                    b.reward_valu,
                    b.reward_points
                ));
            }
        }
    }

    fn adjust_setting(&mut self, delta: i32) {
        match self.settings_cursor {
            0 => {
                let v = self.settings.autosave_interval_secs as i32 + delta;
                self.settings.autosave_interval_secs = v.clamp(1, 60) as u32;
            }
            1 => {
                let v = self.settings.log_lines as i32 + delta;
                self.settings.log_lines = v.clamp(5, 15) as u16;
            }
            2 => {
                self.settings.high_contrast = !self.settings.high_contrast;
            }
            3 => {
                // Steps through the offered rates rather than counting in
                // Hz: the useful values are not evenly spaced and
                // "uncapped" is not a number at all.
                let at = REFRESH_RATES
                    .iter()
                    .position(|&hz| hz == self.settings.refresh_hz)
                    .unwrap_or(2) as i32;
                let n = REFRESH_RATES.len() as i32;
                self.settings.refresh_hz = REFRESH_RATES[(at + delta).clamp(0, n - 1) as usize];
            }
            _ => {}
        }
    }

    /// Publish the season (what freezes) and, if the ice under the player
    /// has thawed, put them ashore.
    fn tick_ice(&mut self) {
        let season = crate::gametime::season(self.total_play_secs());
        if self.world.season == season {
            return;
        }
        self.world.season = season;
        let (px, py) = (self.player.x, self.player.y);
        if !self.player.on_boat
            && !self.jump.noclip // test-jump hook: `noclip`
            && self.world.get(px, py) == Tile::Water
            && !self.world.ice_at(px, py)
        {
            self.cancel_walk();
            self.snap_player_to_walkable();
            self.narrator.say("The ice gives way with the thaw. You scramble ashore, soaked.");
        }
    }

    /// If the player's current world cell isn't walkable (e.g. they
    /// portalled into a labyrinth dim where their saved coords now
    /// happen to be wall), sweep outward in expanding rings until a
    /// walkable cell is found and snap them there. Gives up after
    /// radius 80 · past that the dim is broken anyway.
    /// On load, on the surface: settlements move between versions, so a
    /// saved spot can be inside a wall, a house or a pocket walled off
    /// from the country. Moves to the nearest cell from which a walk
    /// reaches open ground.
    fn snap_player_to_open_ground(&mut self) {
        const ENOUGH: usize = 400;
        let w = &self.world;
        let ok = |x: i32, y: i32| w.get(x, y).walkable() || w.ice_at(x, y);
        // Whether a walk from (x, y) reaches ENOUGH cells.
        let open = |x: i32, y: i32| {
            if !ok(x, y) {
                return false;
            }
            let mut seen = std::collections::HashSet::from([(x, y)]);
            let mut q = std::collections::VecDeque::from([(x, y)]);
            while let Some((cx, cy)) = q.pop_front() {
                for (dx, dy) in [(0, 1), (1, 0), (0, -1), (-1, 0)] {
                    let n = (cx + dx, cy + dy);
                    if seen.len() >= ENOUGH {
                        return true;
                    }
                    if !seen.contains(&n) && ok(n.0, n.1) {
                        seen.insert(n);
                        q.push_back(n);
                    }
                }
            }
            false
        };
        let (px, py) = (self.player.x, self.player.y);
        // A small island stays the player's business; only a spot in or
        // by a settlement is suspect.
        let in_town = !crate::world::settlements_near(px, py, 2, w.seed).is_empty();
        if ok(px, py) && (!in_town || open(px, py)) {
            return;
        }
        for r in 1..120i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    if open(px + dx, py + dy) {
                        self.player.x = px + dx;
                        self.player.y = py + dy;
                        self.narrator.say("The world has shifted since you were last here; you find your feet nearby.");
                        return;
                    }
                }
            }
        }
        self.snap_player_to_walkable();
    }

    fn snap_player_to_walkable(&mut self) {
        let (px, py) = (self.player.x, self.player.y);
        if self.world.get(px, py).walkable() || self.world.ice_at(px, py) {
            return;
        }
        for r in 1..80i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    // only the outermost ring at this radius
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let nx = px + dx;
                    let ny = py + dy;
                    if self.world.get(nx, ny).walkable() || self.world.ice_at(nx, ny) {
                        self.player.x = nx;
                        self.player.y = ny;
                        return;
                    }
                }
            }
        }
    }

    pub fn stamina_max(&self) -> f32 {
        STAMINA_BASE_MAX
            + self.skill_tree.stamina_max_bonus()
            + self.tal(crate::effects::Stat::StaminaMax).max(-50.0)
    }

    /// Spend `cost` stamina for a non-fishing action. With Second Wind unlocked
    /// and stamina under 10% of max, costs are waived. At 0 stamina the
    /// caller should refuse the action.
    fn spend_stamina(&mut self, cost: f32) {
        if cost <= 0.0 {
            return;
        }
        let max = self.stamina_max();
        if self.skill_tree.stamina_second_wind() && self.stamina < max * 0.10 {
            return;
        }
        // Boots can shrink the per-action drain (diamond boots = ~30% less).
        let cost = cost * self.player.gear.combined_perks().stamina_loss_mult;
        self.stamina = (self.stamina - cost).max(0.0);
        if self.stamina <= 0.1 && self.anim_tick % 40 == 0 {
            self.narrator.say("You are exhausted. Sit down and fish.");
        }
    }

    fn grant_stamina(&mut self, amount: f32) {
        if amount <= 0.0 {
            return;
        }
        let max = self.stamina_max();
        self.stamina = (self.stamina + amount).min(max);
    }

    /// Stamina drained per random walk event (not per step). Reduced by
    /// the Light Step skill.
    fn walk_event_drain(&self) -> f32 {
        let red = self.skill_tree.stamina_walk_reduce();
        (1.0 * (1.0 - red)).max(0.0)
    }

    fn reroll_steps_until_drain(&mut self) {
        let r = crate::fish::next_rand_f32(&mut self.rng_state);
        // Uniform 15..=40 inclusive.
        self.steps_until_drain = 15 + (r * 26.0) as u32;
    }

    pub fn do_save(&mut self) -> bool {
        let data = self.current_save();
        self.last_autosave_hash = save_hash(&data);
        self.last_autosave_at = Instant::now();
        match save::save_to_disk(&data) {
            Ok(()) => {
                self.narrator.say("Saved.");
                true
            }
            Err(e) => {
                self.narrator.say(format!("Save failed: {e}"));
                false
            }
        }
    }

    fn show_xp_gain(&mut self, skill: &'static str, gained: u64, total_xp: u64, level: u32) {
        self.narrator.say(format!("+{gained} {skill} xp"));
        // 5 seconds at 20fps -> 100 ticks
        self.push_banner(
            BannerKind::Xp { level, total_xp },
            format!("+{gained} {skill} xp"),
            100,
        );
    }

    fn tick_cast(&mut self) {
        let now = self.anim_tick;
        let Some(c) = self.cast.as_mut() else {
            return;
        };
        match c.phase {
            CastPhase::Casting => {
                c.cast_pos += c.cast_vel;
                if c.cast_pos > 1.0 {
                    c.cast_pos = 1.0;
                    c.cast_vel = -c.cast_vel.abs();
                }
                if c.cast_pos < 0.0 {
                    c.cast_pos = 0.0;
                    c.cast_vel = c.cast_vel.abs();
                }
            }
            CastPhase::Waiting => {
                if c.wait_ticks_left > 0 {
                    c.wait_ticks_left -= 1;
                } else {
                    c.phase = CastPhase::Biting;
                    c.bit_at = now;
                    c.bite_ticks_left = 40;
                }
            }
            CastPhase::Biting => {
                if c.bite_ticks_left > 0 {
                    c.bite_ticks_left -= 1;
                } else {
                    let name = c.fish.name.clone();
                    self.cast = None;
                    self.narrator
                        .say(format!("The {name} slipped off the hook."));
                    self.stats.fish_escaped += 1;
                    self.tal_event(crate::effects::Ev::Escape);
                    if self.stats.catch_streak > 0 {
                        self.narrator
                            .say(format!("Streak broken at {}.", self.stats.catch_streak));
                        self.stats.catch_streak = 0;
                    }
                }
            }
        }
    }

    fn cast_action(&mut self) {
        // Pre-compute &self-needing bits before taking a mutable borrow on
        // self.cast. Without this the re-roll path can't reach the weather
        // / play-secs helpers without a borrow conflict.
        let scales_bite_speed = self.scales_bonus("bite_speed");
        let pre_weather = self.current_weather();
        let pre_total_secs = self.total_play_secs();
        let now = self.anim_tick;
        // Talisman and wear bonuses, read before the cast is borrowed.
        let tal_bite = self.tal(crate::effects::Stat::BiteSpeed) / 100.0;
        let tal_rare = self.tal(crate::effects::Stat::RareChance) / 100.0;
        let tal_speed = self.tal(crate::effects::Stat::FishingSpeed) / 100.0;
        let mut landed = false;
        let Some(c) = self.cast.as_mut() else {
            return;
        };
        match c.phase {
            CastPhase::Casting => {
                c.cast_strength = c.cast_pos.clamp(0.0, 1.0);
                // bobber distance: 1..=3 cells based on strength, plus permanent
                // buff bonus from rare fish like the Long Caster.
                let max_d =
                    (1 + (c.cast_strength * 2.0).round() as i32 + self.buffs.bobber_range_bonus)
                        .max(1);
                let (fx, fy) = self.player.facing;
                let mut bd = 1;
                // Ice fishing: the line goes down a hole at your feet.
                let (hx, hy) = (self.player.x + fx, self.player.y + fy);
                let max_d = if self.world.ice_at(hx, hy) { 1 } else { max_d };
                for d in 1..=max_d {
                    let bx = self.player.x + fx * d;
                    let by = self.player.y + fy * d;
                    if matches!(
                        self.world.get(bx, by),
                        Tile::Water | Tile::Dock | Tile::Well
                    ) {
                        bd = d;
                    } else {
                        break;
                    }
                }
                c.bobber = (self.player.x + fx * bd, self.player.y + fy * bd);
                c.hotspot = crate::world::is_hotspot(c.bobber.0, c.bobber.1, self.world.seed);
                // On a hotspot strike, re-roll the previously-picked fish
                // (which may already be junk) under a no-trash gate so the
                // promised "no garbage" guarantee actually holds.
                if c.hotspot && c.fish.joke {
                    let (bx, by) = c.bobber;
                    let biome_label = biome_at(bx, by, self.world.seed).label().to_string();
                    let water = water_kind_at(&self.world, bx, by).to_string();
                    let depth = if water == "ocean" {
                        ocean_depth_at(&self.world, bx, by)
                    } else {
                        0
                    };
                    let rare_window = crate::gametime::time_of_day(pre_total_secs).is_rare_window()
                        || crate::weather::weather_modifiers(pre_weather).rare_pct > 0.0
                        || crate::fish::next_rand_f32(&mut self.rng_state) < tal_rare;
                    let bait_pool_pull = self
                        .bait_pending_pool_pull
                        .as_ref()
                        .map(|(t, m)| (t.as_str(), *m));
                    c.fish = crate::fish::pick_fish_full(
                        &mut self.rng_state,
                        fishlist::fish(),
                        &biome_label,
                        &water,
                        None,
                        rare_window,
                        Some(pre_weather.value()),
                        self.stats.fish_caught,
                        self.skills.fishing_level(),
                        self.player.rods.max_owned,
                        depth,
                        bait_pool_pull,
                        true,
                    );
                }
                // geometric wait length
                let r = crate::fish::next_rand_f32(&mut self.rng_state);
                let k = (1.0f32 - r * 0.9999).ln() / 0.75f32.ln();
                let secs = (k.ceil() as u32).clamp(1, 30) as f32;
                let total_bite_speed = (self.bait_pending_bite_speed
                    + self.player.tackle.sum_effect("bite_speed")
                    + scales_bite_speed
                    + tal_bite)
                    .clamp(0.0, 0.7);
                let bite_mult = (1.0 - total_bite_speed).max(0.3);
                let scaled =
                    secs * (1.0 - c.cast_strength * 0.5) * self.buffs.wait_mult() * bite_mult;
                c.wait_ticks_left = (scaled * 20.0).max(20.0) as u32;
                c.flew_at = now;
                c.phase = CastPhase::Waiting;
                self.narrator
                    .say(format!("Cast lands {} tiles out. Waiting...", bd));
                if c.hotspot {
                    self.narrator.say("Struck a hotspot!".to_string());
                }
                landed = true;
            }
            CastPhase::Biting => {
                let fish = c.fish;
                let (bx, by) = c.bobber;
                let cast_strength = c.cast_strength;
                let hotspot = c.hotspot;
                let biome = biome_at(bx, by, self.world.seed).label().to_string();
                let water = water_kind_at(&self.world, bx, by).to_string();
                self.pending_catch_loc = Some((biome, water));
                self.cast = None;
                self.narrator.say("Something hits the line!".to_string());
                let w_mods = crate::weather::weather_modifiers(self.current_weather());
                let dim_bonus_pct = if matches!(self.world.dim, crate::world::Dimension::AllBlue) {
                    0.10
                } else {
                    0.0
                };
                let bait_catch_speed = match &self.bait_pending {
                    Some((e, m)) if e == "catch_speed" => *m,
                    _ => 0.0,
                };
                let combo_chain_bonus = if self.buffs.combo_chain_left > 0 {
                    self.buffs.combo_chain_mult
                } else {
                    0.0
                };
                let hotspot_bonus = if hotspot { 0.25 } else { 0.0 };
                let extra_speed = w_mods.catch_speed_pct
                    + dim_bonus_pct
                    + bait_catch_speed
                    + combo_chain_bonus
                    + hotspot_bonus
                    + tal_speed;
                let bait_label = self
                    .player
                    .bait
                    .active
                    .as_ref()
                    .and_then(|id| crate::bait::def_by_id(id))
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| "none".to_string());
                let tackle_label = format!(
                    "H{} V{} L{} R{}",
                    self.player.tackle.hat,
                    self.player.tackle.vest,
                    self.player.tackle.line,
                    self.player.tackle.lure,
                );
                let mut f = Fishing::new_with_skills(
                    fish,
                    self.rng_state,
                    self.skills.fishing_level(),
                    self.player.rods.equipped,
                    cast_strength,
                    &self.skill_tree,
                    extra_speed,
                );
                f.gear_bait_label = bait_label;
                f.gear_tackle_label = tackle_label;
                self.scene = Scene::Fishing(f);
            }
            CastPhase::Waiting => {
                // No '!' on the bobber yet · pressing space here aborts the
                // cast instead of doing nothing. Saves the player a separate
                // Esc keystroke.
                self.cast = None;
                self.narrator
                    .say("Reeled in early. Whatever was nibbling, you'll never know.");
            }
        }
        if landed {
            self.tal_event(crate::effects::Ev::Cast);
        }
    }

    /// Per-tick stamina regen. Only the Meditative skill ticks here
    /// fishing's restorative payoff is the per-catch lump grant, not a
    /// continuous drip.
    fn tick_stamina(&mut self) {
        if self.stamina >= self.stamina_max() {
            return;
        }
        let r = self.skill_tree.stamina_idle_regen() * self.tal_mult(crate::effects::Stat::StaminaRegen);
        if r > 0.0 {
            self.grant_stamina(r);
        }
    }

    fn cancel_cast(&mut self) {
        if self.cast.is_some() {
            self.cast = None;
            self.narrator.say("Reeled in the empty line.");
        }
    }

    fn maybe_autosave(&mut self) {
        // Send a snapshot to the background thread every
        // `settings.autosave_interval_secs` seconds, but only if the save
        // actually changed since the last write.
        let secs = self.settings.autosave_interval_secs.max(1) as u64;
        if self.last_autosave_at.elapsed() < Duration::from_secs(secs) {
            return;
        }
        let snapshot = self.current_save();
        let h = save_hash(&snapshot);
        if h == self.last_autosave_hash {
            self.last_autosave_at = Instant::now();
            return;
        }
        if self.autosave_tx.send(snapshot).is_ok() {
            self.last_autosave_hash = h;
        }
        self.last_autosave_at = Instant::now();
    }

    pub fn tick(&mut self) {
        self.tick_at = std::time::Instant::now();
        {
            let _sp = crate::spike::scope("tick: step_air", 4.0);
            self.step_air();
        }
        {
            let _sp = crate::spike::scope("tick: resolve_click", 4.0);
            self.resolve_click();
        }
        let _tick_scope = crate::perf::Scope::new("tick.total");
        if self.world.dim == crate::world::Dimension::Surface {
            crate::roads::warm(self.player.x, self.player.y, self.world.seed);
        }
        self.anim_tick = self.anim_tick.wrapping_add(1);
        self.tick_ice();
        if self.player.valu != self.last_seen_valu {
            self.valu_flash_gain = self.player.valu > self.last_seen_valu;
            self.last_seen_valu = self.player.valu;
            self.valu_flash.fire(26);
        }
        self.valu_flash.tick();
        if self.anim_tick % 20 == 0 {
            self.tick_talisman_day();
        }
        if self.biome_popup_ticks > 0 {
            self.biome_popup_ticks -= 1;
        }
        // A line in the water holds while a popup is up: the bite cannot
        // come and go unseen behind a menu (ui-popups.md).
        if !self.popup_open() {
            let _sp = crate::spike::scope("tick: tick_cast", 4.0);
            self.tick_cast();
        }
        self.tick_stamina();
        self.tick_jump(); // test-jump hook
        self.tick_camp();
        let max = self.stamina_max();
        self.stamina_trail = ease_stamina_trail(
            self.stamina_trail,
            &mut self.stamina_trail_hold,
            self.stamina,
            max,
        );
        {
            let _sp = crate::spike::scope("tick: tick_banners", 4.0);
            self.tick_banners();
        }
        {
            let _sp = crate::spike::scope("tick: maybe_autosave", 4.0);
            self.maybe_autosave();
        }
        // Pantheon meta-progression checks: cheap, idempotent. Only fires when
        // a threshold is crossed and that god isn't already granted.
        if self.anim_tick % 20 == 0 {
            {
                let _sp = crate::spike::scope("tick: check_pantheon_unlocks", 4.0);
                self.check_pantheon_unlocks();
            }
            {
                let _sp = crate::spike::scope("tick: check_achievements", 4.0);
                self.check_achievements();
            }
            {
                let _sp = crate::spike::scope("tick: refresh_daily", 4.0);
                self.refresh_daily();
            }
            {
                let _sp = crate::spike::scope("tick: tick_faceless", 4.0);
                self.tick_faceless();
            }
            {
                let _sp = crate::spike::scope("tick: sync_cape", 4.0);
                self.sync_cape();
            }
            {
                let _sp = crate::spike::scope("tick: tick_cape_payout", 4.0);
                self.tick_cape_payout();
            }
            {
                let _sp = crate::spike::scope("tick: tick_market_day_rollover", 4.0);
                self.tick_market_day_rollover();
            }
            {
                let _sp = crate::spike::scope("tick: tick_bugs_day_rollover", 4.0);
                self.tick_bugs_day_rollover();
            }
            {
                let _sp = crate::spike::scope("tick: check_landmarks", 4.0);
                self.check_landmarks();
            }
        }
        if let Some(t) = self.pending_quit_at {
            if self.anim_tick >= t {
                self.do_save();
                self.running = false;
            }
        }

        let movement_allowed = matches!(self.mode, Mode::Insert)
            && matches!(self.scene, Scene::Overworld | Scene::Perf)
            && self.cast.is_none();
        // Held direction keys only walk indoors (`tick_indoors`).
        // Dropping the hold anywhere else matters: a key still held while
        // stepping out of a door must not keep walking the player across
        // the overworld, which is click-driven.
        if !(movement_allowed && self.indoors.is_some()) {
            self.held_dir = None;
        }
        if movement_allowed {
            let _sp = crate::spike::scope("tick: tick_walk", 4.0);
            self.tick_walk();
        } else {
            self.cancel_walk();
        }
        {
            let _sp = crate::spike::scope("tick: indoors", 2.0);
            self.tick_indoors();
        }
        {
            let _sp = crate::spike::scope("tick: tick_people", 4.0);
            self.tick_people();
        }

        if let Scene::Fishing(g) = &mut self.scene {
            g.tick();
        }
        if let Scene::BugCatch(b) = &mut self.scene {
            b.tick(self.anim_tick);
            if b.result.is_some() {
                self.resolve_bug_catch();
            }
        }
        if let Scene::Boss(b) = &mut self.scene {
            b.tick();
            if let Some(result) = &b.finished {
                let (msg, fa_name, fb_name) = (
                    match result {
                        crate::boss::BossResult::Won => "*** Boss defeated! ***",
                        crate::boss::BossResult::Lost => {
                            "The bosses get away. (Try again with :boss.)"
                        }
                    }
                    .to_string(),
                    b.fish_a.name.clone(),
                    b.fish_b.name.clone(),
                );
                let won = matches!(result, crate::boss::BossResult::Won);
                self.scene = Scene::Overworld;
                self.narrator.say(msg);
                if won {
                    // Quick reward: +20% Fishing XP boost + valu equal to sum of
                    // sell prices.
                    let reward = (fishlist::fish()
                        .iter()
                        .find(|f| f.name == fa_name)
                        .map(|f| f.sell_price())
                        .unwrap_or(0)
                        + fishlist::fish()
                            .iter()
                            .find(|f| f.name == fb_name)
                            .map(|f| f.sell_price())
                            .unwrap_or(0)) as u64
                        * 3;
                    self.player.valu = self.player.valu.saturating_add(reward);
                    self.lifetime_valu = self.lifetime_valu.saturating_add(reward);
                    self.stats.valu_earned = self.stats.valu_earned.saturating_add(reward);
                    self.narrator.say(format!("+{reward}$V boss bounty."));
                }
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        // test-jump hook: F11 runs the checklist entry's jump, Shift+F11 back.
        if key.kind == KeyEventKind::Press && matches!(self.scene, Scene::Overworld) && self.jump_key(key) {
            return;
        }
        if key.kind == KeyEventKind::Press && matches!(self.scene, Scene::Overworld) && self.testlist.key(key.code) {
            return;
        }
        self.pop.track(&self.scene);
        // A menu's own key closes it again (keys.rs).
        if key.kind == KeyEventKind::Press
            && self.camp_rt.run.is_none()
            && self.camp_rt.job.is_none()
            && self.menu.is_none()
            && self.menu_bind_key(key.code)
        {
            return;
        }
        // camp hook: the camp menu and its minigames take the keys.
        if self.camp_key(key) {
            return;
        }
        if let Some(m) = self.menu.as_mut() {
            if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat {
                match key.code {
                    KeyCode::Esc => self.menu = None,
                    KeyCode::Up | KeyCode::Char('k') => m.sel = m.sel.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => m.sel = (m.sel + 1).min(m.items.len() - 1),
                    KeyCode::Enter => {
                        let m = self.menu.take().unwrap();
                        self.choose(m.tile, m.items[m.sel]);
                    }
                    _ => {}
                }
            }
            return;
        }
        if matches!(self.scene, Scene::NamePrompt(_)) {
            if key.kind != KeyEventKind::Press && key.kind != KeyEventKind::Repeat {
                return;
            }
            self.handle_name_prompt(key.code);
            return;
        }

        if matches!(self.mode, Mode::Insert) {
            if let Scene::Boss(b) = &mut self.scene {
                if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                    match key.code {
                        KeyCode::Char('f') | KeyCode::Char('F') => {
                            b.input_left_up();
                            return;
                        }
                        KeyCode::Char('v') | KeyCode::Char('V') => {
                            b.input_left_down();
                            return;
                        }
                        KeyCode::Char('j') | KeyCode::Char('J') => {
                            b.input_right_up();
                            return;
                        }
                        KeyCode::Char('n') | KeyCode::Char('N') => {
                            b.input_right_down();
                            return;
                        }
                        _ => {}
                    }
                }
            }
            if let Scene::Fishing(g) = &mut self.scene {
                match key.code {
                    KeyCode::Char('k') | KeyCode::Char('w') | KeyCode::Up => {
                        g.input_up(key.kind);
                        return;
                    }
                    KeyCode::Char('j') | KeyCode::Char('s') | KeyCode::Down => {
                        g.input_down(key.kind);
                        return;
                    }
                    KeyCode::Char('r') => {
                        // "yank up" · a stronger explicit upward pull.
                        g.input_yank_up(key.kind);
                        return;
                    }
                    KeyCode::Char('t') | KeyCode::Enter => {
                        // "yank down" · strength scales with Rod of
                        // Legends "Heavy Yank" skill (weak → equal to yank-up)
                        let strength = self.skill_tree.yank_down_strength();
                        g.input_yank_down(key.kind, strength);
                        return;
                    }
                    KeyCode::Char('b') if matches!(key.kind, KeyEventKind::Press) => {
                        // Rod of Legends T2: active rectangle boost
                        g.input_legends_boost();
                        return;
                    }
                    KeyCode::Char('n') if matches!(key.kind, KeyEventKind::Press) => {
                        // Tamer T2: active fish slow
                        g.input_tamer_slow();
                        return;
                    }
                    _ => {}
                }
            }
            // The overworld is mouse-driven: clicking the ground is the
            // only way to walk, so direction keys deliberately do nothing
            // there. Indoors keeps them, for walking about a house cell
            // by cell.
            if self.indoors.is_some() && matches!(self.scene, Scene::Overworld) {
                if let Some(dir) = direction_for(key.code) {
                    self.handle_movement(dir, key.kind);
                    return;
                }
            }
        }

        if key.kind != KeyEventKind::Press && key.kind != KeyEventKind::Repeat {
            return;
        }

        match &mut self.mode {
            Mode::Insert => self.insert_key(key),
            Mode::Command(_) => self.command_key(key.code),
        }
    }

    fn handle_name_prompt(&mut self, code: KeyCode) {
        let Scene::NamePrompt(buf) = &mut self.scene else {
            return;
        };
        match code {
            KeyCode::Enter => {
                let trimmed = buf.trim().to_string();
                let name = if trimmed.is_empty() {
                    "angler".to_string()
                } else {
                    trimmed
                };
                self.player.name = name.clone();
                // Derive the world seed from the player's name so it's
                // deterministic per save (two saves under the same name
                // generate the same map · intended; the user wants this).
                let seed = seed_from_name(&name);
                self.world = World::new(seed);
                self.rng_state = seed ^ 0xC0FF_EE42;
                self.narrator.say(format!("Welcome, {name}."));
                self.narrator.say("Try :w to save your progress whenever.");
                self.scene = Scene::Overworld;
                kick_off_pregen(seed);
            }
            KeyCode::Backspace => {
                buf.pop();
            }
            KeyCode::Char(c) if !c.is_control() && buf.chars().count() < 24 => {
                buf.push(c);
            }
            _ => {}
        }
    }

    /// Directional keys inside a house interior. The overworld does not
    /// route here · it walks on mouse clicks only.
    fn handle_movement(&mut self, dir: (i32, i32), kind: KeyEventKind) {
        match kind {
            KeyEventKind::Press => {
                // step immediately on a fresh press or direction change;
                // os-repeat presses just extend the hold without re-stepping
                let fresh = self.held_dir != Some(dir);
                if fresh {
                    self.step_dispatch(dir.0, dir.1);
                    self.last_step_tick = self.anim_tick;
                }
                self.held_dir = Some(dir);
                self.held_until_tick = self.anim_tick + 10;
            }
            KeyEventKind::Repeat => {
                self.held_dir = Some(dir);
                self.held_until_tick = self.anim_tick + 10;
            }
            KeyEventKind::Release => {
                if self.held_dir == Some(dir) {
                    self.held_dir = None;
                }
            }
        }
    }

    /// Single entry point for "the player wants to step one cell in (dx, dy)",
    /// diagonals included. Routes to the overworld step or to the
    /// house-interior step depending on the current scene. Throttled: the
    /// tick clock is faster than a step, and interior keys under autorepeat
    /// would otherwise blur the player across the map at 30+ cells/sec. The
    /// cooldown is one value on both axes, because isometric ground tiles
    /// are square, and is scaled by boot perks via move_speed_mult. A
    /// diagonal pays sqrt(2) of it, which is the ground it actually
    /// covers, so no direction is faster than any other.
    fn step_dispatch(&mut self, dx: i32, dy: i32) {
        // Lines and feet stay where you cast them: no walking while a cast
        // is live (waiting for bite or hooked).
        if self.cast.is_some() {
            return;
        }
        if self.indoors.is_some() {
            self.indoor_key_step(dx, dy);
            return;
        }
        // Due once the last step's own time is up.
        let over = match self.step_tick {
            Some(t) => self.anim_tick.wrapping_sub(t) as f32 + self.step_lead - self.step_ticks,
            None => f32::MAX,
        };
        if over < 0.0 {
            return;
        }
        // Fired on the first tick it could: the walk carries on from
        // where the last step's time ran out, not from this tick.
        let lead = if self.step_from.is_some() && over < 1.0 { over } else { 0.0 };
        let (before, to) = ((self.player.x, self.player.y), (self.player.x + dx, self.player.y + dy));
        let dur = self.step_time(dx, dy, to) / self.jump.speed(); // test-jump hook: `speed`
        match &self.scene {
            Scene::Overworld => self.step(dx, dy),
            _ => return,
        }
        // Only start a slide if we actually moved: a step into a wall
        // must not drag the camera anywhere.
        let after = (self.player.x, self.player.y);
        self.step_from = (after != before).then_some(before);
        self.step_ticks = dur;
        self.step_lead = if after != before { lead } else { 0.0 };
        self.step_tick = Some(self.anim_tick);
        if after != before {
            let len = if dx != 0 && dy != 0 { std::f32::consts::SQRT_2 } else { 1.0 };
            self.walk_clock.fire(self.anim_tick, len, dur);
        }
    }

    /// A made road under a tile: quicker going, and what a clicked
    /// route prefers. Streets inside a wall are not roads.
    fn on_road(&self, x: i32, y: i32) -> bool {
        self.world.dim == crate::world::Dimension::Surface
            && crate::roads::road_tile(x, y, self.world.seed) == Some(Tile::Path)
            && self.world.get_cached(x, y) == Tile::Path
    }

    /// How many ticks a step of `(dx, dy)` onto `to` takes.
    fn step_time(&self, dx: i32, dy: i32, to: (i32, i32)) -> f32 {
        // One speed over the ground, in every direction.
        //
        // The cooldown was 69 horizontal and 126 vertical, almost
        // exactly the 2:1 shape of a terminal cell. That was right when
        // the world was glyphs: a step north covered twice the screen
        // distance of a step east, so it had to take twice as long to
        // look like one speed. The isometric view has square ground
        // tiles, so both are now the same, and the slower of the two
        // was kept because matching the faster one would quietly make
        // the whole game run at nearly double its tuned pace.
        const BASE_COOLDOWN_MS: f32 = 126.0;
        let mult = (self.player.gear.combined_perks().move_speed_mult
            / self.tal_mult(crate::effects::Stat::WalkSpeed))
        .max(0.2);
        // A diagonal crosses sqrt(2) tiles of ground, so it costs
        // sqrt(2) of the time. Charging it one step's worth made
        // diagonal travel 41% faster than straight travel, which is
        // not a movement option so much as an instruction: every
        // optimal path becomes a staircase.
        let diag = if dx != 0 && dy != 0 {
            std::f32::consts::SQRT_2
        } else {
            1.0
        };
        // Counted in whole simulation ticks, because steps only happen
        // on a tick. A wall-clock cooldown let the slide end before the
        // tick that took the next step (ticks always run a little late),
        // so the player stopped on every tile. Diagonals round to 4
        // ticks against 3 (1.33 rather than 1.41).
        const TICK_MS: f32 = 50.0;
        let raw = BASE_COOLDOWN_MS * mult * diag;
        let cd = ((raw / TICK_MS).ceil() as u64).max(1) as f32;
        // A road is quicker underfoot. Applied to the whole ticks, not
        // folded into `mult` before rounding, where 15% would round
        // away; the fraction of a tick is carried by `step_lead`.
        if matches!(self.scene, Scene::Overworld) && self.on_road(to.0, to.1) {
            cd * ROAD_STEP
        } else {
            cd
        }
    }

    // ---- click to move ------------------------------------------------

    /// Where the player visually is, relative to the tile they logically
    /// occupy. Drives both the camera and the character model, so the
    /// two can never disagree.
    pub fn view_slide(&self) -> (f32, f32) {
        self.view_walk().0
    }

    /// `view_slide`, with what of it is road glide and the way the
    /// figure faces (`road_glide`).
    fn view_walk(&self) -> ((f32, f32), crate::iso::WalkLook) {
        if let Some(s) = self.indoor_slide() {
            return (s, Default::default());
        }
        let frac = self.tick_at.elapsed().as_secs_f32() / 0.050;
        let s = self.slide_at(frac);
        let look = self.road_glide(s);
        ((s.0 + look.glide.0, s.1 + look.glide.1), look)
    }

    // ---- walking the crown of a road ------------------------------------
    //
    // A click-walk on a country road keeps to its centre line twice over:
    // the route prefers tiles near the line (`road_centre`, weighed in
    // `path_bfs_any`), and the drawn figure and the camera are pulled the
    // last fraction of a tile onto it, facing along it (`road_glide`).
    // A grid route down a diagonal road is a staircase; this is what
    // makes it read as walking down the middle. The logical tile never
    // moves, so collision, picking (which goes through the same slide)
    // and saves are untouched. Separate from the stride and the bob,
    // which the renderer reads off the step alone (`WalkLook::glide` is
    // taken back out for that).

    /// Distance of a made road tile from its road's centre line, tiles;
    /// `None` off a road.
    fn road_centre(&self, x: i32, y: i32) -> Option<f32> {
        if !self.on_road(x, y) {
            return None;
        }
        crate::roads::track_at(x, y, self.world.seed).map(|t| t.sd.abs())
    }

    /// How fully a tile pulls the drawn figure onto its road: 1 on a
    /// made road, 0 off one or where a track fades out.
    fn glide_weight(&self, x: i32, y: i32) -> f32 {
        let made = self.on_road(x, y) && crate::roads::track_at(x, y, self.world.seed).is_some_and(|t| t.s > 0.6);
        if made { 1.0 } else { 0.0 }
    }

    /// From `p` (tile coordinates, a tile's middle on its integer point)
    /// onto the centre line that runs under tile `t`, and that line's
    /// heading. Capped short of a tile, so a junction's confusion can
    /// never throw the figure off the paving.
    fn centre_pull(&self, t: (i32, i32), p: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
        let tr = crate::roads::track_at(t.0, t.1, self.world.seed)?;
        let n = (-tr.dir.1, tr.dir.0);
        let sd = (tr.sd + (p.0 - t.0 as f32) * n.0 + (p.1 - t.1 as f32) * n.1).clamp(-0.8, 0.8);
        Some(((-n.0 * sd, -n.1 * sd), tr.dir))
    }

    /// The pull onto a road's centre line for a drawn slide `s`, and the
    /// way the figure faces.
    ///
    /// The slide runs between the tile stood on and one neighbour (the
    /// tile being left, or the next on the route), so the pull is the
    /// two tiles' own pulls blended by how far along the slide is, each
    /// weighed by `glide_w`. That keeps it continuous across a step: the
    /// tile being left counts the same just before the step as just
    /// after it. A walk eases onto the line over its first road step and
    /// off it over its last, or over the step off the road; standing
    /// still, nothing is added. The facing is the way the walk goes,
    /// turned onto the road's tangent as far as the pull is in.
    fn road_glide(&self, s: (f32, f32)) -> crate::iso::WalkLook {
        let none = crate::iso::WalkLook::default();
        if !matches!(self.scene, Scene::Overworld) || self.world.dim != crate::world::Dimension::Surface {
            return none;
        }
        let me = (self.player.x, self.player.y);
        let t = s.0.abs().max(s.1.abs()).min(1.0);
        let sg = |v: f32| if v.abs() < 1e-6 { 0 } else { v.signum() as i32 };
        let other = (t > 1e-6).then(|| (me.0 + sg(s.0), me.1 + sg(s.1)));
        let w_me = if self.walk_path.is_empty() { 0.0 } else { self.glide_w.1 };
        let next = self.walk_path.front().copied();
        let (w_other, fwd) = match other {
            Some(o) if Some(o) == self.step_from => (self.glide_w.0, Some((me.0 - o.0, me.1 - o.1))),
            Some(o) if Some(o) == next => {
                let w = if self.walk_path.len() >= 2 { self.glide_weight(o.0, o.1) } else { 0.0 };
                (w, Some((o.0 - me.0, o.1 - me.1)))
            }
            _ => (0.0, next.map(|n| (n.0 - me.0, n.1 - me.1))),
        };
        let p = (me.0 as f32 + s.0, me.1 as f32 + s.1);
        let mut glide = (0.0, 0.0);
        // The way the walk goes, as a unit vector.
        let f = fwd.map(|f| {
            let l = ((f.0 * f.0 + f.1 * f.1) as f32).sqrt().max(1e-3);
            (f.0 as f32 / l, f.1 as f32 / l)
        });
        let mut tang = (0.0f32, 0.0f32);
        for (tile, w) in [(Some(me), w_me * (1.0 - t)), (other, w_other * t)] {
            let Some(tile) = tile.filter(|_| w > 0.0) else {
                continue;
            };
            if let Some((g, d)) = self.centre_pull(tile, p) {
                glide = (glide.0 + g.0 * w, glide.1 + g.1 * w);
                // Both tiles' tangents, blended like the pull: one
                // tile's alone turns in jumps where the line kinks. The
                // stored heading runs either way along the road.
                let k = match f {
                    Some(f) if d.0 * f.0 + d.1 * f.1 < 0.0 => -1.0,
                    _ => 1.0,
                };
                tang = (tang.0 + d.0 * k * w, tang.1 + d.1 * k * w);
            }
        }
        let w = w_me * (1.0 - t) + w_other * t;
        // Moving, or about to: face the way the walk goes, turned onto
        // the road as far as the pull is in. Standing, the renderer's
        // own rule stands.
        let heading = f.filter(|_| t > 1e-6 || !self.walk_path.is_empty()).map(|f| {
            let h = (f.0 * (1.0 - w) + tang.0, f.1 * (1.0 - w) + tang.1);
            let l = h.0.hypot(h.1).max(1e-3);
            (h.0 / l, h.1 / l)
        });
        crate::iso::WalkLook { glide, heading }
    }

    /// `view_slide` at `frac` of the way through the current tick.
    fn slide_at(&self, frac: f32) -> (f32, f32) {
        let (Some(from), Some(at)) = (self.step_from, self.step_tick) else {
            return (0.0, 0.0);
        };
        let (dx, dy) = (from.0 - self.player.x, from.1 - self.player.y);
        // Anything further than one tile is a teleport, not a step: a
        // boat dumping the player at the pier, or a change of dimension.
        // Sliding the camera across it would be a long smear.
        if dx.abs() > 1 || dy.abs() > 1 {
            return (0.0, 0.0);
        }
        let whole = self.anim_tick.wrapping_sub(at) as f32 + self.step_lead;
        let ticks = whole + frac.clamp(0.0, 1.0);
        let t = (ticks / self.step_ticks).clamp(0.0, 1.0);
        if t >= 1.0 {
            return self.slide_ahead(whole, ticks);
        }
        // Linear while the walk continues, eased only on the last step.
        //
        // Easing every tile makes the camera decelerate into each one
        // and accelerate out of it, which over a route reads as a
        // stutter rather than as smoothing: the player is moving at one
        // speed and the picture is not. Constant velocity across the
        // joins is what sells a tile walk as continuous. The final step
        // still settles, because arriving at a dead stop is the one
        // place a hard cut shows.
        let last = self.walk_path.is_empty();
        let k = if last {
            // Over what is left of it after the lead, from where the
            // linear slide had got to.
            let t0 = (self.step_lead / self.step_ticks).min(0.9);
            let u = ((t - t0) / (1.0 - t0)).clamp(0.0, 1.0);
            (1.0 - t0) * (1.0 - u * u * (3.0 - 2.0 * u))
        } else {
            1.0 - t
        };
        (dx as f32 * k, dy as f32 * k)
    }

    /// The slide once this step's time is up but the next step is not
    /// due until the coming tick: already under way toward the next
    /// tile, so a road's fractional step does not stop at every tile.
    /// Nothing when the walk is over or the next step is overdue
    /// (blocked).
    fn slide_ahead(&self, whole: f32, ticks: f32) -> (f32, f32) {
        let Some(&next) = self.walk_path.front() else {
            return (0.0, 0.0);
        };
        if whole >= self.step_ticks || self.step_ticks.fract() == 0.0 && self.step_lead == 0.0 {
            return (0.0, 0.0);
        }
        let (dx, dy) = (next.0 - self.player.x, next.1 - self.player.y);
        if dx.abs() > 1 || dy.abs() > 1 || (dx, dy) == (0, 0) {
            return (0.0, 0.0);
        }
        let k = (ticks - self.step_ticks).max(0.0) / self.step_time(dx, dy, next);
        (dx as f32 * k, dy as f32 * k)
    }

    /// Tiles the isometric renderer should outline this frame.
    /// What the render thread needs to draw the relief map, while the map
    /// is up and its popup was laid out.
    pub fn relief_req(&self) -> Option<crate::iso::relief::Req> {
        let Scene::Map { cam } = &self.scene else {
            return None;
        };
        let r = map_rect()?;
        let (ox, oy, _, _) = crate::kitty::world_rect();
        let (cw, ch) = crate::kitty::cell_px();
        let seen = self.seen_cells.get(&self.world.dim).cloned().unwrap_or_default();
        let dim = self.world.dim as u64;
        // `discoveries::pack`: 5 bits of dimension, 29 signed bits per axis.
        let unpack = |v: u64| ((v << 35) as i64 >> 35) as i32;
        let finds = self.finds.spent.iter().filter(|&&k| k >> 58 == dim).map(|&k| (unpack(k >> 29), unpack(k))).collect();
        Some(crate::iso::relief::Req {
            cam: *cam,
            rect: ((r.x as i32 - ox as i32) * cw, (r.y as i32 - oy as i32) * ch, r.width as i32 * cw, r.height as i32 * ch),
            seen_key: crate::iso::relief::seen_key(&seen),
            seen: std::sync::Arc::new(seen),
            player: (self.player.x, self.player.y),
            camp: self.world.camp.at,
            finds: std::sync::Arc::new(finds),
        })
    }

    pub fn marks(&self) -> crate::iso::Marks {
        // Indoors the view stays zoomed in on the house under a menu or
        // a conversation too.
        let inside = self.inside_view();
        if !matches!(self.scene, Scene::Overworld) || inside.is_some() {
            let (slide, road) = self.view_walk();
            return crate::iso::Marks { inside, slide, road, walk: self.walk_marks(), ..Default::default() };
        }
        // Any object under the cursor gets a grey outline instead of the
        // ground ring; the one being walked to, or the one a menu is
        // open on, is yellow. The walk's own target ring gives way to it.
        let hover_obj = self.hover_tile.filter(|&(x, y)| self.has_object(x, y));
        let focus = self.interact_at.or(self.menu.as_ref().map(|m| m.tile));
        let (slide, road) = self.view_walk();
        crate::iso::Marks {
            hover: self.hover_tile.filter(|_| hover_obj.is_none()),
            target: self.walk_to.filter(|_| self.interact_at.is_none()),
            focus,
            hover_obj,
            cast: self.cast.as_ref().map(|c| crate::iso::CastView {
                bobber: c.bobber,
                facing: self.player.facing,
                charge: matches!(c.phase, CastPhase::Casting)
                    .then(|| c.cast_pos.clamp(0.0, 1.0)),
                biting: matches!(c.phase, CastPhase::Biting),
                flew_at: c.flew_at as f64,
                bit_at: c.bit_at as f64,
            }),
            slide,
            road,
            inside: None,
            walk: self.walk_marks(),
        }
    }

    /// The player's stride for the renderer, now: see `WalkClock`.
    pub fn walk_marks(&self) -> crate::iso::Walk {
        let frac = (self.tick_at.elapsed().as_secs_f32() / 0.050).clamp(0.0, 1.0);
        self.walk_at(frac)
    }

    /// `walk_marks` at `frac` of the way through the current tick.
    fn walk_at(&self, frac: f32) -> crate::iso::Walk {
        let going = !self.walk_path.is_empty() || self.held_dir.is_some() || self.indoor_going();
        let (phase, gait) = self.walk_clock.pose(self.anim_tick, frac, going);
        let (fx, fy) = self.player.facing;
        let m = ((fx * fx + fy * fy) as f32).sqrt();
        let face = if m > 0.0 { (fx as f32 / m, fy as f32 / m) } else { (0.0, 0.0) };
        crate::iso::Walk { phase, gait, face }
    }

    /// Returns true if the hover changed, i.e. if the frame needs redrawing.
    pub fn set_hover(&mut self, tile: Option<(i32, i32)>) -> bool {
        let tile = if matches!(self.scene, Scene::Overworld) && !self.indoor_active() { tile } else { None };
        let changed = self.hover_tile != tile;
        self.hover_tile = tile;
        changed
    }

    /// Plan a walk to the clicked tile. A click with no route (water, a
    /// wall, somewhere off the searched window) just cancels the current
    /// walk rather than reporting an error: the cursor is already showing
    /// the player what they picked.
    pub fn click_tile(&mut self, tile: (i32, i32)) {
        if !matches!(self.scene, Scene::Overworld) {
            return;
        }
        // Shown at once; planned on the next tick.
        self.menu = None;
        self.pending_click = Some(tile);
        if self.interactable_at(tile.0, tile.1) {
            self.interact_at = Some(tile);
            // Somebody walking stops for the player at once, before the
            // next tick can carry them off the tile that was clicked.
            self.hail_at(tile);
        } else {
            self.interact_at = None;
            self.walk_to = Some(tile);
        }
    }

    /// Plan the walk for the last click since the previous tick.
    pub fn resolve_click(&mut self) {
        let Some(tile) = self.pending_click.take() else { return };
        if !matches!(self.scene, Scene::Overworld) {
            self.cancel_walk();
            return;
        }
        if self.interactable_at(tile.0, tile.1) {
            self.click_use(tile);
            return;
        }
        // A live cast pins the player's feet, and reeling in used to be
        // reachable only from the keyboard. Now that the overworld is
        // driven by the mouse, asking to walk somewhere has to imply
        // reeling in first, or a forgotten bobber leaves the player
        // stuck with nothing on screen explaining why.
        if self.cast.is_some() {
            self.cancel_cast();
        }
        self.walk_path.clear();
        self.walk_stall = 0;
        match self.path_to(tile) {
            Some(path) if !path.is_empty() => {
                self.walk_to = Some(tile);
                self.walk_path = path.into();
            }
            _ => self.walk_to = None,
        }
    }

    /// Something the player can walk up to and use: a person, a door, a
    /// station, a portal or a forage spot. Water is left out on purpose:
    /// it is most of the map, so outlining it on hover would be noise,
    /// and right-clicking it keeps meaning "walk there".
    pub fn interactable_at(&self, x: i32, y: i32) -> bool {
        if (x, y) == (self.player.x, self.player.y) {
            return false;
        }
        let dim = self.world.dim;
        if self.person_at(x, y).is_some() {
            return true;
        }
        if dim == crate::world::Dimension::Mines && self.faceless.contains(&(x, y)) {
            return true;
        }
        if self.camp_blocks(x, y) {
            return true;
        }
        let t = self.world.get_cached(x, y);
        if matches!(
            t,
            Tile::DoorRod
                | Tile::DoorSchool
                | Tile::DimPortal
                | Tile::MineEntrance
                | Tile::MineExit
                | Tile::MountainEntrance
                | Tile::DoorHouse
                | Tile::Smelter
                | Tile::Forge
                | Tile::CookingPot
                | Tile::BaitBench
                | Tile::Chest
                | Tile::OreRock
                | Tile::Well
                | Tile::Signpost
                | Tile::CropBin
        ) {
            return true;
        }
        self.find_at(x, y).is_some()
            || crate::forage::forage_at(t, self.world.biome(x, y), dim).is_some()
            || (t == Tile::Field && self.crop_describe(x, y).is_some())
    }

    /// Right-click on something usable: walk to the nearest tile beside
    /// it (four-way, the way `interact_facing` looks), then use it.
    fn click_use(&mut self, obj: (i32, i32)) {
        if self.cast.is_some() {
            self.cancel_cast();
        }
        self.cancel_walk();
        let here = (self.player.x, self.player.y);
        let sides = [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(dx, dy)| (obj.0 + dx, obj.1 + dy));
        if sides.contains(&here) {
            self.use_adjacent(obj);
            return;
        }
        let reach = (here.0 - obj.0).abs().max((here.1 - obj.1).abs());
        let path = path_bfs_any(
            here,
            path_window(reach),
            |x, y| self.can_walk(x, y),
            |x, y, dx, dy| self.step_ok(x, y, dx, dy),
            |x, y| self.road_centre(x, y),
            |x, y| sides.contains(&(x, y)),
        );
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            self.walk_to = path.last().copied();
            self.walk_path = path.into();
            self.interact_at = Some(obj);
        }
    }

    /// Turn to a neighbouring tile and do `use_kind` to it.
    fn use_adjacent(&mut self, obj: (i32, i32)) {
        let (dx, dy) = (obj.0 - self.player.x, obj.1 - self.player.y);
        if dx.abs() + dy.abs() != 1 {
            return;
        }
        self.player.facing = (dx, dy);
        let kind = std::mem::replace(&mut self.use_kind, ObjAction::Interact);
        match kind {
            ObjAction::TalkTo => self.talk_to(obj),
            _ => self.interact_facing(),
        }
    }

    /// The tile output pixel (px, py) points at, through a frame's
    /// camera: the object drawn there if any, front-most, else the
    /// ground. Hover, click and right-click all resolve through this.
    #[allow(clippy::too_many_arguments)]
    pub fn pick(&self, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), px: f32, py: f32) -> (i32, i32) {
        crate::iso::pick_object(&self.world, player, w, h, slide, px, py, |x, y| self.has_object(x, y))
            .unwrap_or_else(|| crate::iso::pick(&self.world, player, w, h, slide, px, py))
    }

    /// Whether a tile holds an object the cursor outlines: a model of
    /// its own, or anything usable.
    pub fn has_object(&self, x: i32, y: i32) -> bool {
        (x, y) != (self.player.x, self.player.y)
            && (crate::iso::has_model(&self.world, x, y) || self.interactable_at(x, y))
    }

    /// What the menu offers for a tile, in order.
    pub fn object_actions(&self, x: i32, y: i32) -> Vec<ObjAction> {
        let mut v = Vec::new();
        if self.interactable_at(x, y) {
            v.push(ObjAction::Interact);
        }
        if self.person_at(x, y).is_some() {
            v.push(ObjAction::TalkTo);
        }
        v.push(ObjAction::Inspect);
        v
    }

    /// Left click: walk there, or walk up to it and use it.
    pub fn left_click(&mut self, tile: (i32, i32)) {
        if self.indoor_active() {
            return;
        }
        self.use_kind = ObjAction::Interact;
        self.click_tile(tile);
    }

    /// Right click: the object menu, or on bare ground, stop.
    pub fn right_click(&mut self, tile: (i32, i32), at: (u16, u16)) {
        if !matches!(self.scene, Scene::Overworld) || self.indoor_active() {
            return;
        }
        if !self.has_object(tile.0, tile.1) {
            self.menu = None;
            self.cancel_input();
            return;
        }
        // A wayfarer waits while the player makes up their mind.
        self.hail_at(tile);
        let title = match self.person_at(tile.0, tile.1) {
            Some(n) => n.name.clone(),
            None if self.camp_blocks(tile.0, tile.1) => self.camp_name_at(tile.0, tile.1).unwrap_or_default(),
            None if self.find_at(tile.0, tile.1).is_some() => self.find_name(tile.0, tile.1),
            // The tile's own name, "BaitBench" read as "Bait bench".
            None => {
                let raw = format!("{:?}", self.world.get_cached(tile.0, tile.1));
                let mut out = String::new();
                for (i, ch) in raw.chars().enumerate() {
                    if i > 0 && ch.is_uppercase() {
                        out.push(' ');
                        out.extend(ch.to_lowercase());
                    } else {
                        out.push(ch);
                    }
                }
                out
            }
        };
        self.menu = Some(ObjMenu {
            tile,
            title,
            at,
            items: self.object_actions(tile.0, tile.1),
            sel: 0,
            rect: None,
        });
    }

    /// Which menu row a cell is on, if it is on one.
    fn menu_row(&self, col: u16, row: u16) -> Option<usize> {
        let m = self.menu.as_ref()?;
        let r = m.rect?;
        if col <= r.x || col + 1 >= r.x + r.width || row <= r.y || row + 1 >= r.y + r.height {
            return None;
        }
        let i = (row - r.y - 1) as usize;
        (i < m.items.len()).then_some(i)
    }

    /// Pointer moved while the menu is open. True if the lit row changed.
    pub fn menu_hover(&mut self, col: u16, row: u16) -> bool {
        let Some(i) = self.menu_row(col, row) else { return false };
        let m = self.menu.as_mut().unwrap();
        let changed = m.sel != i;
        m.sel = i;
        changed
    }

    /// A click while the menu is open: a row runs it, anywhere else
    /// closes the menu.
    pub fn menu_press(&mut self, col: u16, row: u16) {
        match self.menu_row(col, row) {
            Some(i) => {
                let m = self.menu.take().unwrap();
                self.choose(m.tile, m.items[i]);
            }
            None => self.menu = None,
        }
    }

    /// Run a menu action on a tile.
    pub fn choose(&mut self, tile: (i32, i32), act: ObjAction) {
        self.menu = None;
        match act {
            ObjAction::Inspect => {
                if self.read_signpost(tile.0, tile.1) {
                    return;
                }
                let line = self.describe_at(tile.0, tile.1);
                self.narrator.say(line);
                let near = (tile.0 - self.player.x).abs() <= 1 && (tile.1 - self.player.y).abs() <= 1;
                if near && matches!(self.world.get(tile.0, tile.1), Tile::Curio) {
                    self.search_curio(tile.0, tile.1);
                }
            }
            ObjAction::Interact | ObjAction::TalkTo => {
                self.use_kind = act;
                self.click_tile(tile);
                // `click_tile` resets nothing about the kind: it is read
                // on arrival.
                self.use_kind = act;
            }
        }
    }

    /// Plain conversation, whatever else the person does.
    fn talk_to(&mut self, at: (i32, i32)) {
        let Some(npc) = npc::npc_at_dim(at.0, at.1, self.world.dim, self.world.seed) else {
            if let Some(w) = self.walker_at(at.0, at.1) {
                self.talk_walker(w);
            }
            return;
        };
        self.narrator.say(format!("You greet {}.", npc.name));
        let id = npc.id.clone();
        self.scene = Scene::Dialogue { npc, line: 0 };
        self.begin_talk(dialogue::Who::Roster);
        self.quest_progress("talk", &id);
        self.stats.npcs_talked += 1;
    }

    /// One line about what is at a tile, for Inspect.
    /// What the signpost at a cell says, if one stands there.
    fn signpost_lines(&self, x: i32, y: i32) -> Option<Vec<String>> {
        if self.world.dim != crate::world::Dimension::Surface || self.world.get(x, y) != Tile::Signpost {
            return None;
        }
        crate::roads::signpost_at(x, y, self.world.seed).map(|s| crate::roads::sign_lines(&s))
    }

    /// Read a signpost into the log, a line per finger.
    fn read_signpost(&mut self, x: i32, y: i32) -> bool {
        let Some(lines) = self.signpost_lines(x, y) else {
            return false;
        };
        for l in lines {
            self.narrator.say(&l);
        }
        true
    }

    fn describe_at(&self, x: i32, y: i32) -> String {
        if self.faceless.iter().any(|&(fx, fy)| fx == x && fy == y) {
            return crate::inspect_text::get("faceless:inspect").to_string();
        }
        if let Some(npc) = self.person_at(x, y) {
            return format!("{}. Right-click to talk.", npc.name);
        }
        if let Some(line) = self.camp_describe(x, y) {
            return line;
        }
        if let Some(line) = self.find_look(x, y) {
            return line;
        }
        if let Some(line) = self.crop_describe(x, y) {
            return line;
        }
        let t = self.world.get(x, y);
        if matches!(t, Tile::Curio) {
            if let Some((entry, _)) = crate::world::curio_at(x, y, self.world.dim, self.world.seed) {
                return crate::inspect_text::get(&format!("curio:{}", entry.0)).to_string();
            }
        }
        if let Some(lines) = self.signpost_lines(x, y) {
            return lines.join(" ");
        }
        t.describe().to_string()
    }

    /// Abandon the route only. Must not touch the cast: `tick_walk`
    /// calls this precisely *because* a cast has started, so cancelling
    /// the cast here reeled the line in on the tick after every throw.
    pub fn cancel_walk(&mut self) {
        self.walk_path.clear();
        self.glide_w = (0.0, 0.0);
        self.walk_to = None;
        self.interact_at = None;
        self.walk_stall = 0;
    }

    /// The player asking to stop whatever is in progress.
    ///
    /// Separate from `cancel_walk` because the overworld is driven by
    /// the mouse and reeling in has no other binding there, so the
    /// cancel button has to clear a cast as well as a route. Internal
    /// callers that merely want the route dropped use `cancel_walk`.
    pub fn cancel_input(&mut self) {
        self.cancel_walk();
        if self.cast.is_some() {
            self.cancel_cast();
        }
    }

    /// Route from the player to `goal` over walkable tiles. See
    /// `path_bfs`: the search itself is scene-independent, this only
    /// supplies "can the player stand here".
    fn path_to(&self, goal: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let start = (self.player.x, self.player.y);
        let reach = (goal.0 - start.0).abs().max((goal.1 - start.1).abs());
        path_bfs_with(
            start,
            goal,
            path_window(reach),
            |x, y| self.can_walk(x, y),
            |x, y, dx, dy| self.step_ok(x, y, dx, dy),
            |x, y| self.road_centre(x, y),
        )
    }

    /// Whether a step between two standable tiles is allowed: no
    /// boarding a bridge over its rails.
    fn step_ok(&self, x: i32, y: i32, dx: i32, dy: i32) -> bool {
        crate::world::bridge_step_ok(&self.world, x, y, dx, dy)
    }

    /// Whether the player can stand on a tile, for route planning.
    fn can_walk(&self, x: i32, y: i32) -> bool {
        let t = self.world.get_cached(x, y);
        (self.jump.noclip || t.walkable() || (self.player.on_boat && is_boatable(t)) || self.world.ice_at(x, y)) // test-jump hook: `noclip`
            && !self.faceless.iter().any(|&(fx, fy)| fx == x && fy == y)
            && npc::npc_at_dim(x, y, self.world.dim, self.world.seed).is_none()
            && !self.camp_blocks(x, y)
    }

    /// Consume one tile of the planned route. Called once per tick.
    fn tick_walk(&mut self) {
        if self.walk_path.is_empty() {
            return;
        }
        if !matches!(self.scene, Scene::Overworld) || self.cast.is_some() {
            self.cancel_walk();
            return;
        }
        let next = self.walk_path[0];
        let before = (self.player.x, self.player.y);
        let (dx, dy) = ((next.0 - before.0).signum(), (next.1 - before.1).signum());
        self.step_dispatch(dx, dy);
        let now = (self.player.x, self.player.y);
        if now == next {
            self.walk_path.pop_front();
            self.walk_stall = 0;
            // Road glide: the tile left keeps the pull it had; the one
            // arrived on pulls unless the walk ends there.
            let to = if self.walk_path.is_empty() { 0.0 } else { self.glide_weight(now.0, now.1) };
            self.glide_w = (self.glide_w.1, to);
            if self.walk_path.is_empty() {
                self.walk_to = None;
                if let Some(obj) = self.interact_at.take() {
                    self.use_adjacent(obj);
                }
            }
        } else if now != before {
            // Landed somewhere the route did not expect (a boat dismount,
            // a teleport); the rest of the route is meaningless.
            self.cancel_walk();
        } else {
            // No movement. Usually just the step cooldown, so give it a
            // couple of seconds before deciding the way is blocked.
            self.walk_stall += 1;
            if self.walk_stall > 40 {
                self.cancel_walk();
            }
        }
    }

    fn insert_key(&mut self, key: KeyEvent) {
        let code = key.code;
        if code == KeyCode::Esc {
            match self.scene {
                // Esc in the world backs out of whatever is going on,
                // and with nothing going on brings up the settings.
                Scene::Overworld => {
                    if self.cast.is_some() {
                        self.cancel_cast();
                    } else if !self.walk_path.is_empty() {
                        self.cancel_walk();
                    } else {
                        self.open_menu(keys::Menu::Settings);
                    }
                }
                _ => self.exit_subscene(),
            }
            return;
        }
        // Shortcut from any insert-mode scene that doesn't consume ':' to
        // command mode. Suppressed in any scene where ':' is either part of
        // text input (Notes, NamePrompt, Fishdex filter, Mining ore name) or
        // an active minigame the player must not lose ticks during
        // (Fishing, Boss, Dialogue).
        let fishdex_filtering = matches!(
            &self.scene, Scene::Fishdex(d) if d.editing_filter
        );
        let cookbook_filtering = false;
        let cmd_shortcut_blocked = matches!(
            self.scene,
            Scene::Notes(_)
                | Scene::NamePrompt(_)
                | Scene::Dialogue { .. }
                | Scene::Mining(_)
                | Scene::Chopping(_)
                | Scene::Fishing(_)
                | Scene::Boss(_)
                | Scene::BugCatch(_)
        ) || fishdex_filtering
            || cookbook_filtering;
        if code == KeyCode::Char(':') && !cmd_shortcut_blocked {
            self.mode = Mode::Command(String::new());
            return;
        }
        match &mut self.scene {
            Scene::Overworld => self.handle_overworld(code),
            Scene::Fishdex(d) => {
                if d.editing_filter {
                    match code {
                        KeyCode::Enter => d.apply_filter(&self.caught),
                        KeyCode::Esc => d.clear_filter(),
                        KeyCode::Backspace => d.pop_filter(),
                        KeyCode::Char(c) if !c.is_control() => d.push_filter(c),
                        _ => {}
                    }
                } else {
                    match code {
                        KeyCode::Char('j') | KeyCode::Down => d.cursor_down(&self.caught),
                        KeyCode::Char('k') | KeyCode::Up => d.cursor_up(&self.caught),
                        KeyCode::Char('/') => d.start_filter(),
                        KeyCode::Char('c') => {
                            // Jump from the selected fish into the
                            // cookbook with the filter set to its name
                            // but only if the player is standing at a
                            // cooking pot.
                            let sel = d.state.selected().unwrap_or(0);
                            let known = self.caught.get(sel).copied().unwrap_or(false);
                            if !known {
                                // skip silently · fish not caught yet
                            } else {
                                self.scene = Scene::Overworld;
                                let k = self.is_near_cooking_pot();
                                self.open_camp_menu(true, k);
                            }
                        }
                        KeyCode::Char('q') | KeyCode::Char('e') => self.exit_subscene(),
                        _ => {}
                    }
                }
            }
            Scene::RodShop { cursor } => {
                let owned = self.player.rods.max_owned;
                let next = owned + 1;
                match code {
                    KeyCode::Char('q') | KeyCode::Esc => self.exit_subscene(),
                    KeyCode::Char('j') | KeyCode::Down => {
                        let last = (crate::rod::rods().len() as u32).saturating_sub(1);
                        *cursor = (*cursor + 1).min(last);
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        // buy the next rod if possible
                        if let Some(rod) = crate::rod::get(next) {
                            // tier 201 = The Fishing Rod: requires the Fish + 1M valu.
                            // Fish is NOT consumed; you keep it forever.
                            if next == 201 {
                                let has_fish = self.has_unique("Fish");
                                const CRAFT_COST: u64 = 1_000_000;
                                if !has_fish {
                                    self.narrator.say(
                                        "The Fishing Rod requires THE FISH. You haven't caught it.",
                                    );
                                } else if self.player.valu < CRAFT_COST {
                                    self.narrator.say(format!(
                                        "Crafting The Fishing Rod costs {CRAFT_COST}$V."
                                    ));
                                } else {
                                    self.player.valu -= CRAFT_COST;
                                    self.player.rods.max_owned = next;
                                    self.player.rods.equipped = next;
                                    self.narrator.say(format!(
                                        "*** CRAFTED {} for {CRAFT_COST}$V. The Fish stays with you. ***",
                                        rod.name
                                    ));
                                }
                            } else if next == 202 {
                                // The Rod: requires all 4 gods + The Fishing Rod owned.
                                // No valu cost; this is the apex of the pantheon.
                                let missing: Vec<&str> = ["Ish", "Fsh", "Fih", "Fis"]
                                    .into_iter()
                                    .filter(|n| !self.has_unique(n))
                                    .collect();
                                if owned < 201 {
                                    self.narrator.say("The Rod requires The Fishing Rod first.");
                                } else if !missing.is_empty() {
                                    self.narrator.say(format!(
                                        "The Rod requires the Pantheon. Missing: {}.",
                                        missing.join(", ")
                                    ));
                                } else {
                                    self.player.rods.max_owned = next;
                                    self.player.rods.equipped = next;
                                    self.narrator.say(
                                        "*** YOU ASSEMBLE THE PANTHEON. THE ROD IS YOURS. ***",
                                    );
                                    self.narrator.say(
                                        "Fish permits this. Ish rages, Fsh wonders, Fih laughs, Fis knows.",
                                    );
                                }
                            } else if self.buffs.free_rods > 0 {
                                self.buffs.free_rods -= 1;
                                self.player.rods.max_owned = next;
                                self.player.rods.equipped = next;
                                self.narrator.say(format!(
                                    "Free rod redeemed! Got #{next} - {} (no cost).",
                                    rod.name
                                ));
                            } else if let Some((req_diff, req_count)) =
                                crate::rod::mastery_gate(next).filter(|_| {
                                    !self.mastery_gate_met(crate::rod::mastery_gate(next).unwrap())
                                })
                            {
                                let have: u32 = self.mastery_count_at_difficulty(req_diff);
                                self.narrator.say(format!(
                                    "Mastery gate: need {req_count} catches of any difficulty-{req_diff} fish. ({have} so far.)"
                                ));
                            } else if self.player.valu >= rod.price() {
                                self.player.valu -= rod.price();
                                self.player.rods.max_owned = next;
                                self.player.rods.equipped = next;
                                self.narrator.say(format!(
                                    "Bought rod #{next} - {} for {}$V",
                                    rod.name,
                                    rod.price()
                                ));
                            } else {
                                self.narrator.say(format!(
                                    "Need {}$V to buy {}.",
                                    rod.price(),
                                    rod.name
                                ));
                            }
                        }
                    }
                    KeyCode::Char('e') => {
                        // equip the selected if owned
                        let tier = *cursor + 1;
                        if tier <= owned {
                            self.player.rods.equipped = tier;
                            self.narrator.say(format!("Equipped tier {tier}."));
                        }
                    }
                    _ => {}
                }
            }
            Scene::FishingSchool { cursor, tab } => {
                use crate::skill_tree::{step_cursor, Blocker, TreeBranch};
                let branches = TreeBranch::ALL;
                let branch = branches[(*tab).min(branches.len() - 1)];
                let nodes = crate::skill_tree::nodes_in_tree(branch);
                let n = nodes.len();
                let mut to_tab = |t: usize, cursor: &mut usize, tab: &mut usize| {
                    *tab = t % branches.len();
                    *cursor = crate::skill_tree::layout(branches[*tab]).first().map_or(0, |s| s.idx);
                };
                match code {
                    KeyCode::Char('q') | KeyCode::Esc => self.exit_subscene(),
                    KeyCode::Char('j') | KeyCode::Down => *cursor = step_cursor(branch, *cursor, 0, 1),
                    KeyCode::Char('k') | KeyCode::Up => *cursor = step_cursor(branch, *cursor, 0, -1),
                    KeyCode::Char('h') | KeyCode::Left => *cursor = step_cursor(branch, *cursor, -1, 0),
                    KeyCode::Char('l') | KeyCode::Right => *cursor = step_cursor(branch, *cursor, 1, 0),
                    KeyCode::Tab | KeyCode::Char(']') => to_tab(*tab + 1, cursor, tab),
                    KeyCode::BackTab | KeyCode::Char('[') => to_tab(*tab + branches.len() - 1, cursor, tab),
                    KeyCode::Char(c @ '1'..='9') => {
                        let i = c as usize - '1' as usize;
                        if i < branches.len() {
                            to_tab(i, cursor, tab);
                        }
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if n == 0 {
                            return;
                        }
                        let node = nodes[(*cursor).min(n - 1)];
                        let available = self.skill_points_available();
                        match self.skill_tree.blocker(node, available) {
                            Some(Blocker::NoPoints) => self.narrator.say("No skill points to spend."),
                            Some(Blocker::Maxed) => self.narrator.say("Already at max rank."),
                            Some(Blocker::NeedsParent) => {
                                self.narrator.say("Locked: learn a skill it branches from first.")
                            }
                            Some(Blocker::TierLocked { need, have }) => self.narrator.say(format!(
                                "Tier locked: {need} points in {} opens it ({have} now).",
                                branch.label()
                            )),
                            None => {
                                crate::skill_tree::invest(&mut self.skill_tree, node);
                                self.skill_flash = Some((node.id.clone(), self.anim_tick));
                                self.narrator.say(format!(
                                    "Learned {} (rank {}/{}).",
                                    node.label,
                                    self.skill_tree.rank(&node.id),
                                    node.max_rank
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Scene::Boss(_) => {
                // F/V/J/N already handled before the mode dispatch; only esc/q
                // here lets the player back out (counts as forfeit).
                if matches!(code, KeyCode::Esc | KeyCode::Char('q')) {
                    self.narrator.say("You forfeit the fight.");
                    self.scene = Scene::Overworld;
                }
            }
            Scene::Fishing(_) => {
                if matches!(code, KeyCode::Char('q')) {
                    self.exit_subscene();
                }
            }
            Scene::Help(_) | Scene::Stats => match code {
                KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                KeyCode::Char('j') | KeyCode::Down => self.pop.scroll += 1,
                KeyCode::Char('k') | KeyCode::Up => self.pop.scroll = self.pop.scroll.saturating_sub(1),
                KeyCode::PageDown => self.pop.scroll += 10,
                KeyCode::PageUp => self.pop.scroll = self.pop.scroll.saturating_sub(10),
                KeyCode::Tab | KeyCode::Char('h') | KeyCode::Char('l') | KeyCode::Left | KeyCode::Right => {
                    if let Scene::Help(t) = &mut self.scene {
                        *t = match t {
                            HelpTopic::Controls => HelpTopic::Commands,
                            HelpTopic::Commands => HelpTopic::Controls,
                        };
                        self.pop.scroll = 0;
                    }
                }
                _ => {}
            },
            Scene::Settings => match code {
                KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                KeyCode::Char('j') | KeyCode::Down => {
                    self.settings_cursor = (self.settings_cursor + 1).min(3);
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.settings_cursor = self.settings_cursor.saturating_sub(1);
                }
                KeyCode::Char('h') | KeyCode::Left => self.adjust_setting(-1),
                KeyCode::Char('l') | KeyCode::Right => self.adjust_setting(1),
                _ => {}
            },
            Scene::Map { cam } => {
                use std::f32::consts::FRAC_PI_8;
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                    KeyCode::Left | KeyCode::Char('h') => cam.pan(-1.0, 0.0),
                    KeyCode::Right | KeyCode::Char('l') => cam.pan(1.0, 0.0),
                    KeyCode::Up | KeyCode::Char('k') => cam.pan(0.0, 1.0),
                    KeyCode::Down | KeyCode::Char('j') => cam.pan(0.0, -1.0),
                    KeyCode::Char('+') | KeyCode::Char('=') => cam.zoom_by(1),
                    KeyCode::Char('-') | KeyCode::Char('_') => cam.zoom_by(-1),
                    KeyCode::Char('[') | KeyCode::Char('<') => cam.rotate(-FRAC_PI_8),
                    KeyCode::Char(']') | KeyCode::Char('>') => cam.rotate(FRAC_PI_8),
                    KeyCode::Char('t') | KeyCode::PageUp => cam.tilt(0.1),
                    KeyCode::Char('g') | KeyCode::PageDown => cam.tilt(-0.1),
                    KeyCode::Char('c') | KeyCode::Char('0') => {
                        *cam = crate::iso::relief::MapCam { yaw: cam.yaw, pitch: cam.pitch, zoom: cam.zoom, ..crate::iso::relief::MapCam::at((self.player.x, self.player.y)) }
                    }
                    _ => {}
                }
                let b = self.seen_cells.get(&self.world.dim).and_then(crate::iso::relief::seen_bounds);
                if let (Scene::Map { cam }, Some(b)) = (&mut self.scene, b) {
                    cam.clamp_to(b);
                }
            }
            Scene::Quests { cursor } => {
                let active = active_quest_ids(&self.quest_done);
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                    KeyCode::Char('j') | KeyCode::Down => {
                        if !active.is_empty() {
                            *cursor = (*cursor + 1).min(active.len() - 1);
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Char('p') => {
                        if let Some(id) = active.get(*cursor) {
                            if self.pinned_quest.as_deref() == Some(id.as_str()) {
                                self.pinned_quest = None;
                                self.narrator.say("Unpinned quest.");
                            } else {
                                self.pinned_quest = Some(id.clone());
                                self.narrator
                                    .say(format!("Pinned: {}", quest_title(id).unwrap_or("?")));
                            }
                        }
                    }
                    KeyCode::Char('b') => {
                        if self.bounty.is_some() {
                            if let Some(b) = self.bounty.take() {
                                self.narrator
                                    .say(format!("Bounty abandoned: {}.", b.title()));
                            }
                        } else if let Some(b) =
                            crate::procedural_quests::roll(&self.caught, &mut self.rng_state)
                        {
                            self.narrator.say(format!(
                                "New bounty: {}. Reward: +{}$V, +{} skill point(s).",
                                b.title(),
                                b.reward_valu,
                                b.reward_points
                            ));
                            self.bounty = Some(b);
                        } else {
                            self.narrator
                                .say("Catch at least one non-unique fish first.");
                        }
                    }
                    _ => {}
                }
            }
            Scene::Fishmonger { .. } => {
                // Take ownership of the scene so we can mutate step
                // without holding a borrow on self.scene while we
                // also mutate self.player/etc.
                let prev = std::mem::replace(&mut self.scene, Scene::Overworld);
                if let Scene::Fishmonger { cursor, step } = prev {
                    let (next_cursor, next_step) =
                        self.handle_fishmonger(code, key.kind, cursor, step);
                    if let Some(step) = next_step {
                        self.scene = Scene::Fishmonger {
                            cursor: next_cursor,
                            step,
                        };
                    }
                    // else: returned to Overworld already
                }
                return;
            }
            Scene::LootPool { cursor } => {
                let n = LOOT_POOLS.len();
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                    KeyCode::Char('j') | KeyCode::Down => {
                        *cursor = (*cursor + 1).min(n.saturating_sub(1));
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        let pool = LOOT_POOLS[*cursor];
                        if pool.0.is_empty() {
                            self.current_pool_override = None;
                            self.narrator.say("Pool cleared - normal fishing.");
                        } else {
                            self.current_pool_override = Some(pool.0.to_string());
                            self.narrator.say(format!(
                                "Pool locked to {}. The Rod lets you fish anywhere.",
                                pool.1
                            ));
                        }
                        self.scene = Scene::Overworld;
                    }
                    _ => {}
                }
            }
            Scene::Debug { cursor } => {
                let entries = debug_entries_count();
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.scene = Scene::Overworld;
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        *cursor = (*cursor + 1).min(entries.saturating_sub(1));
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Char('h') | KeyCode::Left => {
                        let c = *cursor;
                        self.debug_adjust(c, -1);
                    }
                    KeyCode::Char('l') | KeyCode::Right => {
                        let c = *cursor;
                        self.debug_adjust(c, 1);
                    }
                    KeyCode::Char('H') => {
                        let c = *cursor;
                        self.debug_adjust(c, -100);
                    }
                    KeyCode::Char('L') => {
                        let c = *cursor;
                        self.debug_adjust(c, 100);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        let c = *cursor;
                        self.debug_action(c);
                    }
                    _ => {}
                }
            }
            Scene::Pack(_) => self.handle_pack_key(code),
            Scene::Notes(buf) => {
                match code {
                    KeyCode::Esc => {
                        // save and leave
                        let txt = buf.to_text();
                        match notes::save(&txt) {
                            Ok(()) => self.narrator.say("Notebook saved."),
                            Err(e) => self.narrator.say(format!("Note save failed: {e}")),
                        }
                        self.scene = Scene::Overworld;
                    }
                    KeyCode::Enter => {
                        let row = buf.cursor_row;
                        let split_at = {
                            let line = &buf.lines[row];
                            line.char_indices()
                                .nth(buf.cursor_col)
                                .map(|(i, _)| i)
                                .unwrap_or(line.len())
                        };
                        let rest = buf.lines[row].split_off(split_at);
                        buf.lines.insert(row + 1, rest);
                        buf.cursor_row += 1;
                        buf.cursor_col = 0;
                    }
                    KeyCode::Backspace => {
                        if buf.cursor_col > 0 {
                            let byte = buf.lines[buf.cursor_row]
                                .char_indices()
                                .nth(buf.cursor_col - 1)
                                .map(|(i, _)| i);
                            if let Some(b) = byte {
                                let end = buf.lines[buf.cursor_row]
                                    .char_indices()
                                    .nth(buf.cursor_col)
                                    .map(|(i, _)| i)
                                    .unwrap_or(buf.lines[buf.cursor_row].len());
                                buf.lines[buf.cursor_row].replace_range(b..end, "");
                                buf.cursor_col -= 1;
                            }
                        } else if buf.cursor_row > 0 {
                            let cur = buf.lines.remove(buf.cursor_row);
                            buf.cursor_row -= 1;
                            buf.cursor_col = buf.lines[buf.cursor_row].chars().count();
                            buf.lines[buf.cursor_row].push_str(&cur);
                        }
                    }
                    KeyCode::Left => {
                        if buf.cursor_col > 0 {
                            buf.cursor_col -= 1;
                        } else if buf.cursor_row > 0 {
                            buf.cursor_row -= 1;
                            buf.cursor_col = buf.lines[buf.cursor_row].chars().count();
                        }
                    }
                    KeyCode::Right => {
                        let len = buf.lines[buf.cursor_row].chars().count();
                        if buf.cursor_col < len {
                            buf.cursor_col += 1;
                        } else if buf.cursor_row + 1 < buf.lines.len() {
                            buf.cursor_row += 1;
                            buf.cursor_col = 0;
                        }
                    }
                    KeyCode::Up => {
                        if buf.cursor_row > 0 {
                            buf.cursor_row -= 1;
                            buf.cursor_col = buf
                                .cursor_col
                                .min(buf.lines[buf.cursor_row].chars().count());
                        }
                    }
                    KeyCode::Down => {
                        if buf.cursor_row + 1 < buf.lines.len() {
                            buf.cursor_row += 1;
                            buf.cursor_col = buf
                                .cursor_col
                                .min(buf.lines[buf.cursor_row].chars().count());
                        }
                    }
                    KeyCode::Char(c) => {
                        let byte = buf.lines[buf.cursor_row]
                            .char_indices()
                            .nth(buf.cursor_col)
                            .map(|(i, _)| i)
                            .unwrap_or(buf.lines[buf.cursor_row].len());
                        buf.lines[buf.cursor_row].insert(byte, c);
                        buf.cursor_col += 1;
                    }
                    _ => {}
                }
            }
            Scene::Dialogue { .. } => self.talk_key(code),
            Scene::NamePrompt(_) => {}
            Scene::Mining(_) => self.handle_mining_key(code),
            Scene::Blacksmith { .. } => self.handle_blacksmith_key(code),
            Scene::SellGear { .. } => self.handle_sell_gear_key(code),
            Scene::Smelt { .. } => self.handle_smelt_key(code),
            Scene::Forge { .. } => self.handle_forge_key(code),
            Scene::TackleShop { .. } => self.handle_tackle_key(code),
            Scene::BaitShop { .. } => self.handle_bait_key(code),
            Scene::CropStore { .. } => self.handle_crop_store_key(code),
            Scene::Shipwright { .. } => self.handle_shipwright_key(code),
            Scene::Chopping(_) => self.handle_chop_key(code),
            Scene::Achievements { cursor } => match code {
                KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                KeyCode::Char('j') | KeyCode::Down => {
                    let n = crate::achievements::chains().len();
                    if n > 0 {
                        *cursor = (*cursor + 1).min(n - 1);
                    }
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    *cursor = cursor.saturating_sub(1);
                }
                _ => {}
            },
            Scene::BugCatch(_) => self.handle_bug_catch_key(code),
            Scene::Perf => {
                // Esc / q closes the overlay; every other key falls through
                // to the overworld handler so the player can keep walking
                // while watching the perf numbers update live.
                if matches!(code, KeyCode::Esc | KeyCode::Char('q')) {
                    self.scene = Scene::Overworld;
                } else {
                    self.handle_overworld(code);
                }
            }
            Scene::LureBench { cursor } => {
                let recipes = crate::lure_recipes::recipes();
                let n = recipes.len();
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                    KeyCode::Char('j') | KeyCode::Down => {
                        if n > 0 {
                            *cursor = (*cursor + 1).min(n - 1);
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        let idx = *cursor;
                        self.craft_lure(idx);
                    }
                    _ => {}
                }
            }
            Scene::Scales { cursor } => {
                let n = Self::SCALES_AXES.len();
                match code {
                    KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
                    KeyCode::Char('j') | KeyCode::Down => {
                        if n > 0 {
                            *cursor = (*cursor + 1).min(n - 1);
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        let idx = *cursor;
                        if let Some(axis) = Self::SCALES_AXES.get(idx) {
                            let spent = self.scales_spent.get(*axis).copied().unwrap_or(0);
                            if spent >= 1000 {
                                self.narrator
                                    .say(format!("{axis} is already maxed (1000/1000)."));
                            } else if self.scales == 0 {
                                self.narrator.say("No scales to spend.".to_string());
                            } else {
                                self.scales -= 1;
                                self.scales_spent
                                    .entry((*axis).to_string())
                                    .and_modify(|v| *v += 1)
                                    .or_insert(1);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// What a bait counter lists: every bait the village shop sells or
    /// the player owns, or a travelling merchant's pack. The price is
    /// `None` for a wild bait the counter does not sell.
    fn bait_rows(&self, from: Option<u64>) -> Vec<(&'static crate::bait::BaitDef, Option<u64>)> {
        if let Some(who) = from {
            return crate::wayfarer::wares(who);
        }
        let stock = &self.player.bait;
        crate::bait::defs()
            .iter()
            .filter(|d| d.cost > 0 || stock.count(&d.id) > 0)
            .map(|d| (d, (!crate::bait::is_wild(&d.id) && !crate::bait::is_crop_bait(&d.id)).then_some(d.cost)))
            .collect()
    }

    fn handle_bait_key(&mut self, code: KeyCode) {
        let Scene::BaitShop { from, .. } = self.scene else {
            return;
        };
        let defs = self.bait_rows(from);
        let n = defs.len();
        let Scene::BaitShop { cursor, .. } = &mut self.scene else {
            return;
        };
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.scene = Scene::Overworld;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if n > 0 {
                    *cursor = (*cursor + 1).min(n - 1);
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                *cursor = cursor.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(&(d, price)) = defs.get(*cursor) {
                    let Some(cost) = price else {
                        self.narrator
                            .say(format!("{} is wild, not sold here.", d.name));
                        return;
                    };
                    let gate = d.min_rod_tier();
                    if self.player.rods.max_owned < gate {
                        self.narrator.say(format!(
                            "Need rod tier {gate} for {}. (You have tier {}.)",
                            d.name, self.player.rods.max_owned
                        ));
                        return;
                    }
                    if self.player.valu < cost {
                        self.narrator.say(format!(
                            "Need {}$V for one {}. You have {}$V.",
                            cost, d.name, self.player.valu
                        ));
                        return;
                    }
                    self.player.valu -= cost;
                    self.player.bait.add(&d.id, 1);
                    self.narrator
                        .say(format!("Bought 1 {} ({}$V).", d.name, cost));
                }
            }
            KeyCode::Char('e') => {
                // Equip the bait under the cursor (if owned).
                if let Some(&(d, _)) = defs.get(*cursor) {
                    if self.player.bait.count(&d.id) > 0 {
                        self.player.bait.active = Some(d.id.clone());
                        self.narrator.say(format!("Equipped {}.", d.name));
                    } else {
                        self.narrator.say("You don't own any of this bait.");
                    }
                }
            }
            KeyCode::Char('u') => {
                self.player.bait.active = None;
                self.narrator.say("Unequipped bait.");
            }
            _ => {}
        }
    }

    fn handle_tackle_key(&mut self, code: KeyCode) {
        use crate::tackle::Slot;
        let Scene::TackleShop { slot_idx, cursor } = &mut self.scene else {
            return;
        };
        let slot = Slot::ALL[*slot_idx % Slot::ALL.len()];
        let defs = crate::tackle::defs_for_slot(slot);
        let n = defs.len();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.scene = Scene::Overworld;
                return;
            }
            KeyCode::Char('h') | KeyCode::Left => {
                *slot_idx = (*slot_idx + Slot::ALL.len() - 1) % Slot::ALL.len();
                *cursor = 0;
                return;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                *slot_idx = (*slot_idx + 1) % Slot::ALL.len();
                *cursor = 0;
                return;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if n > 0 {
                    *cursor = (*cursor + 1).min(n - 1);
                }
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                *cursor = cursor.saturating_sub(1);
                return;
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(d) = defs.get(*cursor) {
                    let owned = self.player.tackle.owned(slot);
                    if d.tier <= owned {
                        self.narrator
                            .say(format!("Already own {} (tier {}).", d.name, d.tier));
                        return;
                    }
                    if d.tier != owned + 1 {
                        self.narrator.say("Buy the previous tier first.");
                        return;
                    }
                    let gate = d.min_rod_tier();
                    if self.player.rods.max_owned < gate {
                        self.narrator.say(format!(
                            "Need rod tier {gate} to use this tackle. (You have tier {}.)",
                            self.player.rods.max_owned
                        ));
                        return;
                    }
                    if self.player.valu < d.cost {
                        self.narrator.say(format!(
                            "Need {}$V. You have {}$V.",
                            d.cost, self.player.valu
                        ));
                        return;
                    }
                    self.player.valu -= d.cost;
                    self.player.tackle.set_tier(slot, d.tier);
                    self.narrator
                        .say(format!("Bought {} ({}$V).", d.name, d.cost));
                }
                return;
            }
            _ => return,
        }
    }

    fn handle_blacksmith_key(&mut self, code: KeyCode) {
        const OPTIONS: usize = 3;
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.scene = Scene::Overworld;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Scene::Blacksmith { cursor } = &mut self.scene {
                    *cursor = ((*cursor as usize + 1) % OPTIONS) as u8;
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Scene::Blacksmith { cursor } = &mut self.scene {
                    *cursor = ((*cursor as usize + OPTIONS - 1) % OPTIONS) as u8;
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let pick = if let Scene::Blacksmith { cursor } = self.scene {
                    cursor
                } else {
                    return;
                };
                match pick {
                    0 => {
                        self.sell_ore_and_ingots();
                        self.scene = Scene::Overworld;
                    }
                    1 => {
                        if self.player.gear.owned.is_empty() {
                            self.narrator.say("You haven't forged anything yet.");
                        } else {
                            self.scene = Scene::SellGear { cursor: 0 };
                        }
                    }
                    _ => {
                        self.scene = Scene::Overworld;
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_sell_gear_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.scene = Scene::Blacksmith { cursor: 1 };
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let n = self.player.gear.owned.len();
                if let Scene::SellGear { cursor } = &mut self.scene {
                    if n > 0 {
                        *cursor = (*cursor + 1).min(n - 1);
                    }
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Scene::SellGear { cursor } = &mut self.scene {
                    *cursor = cursor.saturating_sub(1);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let idx = if let Scene::SellGear { cursor } = self.scene {
                    cursor
                } else {
                    return;
                };
                if self.sell_forged_gear_at(idx) && self.player.gear.owned.is_empty() {
                    self.scene = Scene::Blacksmith { cursor: 1 };
                }
            }
            _ => {}
        }
    }

    /// Sell the gear at `idx` in `player.gear.owned`. Price = sum of
    /// the recipe's ingot values × 1.10. Counts as 1 against today's
    /// blacksmith cap. Removes from owned + unequips if currently worn.
    /// Returns true if a sale completed (so caller can clamp the cursor).
    fn sell_forged_gear_at(&mut self, idx: usize) -> bool {
        self.tick_market_day_rollover();
        let cap = self.blacksmith_daily_cap();
        if self.ore_sold_today >= cap {
            self.narrator.say(format!(
                "Blacksmith: \"Books are closed for today. (cap {cap}/day.)\""
            ));
            return false;
        }
        let id = match self.player.gear.owned.get(idx).cloned() {
            Some(id) => id,
            None => return false,
        };
        let Some(def) = crate::gear::def_by_id(&id) else {
            return false;
        };
        let ingot_total: u64 = def
            .recipe
            .ingots
            .iter()
            .map(|(name, qty)| {
                crate::mining::ore_by_name(name)
                    .map(|o| o.ingot_value() * (*qty as u64))
                    .unwrap_or(0)
            })
            .sum();
        let mult = self.buffs.price_mult() * self.skill_tree.valu_mult() * self.tal_mult(crate::effects::Stat::SellValue);
        let price = ((ingot_total as f32) * 1.10 * mult).round() as u64;
        // remove from owned + unequip if currently worn
        self.player.gear.owned.remove(idx);
        for slot in crate::gear::Slot::ALL {
            if self.player.gear.equipped(slot) == Some(&id) {
                self.player.gear.equip(slot, None);
            }
        }
        self.player.valu = self.player.valu.saturating_add(price);
        self.lifetime_valu = self.lifetime_valu.saturating_add(price);
        self.stats.valu_earned = self.stats.valu_earned.saturating_add(price);
        self.ore_sold_today = self.ore_sold_today.saturating_add(1);
        self.tal_event(crate::effects::Ev::Sell);
        self.narrator.say(format!(
            "Sold {} for {}$V. ({}/{} today)",
            def.name, price, self.ore_sold_today, cap,
        ));
        true
    }

    fn handle_smelt_key(&mut self, code: KeyCode) {
        match code {
            // Only Esc quits · 'q' is a valid character in ore names
            // (turquoise) and must remain typeable.
            KeyCode::Esc => {
                self.scene = Scene::Overworld;
                return;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let n = self.smeltable_ores().len();
                if let Scene::Smelt { cursor, typed } = &mut self.scene {
                    if n > 0 {
                        *cursor = (*cursor + 1).min(n.saturating_sub(1));
                    }
                    typed.clear();
                }
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Scene::Smelt { cursor, typed } = &mut self.scene {
                    *cursor = cursor.saturating_sub(1);
                    typed.clear();
                }
                return;
            }
            KeyCode::Backspace => {
                if let Scene::Smelt { typed, .. } = &mut self.scene {
                    typed.pop();
                }
                return;
            }
            KeyCode::Char(c) => {
                // Type the ORE NAME (one per row) · same flavor as the
                // mining minigame, so smelting copper feels different from
                // smelting diamond.
                let ore_picked: Option<&'static crate::mining::OreDef> = {
                    let avail = self.smeltable_ores();
                    if let Scene::Smelt { cursor, typed } = &mut self.scene {
                        let idx = (*cursor).min(avail.len().saturating_sub(1));
                        let target: Option<&'static str> = avail.get(idx).map(|(o, _)| o.name);
                        if let Some(target) = target {
                            let next_idx = typed.chars().count();
                            if let Some(exp) = target.chars().nth(next_idx) {
                                if c.eq_ignore_ascii_case(&exp) {
                                    typed.push(exp);
                                }
                            }
                            if typed.len() >= target.len() {
                                typed.clear();
                                avail.get(idx).map(|(o, _)| *o)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(ore) = ore_picked {
                    self.perform_smelt(ore);
                    // If that drained the row, clamp the cursor.
                    let n = self.smeltable_ores().len();
                    if let Scene::Smelt { cursor, .. } = &mut self.scene {
                        if n == 0 {
                            self.scene = Scene::Overworld;
                            return;
                        }
                        *cursor = (*cursor).min(n - 1);
                    }
                }
                return;
            }
            _ => {}
        }
    }

    fn handle_forge_key(&mut self, code: KeyCode) {
        match code {
            // Only Esc quits · 'q' is needed in some forged-piece names.
            KeyCode::Esc => {
                self.scene = Scene::Overworld;
                return;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let n = self.forgeable_gear().len();
                if let Scene::Forge { cursor, typed } = &mut self.scene {
                    if n > 0 {
                        *cursor = (*cursor + 1).min(n.saturating_sub(1));
                    }
                    typed.clear();
                }
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Scene::Forge { cursor, typed } = &mut self.scene {
                    *cursor = cursor.saturating_sub(1);
                    typed.clear();
                }
                return;
            }
            KeyCode::Backspace => {
                if let Scene::Forge { typed, .. } = &mut self.scene {
                    typed.pop();
                }
                return;
            }
            KeyCode::Char(c) => {
                let picked: Option<&'static crate::gear::GearDef> = {
                    let avail = self.forgeable_gear();
                    if let Scene::Forge { cursor, typed } = &mut self.scene {
                        let idx = (*cursor).min(avail.len().saturating_sub(1));
                        let target = avail.get(idx).map(|d| d.name.to_ascii_lowercase());
                        if let Some(t) = target.as_deref() {
                            let next_idx = typed.chars().count();
                            if let Some(exp) = t.chars().nth(next_idx) {
                                // skip spaces transparently · typing fluid
                                if exp == ' ' {
                                    typed.push(' ');
                                    if let Some(exp2) = t.chars().nth(typed.chars().count()) {
                                        if c.eq_ignore_ascii_case(&exp2) {
                                            typed.push(exp2);
                                        }
                                    }
                                } else if c.eq_ignore_ascii_case(&exp) {
                                    typed.push(exp);
                                }
                            }
                            if typed.len() >= t.len() {
                                typed.clear();
                                avail.get(idx).copied()
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(def) = picked {
                    self.perform_forge(def);
                    let n = self.forgeable_gear().len();
                    if let Scene::Forge { cursor, .. } = &mut self.scene {
                        if n == 0 {
                            self.scene = Scene::Overworld;
                            return;
                        }
                        *cursor = (*cursor).min(n - 1);
                    }
                }
                return;
            }
            _ => {}
        }
    }

    fn handle_mining_key(&mut self, code: KeyCode) {
        match code {
            // Only Esc quits · 'q' is a valid character in ore names
            // (turquoise) and must be available to type.
            KeyCode::Esc => {
                self.scene = Scene::Overworld;
            }
            KeyCode::Char(c) => {
                if self.stamina <= 0.0 && !self.skill_tree.stamina_second_wind() {
                    self.narrator.say("Too tired to swing. Fish first.");
                    self.scene = Scene::Overworld;
                    return;
                }
                let completed = {
                    let Scene::Mining(m) = &mut self.scene else {
                        return;
                    };
                    let before = m.typed.len();
                    let done = m.type_char(c);
                    // A good letter is a pick strike: chips fly in the view.
                    if m.typed.len() > before {
                        crate::iso::mine_rock::strike(m.dim, m.x, m.y);
                    }
                    done
                };
                if completed {
                    self.spend_stamina(1.0);
                }
                let Scene::Mining(m) = &mut self.scene else {
                    return;
                };
                if completed {
                    let key = (m.dim, m.x, m.y);
                    let ore = m.ore;
                    crate::mining::record_mine(&mut self.veins, key);
                    self.show_veins();
                    let item = crate::item::Item {
                        name: ore.name.to_string(),
                        category: crate::item::Category::Mineral,
                        description: "Mined from a vein. A smith will weigh it for you."
                            .to_string(),
                    };
                    self.player.items.push(item);
                    let base_weight: u64 = (ore.value / 20).max(2);
                    let tackle_xp = 1.0 + self.player.tackle.sum_effect("xp_mult");
                    let faceless_boost = if crate::mining::now_secs() < self.mining_boost_until {
                        1.25
                    } else {
                        1.0
                    };
                    let weight = ((base_weight as f32)
                        * self.skill_tree.global_xp_mult()
                        * self.skill_tree.mining_xp_mult()
                        * tackle_xp
                        * faceless_boost
                        * self.tal_mult(crate::effects::Stat::XpGain)) as u64;
                    let weight = weight.max(1);
                    let before = self.skills.mining_level();
                    self.skills.mining_xp += weight;
                    let after = self.skills.mining_level();
                    self.show_xp_gain("Mining", weight, self.skills.mining_xp, after);
                    if after > before {
                        self.narrator
                            .say(format!("Mining level up! Now level {after}."));
                    }
                    self.narrator.say(format!("You chip a {} loose.", ore.name));
                    self.scene = Scene::Overworld;
                    self.tal_event(crate::effects::Ev::Mine);
                    self.find_talisman(0.01, 5.0, None, None, "Something glints in the rubble");
                }
            }
            _ => {}
        }
    }

    fn command_key(&mut self, code: KeyCode) {
        let Mode::Command(buf) = &mut self.mode else {
            return;
        };
        match code {
            KeyCode::Esc => {
                self.mode = Mode::Insert;
            }
            KeyCode::Enter => {
                let cmd = std::mem::take(buf);
                self.mode = Mode::Insert;
                // Typed with or without the leading colon.
                self.execute_command(cmd.strip_prefix(':').unwrap_or(&cmd));
            }
            KeyCode::Backspace => {
                buf.pop();
            }
            KeyCode::Char(c) => {
                buf.push(c);
            }
            _ => {}
        }
    }

    fn execute_command(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        // Hidden developer console gate. Any command longer than 5 chars is
        // hashed (SHA-512) and compared to a hardcoded digest; on match,
        // open the debug scene. The plaintext command is never written to
        // source, so reading this file doesn't reveal the magic string.
        if trimmed.len() > 5 && debug_command_matches(trimmed) {
            self.scene = Scene::Debug { cursor: 0 };
            self.mode = Mode::Insert;
            self.narrator.say("*** developer console opened ***");
            self.jump.unlocked = true; // test-jump hook: :dhelp lists the commands
            return;
        }
        match trimmed {
            // ---- test-jump debug commands (see `testjump`) ----
            // tp, time, weather, day, give, money, camp <s> <k> <p>,
            // cook <recipe>, speed, noclip, where, back, jump, dhelp.
            // Only once the secret command has opened the console this
            // session; `back` also undoes a checklist jump.
            cmd if testjump::is_cmd(cmd) && (self.jump.unlocked || cmd == "back") => self.debug_cmd(cmd),
            // ---- end test-jump debug commands ----
            "w" => {
                self.do_save();
            }
            "wq" | "x" => {
                self.do_save();
                self.running = false;
            }
            "q" => {
                self.do_save();
                self.running = false;
            }
            "t" | "tasks" => {
                self.scene = Scene::Quests { cursor: 0 };
                self.mode = Mode::Insert;
            }
            "q!" => {
                self.running = false;
            }
            "e" => {
                self.narrator.say("You leaf through the fishdex.");
                self.scene = Scene::Fishdex(Fishdex::new());
                self.mode = Mode::Insert;
            }
            "n" | "notes" => {
                self.narrator.say("You open your notebook.");
                self.scene = Scene::Notes(NotesBuf::from_text(&notes::load()));
                self.mode = Mode::Insert;
            }
            "i" | "inv" | "inventory" => {
                self.open_pack(crate::pack::Page::Inventory);
            }
            "c" | "controls" => {
                self.scene = Scene::Help(HelpTopic::Controls);
                self.mode = Mode::Insert;
            }
            "help" => {
                self.scene = Scene::Help(HelpTopic::Commands);
                self.mode = Mode::Insert;
            }
            "s" | "stats" => {
                self.scene = Scene::Stats;
                self.mode = Mode::Insert;
            }
            "scales" => {
                self.scene = Scene::Scales { cursor: 0 };
                self.mode = Mode::Insert;
            }
            "perf" | "performancemenu" => {
                self.scene = Scene::Perf;
                self.mode = Mode::Insert;
            }
            "prestige" => {
                self.do_prestige(false);
            }
            "prestige newmap" | "prestige regen" | "prestige reroll" => {
                self.do_prestige(true);
            }
            cmd if cmd.starts_with("cook ") || cmd == "cook" => {
                let name = cmd.strip_prefix("cook").unwrap_or("").trim();
                if name.is_empty() {
                    // The cookbook; cooking itself happens at camp.
                    let k = self.is_near_cooking_pot();
                    self.open_camp_menu(true, k);
                    self.mode = Mode::Insert;
                } else {
                    self.do_cook(name);
                }
            }
            "recipes" | "cookbook" | "rb" => {
                let k = self.is_near_cooking_pot();
                self.open_camp_menu(true, k);
                self.mode = Mode::Insert;
            }
            "camp" => {
                let k = self.is_near_cooking_pot();
                self.open_camp_menu(false, k);
                self.mode = Mode::Insert;
            }
            cmd if cmd.starts_with("feed") => {
                let arg = cmd.strip_prefix("feed").unwrap_or("").trim();
                let n: u32 = arg.parse().unwrap_or(1).max(1);
                self.do_feed_crew(n);
                self.tutorial_advance(8);
            }
            cmd if cmd.starts_with("process") => {
                let arg = cmd.strip_prefix("process").unwrap_or("").trim();
                // Disambiguate by name: ores get routed to ore-bait synth,
                // everything else falls through to the fish-chunk path.
                if crate::mining::ore_by_name(arg).is_some() || arg.eq_ignore_ascii_case("all-ore")
                {
                    self.do_process_ore(arg);
                } else {
                    self.do_process_fish(arg);
                }
            }
            cmd if cmd.starts_with("burn") => {
                let arg = cmd.strip_prefix("burn").unwrap_or("").trim();
                let n: u32 = arg.parse().unwrap_or(1).max(1);
                self.do_burn_biofuel(n);
                self.tutorial_advance(8);
            }
            "chop" => {
                self.do_chop();
            }
            "shipwright" | "yard" => {
                self.do_open_shipwright();
            }
            "boss" => {
                // Trigger a boss fight against two random caught fish.
                let pool: Vec<usize> = self
                    .caught
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c)
                    .map(|(i, _)| i)
                    .collect();
                if pool.len() < 2 {
                    self.narrator.say("Catch at least two fish first.");
                } else {
                    let r1 = crate::fish::next_rand_f32(&mut self.rng_state);
                    let r2 = crate::fish::next_rand_f32(&mut self.rng_state);
                    let a = pool[((r1 * pool.len() as f32) as usize).min(pool.len() - 1)];
                    let b = pool[((r2 * pool.len() as f32) as usize).min(pool.len() - 1)];
                    let fa = &crate::fishlist::fish()[a];
                    let fb = &crate::fishlist::fish()[b];
                    self.scene = Scene::Boss(crate::boss::Boss::new(
                        fa,
                        fb,
                        self.rng_state,
                        self.skills.fishing_level(),
                    ));
                    self.mode = Mode::Insert;
                    self.narrator.say(format!(
                        "BOSS: {} & {} approach. F/V left, J/N right.",
                        fa.name, fb.name
                    ));
                }
            }
            "bounty" => {
                if let Some(b) = &self.bounty {
                    self.narrator.say(format!(
                        "Active bounty: {} ({}/{}).",
                        b.title(),
                        b.progress,
                        b.count
                    ));
                } else if let Some(b) =
                    crate::procedural_quests::roll(&self.caught, &mut self.rng_state)
                {
                    self.narrator.say(format!(
                        "New bounty: {}. Reward: +{}$V, +{} skill point(s).",
                        b.title(),
                        b.reward_valu,
                        b.reward_points
                    ));
                    self.bounty = Some(b);
                } else {
                    self.narrator
                        .say("Catch at least one non-unique fish first.");
                }
            }
            "abandon" => {
                if self.bounty.take().is_some() {
                    self.narrator.say("Bounty abandoned.");
                } else {
                    self.narrator.say("No bounty to abandon.");
                }
            }
            "saves" => {
                let metas = save::list_saves_meta();
                if metas.is_empty() {
                    self.narrator.say("No save files on disk yet.");
                } else {
                    self.narrator
                        .say(format!("Saves on disk ({}):", metas.len()));
                    for (name, bytes) in &metas {
                        self.narrator.say(format!("  {} ({} B)", name, bytes));
                    }
                }
            }
            "m" | "map" => {
                self.mark_seen_around_player();
                self.scene = Scene::Map { cam: crate::iso::relief::MapCam::at((self.player.x, self.player.y)) };
                self.mode = Mode::Insert;
            }
            "o" | "options" | "settings" => {
                self.scene = Scene::Settings;
                self.mode = Mode::Insert;
            }
            "h" => self
                .narrator
                .say("Press ? for every key; :help lists the commands."),
            "inspect" | "look" => self.inspect_surroundings(),
            "g" | "pickup" => self.pickup_here(),
            "tackle" | "tk" => {
                self.scene = Scene::TackleShop {
                    slot_idx: 0,
                    cursor: 0,
                };
                self.mode = Mode::Insert;
            }
            "bait" | "b" => {
                self.scene = Scene::BaitShop { cursor: 0, from: None };
                self.mode = Mode::Insert;
            }
            "a" | "achievements" => {
                self.scene = Scene::Achievements { cursor: 0 };
                self.mode = Mode::Insert;
            }
            "k" | "pool" => {
                if self.player.rods.equipped >= 202 {
                    self.scene = Scene::LootPool { cursor: 0 };
                    self.mode = Mode::Insert;
                    self.narrator.say("THE ROD hums. Choose your pool.");
                } else {
                    self.narrator
                        .say("Need The Rod (tier 202) to choose a pool.");
                }
            }
            "l" | "leave" | "surface" => {
                if self.world.dim == crate::world::Dimension::Surface {
                    self.narrator.say("You are already on the surface.");
                } else {
                    self.world.dim = crate::world::Dimension::Surface;
                    self.narrator.say("You return to Sentinel.");
                }
            }
            "" => {}
            // :travel <name>  · jump to a specialty dim if your rod tier
            // qualifies. Surface is always free; leaving uses :l.
            other if other.starts_with("travel ") || other.starts_with("t ") => {
                let name = other.splitn(2, ' ').nth(1).unwrap_or("").trim();
                if let Some(dim) = crate::world::Dimension::from_name(name) {
                    let gate = dim.min_rod_tier();
                    if self.player.rods.max_owned < gate {
                        self.narrator.say(format!(
                            "{} needs rod tier {gate}. (You have tier {}.)",
                            dim.label(),
                            self.player.rods.max_owned
                        ));
                    } else {
                        self.world.dim = dim;
                        self.snap_player_to_walkable();
                        self.narrator
                            .say(format!("You arrive at: {}.", dim.label()));
                    }
                } else {
                    self.narrator.say(format!("Unknown destination: '{name}'."));
                }
            }
            "gear" | "eq" | "equip" | "equipment" => {
                self.open_pack(crate::pack::Page::Equipment);
            }
            "acc" | "accessories" | "talismans" | "bag" => {
                self.open_pack(crate::pack::Page::Accessories);
            }
            "craft" | "bench" | "workbench" => {
                self.open_pack(crate::pack::Page::Workbench);
            }
            "journal" | "j" | "finds" | "discoveries" => {
                self.open_pack(crate::pack::Page::Journal);
            }
            "smelt" => {
                if !self.is_near_blacksmith() {
                    self.narrator
                        .say("You'd need a blacksmith nearby. Find one in any village.");
                } else if self.smeltable_ores().is_empty() {
                    self.narrator.say("Nothing smeltable. Mine some ore first.");
                } else {
                    self.scene = Scene::Smelt {
                        cursor: 0,
                        typed: String::new(),
                    };
                    self.mode = Mode::Insert;
                }
            }
            "sellore" | "sell-ore" | "smelt-sell" => {
                if !self.is_near_blacksmith() {
                    self.narrator
                        .say("You'd need a blacksmith nearby. Find one in any village.");
                } else {
                    self.sell_ore_and_ingots();
                }
            }
            "forge" => {
                if !self.is_near_blacksmith() {
                    self.narrator
                        .say("You'd need a blacksmith nearby. Find one in any village.");
                } else if self.forgeable_gear().is_empty() {
                    self.narrator
                        .say("Nothing to forge. Smelt some ingots, level up Blacksmithing, or save up valu.");
                } else {
                    self.scene = Scene::Forge {
                        cursor: 0,
                        typed: String::new(),
                    };
                    self.mode = Mode::Insert;
                }
            }
            other => self.narrator.say(format!("Unknown command: :{other}")),
        }
    }

    /// (ore, raw_count) pairs for every ore the player has at least
    /// `ore.ore_per_ingot` raw chunks of. Used by the smelt UI.
    /// Hand the vein table to the renderer: worked veins lose their glow.
    fn show_veins(&self) {
        crate::iso::mine_rock::set_veins(
            self.veins.iter().map(|(&(d, x, y), v)| (d, x, y, v.charges_used, v.ready_at_secs)),
        );
    }

    fn smeltable_ores(&self) -> Vec<(&'static crate::mining::OreDef, u32)> {
        let mut counts: std::collections::BTreeMap<&'static str, u32> = Default::default();
        for it in &self.player.items {
            if matches!(it.category, crate::item::Category::Mineral) {
                *counts.entry(canonical_ore_name(&it.name)).or_default() += 1;
            }
        }
        let mut out = Vec::new();
        for ore in crate::mining::ORES.iter() {
            let c = counts.get(ore.name).copied().unwrap_or(0);
            if c >= ore.ore_per_ingot {
                out.push((ore, c));
            }
        }
        out
    }

    /// Consume `ore.ore_per_ingot` raw ore items of this type from the
    /// player's inventory and produce one ingot. Returns true if performed.
    fn perform_smelt(&mut self, ore: &'static crate::mining::OreDef) -> bool {
        let need = ore.ore_per_ingot as usize;
        let mut indices: Vec<usize> = Vec::new();
        for (i, it) in self.player.items.iter().enumerate() {
            if matches!(it.category, crate::item::Category::Mineral)
                && canonical_ore_name(&it.name) == ore.name
            {
                indices.push(i);
                if indices.len() == need {
                    break;
                }
            }
        }
        if indices.len() < need {
            return false;
        }
        // Drain in reverse so indices stay valid.
        for &i in indices.iter().rev() {
            self.player.items.remove(i);
        }
        *self.player.ingots.entry(ore.name.to_string()).or_insert(0) += 1;
        let xp = (ore.tier as u64).pow(2) * 6 + 8;
        let before = self.skills.blacksmithing_level();
        self.skills.blacksmithing_xp += xp;
        let after = self.skills.blacksmithing_level();
        self.show_xp_gain("Blacksmithing", xp, self.skills.blacksmithing_xp, after);
        if after > before {
            self.narrator
                .say(format!("Blacksmithing level up! Now level {after}."));
        }
        self.narrator.say(format!(
            "You smelt {} {} into a {} ingot.",
            need, ore.name, ore.name
        ));
        self.tal_event(crate::effects::Ev::Smelt);
        true
    }

    /// Every GearDef the player currently meets the requirements for
    /// (skill level + ingot stockpile + valu). Used by the forge UI.
    fn forgeable_gear(&self) -> Vec<&'static crate::gear::GearDef> {
        crate::gear::defs()
            .iter()
            .filter(|d| self.can_forge(d))
            .collect()
    }

    fn can_forge(&self, def: &crate::gear::GearDef) -> bool {
        if self.skills.blacksmithing_level() < def.min_blacksmithing_level {
            return false;
        }
        if self.skills.mining_level() < def.min_mining_level {
            return false;
        }
        if self.player.valu < def.recipe.valu {
            return false;
        }
        for (id, qty) in &def.recipe.ingots {
            if self.player.ingots.get(id).copied().unwrap_or(0) < *qty {
                return false;
            }
        }
        true
    }

    fn perform_forge(&mut self, def: &'static crate::gear::GearDef) -> bool {
        if !self.can_forge(def) {
            return false;
        }
        // Pay costs.
        self.player.valu -= def.recipe.valu;
        for (id, qty) in &def.recipe.ingots {
            let entry = self.player.ingots.entry(id.clone()).or_insert(0);
            *entry = entry.saturating_sub(*qty);
        }
        // Bank the gear. Auto-equip *only* if the slot is currently empty
        // · never clobber a deliberately-worn piece. Use `:gear` to swap.
        self.player.gear.add_owned(&def.id);
        if let Some(slot) = def.slot_enum() {
            if self.player.gear.equipped(slot).is_none() {
                self.player.gear.equip(slot, Some(def.id.clone()));
            }
        }
        // BS XP scales with tier.
        let xp = (def.tier as u64).pow(2) * 25 + 50;
        let before = self.skills.blacksmithing_level();
        self.skills.blacksmithing_xp += xp;
        let after = self.skills.blacksmithing_level();
        self.show_xp_gain("Blacksmithing", xp, self.skills.blacksmithing_xp, after);
        if after > before {
            self.narrator
                .say(format!("Blacksmithing level up! Now level {after}."));
        }
        self.narrator.say(format!("You forge a {}.", def.name));
        self.tal_event(crate::effects::Ev::Forge);
        true
    }

    /// Compute the current weather honouring season-filter rules. Used
    /// from all the formerly-direct `weather::weather_for(..)` callers so
    /// they all see the same season-aware value.
    /// Move the drawn weather one tick toward the weather there is.
    ///
    /// The enum changes in one step and drawing it directly made rain
    /// and puddles flash on and off. Here falling weather eases off over
    /// a few seconds (drops already in the air still land, see
    /// `Air::rain_trend`), nothing falls for a short lull, and only then
    /// does the next kind start, easing in. Rain getting heavier or
    /// lighter, or wind and haze, just ease. The ground wets through
    /// over a shower and dries over a couple of minutes after it.
    fn step_air(&mut self) {
        let wx = self.current_weather();
        let want = crate::iso::Air {
            wind: wx.wind(),
            rain: wx.rain(),
            snow: wx.snow(),
            haze: wx.haze(),
            ..crate::iso::Air::default()
        };
        self.air = Some(ease_air(self.air, &mut self.air_rest, want));
    }

    /// The weather to draw this frame: see `step_air`.
    pub fn air_now(&self) -> crate::iso::Air {
        self.air.unwrap_or_else(|| {
            let wx = self.current_weather();
            crate::iso::Air {
                wind: wx.wind(),
                rain: wx.rain(),
                snow: wx.snow(),
                haze: wx.haze(),
                wet: if wx.rain() > 0.0 { 1.0 } else { 0.0 },
                rain_trend: 0.0,
                snow_trend: 0.0,
            }
        })
    }

    pub fn current_weather(&self) -> crate::weather::Weather {
        let secs = self.total_play_secs();
        let day = crate::gametime::game_days(secs);
        let season = crate::gametime::season(secs);
        crate::weather::weather_for_with_season(
            day,
            self.world.dim,
            self.current_biome.unwrap_or(crate::world::Biome::Meadow),
            self.world.seed,
            season,
        )
    }

    /// Push the current world light at the renderer. Underground dims get
    /// their own fixed light; the surface runs the sun curve, knocked
    /// down and desaturated by overcast weather.
    fn sync_world_light(&self) {
        use crate::weather::Weather;
        let (tint, amount, gain) = match crate::world::dim_light(self.world.dim) {
            Some(fixed) => fixed,
            None => {
                let (mut tint, mut amount, mut gain) =
                    crate::gametime::sun_light(self.total_play_secs());
                // Cloud cover flattens the light: less colour, less punch.
                // Cloud cover mostly steals brightness. It should not steal
                // the whole sunset: a rainy dusk is still orange, just a
                // muted one, so desaturation stays light.
                let (dim_mult, desat) = match self.current_weather() {
                    Weather::Thunderstorm | Weather::Blizzard => (0.68, 0.30),
                    Weather::Rain | Weather::Snow | Weather::Sandstorm => (0.80, 0.22),
                    Weather::Fog => (0.82, 0.34),
                    Weather::Cloudy => (0.91, 0.12),
                    _ => (1.0, 0.0),
                };
                gain *= dim_mult;
                amount *= 1.0 - desat;
                if desat > 0.0 {
                    let grey = ((tint.0 as u32 + tint.1 as u32 + tint.2 as u32) / 3) as u8;
                    let blend = |c: u8| (c as f32 + (grey as f32 - c as f32) * desat) as u8;
                    tint = (blend(tint.0), blend(tint.1), blend(tint.2));
                }
                (tint, amount, gain)
            }
        };
        crate::world::set_light(tint, amount, gain);
    }

    /// True if the player has caught the named unique fish (Fish, Ish, Fsh, ...).
    fn has_unique(&self, name: &str) -> bool {
        fishlist::fish()
            .iter()
            .position(|f| f.unique && f.name == name)
            .and_then(|i| self.caught.get(i).copied())
            .unwrap_or(false)
    }

    /// Force-grants a unique fish to the player as if they'd caught it. Used
    /// for Pantheon gods that arrive via meta-progression (Fsh at 100 catches,
    /// Fih at 100h, Fis at 200 species) rather than the rod minigame.
    fn grant_unique(&mut self, name: &str, where_from: &str) {
        let Some(i) = fishlist::fish()
            .iter()
            .position(|f| f.unique && f.name == name)
        else {
            return;
        };
        if self.caught.get(i).copied().unwrap_or(false) {
            return;
        }
        let fish_ref = &fishlist::fish()[i];
        self.caught[i] = true;
        self.on_fish_first_discovered(i);
        if let Some(slot) = self.caught_at.get_mut(i) {
            if slot.is_none() {
                *slot = Some((where_from.to_string(), "-".to_string()));
            }
        }
        if fish_ref.fossilized {
            self.player.fossils.push(fish_ref);
            self.stats.fossils_caught = self.stats.fossils_caught.saturating_add(1);
        } else {
            self.player.inventory.push(fish_ref);
        }
        self.narrator.say(format!(
            "*** {} ARRIVES. {} ***",
            name.to_uppercase(),
            where_from
        ));
        self.narrator.say(format!("{}", fish_ref.description));
    }

    /// Check the Pantheon force-grant conditions. Idempotent: each god is
    /// granted at most once, and the check is cheap (early-exit on already-have).
    fn check_pantheon_unlocks(&mut self) {
        // Fsh: curiosity arrives after 100 lifetime catches.
        if !self.has_unique("Fsh") && self.stats.fish_caught >= 100 {
            self.grant_unique("Fsh", "Drawn from the forest by 100 catches");
        }
        // Fih: happiness arrives at 100 hours played.
        if !self.has_unique("Fih") && self.total_play_secs() >= 100 * 3600 {
            self.grant_unique("Fih", "Drawn from the swamp by 100 hours of life");
        }
        // Fis: wiseness arrives at 200 unique species (gods count too).
        let species = self.caught.iter().filter(|c| **c).count() as u64;
        if !self.has_unique("Fis") && species >= 200 {
            self.grant_unique("Fis", "Drawn from the tundra by 200 species");
        }
    }

    /// Skill points earned over the save, from every stream.
    pub(crate) fn skill_points_earned(&self) -> u32 {
        crate::skill_tree::SkillTree::earned(
            self.skills.fishing_level(),
            self.achievements.points_granted + self.daily_bonus_points + self.challenge_bonus_points,
            self.mastery_milestones,
            self.skills.encyclopedia_level(),
            self.skills.cooking_level(),
            self.skills.mining_level(),
            self.skills.woodcutting_level(),
            self.skills.blacksmithing_level(),
        )
    }

    pub(crate) fn skill_points_available(&self) -> u32 {
        self.skill_points_earned().saturating_sub(self.skill_tree.spent)
    }

    fn exit_subscene(&mut self) {
        match &self.scene {
            Scene::Fishing(g) => {
                let fish_ref: &'static crate::fish::FishDef = g.fish;
                let raw_caught = matches!(g.finished, Some(FishingResult::Caught));
                let mut escaped = matches!(g.finished, Some(FishingResult::Escaped));
                // Blessed (escape_save_pct): roll once on every escape, and
                // on success flip it into a catch instead.
                let mut caught = raw_caught;
                if escaped {
                    let p = self.skill_tree.escape_save_pct();
                    if p > 0.0 {
                        let r = crate::fish::next_rand_f32(&mut self.rng_state);
                        if r < p {
                            caught = true;
                            escaped = false;
                            self.narrator
                                .say("Blessed: the line held. You bring it in anyway.");
                        }
                    }
                }
                if caught {
                    let mut already_had_unique = false;
                    if let Some(i) = fishlist::fish()
                        .iter()
                        .position(|f| std::ptr::eq(f, fish_ref))
                    {
                        if fish_ref.unique && self.caught.get(i).copied().unwrap_or(false) {
                            already_had_unique = true;
                        }
                        let first_time = !self.caught.get(i).copied().unwrap_or(false);
                        self.caught[i] = true;
                        if first_time {
                            self.on_fish_first_discovered(i);
                        }
                        if let Some(slot) = self.caught_at.get_mut(i) {
                            if slot.is_none() {
                                *slot = self.pending_catch_loc.clone();
                            }
                        }
                        // compute these BEFORE taking &mut slot so we don't
                        // hold conflicting borrows of self.
                        let secs = self.total_play_secs();
                        let w = self.current_weather();
                        let tod = crate::gametime::time_of_day(secs);
                        let season = crate::gametime::season(secs);
                        // Only what the player could read at the time.
                        let [watch, glass, astro] = self.knows_all();
                        let unknown = || "?".to_string();
                        if let Some(slot) = self.caught_context.get_mut(i) {
                            if slot.is_none() {
                                *slot = Some((
                                    if watch { tod.label().to_string() } else { unknown() },
                                    if glass { format!("{} {}", w.category(), w.value()) } else { unknown() },
                                    if astro { season.label().to_string() } else { unknown() },
                                ));
                            }
                        }
                    }
                    if fish_ref.unique && already_had_unique {
                        self.narrator.say(format!(
                            "You see the {} again but you already have it. It slips back into the deep.",
                            fish_ref.name
                        ));
                    } else {
                        // Atlantis Population is a quantity multiplier:
                        // Low=1, Medium=2, High=3 copies per catch.
                        let w = self.current_weather();
                        let copies = match w {
                            crate::weather::Weather::PopMedium => 2,
                            crate::weather::Weather::PopHigh => 3,
                            _ => 1,
                        };
                        // Necklace perk: roll for a bonus copy (uniques excluded).
                        let dbl_chance = self.player.gear.combined_perks().double_fish_chance
                            + self.tal(crate::effects::Stat::DoubleCatch) / 100.0;
                        let bonus = if !fish_ref.unique
                            && dbl_chance > 0.0
                            && crate::fish::next_rand_f32(&mut self.rng_state) < dbl_chance
                        {
                            1
                        } else {
                            0
                        };
                        // unique fish never duplicate
                        let actual_copies = if fish_ref.unique { 1 } else { copies + bonus };
                        for _ in 0..actual_copies {
                            if fish_ref.fossilized {
                                self.player.fossils.push(fish_ref);
                                self.stats.fossils_caught =
                                    self.stats.fossils_caught.saturating_add(1);
                            } else {
                                self.player.inventory.push(fish_ref);
                            }
                        }
                        if bonus > 0 {
                            self.narrator
                                .say("Your necklace hums · a second fish slides into the basket.");
                        }
                        let name = fish_ref.name.clone();
                        if fish_ref.unique {
                            self.narrator
                                .say(format!("*** YOU REEL IN THE {}! ***", name.to_uppercase()));
                        } else if actual_copies > 1 {
                            self.narrator.say(format!(
                                "You reel in {} {}s! (Atlantean Population bonus)",
                                actual_copies, name
                            ));
                        } else {
                            self.narrator.say(format!("You reel in a {}!", name));
                        }
                        self.narrator
                            .say(format!("Basket: {} fish.", self.player.inventory.len()));
                    }
                    let base_xp = fish_catch_xp(fish_ref.difficulty);
                    let tackle_xp = 1.0 + self.player.tackle.sum_effect("xp_mult");
                    let bait_xp = match &self.bait_pending {
                        Some((e, m)) if e == "xp_mult" => 1.0 + *m,
                        _ => 1.0,
                    };
                    let dim_bonus = self.dim_bonus_mult();
                    let scales_xp = 1.0 + self.scales_bonus("xp_mult");
                    let prestige_xp = self.prestige_xp_mult();
                    let landmark_xp = 1.0 + self.landmark_bonus("xp_mult");
                    let gained = ((base_xp as f32)
                        * self.skill_tree.global_xp_mult()
                        * tackle_xp
                        * bait_xp
                        * dim_bonus
                        * scales_xp
                        * prestige_xp
                        * landmark_xp
                        * self.tal_mult(crate::effects::Stat::XpGain)) as u64;
                    let gained = gained.max(1);
                    // Bait valu_mult: pay a one-time bonus equal to the fish's
                    // sell price * magnitude, right now (so the player doesn't
                    // have to remember which fish was caught with which bait).
                    if let Some((e, m)) = self.bait_pending.clone() {
                        if e == "valu_mult" {
                            let bonus = ((fish_ref.sell_price() as f32) * m) as u64;
                            self.player.valu = self.player.valu.saturating_add(bonus);
                            self.lifetime_valu = self.lifetime_valu.saturating_add(bonus);
                            self.stats.valu_earned = self.stats.valu_earned.saturating_add(bonus);
                            self.narrator.say(format!("+{bonus}$V bait bonus."));
                        }
                    }
                    self.bait_pending = None;
                    self.bait_pending_bite_speed = 0.0;
                    self.bait_pending_pool_pull = None;
                    // Combo chain ticks down after each cast resolves.
                    if self.buffs.combo_chain_left > 0 {
                        self.buffs.combo_chain_left -= 1;
                        if self.buffs.combo_chain_left == 0 {
                            self.buffs.combo_chain_mult = 0.0;
                            self.narrator.say("Combo chain expired.".to_string());
                        }
                    }
                    // Scales drop: ~5% per catch. Token currency is its own
                    // axis-shaped slow-burn upgrade · see `:scales`.
                    let scale_odds = 0.05 + self.tal(crate::effects::Stat::ScaleFind) / 100.0;
                    if crate::fish::next_rand_f32(&mut self.rng_state) < scale_odds {
                        self.scales = self.scales.saturating_add(1);
                        self.narrator
                            .say("A scale catches in the line. (+1 scale)".to_string());
                    }
                    // Each catch gives a small fixed dose of stamina back
                    // · 5..=10, jittered per catch. Scaled by Relaxed.
                    let r = crate::fish::next_rand_f32(&mut self.rng_state);
                    let relax = (5.0 + r * 5.0)
                        * self.skill_tree.stamina_fish_regen_mult()
                        * self.tal_mult(crate::effects::Stat::StaminaRegen);
                    self.grant_stamina(relax);
                    self.stats.fish_caught += 1;
                    self.stats.catch_streak = self.stats.catch_streak.saturating_add(1);
                    if self.stats.catch_streak > self.stats.max_catch_streak {
                        self.stats.max_catch_streak = self.stats.catch_streak;
                    }
                    // Shiny roll: classic 1/8192, halved odds (1/4096)
                    // while the Shiny Charm is owned. Purely cosmetic;
                    // no effect on stats, sale, mastery, or anything else.
                    let shiny_divisor: f32 = if self.player.has_shiny_charm {
                        4096.0
                    } else {
                        8192.0
                    };
                    if crate::fish::next_rand_f32(&mut self.rng_state) < 1.0 / shiny_divisor {
                        self.stats.shiny_catches = self.stats.shiny_catches.saturating_add(1);
                        let fish_idx = fishlist::fish()
                            .iter()
                            .position(|f| std::ptr::eq(f, fish_ref));
                        if let Some(i) = fish_idx {
                            if let Some(slot) = self.shiny_per_species.get_mut(i) {
                                *slot = slot.saturating_add(1);
                            }
                        }
                        self.narrator.say(format!(
                            "*** SHINY {} !! 1/{}. ***",
                            fish_ref.name.to_uppercase(),
                            shiny_divisor as u32
                        ));
                        // Milestone: 1000 lifetime shinies grants the
                        // Shiny Charm. Goes into Misc; doubles the rate;
                        // does nothing else.
                        if !self.player.has_shiny_charm && self.stats.shiny_catches >= 1000 {
                            self.player.has_shiny_charm = true;
                            self.player.items.push(crate::item::Item {
                                name: "Shiny Charm".to_string(),
                                category: crate::item::Category::Misc,
                                description: String::new(),
                            });
                            self.narrator.say(
                                "*** SHINY CHARM acquired. Shiny rate doubled. ***".to_string(),
                            );
                        }
                    }
                    // Crew hunger ticks up on every catch made while aboard
                    // the boat. Saturating at 100; the cast-block kicks in
                    // when it hits 100 so the player must :feed before the
                    // next cast.
                    if self.player.on_boat {
                        self.player.crew_hunger = (self.player.crew_hunger + 1).min(100);
                        if self.player.crew_hunger == 100 {
                            self.narrator.say(
                                "The crew is starving. Feed them (:feed <n>) before casting again."
                                    .to_string(),
                            );
                        }
                    }
                    // Roll a size class and apply mastery-challenge progress.
                    let size = crate::mastery_challenges::roll_size(crate::fish::next_rand_f32(
                        &mut self.rng_state,
                    ));
                    if matches!(
                        size,
                        crate::mastery_challenges::SizeClass::Large
                            | crate::mastery_challenges::SizeClass::Huge
                    ) {
                        self.narrator.say(format!(
                            "...{} {}.",
                            size.label().to_uppercase(),
                            fish_ref.name
                        ));
                    }
                    self.tick_streak(&fish_ref.name);
                    self.tick_mastery_challenges_catch(&fish_ref.name, size);
                    // Fish mastery: bump per-species counter. The narrator
                    // celebrates the soft milestones (1/5/10/25/50/100), but
                    // only the deeper ones (50, 250) grant a skill point
                    // otherwise 600+ species × 6 free points each drowns
                    // the tree in income and it self-completes from a single
                    // "catch one of everything" sweep.
                    if let Some(i) = fishlist::fish()
                        .iter()
                        .position(|f| std::ptr::eq(f, fish_ref))
                    {
                        let before_m = self.mastery.get(i).copied().unwrap_or(0);
                        if let Some(slot) = self.mastery.get_mut(i) {
                            *slot = slot.saturating_add(1);
                        }
                        let after_m = before_m + 1;
                        const NARRATE_AT: &[u32] = &[1, 5, 10, 25, 50, 100, 250];
                        const POINT_AT: &[u32] = &[50, 250];
                        if NARRATE_AT.contains(&after_m) {
                            let grants_point = POINT_AT.contains(&after_m);
                            if grants_point {
                                self.mastery_milestones = self.mastery_milestones.saturating_add(1);
                                self.narrator.say(format!(
                                    "*** Mastery {after_m} on {}! +1 skill point. ***",
                                    fish_ref.name
                                ));
                            } else {
                                self.narrator.say(format!(
                                    "*** Mastery {after_m} on {}! ***",
                                    fish_ref.name
                                ));
                            }
                        }
                    }
                    let before = self.skills.fishing_level();
                    self.skills.fishing_xp += gained;
                    let after = self.skills.fishing_level();
                    self.show_xp_gain("Fishing", gained, self.skills.fishing_xp, after);
                    if after > before {
                        self.narrator
                            .say(format!("Fishing level up! Now level {after}."));
                    }
                    self.check_encyclopedia_milestones();
                    if let Some(eff) = &fish_ref.effect {
                        if let Some((msg, kind)) = crate::buffs::apply_effect(&mut self.buffs, eff)
                        {
                            self.narrator.say(format!("*** {msg} ***"));
                            if let crate::buffs::EffectKind::FishingXp(xp) = kind {
                                let before2 = self.skills.fishing_level();
                                self.skills.fishing_xp += xp;
                                let after2 = self.skills.fishing_level();
                                self.show_xp_gain("Fishing", xp, self.skills.fishing_xp, after2);
                                if after2 > before2 {
                                    self.narrator
                                        .say(format!("Fishing level up! Now level {after2}."));
                                }
                            }
                        }
                    }
                    self.on_catch_talismans(fish_ref);
                    self.quest_progress("catch", &fish_ref.name);
                    // also tick the generic "catch any fish" counter so
                    // quests like Shipwright's Hull (1250 catches) work
                    self.quest_progress_silent("catch", "any");
                    self.tick_bounty(&fish_ref.name);
                    if self.tutorial_step <= 3 {
                        self.tutorial_advance(3);
                    }
                } else if escaped {
                    self.narrator
                        .say("It slipped the line. You'll never know what.".to_string());
                    self.stats.fish_escaped += 1;
                    self.tal_event(crate::effects::Ev::Escape);
                    if self.stats.catch_streak > 0 {
                        self.narrator
                            .say(format!("Streak broken at {}.", self.stats.catch_streak));
                        self.stats.catch_streak = 0;
                    }
                } else {
                    self.narrator.say("You leave the line slack and step away.");
                }
            }
            // ---- trade ----
            Scene::RodShop { .. } if self.indoors.is_some() => {
                self.narrator.say("You step back from the bar.");
            }
            // ---- end trade ----
            Scene::RodShop { .. } | Scene::FishingSchool { .. } => {
                self.narrator.say("You step back outside.");
            }
            _ => {}
        }
        self.pending_catch_loc = None;
        self.scene = Scene::Overworld;
    }

    fn handle_overworld(&mut self, code: KeyCode) {
        // Bare overworld keys: `f` to interact, `x` to inspect, space to
        // cast, and a key per menu (`keys::BINDS`). Walking is not here
        // at all · the overworld moves on mouse clicks.
        if let Some(m) = keys::world_bind(code) {
            self.open_menu(m);
            return;
        }
        if self.indoors.is_some() {
            match code {
                KeyCode::Char('f') => self.indoor_use(),
                KeyCode::Char('x') => self.indoor_inspect(),
                KeyCode::Char(' ') => self.narrator.say("No room to cast in here."),
                _ => {}
            }
            return;
        }
        match code {
            KeyCode::Char('f') => {
                if self.cast.is_some() {
                    // f during cast = no-op so player doesn't restart
                } else {
                    self.interact_facing();
                }
            }
            KeyCode::Char('x') => self.inspect_surroundings(),
            KeyCode::Char(' ') => self.cast_action(),
            KeyCode::Esc if self.cast.is_some() => self.cancel_cast(),
            _ => {}
        }
    }

    fn inspect_surroundings(&mut self) {
        let (dx, dy) = self.player.facing;
        let tx = self.player.x + dx;
        let ty = self.player.y + dy;
        if self.faceless.iter().any(|&(x, y)| x == tx && y == ty) {
            self.narrator
                .say(crate::inspect_text::get("faceless:inspect"));
            return;
        }
        if let Some(npc) = self.person_at(tx, ty) {
            self.narrator.say(format!("{}: click to talk.", npc.name));
            return;
        }
        if let Some(line) = self.find_look(tx, ty) {
            self.narrator.say(line);
            return;
        }
        if let Some(line) = self.crop_describe(tx, ty) {
            self.narrator.say(line);
            return;
        }
        let t = self.world.get(tx, ty);
        // Inspect-to-board: if the player has a boat and the inspected
        // tile is open water, step in and become the boat. Otherwise just
        // describe what's there · every tile has a describe() entry.
        if t == Tile::Water && self.world.ice_at(tx, ty) {
            self.narrator.say(ICE_LINE);
            return;
        }
        if is_boatable(t) && self.player.has_boat && !self.player.on_boat {
            self.player.on_boat = true;
            self.player.x = tx;
            self.player.y = ty;
            self.narrator.say("You push off, riding the boat.");
            self.check_biome_change();
            self.mark_seen_around_player();
            return;
        }
        if matches!(t, Tile::Curio) {
            if let Some((entry, _idx)) =
                crate::world::curio_at(tx, ty, self.world.dim, self.world.seed)
            {
                let key = format!("curio:{}", entry.0);
                self.narrator.say(crate::inspect_text::get(&key));
                self.search_curio(tx, ty);
                return;
            }
        }
        if self.read_signpost(tx, ty) {
            return;
        }
        self.narrator.say(t.describe());
    }

    fn step(&mut self, dx: i32, dy: i32) {
        self.player.facing = (dx, dy);
        let nx = self.player.x + dx;
        let ny = self.player.y + dy;
        if self.faceless.iter().any(|&(x, y)| x == nx && y == ny) {
            return; // faceless block; talk with f to engage
        }
        if npc::npc_at_dim(nx, ny, self.world.dim, self.world.seed).is_some() {
            return; // blocked by NPC; press f to interact
        }
        let t = self.world.get(nx, ny);
        let noclip = self.jump.noclip; // test-jump hook: `noclip`
        let open = |t: Tile, x: i32, y: i32| {
            noclip || t.walkable() || (self.player.on_boat && is_boatable(t)) || (t == Tile::Water && self.world.ice_at(x, y))
        };
        if !open(t, nx, ny) {
            return;
        }
        let ice = t == Tile::Water && self.world.ice_at(nx, ny);
        // No cutting corners on a diagonal: both of the orthogonal tiles
        // the step passes between have to be open too. `path_bfs` already
        // refuses such a step, but a route is planned once and the world
        // keeps moving under it (tide, a felled tree, a placed sign).
        if dx != 0 && dy != 0 {
            let side_x = self.world.get(nx, self.player.y);
            let side_y = self.world.get(self.player.x, ny);
            if !open(side_x, nx, self.player.y) || !open(side_y, self.player.x, ny) {
                return;
            }
        }
        // A bridge deck is boarded at its ends only, not over the rails.
        if !crate::world::bridge_step_ok(&self.world, self.player.x, self.player.y, dx, dy) {
            return;
        }
        // Hull-tier depth gate: the boat won't push past the depth your
        // hull is rated for. Each tier opens deeper water; tier 6 reaches
        // the Fog Sea. Stepping back toward shore is always allowed.
        if self.player.on_boat
            && matches!(self.world.dim, crate::world::Dimension::Surface)
            && is_boatable(t)
            && !ice
            && !matches!(t, Tile::Dock)
        {
            let depth = ocean_depth_at(&self.world, nx, ny);
            let limit = crate::player::ocean_depth_max(self.player.hull_tier);
            if depth > limit {
                self.narrator.say(format!(
                    "The {} won't take open water this deep ({} > {}). Upgrade the hull.",
                    crate::player::hull_label(self.player.hull_tier),
                    depth,
                    limit,
                ));
                return;
            }
        }
        self.player.x = nx;
        self.player.y = ny;
        // Stepping onto a non-water tile (or ice) dismounts the boat.
        if self.player.on_boat && ice {
            self.player.on_boat = false;
            self.narrator.say("You climb out onto the ice, leaving the boat at its edge.");
        } else if self.player.on_boat && !is_boatable(t) {
            self.player.on_boat = false;
            self.narrator
                .say("You step ashore, leaving the boat behind.");
        }
        // Biofuel drains 1 per step while aboard. Hitting empty dumps the
        // player back at the home pier · single-coord teleport (0, 5) at
        // the top of the dock · and disembarks. The crew's hunger stays as
        // is, so a long run back to land is still a punishment.
        if self.player.on_boat && self.player.hull_tier > 0 {
            self.player.biofuel = self.player.biofuel.saturating_sub(1);
            if self.player.biofuel == 0 {
                self.player.x = 0;
                self.player.y = 5;
                self.player.on_boat = false;
                self.narrator.say(
                    "*** Engine sputters dry. The boat drifts home empty. You wake on the pier. ***"
                        .to_string(),
                );
            }
        }
        self.check_biome_change();
        self.mark_seen_around_player();
        let weight: u64 = if dy != 0 { 2 } else { 1 };
        // Stamina drain is a random event roughly every 5..=20 steps
        // (Second Wind under 10% waives it). Vertical steps tick the
        // counter twice since they cover 2x as much ground.
        for _ in 0..weight {
            if self.steps_until_drain == 0 {
                self.reroll_steps_until_drain();
            }
            self.steps_until_drain = self.steps_until_drain.saturating_sub(1);
            if self.steps_until_drain == 0 {
                let drain = self.walk_event_drain();
                self.spend_stamina(drain);
                self.reroll_steps_until_drain();
            }
        }
        self.stats.steps += weight;
        if self.tutorial_step == 0 {
            self.tutorial_advance(0);
        } else if self.tutorial_step == 1 && self.player.y >= 8 {
            // close enough to the pier; nudge with the cast hint
            self.tutorial_advance(1);
        }
        let wxp = ((weight as f32) * self.skill_tree.global_xp_mult()) as u64;
        self.skills.walking_xp += wxp.max(weight);
        for _ in 0..weight {
            self.quest_progress_silent("walk", "any");
            if let Some(b) = self.current_biome {
                self.quest_progress_silent("walk", b.label());
            }
        }
    }

    fn pickup_here(&mut self) {
        self.spend_stamina(0.2);
        let candidates = [(0, 0), (0, -1), (0, 1), (-1, 0), (1, 0)];
        for (dx, dy) in candidates {
            let (tx, ty) = (self.player.x + dx, self.player.y + dy);
            let t = self.world.get(tx, ty);
            let item = match t {
                Tile::Flower => Some(Item {
                    name: "wildflower".into(),
                    category: Category::Plant,
                    description: "A small, soft-petalled wildflower.".into(),
                }),
                Tile::Pebble => Some(Item {
                    name: "pebble".into(),
                    category: Category::Mineral,
                    description: "A smooth pebble worth nothing in particular.".into(),
                }),
                _ => None,
            };
            if let Some(it) = item {
                self.narrator.say(format!("You pick up a {}.", it.name));
                self.player.items.push(it);
                self.stats.items_picked += 1;
                return;
            }
        }
        self.narrator.say("Nothing to pick up here.");
    }

    fn interact_facing(&mut self) {
        let (dx, dy) = self.player.facing;
        let nx = self.player.x + dx;
        let ny = self.player.y + dy;
        if self.try_interact_faceless(nx, ny) {
            return;
        }
        if self.camp_interact(nx, ny) {
            return;
        }
        // Somebody standing there comes before whatever is at their feet.
        if npc::npc_at_dim(nx, ny, self.world.dim, self.world.seed).is_none() {
            if let Some(w) = self.walker_at(nx, ny) {
                self.meet_walker(w);
                return;
            }
        }
        if self.try_catch_bug_at(nx, ny) {
            return;
        }
        if self.try_dig_soil_at(nx, ny) {
            return;
        }
        if self.try_find_at(nx, ny) {
            return;
        }
        if self.try_forage_at(nx, ny) {
            return;
        }
        // The farm's crop is not ours to pick: using it looks closer.
        if let Some(line) = self.crop_describe(nx, ny) {
            self.narrator.say(line);
            return;
        }
        if let Some(npc) = npc::npc_at_dim(nx, ny, self.world.dim, self.world.seed) {
            if npc.id == "sailor" {
                self.interact_sailor();
                return;
            }
            if npc.id == "fishmonger" || npc.id == "tut-monger" {
                self.scene = Scene::Fishmonger {
                    cursor: 0,
                    step: FishmongerStep::PickFish,
                };
                self.mode = Mode::Insert;
                return;
            }
            if npc.id == "shipwright" {
                self.interact_shipwright();
                return;
            }
            if npc.id == "miner" {
                self.interact_miner();
                return;
            }
            if npc.id == "old-angler" {
                if self.interact_old_angler() {
                    return;
                }
                // fall through to generic dialogue otherwise
            }
            if npc.id == "blacksmith" || npc.id == "blacksmith-template" {
                self.scene = Scene::Blacksmith { cursor: 0 };
                self.mode = Mode::Insert;
                return;
            }
            if npc.id == "fishmonger-template" {
                self.scene = Scene::Fishmonger {
                    cursor: 0,
                    step: FishmongerStep::PickFish,
                };
                self.mode = Mode::Insert;
                return;
            }
            if npc.id == "archeologist-template" {
                self.interact_archeologist(npc);
                return;
            }
            self.narrator.say(format!("You greet {}.", npc.name));
            let id = npc.id.clone();
            self.scene = Scene::Dialogue { npc, line: 0 };
            self.begin_talk(dialogue::Who::Roster);
            self.quest_progress("talk", &id);
            self.stats.npcs_talked += 1;
            return;
        }
        // ---- trade ---- a tavern's door is walked through; its rods are
        // sold over the bar inside.
        if self.world.get(nx, ny) == Tile::DoorRod && self.world.dim == crate::world::Dimension::Surface {
            if let Some(b) = crate::world::build_at(nx, ny, self.world.seed).filter(crate::interior::enterable) {
                if self.enter(b) {
                    return;
                }
            }
        }
        // ---- end trade ----
        match self.world.get(nx, ny) {
            Tile::DoorRod => {
                self.narrator.say("You step into the rod shop.");
                let last = (crate::rod::rods().len() as u32).saturating_sub(1);
                let cursor = self.player.rods.max_owned.min(last);
                self.scene = Scene::RodShop { cursor };
                self.mode = Mode::Insert;
            }
            Tile::DoorSchool => {
                self.narrator.say("You step into the fishing school.");
                self.scene = Scene::FishingSchool { cursor: 0, tab: 0 };
            }
            Tile::DimPortal => {
                if let Some(dest) = crate::world::dim_portal_for(nx, ny, self.world.seed) {
                    let gate = dest.min_rod_tier();
                    if self.player.rods.max_owned < gate {
                        self.narrator.say(format!(
                            "{}: rod tier {gate} required. (You have tier {}.)",
                            dest.label(),
                            self.player.rods.max_owned
                        ));
                    } else {
                        self.world.dim = dest;
                        self.snap_player_to_walkable();
                        self.quest_progress("visit_dim", dest.label());
                        self.narrator
                            .say(format!("You arrive at: {}.", dest.label()));
                    }
                }
            }
            Tile::MineEntrance => {
                // Two flavours of entrance share the MineEntrance tile:
                // dry mineshafts (-> Mines, rod gate 3) and lakebed A-frames
                // on lake islands (-> Lakebed, rod gate 25). The lakebed
                // anchor check tells them apart.
                let is_lakebed = crate::world::is_lakebed_entrance_anchor(nx, ny, self.world.seed);
                if is_lakebed {
                    let gate = crate::world::Dimension::Lakebed.min_rod_tier();
                    if self.player.rods.max_owned < gate {
                        self.narrator.say(format!(
                            "The flooded shaft swallows the line. You need rod tier {gate} to descend safely."
                        ));
                        return;
                    }
                    self.world.dim = crate::world::Dimension::Lakebed;
                    self.quest_progress("visit_dim", "Lakebed Caves");
                    self.narrator
                        .say("You drop through the A-frame. The world goes blue and still.");
                } else {
                    const MINES_ROD_GATE: u32 = 3;
                    if self.player.rods.max_owned < MINES_ROD_GATE {
                        self.narrator.say(format!(
                            "The shaft groans. You need rod tier {MINES_ROD_GATE} to risk going down."
                        ));
                        return;
                    }
                    self.world.dim = crate::world::Dimension::Mines;
                    self.visited_mines = true;
                    self.quest_progress("visit_dim", "Mines");
                    self.narrator
                        .say("You descend the mineshaft. The light dies behind you.");
                }
            }
            Tile::MineExit => {
                self.world.dim = crate::world::Dimension::Surface;
                self.narrator.say("You climb back up to Sentinel's air.");
            }
            Tile::MountainEntrance => {
                let gate = crate::world::Dimension::MountainCave.min_rod_tier();
                if self.player.rods.max_owned < gate {
                    self.narrator.say(format!(
                        "The cave mouth gapes cold. You need rod tier {gate} to brave it."
                    ));
                    return;
                }
                self.world.dim = crate::world::Dimension::MountainCave;
                self.quest_progress("visit_dim", "Mountain Cave");
                self.narrator
                    .say("You step inside. The air bites · meltwater drips from every crag.");
            }
            Tile::DoorHouse => {
                // Walked into, not cut to: see `indoors`.
                match crate::world::build_at(nx, ny, self.world.seed).filter(crate::interior::enterable) {
                    Some(b) if self.world.dim == crate::world::Dimension::Surface => {
                        self.enter(b);
                    }
                    _ => self.narrator.say("The door is shut. Nobody answers."),
                }
            }
            Tile::Smelter => {
                if self.smeltable_ores().is_empty() {
                    self.narrator
                        .say("The smelter's hot, but you have nothing to smelt.");
                } else {
                    self.scene = Scene::Smelt {
                        cursor: 0,
                        typed: String::new(),
                    };
                    self.mode = Mode::Insert;
                }
            }
            Tile::Forge => {
                if self.forgeable_gear().is_empty() {
                    self.narrator
                        .say("The forge is warm, but you have no recipe you can complete.");
                } else {
                    self.scene = Scene::Forge {
                        cursor: 0,
                        typed: String::new(),
                    };
                    self.mode = Mode::Insert;
                }
            }
            Tile::CookingPot => {
                // The village kitchen: camp sets, the pantry, selling
                // dishes and the cookbook. Cooking itself is at camp.
                self.open_camp_menu(false, true);
                self.tutorial_advance(6);
            }
            Tile::BaitBench => {
                self.scene = Scene::LureBench { cursor: 0 };
                self.mode = Mode::Insert;
            }
            Tile::CropBin => {
                self.open_crop_store(nx, ny);
            }
            Tile::Chest => {
                self.open_ocean_chest(nx, ny);
            }
            Tile::Signpost => {
                self.read_signpost(nx, ny);
            }
            Tile::OreRock => {
                if !self.player.has_pickaxe {
                    self.narrator
                        .say("You'd need a pickaxe. Find the Miner east of the village.");
                    return;
                }
                let key = (self.world.dim, nx, ny);
                let ore = crate::mining::ore_at_vein(nx, ny, self.world.dim, self.world.seed);
                let pt = self.player.pickaxe_tier();
                if pt < ore.min_pickaxe_tier {
                    let needed = crate::gear::defs()
                        .iter()
                        .filter(|d| {
                            d.slot_enum() == Some(crate::gear::Slot::Pickaxe)
                                && d.perks.pickaxe_tier == ore.min_pickaxe_tier
                        })
                        .map(|d| d.name.clone())
                        .next()
                        .unwrap_or_else(|| format!("tier-{}", ore.min_pickaxe_tier));
                    self.narrator.say(format!(
                        "This {} vein needs a {} (you have tier {}). Forge one at the blacksmith.",
                        ore.name, needed, pt,
                    ));
                    return;
                }
                match crate::mining::vein_status(&self.veins, key) {
                    crate::mining::VeinStatus::OnCooldown(secs_left) => {
                        let mins = (secs_left + 59) / 60;
                        self.narrator
                            .say(format!("This vein is resting. ~{mins}m left."));
                        return;
                    }
                    crate::mining::VeinStatus::Ready => {}
                }
                let mut m = crate::mining::Mining::new(nx, ny, self.world.dim, ore);
                // Ring perk: prewrite N letters of the ore's name so the
                // typing minigame starts partially done.
                // Mine speed pre-types that share of the name on top.
                let quick = ((ore.name.len() as f32) * (1.0 - 1.0 / self.tal_mult(crate::effects::Stat::MineSpeed)))
                    .floor()
                    .max(0.0) as usize;
                let prewrite = (self.player.gear.combined_perks().ore_prewrite_letters as usize + quick)
                    .min(ore.name.len().saturating_sub(1));
                if prewrite > 0 {
                    for c in ore.name.chars().take(prewrite) {
                        m.typed.push(c);
                    }
                }
                self.scene = Scene::Mining(m);
            }
            Tile::Dock
            | Tile::Water
            | Tile::Well
            | Tile::MineralWater
            | Tile::DeepWater
            | Tile::Lava => {
                // Crew won't haul a line while they're starving. Cast is
                // blocked until the player feeds them (-3 hunger per fish
                // via `:feed`). Land fishing is unaffected.
                if self.player.on_boat && self.player.crew_hunger >= 100 {
                    self.narrator.say(
                        "The crew refuses to row. They need feeding (:feed <n>) first.".to_string(),
                    );
                    return;
                }
                // Wells unlock the inferno: at 100 lifetime well casts, the
                // next interaction with a well drops you into the inferno
                // instead of fishing.
                if matches!(self.world.get(nx, ny), Tile::Well)
                    && self.world.dim == crate::world::Dimension::Surface
                {
                    self.stats.well_casts = self.stats.well_casts.saturating_add(1);
                    self.quest_progress_silent("well_cast", "any");
                    // Only the *first* time well_casts crosses 100 do we
                    // teleport. Subsequent well casts still fish normally.
                    const INFERNO_ROD_GATE: u32 = 75;
                    if self.stats.well_casts == 100 && self.player.rods.max_owned < INFERNO_ROD_GATE
                    {
                        self.narrator.say(format!(
                            "The well shudders, but spits you back out. Need rod tier {INFERNO_ROD_GATE} to survive the fall."
                        ));
                        // Don't open the portal yet; well_casts can keep ticking.
                    } else if self.stats.well_casts == 100 {
                        self.narrator
                            .say("*** The well's bottom opens. You fall into the Inferno. ***");
                        self.world.dim = crate::world::Dimension::Inferno;
                        self.visited_inferno = true;
                        self.quest_progress("visit_dim", "Inferno");
                        self.player.x = 0;
                        self.player.y = 7;
                        self.narrator
                            .say("To the north: the Fallen Fish waits in his keep.");
                        return;
                    }
                }
                let (water_kind, biome) = fishing_context(&self.world, nx, ny);
                let weather = self.current_weather();
                let dim_pool = dim_default_pool(
                    self.world.dim,
                    self.world.get(nx, ny),
                    weather,
                    &mut self.rng_state,
                    (nx, ny),
                    self.world.seed,
                );
                // Fog Sea is a fishing_context-derived label, not a dim,
                // so it bypasses dim_default_pool. Route it explicitly to
                // the ghost-fish pool here.
                let fog_pool = if biome == "Fog Sea" {
                    Some("ghost".to_string())
                } else {
                    None
                };
                let pool_override = self
                    .current_pool_override
                    .clone()
                    .or(fog_pool)
                    .or_else(|| dim_pool.map(|s| s.to_string()));
                // Necklace perk: chance the bait is *not* consumed this cast.
                // Resolve before we touch the stock so the active bait still
                // applies its effect this cast.
                let nb_chance = self.player.gear.combined_perks().no_bait_consume_chance
                    + self.tal(crate::effects::Stat::BaitSaver) / 100.0;
                let skip_bait =
                    nb_chance > 0.0 && crate::fish::next_rand_f32(&mut self.rng_state) < nb_chance;
                let bait_effect_peek = self
                    .player
                    .bait
                    .active
                    .as_ref()
                    .and_then(|id| crate::bait::def_by_id(id))
                    .map(|b| (b.effect.clone(), b.magnitude, b.name.clone()));
                // Snapshot the active bait's secondary axes (bite_speed,
                // pool_pull) before consume, so the necklace skip-bait branch
                // keeps them too.
                let (bait_bite_speed, bait_pool_pull, bait_pool_override) = {
                    if let Some(active_id) = self.player.bait.active.clone() {
                        if let Some(d) = crate::bait::def_by_id(&active_id) {
                            let pp = if !d.pool_pull.is_empty() && d.pool_pull_mult > 0.0 {
                                Some((d.pool_pull.clone(), d.pool_pull_mult))
                            } else {
                                None
                            };
                            let pov = if d.pool_override.is_empty() {
                                None
                            } else {
                                Some(d.pool_override.clone())
                            };
                            (d.bite_speed, pp, pov)
                        } else {
                            (0.0, None, None)
                        }
                    } else {
                        (0.0, None, None)
                    }
                };
                let (bait_used, bait_effect) = if skip_bait {
                    if let Some((_, _, name)) = &bait_effect_peek {
                        self.narrator
                            .say(format!("Necklace pulses · your {name} survives the cast."));
                    }
                    let eff = bait_effect_peek
                        .as_ref()
                        .map(|(eff, mag, _)| (eff.clone(), *mag));
                    (None, eff)
                } else {
                    let used = self.player.bait.consume_active();
                    let eff = used.map(|b| (b.effect.clone(), b.magnitude));
                    (used, eff)
                };
                if let Some(b) = bait_used {
                    self.narrator.say(format!("Bait: {} consumed.", b.name));
                }
                self.bait_pending_bite_speed = bait_bite_speed;
                self.bait_pending_pool_pull = bait_pool_pull;
                // Combo-chain bait: arms a 3-cast catch_speed buff. Any
                // existing chain is overwritten (the new bait dictates the
                // magnitude).
                if let Some((e, m)) = &bait_effect {
                    if e == "combo_chain" {
                        self.buffs.combo_chain_left = 3;
                        self.buffs.combo_chain_mult = *m;
                        self.narrator.say(format!(
                            "Combo chain armed: +{:.0}% catch speed for 3 casts.",
                            m * 100.0
                        ));
                    }
                }
                let rare_boost = bait_effect
                    .as_ref()
                    .map(|(e, _)| e == "rare_chance")
                    .unwrap_or(false);
                self.bait_pending = bait_effect;
                let weather_now = self.current_weather();
                let weather_rare = crate::weather::weather_modifiers(weather_now).rare_pct > 0.0;
                let tal_rare = self.tal(crate::effects::Stat::RareChance) / 100.0;
                let rare_window = crate::gametime::time_of_day(self.total_play_secs())
                    .is_rare_window()
                    || rare_boost
                    || weather_rare
                    || crate::fish::next_rand_f32(&mut self.rng_state) < tal_rare;
                let weather_name = weather.value();
                let depth = if water_kind == "ocean" {
                    ocean_depth_at(&self.world, nx, ny)
                } else {
                    0
                };
                let bait_pool_pull = self
                    .bait_pending_pool_pull
                    .as_ref()
                    .map(|(tag, mult)| (tag.as_str(), *mult));
                // Bait pool override is only used when the rod isn't
                // forcing its own pool · so The Rod's mineral cast still
                // wins over an ore-bait override layered underneath.
                let effective_pool = pool_override.as_deref().or(bait_pool_override.as_deref());
                let f = crate::fish::pick_fish_full(
                    &mut self.rng_state,
                    fishlist::fish(),
                    &biome,
                    water_kind,
                    effective_pool,
                    rare_window,
                    Some(weather_name),
                    self.stats.fish_caught,
                    self.skills.fishing_level(),
                    self.player.rods.max_owned,
                    depth,
                    bait_pool_pull,
                    false,
                );
                if self.world.ice_at(nx, ny) {
                    self.narrator.say("You chip a hole in the ice and drop a line through.");
                }
                self.narrator.say("Casting line - aim for the green!");
                self.stats.casts += 1;
                self.cast = Some(CastState {
                    phase: CastPhase::Casting,
                    fish: f,
                    bobber: (nx, ny),
                    cast_pos: 0.0,
                    cast_vel: 0.10,
                    cast_strength: 0.0,
                    wait_ticks_left: 0,
                    bite_ticks_left: 0,
                    flew_at: 0,
                    bit_at: 0,
                    hotspot: false,
                });
            }
            _ => {
                // The Rod + a chosen pool: fish on any tile (Grass, CaveFloor,
                // even dry dirt). The rod bends reality.
                if self.player.rods.equipped >= 202 && self.current_pool_override.is_some() {
                    let pool_override = self.current_pool_override.clone();
                    let (water_kind, biome) = fishing_context(&self.world, nx, ny);
                    let rare_window =
                        crate::gametime::time_of_day(self.total_play_secs()).is_rare_window();
                    let w = self.current_weather();
                    let f = crate::fish::pick_fish_full(
                        &mut self.rng_state,
                        fishlist::fish(),
                        &biome,
                        water_kind,
                        pool_override.as_deref(),
                        rare_window,
                        Some(w.value()),
                        self.stats.fish_caught,
                        self.skills.fishing_level(),
                        self.player.rods.max_owned,
                        0,
                        None,
                        false,
                    );
                    self.narrator.say(format!(
                        "THE ROD pierces reality. Pool: {}.",
                        pool_override.as_deref().unwrap_or("?")
                    ));
                    self.stats.casts += 1;
                    self.cast = Some(CastState {
                        phase: CastPhase::Casting,
                        fish: f,
                        bobber: (nx, ny),
                        cast_pos: 0.0,
                        cast_vel: 0.10,
                        cast_strength: 0.0,
                        wait_ticks_left: 0,
                        bite_ticks_left: 0,
                        flew_at: 0,
                        bit_at: 0,
                        hotspot: false,
                    });
                } else {
                    self.narrator.say("Nothing to interact with.");
                }
            }
        }
    }

    /// Drive the Fishmonger menu. Takes ownership of the prior (cursor,
    /// step) and returns the next (cursor, Option<step>) · None means the
    /// caller should restore the Overworld scene.
    fn handle_fishmonger(
        &mut self,
        code: KeyCode,
        kind: KeyEventKind,
        mut cursor: usize,
        step: FishmongerStep,
    ) -> (usize, Option<FishmongerStep>) {
        let grouped = self.fishmonger_listing();
        match step {
            FishmongerStep::PickFish => match code {
                KeyCode::Esc | KeyCode::Char('q') => (cursor, None),
                KeyCode::Char('j') | KeyCode::Down => {
                    if !grouped.is_empty() {
                        cursor = (cursor + 1).min(grouped.len() - 1);
                    }
                    (cursor, Some(FishmongerStep::PickFish))
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    cursor = cursor.saturating_sub(1);
                    (cursor, Some(FishmongerStep::PickFish))
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some((name, _price, count)) = grouped.get(cursor) {
                        (
                            0,
                            Some(FishmongerStep::PickQuantity {
                                picked: name.clone(),
                                max: *count,
                            }),
                        )
                    } else {
                        (cursor, Some(FishmongerStep::PickFish))
                    }
                }
                _ => (cursor, Some(FishmongerStep::PickFish)),
            },
            FishmongerStep::PickQuantity { picked, max } => match code {
                KeyCode::Esc | KeyCode::Char('q') => (cursor, Some(FishmongerStep::PickFish)),
                KeyCode::Char('j') | KeyCode::Down => {
                    cursor = (cursor + 1).min(3);
                    (cursor, Some(FishmongerStep::PickQuantity { picked, max }))
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    cursor = cursor.saturating_sub(1);
                    (cursor, Some(FishmongerStep::PickQuantity { picked, max }))
                }
                KeyCode::Enter | KeyCode::Char(' ') => match cursor {
                    // Order matches the user-facing menu: ALL / ONE / X / Quit.
                    0 => {
                        let total = self.fishmonger_quote(&picked, max);
                        (
                            0,
                            Some(FishmongerStep::Confirm {
                                picked,
                                qty: max,
                                total,
                            }),
                        )
                    }
                    1 => {
                        let total = self.fishmonger_quote(&picked, 1);
                        (
                            0,
                            Some(FishmongerStep::Confirm {
                                picked,
                                qty: 1,
                                total,
                            }),
                        )
                    }
                    2 => (
                        0,
                        Some(FishmongerStep::EnterQuantity {
                            picked,
                            max,
                            buf: String::new(),
                        }),
                    ),
                    _ => (cursor, Some(FishmongerStep::PickFish)),
                },
                _ => (cursor, Some(FishmongerStep::PickQuantity { picked, max })),
            },
            FishmongerStep::EnterQuantity {
                picked,
                max,
                mut buf,
            } => match code {
                KeyCode::Esc => (0, Some(FishmongerStep::PickQuantity { picked, max })),
                KeyCode::Backspace => {
                    buf.pop();
                    (
                        cursor,
                        Some(FishmongerStep::EnterQuantity { picked, max, buf }),
                    )
                }
                KeyCode::Char(c) if c.is_ascii_digit() => {
                    if matches!(kind, KeyEventKind::Press | KeyEventKind::Repeat) && buf.len() < 9 {
                        buf.push(c);
                    }
                    (
                        cursor,
                        Some(FishmongerStep::EnterQuantity { picked, max, buf }),
                    )
                }
                KeyCode::Enter => {
                    let n: u64 = buf.parse().unwrap_or(0);
                    let n = n.min(max);
                    if n == 0 {
                        return (cursor, Some(FishmongerStep::PickFish));
                    }
                    let total = self.fishmonger_quote(&picked, n);
                    (
                        0,
                        Some(FishmongerStep::Confirm {
                            picked,
                            qty: n,
                            total,
                        }),
                    )
                }
                _ => (
                    cursor,
                    Some(FishmongerStep::EnterQuantity { picked, max, buf }),
                ),
            },
            FishmongerStep::Confirm { picked, qty, total } => match code {
                KeyCode::Char('y') | KeyCode::Enter | KeyCode::Char(' ') => {
                    self.sell_fish_by_name(&picked, qty);
                    (0, Some(FishmongerStep::PickFish))
                }
                KeyCode::Char('n') | KeyCode::Esc | KeyCode::Char('q') => {
                    (0, Some(FishmongerStep::PickFish))
                }
                _ => (cursor, Some(FishmongerStep::Confirm { picked, qty, total })),
            },
        }
    }

    /// Group the (non-unique) basket by species name. Returns
    /// (name, unit_price_with_buff, count). Stable ordering matches inv.
    // -------- faceless wanderers (Mines only) -----------------------------

    /// Number of faceless figures kept in the player's vision in the Mines.
    const FACELESS_COUNT: usize = 3;
    fn ensure_faceless_spawned(&mut self) {
        if self.world.dim != crate::world::Dimension::Mines {
            self.faceless.clear();
            return;
        }
        while self.faceless.len() < Self::FACELESS_COUNT {
            // Spawn close enough to be on-screen · not arm's reach but well
            // within the viewport · so there are always 2-3 visible.
            if let Some(p) = self.random_walkable_near(self.player.x, self.player.y, 5, 14) {
                self.faceless.push(p);
            } else {
                break;
            }
        }
    }

    fn random_walkable_near(
        &mut self,
        cx: i32,
        cy: i32,
        min_r: i32,
        max_r: i32,
    ) -> Option<(i32, i32)> {
        for _ in 0..32 {
            let r = crate::fish::next_rand_f32(&mut self.rng_state);
            let dx = ((r * (2.0 * max_r as f32 + 1.0)) as i32) - max_r;
            let r2 = crate::fish::next_rand_f32(&mut self.rng_state);
            let dy = ((r2 * (2.0 * max_r as f32 + 1.0)) as i32) - max_r;
            if dx.abs() < min_r && dy.abs() < min_r {
                continue;
            }
            let x = cx + dx;
            let y = cy + dy;
            if self.world.get(x, y).walkable() {
                return Some((x, y));
            }
        }
        None
    }

    fn tick_faceless(&mut self) {
        if self.world.dim != crate::world::Dimension::Mines {
            self.faceless.clear();
            return;
        }
        self.ensure_faceless_spawned();
        // Re-anchor any wanderer that drifted too far from the player.
        let px = self.player.x;
        let py = self.player.y;
        for i in 0..self.faceless.len() {
            let (x, y) = self.faceless[i];
            let far = (x - px).abs() > 15 || (y - py).abs() > 15;
            if far {
                if let Some(p) = self.random_walkable_near(px, py, 5, 14) {
                    self.faceless[i] = p;
                }
                continue;
            }
            // 60% chance to wander one tile per tick (called every 20 ticks).
            let r = crate::fish::next_rand_f32(&mut self.rng_state);
            if r > 0.60 {
                continue;
            }
            let dir = crate::fish::next_rand_f32(&mut self.rng_state);
            let (dx, dy) = if dir < 0.25 {
                (-1, 0)
            } else if dir < 0.50 {
                (1, 0)
            } else if dir < 0.75 {
                (0, -1)
            } else {
                (0, 1)
            };
            let nx = x + dx;
            let ny = y + dy;
            if self.world.get(nx, ny).walkable() {
                self.faceless[i] = (nx, ny);
            }
        }
    }

    fn try_interact_faceless(&mut self, nx: i32, ny: i32) -> bool {
        if self.world.dim != crate::world::Dimension::Mines {
            return false;
        }
        let idx = self.faceless.iter().position(|&(x, y)| x == nx && y == ny);
        let Some(idx) = idx else { return false };
        // Remove this faceless on encounter · they only appear once each.
        self.faceless.swap_remove(idx);
        let roll = crate::fish::next_rand_f32(&mut self.rng_state);
        if roll < 0.25 {
            // Blessing: +25% mining xp for 60 seconds. The friendly one
            // turns out to have a name · generated on the spot.
            self.mining_boost_until = crate::mining::now_secs() + 60;
            let name = random_friendly_name(&mut self.rng_state);
            let line = crate::inspect_text::get("faceless:blessing").replace("{name}", &name);
            self.narrator.say(line);
            self.narrator.say("(Mining XP +25% for 1 minute.)");
        } else {
            // Curse: spam the line and quit in ~3 seconds.
            for _ in 0..20 {
                self.narrator
                    .say(crate::inspect_text::get("faceless:curse"));
            }
            // ~3 seconds at 20fps = 60 ticks
            self.pending_quit_at = Some(self.anim_tick + 60);
        }
        true
    }

    fn tick_streak(&mut self, name: &str) {
        let new = match &self.streak_species {
            Some(prev) if prev == name => self.streak_count.saturating_add(1),
            _ => 1,
        };
        self.streak_species = Some(name.to_string());
        self.streak_count = new;
    }

    fn complete_challenge(&mut self, ch: &crate::mastery_challenges::Challenge) {
        if self.challenge_done.contains(&ch.id) {
            return;
        }
        self.challenge_done.push(ch.id.clone());
        self.challenge_bonus_points = self.challenge_bonus_points.saturating_add(ch.reward_points);
        self.narrator.say(format!(
            "*** {} (+{} skill point{}). ***",
            ch.title,
            ch.reward_points,
            if ch.reward_points == 1 { "" } else { "s" }
        ));
    }

    fn tick_mastery_challenges_catch(
        &mut self,
        name: &str,
        size: crate::mastery_challenges::SizeClass,
    ) {
        use crate::mastery_challenges::ChallengeKind::*;
        let chs = crate::mastery_challenges::challenges_for_name(name).to_vec();
        let streak = self.streak_count;
        for ch in chs {
            if self.challenge_done.contains(&ch.id) {
                continue;
            }
            let should_tick = match ch.kind {
                CatchLarge => matches!(size, crate::mastery_challenges::SizeClass::Large),
                CatchHuge => matches!(size, crate::mastery_challenges::SizeClass::Huge),
                Streak | BulkSale => false,
            };
            if should_tick {
                let entry = self.challenge_progress.entry(ch.id.clone()).or_insert(0);
                *entry = entry.saturating_add(1);
                if *entry >= ch.target {
                    self.complete_challenge(&ch);
                }
            }
            // Streak: completion test uses live streak count.
            if matches!(ch.kind, Streak) && streak >= ch.target {
                self.complete_challenge(&ch);
            }
        }
    }

    fn tick_mastery_challenges_sale(&mut self, name: &str, sold: u64) {
        use crate::mastery_challenges::ChallengeKind::*;
        let chs = crate::mastery_challenges::challenges_for_name(name).to_vec();
        for ch in chs {
            if !matches!(ch.kind, BulkSale) {
                continue;
            }
            if sold >= ch.target as u64 {
                self.complete_challenge(&ch);
            }
        }
    }

    /// Valu granted per unlocked achievement on each in-game month rollover.
    /// Tunable. With ~50 achievements you'd get 12,500$V/month at full
    /// unlock · meaningful stipend at endgame, modest reward early.
    const CAPE_VALU_PER_ACHIEVEMENT: u64 = 250;

    /// Synthetic cape "id" tracks the unlocked-achievement count. The cape
    /// is auto-equipped and unforgeable; the EquippedGear.cape slot stores
    /// this id so the inventory panel can render "Cape of N Memories".
    /// def_by_id lookups return None for capes · they don't compose with
    /// the standard gear perks.
    fn sync_cape(&mut self) {
        let n = self.achievements.unlocked.len();
        if n == 0 {
            self.player.gear.cape = None;
            return;
        }
        let id = format!("cape-of-{n}-memories");
        if self.player.gear.cape.as_deref() != Some(id.as_str()) {
            self.player.gear.cape = Some(id);
        }
    }

    /// Current in-game month id (monotonic across years).
    fn current_month_id(&self) -> u64 {
        let secs = self.total_play_secs();
        let m = crate::gametime::month_of_year(secs) as u64;
        let y = crate::gametime::year(secs);
        y * crate::gametime::MONTHS_PER_YEAR + m
    }

    fn current_day_id(&self) -> u64 {
        crate::gametime::game_days(self.total_play_secs())
    }

    /// Pay the cape stipend on the 1st of every in-game month. Skips the
    /// first observed month (sets baseline) so loading an old save doesn't
    /// retroactively dump a fat lump-sum.
    fn tick_cape_payout(&mut self) {
        let cur = self.current_month_id();
        if self.last_cape_payout_month == 0 {
            // Baseline: bump to (cur + 1) so the *next* month rollover triggers
            // the first payout · players get a clean monthly cadence.
            self.last_cape_payout_month = cur + 1;
            return;
        }
        if cur >= self.last_cape_payout_month {
            let cape_lv = self.achievements.unlocked.len() as u64;
            let pay = cape_lv.saturating_mul(Self::CAPE_VALU_PER_ACHIEVEMENT);
            if pay > 0 {
                self.player.valu = self.player.valu.saturating_add(pay);
                self.lifetime_valu = self.lifetime_valu.saturating_add(pay);
                self.narrator.say(format!(
                    "*** The month turns. Your cape stirs; {pay}$V flutter from its hem. ({cape_lv} memories.) ***"
                ));
            }
            self.last_cape_payout_month = cur + 1;
        }
    }

    /// Reset per-day merchant counters when the in-game day flips.
    fn tick_market_day_rollover(&mut self) {
        let cur = self.current_day_id();
        if cur != self.last_market_day {
            self.fish_sold_today = 0;
            self.ore_sold_today = 0;
            self.last_market_day = cur;
        }
    }

    /// Per-day quantity a fishmonger will buy. Roughly calibrated against
    /// the fishing loop: ~25s per catch, 2/3 of an in-game day continuous
    /// is ~64 fish at peak. Scaled by Fishing level so newer players are
    /// rate-bounded and endgame players can dump big hauls.
    ///
    /// Curve: `base + level^0.85 * scale`
    ///   lv  1 →  22
    ///   lv 10 →  38
    ///   lv 25 →  60
    ///   lv 50 →  90
    ///   lv100 → 145
    pub fn fishmonger_daily_cap(&self) -> u32 {
        let lv = self.skills.fishing_level() as f32;
        (20.0 + lv.powf(0.85) * 2.5) as u32
    }

    /// Per-day quantity a blacksmith merchant will buy (raw ore + ingots
    /// combined). Mining loop is ~4s/ore so a 2/3-day grind tops ~400 raw
    /// per peak day. Scaled by Blacksmithing level.
    ///
    /// Curve: `60 + level^0.85 * 7`
    ///   lv  1 →  67
    ///   lv 10 → 109
    ///   lv 25 → 174
    ///   lv 50 → 261
    ///   lv100 → 422
    pub fn blacksmith_daily_cap(&self) -> u32 {
        let lv = self.skills.blacksmithing_level() as f32;
        (60.0 + lv.powf(0.85) * 7.0) as u32
    }

    /// Dump every raw ore + ingot to the blacksmith merchant, up to today's
    /// quantity cap. Raw ore sells at `ore.value`, ingots at `ore.ingot_value()`.
    /// Each item counts as 1 against the cap regardless of value, so the cap
    /// represents merchant attention/throughput rather than wallet size.
    fn sell_ore_and_ingots(&mut self) {
        self.tick_market_day_rollover();
        let cap = self.blacksmith_daily_cap();
        let mut remaining = cap.saturating_sub(self.ore_sold_today);
        if remaining == 0 {
            self.narrator.say(format!(
                "Blacksmith: \"Cart's full for today · bring more tomorrow. (cap {cap}/day at your Blacksmithing level.)\""
            ));
            return;
        }
        let mult = self.buffs.price_mult() * self.skill_tree.valu_mult() * self.tal_mult(crate::effects::Stat::SellValue);
        let mut total = 0u64;
        let mut sold_count = 0u32;
        // Raw ore first (lower value per unit so player gets best burn rate)
        let mut keep: Vec<crate::item::Item> = Vec::with_capacity(self.player.items.len());
        for it in self.player.items.drain(..).collect::<Vec<_>>() {
            if remaining == 0 {
                keep.push(it);
                continue;
            }
            if matches!(it.category, crate::item::Category::Mineral) {
                if let Some(ore) = crate::mining::ore_by_name(&it.name) {
                    let price = (ore.value as f32 * mult).round() as u64;
                    total = total.saturating_add(price);
                    sold_count += 1;
                    remaining -= 1;
                    continue;
                }
            }
            keep.push(it);
        }
        self.player.items = keep;
        // Then ingots.
        let ingot_keys: Vec<String> = self.player.ingots.keys().cloned().collect();
        for k in ingot_keys {
            if remaining == 0 {
                break;
            }
            let Some(ore) = crate::mining::ore_by_name(&k) else {
                continue;
            };
            let have = self.player.ingots.get(&k).copied().unwrap_or(0);
            let n = have.min(remaining);
            if n == 0 {
                continue;
            }
            let per = (ore.ingot_value() as f32 * mult).round() as u64;
            total = total.saturating_add(per.saturating_mul(n as u64));
            sold_count = sold_count.saturating_add(n);
            remaining -= n;
            if let Some(e) = self.player.ingots.get_mut(&k) {
                *e -= n;
            }
        }
        self.player.ingots.retain(|_, v| *v > 0);
        if sold_count == 0 {
            self.narrator
                .say("Blacksmith: \"You haven't got a chip of ore. Come back when you do.\"");
            return;
        }
        self.player.valu = self.player.valu.saturating_add(total);
        self.lifetime_valu = self.lifetime_valu.saturating_add(total);
        if total > 0 {
            self.tal_event(crate::effects::Ev::Sell);
        }
        self.stats.valu_earned = self.stats.valu_earned.saturating_add(total);
        self.ore_sold_today = self.ore_sold_today.saturating_add(sold_count);
        self.narrator.say(format!(
            "Sold {} ore/ingots to the smith for {}$V. ({}/{} today)",
            sold_count, total, self.ore_sold_today, cap,
        ));
    }

    /// True if any of the 8 cells around the player (Chebyshev distance 1)
    /// holds a Blacksmith NPC. Used to gate `:smelt`/`:forge`/`:sellore`
    /// commands so the loop happens at the forge, not anywhere.
    fn is_near_blacksmith(&self) -> bool {
        let (px, py) = (self.player.x, self.player.y);
        for dy in -1..=1 {
            for dx in -1..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                if let Some(n) =
                    crate::npc::npc_at_dim(px + dx, py + dy, self.world.dim, self.world.seed)
                {
                    if n.id == "blacksmith" || n.id == "blacksmith-template" {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// True when the player stands on or adjacent (8-neighbourhood) to a
    /// CookingPot tile. Cooking requires this · you can't reduce sauce in
    /// open air.
    fn is_near_cooking_pot(&self) -> bool {
        let (px, py) = (self.player.x, self.player.y);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let t = self.world.get(px + dx, py + dy);
                if matches!(t, crate::world::Tile::CookingPot) {
                    return true;
                }
            }
        }
        false
    }

    fn check_achievements(&mut self) {
        let snap = crate::achievements::Snapshot {
            catch_total: self.stats.fish_caught,
            casts: self.stats.casts,
            steps: self.stats.steps,
            valu_earned: self.stats.valu_earned,
            fish_sold: self.stats.fish_sold,
            unique_species: self.caught.iter().filter(|c| **c).count() as u32,
            mastery_total: self.mastery_milestones,
            rod_tier: self.player.rods.max_owned,
            mining_level: self.skills.mining_level(),
            fishing_level: self.skills.fishing_level(),
            play_hours: self.total_play_secs() / 3600,
            has_pickaxe: self.player.has_pickaxe,
            has_boat: self.player.has_boat,
            visited_mines: self.visited_mines,
            visited_atlantis: self.visited_atlantis,
            visited_inferno: self.visited_inferno,
            recipes_cooked: self.cooking_mastery.iter().map(|&m| m as u64).sum(),
            recipes_mastered: self.cooking_mastery.iter().filter(|&&m| m >= 5).count() as u32,
            recipes_discovered: self.recipe_discovered.iter().filter(|d| **d).count() as u32,
            wood_chopped: self.stats.wood_chopped,
            trees_felled: self.stats.trees_felled,
            encyclopedia_level: self.skills.encyclopedia_level(),
            cooking_level: self.skills.cooking_level(),
            woodcutting_level: self.skills.woodcutting_level(),
            hull_tier: self.player.hull_tier,
            max_catch_streak: self.stats.max_catch_streak,
            shiny_catches: self.stats.shiny_catches,
            fossils_caught: self.stats.fossils_caught,
            fossils_unearthed: self.stats.fossils_unearthed,
            already_unlocked: &self.achievements.unlocked,
        };
        let new_unlocks = crate::achievements::newly_unlocked(&snap);
        for (chain_id, tier_idx, points, title) in new_unlocks {
            self.achievements
                .unlocked
                .push(crate::achievements::unlocked_id(&chain_id, tier_idx));
            self.achievements.points_granted =
                self.achievements.points_granted.saturating_add(points);
            let plural = if points == 1 { "" } else { "s" };
            self.narrator.say(format!(
                "*** Achievement: {} (+{} skill point{}). ***",
                title, points, plural
            ));
            self.push_banner(
                BannerKind::Achievement,
                format!("{title}   +{points} skill point{plural}"),
                100,
            );
        }
    }

    /// Compute the would-be payout for selling `count` of `name` right now,
    /// without performing the sale. Used by the confirmation prompt.
    fn fishmonger_quote(&self, name: &str, count: u64) -> u64 {
        if count == 0 {
            return 0;
        }
        let biome_label = self.current_biome.map(|b| b.label()).unwrap_or("Meadow");
        let biome_mult = self.skill_tree.biome_value_mult(biome_label);
        let archivist_bonus = self.skill_tree.archivist_per_dex()
            * (self.caught.iter().filter(|c| **c).count() as u64);
        let mult = self.buffs.price_mult()
            * self.skill_tree.valu_mult()
            * biome_mult
            * (1.0 + self.player.tackle.sum_effect("valu_mult"))
            * (1.0 + self.scales_bonus("valu_mult"))
            * (1.0 + self.landmark_bonus("valu_mult"))
            * self.tal_mult(crate::effects::Stat::SellValue);
        let mut sold = 0u64;
        let mut total = 0u64;
        for f in self.player.inventory.iter() {
            if !f.unique && f.name == name && sold < count {
                let mbonus = self.mastery_value_bonus(f);
                let lvl_decay = self.level_value_mult(f);
                let wmods = crate::weather::weather_modifiers(self.current_weather());
                let dim_bonus = self.dim_bonus_mult();
                let price = ((f.sell_price() as f32)
                    * mult
                    * (1.0 + mbonus + wmods.valu_pct)
                    * lvl_decay
                    * dim_bonus)
                    .round() as u64
                    + archivist_bonus;
                total = total.saturating_add(price);
                sold += 1;
            }
        }
        total
    }

    /// +2% sale value per 5 mastery on that species, capped at +50% (125).
    fn mastery_value_bonus(&self, fish_ref: &crate::fish::FishDef) -> f32 {
        let m = fishlist::fish()
            .iter()
            .position(|f| std::ptr::eq(f, fish_ref))
            .and_then(|i| self.mastery.get(i).copied())
            .unwrap_or(0) as f32;
        ((m / 5.0) * 0.02).min(0.5)
    }

    /// All Blue grants a permanent +10% to every multiplier (valu, xp,
    /// rare-chance) just for being in the dim. Other dims = 1.0.
    fn dim_bonus_mult(&self) -> f32 {
        if matches!(self.world.dim, crate::world::Dimension::AllBlue) {
            1.10
        } else {
            1.0
        }
    }

    /// Over-level decay: when the player's fishing level greatly exceeds
    /// the fish's min level, the species is "trivial" and pays less so
    /// that grinding low-tier prey can't substitute for engaging harder
    /// fish. Floor at 30%.
    fn level_value_mult(&self, fish_ref: &crate::fish::FishDef) -> f32 {
        let lvl = self.skills.fishing_level();
        let min = fish_ref.min_fishing_level();
        if lvl <= min {
            return 1.0;
        }
        let over = (lvl - min) as f32;
        (1.0 - 0.005 * over).max(0.30)
    }

    fn fishmonger_listing(&self) -> Vec<(String, u64, u64)> {
        let biome_label = self.current_biome.map(|b| b.label()).unwrap_or("Meadow");
        let biome_mult = self.skill_tree.biome_value_mult(biome_label);
        let archivist_bonus = self.skill_tree.archivist_per_dex()
            * (self.caught.iter().filter(|c| **c).count() as u64);
        let mult = self.buffs.price_mult()
            * self.skill_tree.valu_mult()
            * biome_mult
            * (1.0 + self.player.tackle.sum_effect("valu_mult"))
            * (1.0 + self.scales_bonus("valu_mult"))
            * (1.0 + self.landmark_bonus("valu_mult"))
            * self.tal_mult(crate::effects::Stat::SellValue);
        let mut out: Vec<(String, u64, u64)> = Vec::new();
        for f in self.player.inventory.iter().filter(|f| !f.unique) {
            let mbonus = self.mastery_value_bonus(f);
            let lvl_decay = self.level_value_mult(f);
            let price = ((f.sell_price() as f32) * mult * (1.0 + mbonus) * lvl_decay).round()
                as u64
                + archivist_bonus;
            if let Some(entry) = out.iter_mut().find(|(n, _, _)| n == &f.name) {
                entry.2 += 1;
            } else {
                out.push((f.name.clone(), price, 1));
            }
        }
        out
    }

    /// Sell up to `count` fish of the given species name.
    fn sell_fish_by_name(&mut self, name: &str, count: u64) {
        if count == 0 {
            return;
        }
        // Daily fishmonger cap: only as many fish as the village's
        // remaining headroom for today.
        self.tick_market_day_rollover();
        let cap = self.fishmonger_daily_cap();
        let remaining = cap.saturating_sub(self.fish_sold_today) as u64;
        if remaining == 0 {
            self.narrator.say(format!(
                "Fishmonger: \"Stall's full for today · bring 'em back tomorrow. (cap {cap}/day at your Fishing level.)\""
            ));
            return;
        }
        let count = count.min(remaining);
        let biome_label = self.current_biome.map(|b| b.label()).unwrap_or("Meadow");
        let biome_mult = self.skill_tree.biome_value_mult(biome_label);
        let archivist_bonus = self.skill_tree.archivist_per_dex()
            * (self.caught.iter().filter(|c| **c).count() as u64);
        let mult = self.buffs.price_mult()
            * self.skill_tree.valu_mult()
            * biome_mult
            * (1.0 + self.player.tackle.sum_effect("valu_mult"))
            * (1.0 + self.scales_bonus("valu_mult"))
            * (1.0 + self.landmark_bonus("valu_mult"))
            * self.tal_mult(crate::effects::Stat::SellValue);
        let mut sold = 0u64;
        let mut total = 0u64;
        let mut keep: Vec<&'static crate::fish::FishDef> =
            Vec::with_capacity(self.player.inventory.len());
        for f in self.player.inventory.iter() {
            if !f.unique && f.name == name && sold < count {
                let mbonus = self.mastery_value_bonus(f);
                let lvl_decay = self.level_value_mult(f);
                let wmods = crate::weather::weather_modifiers(self.current_weather());
                let dim_bonus = self.dim_bonus_mult();
                let price = ((f.sell_price() as f32)
                    * mult
                    * (1.0 + mbonus + wmods.valu_pct)
                    * lvl_decay
                    * dim_bonus)
                    .round() as u64
                    + archivist_bonus;
                total = total.saturating_add(price);
                sold += 1;
            } else {
                keep.push(*f);
            }
        }
        if sold == 0 {
            return;
        }
        self.player.inventory = keep;
        self.player.valu = self.player.valu.saturating_add(total);
        self.lifetime_valu = self.lifetime_valu.saturating_add(total);
        if total > 0 {
            self.tal_event(crate::effects::Ev::Sell);
        }
        self.stats.valu_earned = self.stats.valu_earned.saturating_add(total);
        self.stats.fish_sold = self.stats.fish_sold.saturating_add(sold);
        self.fish_sold_today = self.fish_sold_today.saturating_add(sold as u32);
        let cap = self.fishmonger_daily_cap();
        self.narrator.say(format!(
            "Sold {} {} for {}$V. ({}/{} today)",
            sold, name, total, self.fish_sold_today, cap,
        ));
        self.tick_mastery_challenges_sale(name, sold);
    }

    /// Sell every (non-unique) fish in the basket at fishmonger price.
    /// Multiplied by the player's price_mult buff. Unique fish stay.
    #[allow(dead_code)]
    fn sell_all_fish(&mut self) {
        let mult = self.buffs.price_mult() * self.tal_mult(crate::effects::Stat::SellValue);
        let mut total: u64 = 0;
        let mut sold: u64 = 0;
        // Partition: keep unique, sell the rest.
        let keep: Vec<&'static crate::fish::FishDef> = self
            .player
            .inventory
            .iter()
            .filter(|f| f.unique)
            .copied()
            .collect();
        for f in self.player.inventory.iter().filter(|f| !f.unique) {
            let price = f.sell_price();
            let scaled = ((price as f32) * mult).round() as u64;
            total = total.saturating_add(scaled);
            sold += 1;
        }
        if sold == 0 {
            self.narrator
                .say("Fishmonger: \"You've nothing to sell, friend.\"");
            return;
        }
        self.player.inventory = keep;
        self.player.valu = self.player.valu.saturating_add(total);
        self.lifetime_valu = self.lifetime_valu.saturating_add(total);
        if total > 0 {
            self.tal_event(crate::effects::Ev::Sell);
        }
        self.stats.valu_earned = self.stats.valu_earned.saturating_add(total);
        self.stats.fish_sold = self.stats.fish_sold.saturating_add(sold);
        if self.tutorial_step <= 4 {
            self.tutorial_advance(4);
        }
        let avg = total / sold.max(1);
        self.narrator.say(format!(
            "Fishmonger: \"{} fish for {}$V (avg {}). Pleasure.\"",
            sold, total, avg
        ));
    }

    /// Sailor on the pier. Until 1000 fish lifetime, he just chats. After
    /// that, he offers to row you out and dive · instantly puts you in
    /// Atlantis.
    /// Shipwright: builds the player a boat once they've caught 1250 fish.
    /// One-time. After the build, the player can `:inspect` water to board.
    fn interact_miner(&mut self) {
        const PICKAXE_COST: u64 = 500;
        const PICKAXE_ROD_GATE: u32 = 3;
        let Some(npc) = npc::npcs().iter().find(|n| n.id == "miner") else {
            return;
        };
        if self.player.has_pickaxe {
            self.narrator.say(npc.response("owns_pickaxe", &[]));
            return;
        }
        if self.player.rods.max_owned < PICKAXE_ROD_GATE {
            self.narrator.say(format!(
                "Miner: \"You're swinging a stick. Come back with a tier-{PICKAXE_ROD_GATE} rod, friend.\""
            ));
            return;
        }
        if self.player.valu < PICKAXE_COST {
            self.narrator.say(npc.response(
                "cannot_afford",
                &[
                    ("cost", PICKAXE_COST.to_string()),
                    ("have", self.player.valu.to_string()),
                ],
            ));
            return;
        }
        self.player.valu -= PICKAXE_COST;
        self.player.has_pickaxe = true;
        self.narrator
            .say(npc.response("sold", &[("cost", PICKAXE_COST.to_string())]));
    }

    /// Attempt to open the bug-catch micro-game on the faced cell. Returns
    /// true if a bug was found and the scene opened (consumes the `f`).
    fn try_catch_bug_at(&mut self, nx: i32, ny: i32) -> bool {
        if !self.player.has_bug_net {
            return false;
        }
        let dim = self.world.dim;
        if self.bugs_picked_today.contains(&(dim, nx, ny)) {
            return false;
        }
        let tile = self.world.get(nx, ny);
        if !crate::bugs::tile_hosts_bugs(tile) {
            return false;
        }
        let day_id = crate::gametime::game_days(self.total_play_secs());
        let biome = self.world.biome(nx, ny);
        let is_night = matches!(
            crate::gametime::time_of_day(self.total_play_secs()),
            crate::gametime::TimeOfDay::Night
                | crate::gametime::TimeOfDay::Midnight
                | crate::gametime::TimeOfDay::Dusk
        );
        let Some(bug) = crate::bugs::bug_at(nx, ny, dim, biome, is_night, day_id, self.world.seed)
        else {
            return false;
        };
        let widen = self.skill_tree.bug_target_widen();
        let bc = crate::bug_catch::BugCatch::new(
            bug.id.clone(),
            (nx, ny),
            &mut self.rng_state,
            self.anim_tick,
            widen,
        );
        self.scene = Scene::BugCatch(bc);
        self.mode = Mode::Insert;
        self.narrator
            .say(format!("You ready the net for the {}.", bug.name));
        true
    }

    fn handle_bug_catch_key(&mut self, code: KeyCode) {
        let Scene::BugCatch(b) = &mut self.scene else {
            return;
        };
        match code {
            KeyCode::Esc => {
                self.scene = Scene::Overworld;
            }
            KeyCode::Char(' ') | KeyCode::Char('f') | KeyCode::Enter => {
                b.attempt();
                // resolve_bug_catch will fire from tick() next frame; calling
                // it directly here would mid-borrow self.scene, so let the
                // tick path handle it.
            }
            _ => {}
        }
    }

    /// Clear the per-day caches (bugs, soil) when the in-game day advances.
    /// Called periodically from `tick()`. Forage cooldowns are wall-clock
    /// and don't reset on day rollover.
    fn tick_bugs_day_rollover(&mut self) {
        let today = crate::gametime::game_days(self.total_play_secs());
        if today != self.bugs_picked_day_id {
            self.bugs_picked_today.clear();
            self.soil_dug_today.clear();
            self.bugs_picked_day_id = today;
        }
        // Drop any cooldowns that have already expired so the map can't
        // grow without bound across a long save.
        let now = crate::mining::now_secs();
        self.foraged_cooldown.retain(|_, &mut ready| ready > now);
    }

    /// Forage the faced cell for bait. Rocks / trees / cacti / flowers /
    /// pebbles each have biome-aware drop tables. Returns true if the
    /// interaction was consumed.
    fn try_forage_at(&mut self, nx: i32, ny: i32) -> bool {
        let dim = self.world.dim;
        let tile = self.world.get(nx, ny);
        let biome = self.world.biome(nx, ny);
        let berry = matches!(dim, crate::world::Dimension::Surface)
            && tile == crate::world::Tile::TreeTrunk
            && crate::world::berry_bush_at(nx, ny, self.world.seed);
        let found = if berry { Some(crate::forage::berries(biome)) } else { crate::forage::forage_at(tile, biome, dim) };
        let Some((action, table)) = found else {
            return false;
        };
        let key = (dim, nx, ny);
        let now = crate::mining::now_secs();
        if let Some(&ready) = self.foraged_cooldown.get(&key) {
            if now < ready {
                self.narrator.say(action.empty_line().to_string());
                return true;
            }
        }
        // Not every tree has something in it, and a patch picked over
        // runs dry: the odds fall with each forage in the last couple of
        // minutes. Without this, right-clicking down a wood filled the
        // bag, because every tree is its own cooldown.
        const WINDOW: u64 = 120;
        while self.forage_recent.front().is_some_and(|&t| now.saturating_sub(t) > WINDOW) {
            self.forage_recent.pop_front();
        }
        let chance = forage_chance(self.forage_recent.len());
        self.forage_recent.push_back(now);
        if crate::fish::next_rand_f32(&mut self.rng_state) >= chance {
            // Searched and empty: this tree is done for a while too.
            self.foraged_cooldown.insert(key, now + 10 * 60);
            self.narrator.say(format!("You {} but find nothing.", action.verb()));
            return true;
        }
        let Some(bait_id) = crate::forage::pick(table, &mut self.rng_state) else {
            return false;
        };
        let full_id = if bait_id.starts_with("bug:") {
            bait_id.to_string()
        } else if crate::bugs::def_by_id(bait_id).is_some() {
            format!("bug:{bait_id}")
        } else {
            bait_id.to_string()
        };
        self.player.bait.add(&full_id, 1);
        // 30 wall-clock minutes per harvest, matching the user's spec.
        self.foraged_cooldown.insert(key, now + 30 * 60);
        let name = crate::bait::def_by_id(&full_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| bait_id.to_string());
        // Tree-related forage actions drop 2-5 wood as a side yield so
        // hull progression isn't bottlenecked on `:chop`. Roll once per
        // forage; wood goes into the same stack as chopped trees.
        let wood = match action {
            crate::forage::ForageAction::SearchTrunk => {
                2 + (crate::fish::next_rand_f32(&mut self.rng_state) * 3.0) as u32
            }
            crate::forage::ForageAction::SearchLeaves => {
                1 + (crate::fish::next_rand_f32(&mut self.rng_state) * 2.0) as u32
            }
            crate::forage::ForageAction::SearchRoots => {
                2 + (crate::fish::next_rand_f32(&mut self.rng_state) * 3.0) as u32
            }
            _ => 0,
        };
        if wood > 0 {
            self.player.wood = self.player.wood.saturating_add(wood);
        }
        if wood > 0 {
            self.narrator.say(format!(
                "You {} and find a {name}. (+{wood} wood)",
                action.verb()
            ));
        } else {
            self.narrator
                .say(format!("You {} and find a {name}.", action.verb()));
        }
        // Forage counts as a bug catch in the mastery vec if the underlying
        // entry is a bug · keeps the bug-50/bug-500 landmark capes reachable
        // from foraging alone.
        if let Some(idx) = crate::bugs::index_of(bait_id) {
            if let Some(slot) = self.bugs_caught.get_mut(idx) {
                *slot = slot.saturating_add(1);
            }
        }
        self.tal_event(crate::effects::Ev::Forage);
        self.camp_forage(action, biome);
        let here = matches!(dim, crate::world::Dimension::Surface).then_some(biome);
        self.find_talisman(0.02, 0.0, here, None, "Caught in the roots");
        true
    }

    /// Dig a soil patch on the faced cell. Returns true if the dig was
    /// performed (consumes the `f` key). Yields 1-3 earthworm bait per
    /// patch; the patch refreshes the next in-game day.
    fn try_dig_soil_at(&mut self, nx: i32, ny: i32) -> bool {
        if !self.player.has_bug_net {
            return false;
        }
        let dim = self.world.dim;
        if self.soil_dug_today.contains(&(dim, nx, ny)) {
            return false;
        }
        let tile = self.world.get(nx, ny);
        if !crate::bugs::tile_hosts_soil(tile) {
            return false;
        }
        let biome = self.world.biome(nx, ny);
        if !crate::bugs::soil_at(nx, ny, dim, biome, self.world.seed) {
            return false;
        }
        let roll = crate::fish::next_rand_f32(&mut self.rng_state);
        let yield_ = 1 + (roll * 3.0) as u32; // 1..=3
        self.player.bait.add("earthworm", yield_);
        self.soil_dug_today.insert((dim, nx, ny));
        self.narrator
            .say(format!("You dig up {} earthworm(s).", yield_));
        true
    }

    /// Apply a finished bug-catch result. Called from `tick()` once the
    /// scene's `result` field is populated (either by the player attempting
    /// or by the deadline expiring).
    fn resolve_bug_catch(&mut self) {
        let Scene::BugCatch(b) = &self.scene else {
            return;
        };
        let result = b.result;
        let bug_id = b.bug_id.clone();
        let xy = b.world_xy;
        let dim = self.world.dim;
        self.scene = Scene::Overworld;
        match result {
            Some(crate::bug_catch::BugCatchResult::Caught) => {
                if let Some(idx) = crate::bugs::index_of(&bug_id) {
                    if let Some(slot) = self.bugs_caught.get_mut(idx) {
                        *slot = slot.saturating_add(1);
                    }
                }
                self.bugs_picked_today.insert((dim, xy.0, xy.1));
                let name = crate::bugs::def_by_id(&bug_id)
                    .map(|b| b.name.clone())
                    .unwrap_or_else(|| bug_id.clone());
                let bait_id = format!("bug:{}", bug_id);
                self.player.bait.add(&bait_id, 1);
                self.narrator
                    .say(format!("Caught the {name}. (+1 to bait stock)"));
                self.tal_event(crate::effects::Ev::Bug);
            }
            Some(crate::bug_catch::BugCatchResult::Missed) => {
                // Bug flies off for the day either way · missing still
                // disturbs it. Keeps the catch a real decision.
                self.bugs_picked_today.insert((dim, xy.0, xy.1));
                self.narrator.say("It got away.".to_string());
            }
            None => {}
        }
    }

    /// Old Angler hands the player a Bug Net once they've reached a small
    /// catch threshold. Returns true if the interaction was consumed (and
    /// the caller should NOT fall through to the generic dialogue scene).
    /// Per-fossil base unearth fee. Multiplied by the fossil's difficulty
    /// so iconic apex species cost more to bring to life. Tunable.
    const UNEARTH_FEE_PER_DIFF: u64 = 75;

    fn interact_archeologist(&mut self, npc: &'static npc::Npc) {
        // No fossils to unearth · flavor-only response.
        let Some(&fossil) = self.player.fossils.first() else {
            self.narrator.say(npc.response("no_fossils", &[]));
            return;
        };
        let fee = (fossil.difficulty as u64).max(1) * Self::UNEARTH_FEE_PER_DIFF;
        if self.player.valu < fee {
            self.narrator.say(npc.response(
                "too_poor",
                &[
                    ("cost", fee.to_string()),
                    ("have", self.player.valu.to_string()),
                ],
            ));
            return;
        }
        // Find the living counterpart by fossil_slug. If the asset graph
        // is intact this is always Some; if it isn't, refund.
        let Some(living) = fishlist::fish()
            .iter()
            .find(|f| f.unearthed && f.fossil_slug == fossil.fossil_slug)
        else {
            self.narrator
                .say("The archeologist frowns. \"I cannot work with this one.\"".to_string());
            return;
        };
        self.player.valu -= fee;
        // Remove the head fossil and add the living version to the basket.
        self.player.fossils.remove(0);
        self.player.inventory.push(living);
        self.stats.fossils_unearthed = self.stats.fossils_unearthed.saturating_add(1);
        // Auto-discover the living counterpart too · it's a "first catch"
        // moment for the species in the encyclopedia even though no rod
        // was involved.
        if let Some(idx) = fishlist::fish()
            .iter()
            .position(|f| std::ptr::eq(f, living))
        {
            if let Some(slot) = self.caught.get_mut(idx) {
                if !*slot {
                    *slot = true;
                    self.on_fish_first_discovered(idx);
                }
            }
        }
        self.narrator.say(npc.response(
            "unearthed",
            &[("fish", living.name.clone()), ("cost", fee.to_string())],
        ));
    }

    fn interact_old_angler(&mut self) -> bool {
        const BUG_NET_CATCH_GATE: u64 = 25;
        let Some(npc) = npc::npcs().iter().find(|n| n.id == "old-angler") else {
            return false;
        };
        if self.player.has_bug_net {
            // Existing dialogue still triggers most talks; only flag the
            // first re-visit with the "owned" line so the player knows the
            // angler tracks it.
            self.narrator.say(npc.response("bug_net_owned", &[]));
            return false;
        }
        if self.stats.fish_caught < BUG_NET_CATCH_GATE {
            let need = BUG_NET_CATCH_GATE - self.stats.fish_caught;
            self.narrator
                .say(npc.response("bug_net_hint", &[("need", need.to_string())]));
            return false;
        }
        self.player.has_bug_net = true;
        self.narrator.say(npc.response("bug_net_grant", &[]));
        true
    }

    fn interact_shipwright(&mut self) {
        // Now opens the hull-upgrade menu directly. Tier 0 → 1 (the first
        // boat) costs 1k valu + 10 wood and replaces the old "1250 lifetime
        // fish caught" gate that the original gameplay had buried behind
        // an undocumented stat. Subsequent tiers (Coastal Cutter, etc.)
        // gate ocean depth zones up through the Fog Sea.
        self.do_open_shipwright();
    }

    fn interact_sailor(&mut self) {
        const GATE: u64 = 1000;
        let Some(npc) = npc::npcs().iter().find(|n| n.id == "sailor") else {
            return;
        };
        if self.stats.fish_caught < GATE {
            self.narrator.say(npc.response(
                "not_enough",
                &[("count", self.stats.fish_caught.to_string())],
            ));
            return;
        }
        const ATLANTIS_ROD_GATE: u32 = 50;
        if self.player.rods.max_owned < ATLANTIS_ROD_GATE {
            self.narrator.say(format!(
                "Sailor: \"You'd snap your line down there. Get a tier-{ATLANTIS_ROD_GATE} rod first.\""
            ));
            return;
        }
        self.world.dim = crate::world::Dimension::Atlantis;
        self.visited_atlantis = true;
        self.quest_progress("visit_dim", "Atlantis");
        self.player.x = 0;
        self.player.y = 7;
        self.narrator.say(npc.response("taking_you", &[]));
        self.narrator
            .say("*** You dive. Khei opens. Atlantis spreads below you. ***");
        self.narrator
            .say("To the north: the Five Elders' castle. Walk in.");
    }

    fn mark_seen_around_player(&mut self) {
        // Square ground, square reveal; it was 50 by 18 for 2:1 glyphs.
        const VIEW_W: i32 = 30;
        const VIEW_H: i32 = 30;
        // Mapped Mind / fog_radius_bonus widens the reveal · each rank adds
        // one coarse cell on every side.
        let fog_bonus = self.skill_tree.fog_radius_bonus() as i32;
        let extra_w = fog_bonus * crate::app::MAP_CELL_W;
        let extra_h = fog_bonus * crate::app::MAP_CELL_H;
        let (px, py) = (self.player.x, self.player.y);
        let dim = self.world.dim;
        let set = self.seen_cells.entry(dim).or_default();
        for dy in -VIEW_H / 2 - extra_h..=VIEW_H / 2 + extra_h {
            for dx in -VIEW_W / 2 - extra_w..=VIEW_W / 2 + extra_w {
                let cc = coarse_cell(px + dx, py + dy);
                set.insert(cc);
            }
        }
    }

    fn check_biome_change(&mut self) {
        // Non-surface dimensions don't use the biome system; show the dim
        // name in the popup once on entry.
        if self.world.dim != crate::world::Dimension::Surface {
            let label = self.world.dim.label();
            if self.current_location.as_deref() != Some(label) {
                self.current_location = Some(label.to_string());
                self.biome_popup_ticks = 60;
                self.narrator.say(format!("Entered: {label}"));
            }
            return;
        }
        let b = biome_at(self.player.x, self.player.y, self.world.seed);
        self.current_biome = Some(b);
        let label = crate::world::location_name_at(self.player.x, self.player.y, self.world.seed)
            .unwrap_or_else(|| b.label().to_string());
        if self.current_location.as_deref() != Some(label.as_str()) {
            self.current_location = Some(label.clone());
            self.biome_popup_ticks = 60; // 3s at 20fps
            self.narrator.say(format!("Entered: {label}"));
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let _frame_scope = crate::perf::Scope::new("render.total");
        let term = frame.area();
        if term.width < MIN_W || term.height < MIN_H {
            render_too_small(frame, term);
            return;
        }
        let anim_tick = self.anim_tick;
        let caught_snapshot = self.caught.clone();
        let caught_at_snapshot = self.caught_at.clone();
        let caught_context_snapshot = self.caught_context.clone();
        // Perf overlay: keep rendering the world underneath so the per-cell
        // instrumentation actually measures real work while the menu is up.
        // We swap to Overworld for the main match, then restore + draw the
        // small perf panel on top after everything else.
        let perf_overlay = matches!(self.scene, Scene::Perf);
        let saved_scene = if perf_overlay {
            Some(std::mem::replace(&mut self.scene, Scene::Overworld))
        } else {
            None
        };
        // Menus are popups over the live world: draw the world first.
        popup::reset();
        preview::reset();
        MAP_RECT.with(|m| m.set(None));
        self.pop.track(&self.scene);
        if self.popup_scene() {
            self.render_world_layer(frame);
        }
        let school_earned = self.skill_points_earned();
        match &mut self.scene {
            Scene::Overworld => self.render_world_layer(frame),
            Scene::RodShop { cursor } => render_rod_shop(
                frame,
                *cursor,
                self.player.rods.max_owned,
                self.player.rods.equipped,
                self.player.valu,
            ),
            Scene::FishingSchool { cursor, tab } => {
                let earned = school_earned;
                let available = earned.saturating_sub(self.skill_tree.spent);
                render_skill_tree(
                    frame,
                    *cursor,
                    *tab,
                    &self.skill_tree,
                    earned,
                    available,
                    self.skill_flash.as_ref().map(|(id, t)| (id.as_str(), *t)),
                    anim_tick,
                )
            }
            Scene::Fishing(g) => {
                // fishing scene gets the whole frame; log is hidden during reel
                g.render(frame, viewport(frame), anim_tick);
            }
            Scene::Boss(b) => {
                b.render(frame, viewport(frame));
            }
            Scene::Fishdex(d) => {
                let unique = caught_snapshot.iter().filter(|c| **c).count() as u32;
                let blurb = match FISHDEX_MILES.iter().find(|m| unique < m.threshold) {
                    Some(m) => format!(
                        "  next: {} @ {} ({}/{})",
                        m.label, m.threshold, unique, m.threshold
                    ),
                    None => "  all milestones earned".to_string(),
                };
                d.render(
                    frame,
                    &caught_snapshot,
                    &caught_at_snapshot,
                    &caught_context_snapshot,
                    &self.mastery,
                    &blurb,
                    &self.challenge_progress,
                    &self.challenge_done,
                    self.bounty.as_ref(),
                );
            }
            Scene::NamePrompt(buf) => render_name_prompt(frame, buf),
            Scene::Dialogue { .. } => {}
            Scene::Notes(buf) => render_notes(frame, buf),
            Scene::Pack(_) => {}
            Scene::Help(topic) => render_help(frame, *topic, self.pop.scroll),
            Scene::Stats => render_stats(
                frame,
                &self.player.name,
                self.player.valu,
                self.lifetime_valu,
                self.caught.iter().filter(|c| **c).count(),
                fishlist::fish().len(),
                self.player.inventory.len(),
                self.player.items.len(),
                self.quest_done.len(),
                self.total_play_secs(),
                &self.stats,
                &self.skills,
                &self.buffs,
                &self.player.gear,
                self.player.ingots.values().sum::<u32>(),
                self.fish_sold_today,
                self.fishmonger_daily_cap(),
                self.ore_sold_today,
                self.blacksmith_daily_cap(),
                self.recipe_discovered.iter().filter(|d| **d).count(),
                self.cooking_mastery.iter().filter(|m| **m >= 5).count(),
                crate::cooking::RECIPES.len(),
                self.player.wood,
                self.player.hull_tier,
                self.player.biofuel,
                self.player.crew_hunger,
                self.skill_tree.available(
                    self.skills.fishing_level(),
                    self.achievements.points_granted
                        + self.daily_bonus_points
                        + self.challenge_bonus_points,
                    self.mastery_milestones,
                    self.skills.encyclopedia_level(),
                    self.skills.cooking_level(),
                    self.skills.mining_level(),
                    self.skills.woodcutting_level(),
                    self.skills.blacksmithing_level(),
                ),
                crate::skill_tree::SkillTree::earned(
                    self.skills.fishing_level(),
                    self.achievements.points_granted
                        + self.daily_bonus_points
                        + self.challenge_bonus_points,
                    self.mastery_milestones,
                    self.skills.encyclopedia_level(),
                    self.skills.cooking_level(),
                    self.skills.mining_level(),
                    self.skills.woodcutting_level(),
                    self.skills.blacksmithing_level(),
                ),
                self.pop.scroll,
            ),
            Scene::Settings => render_settings(frame, self.settings_cursor, &self.settings),
            Scene::Quests { cursor } => render_quests(
                frame,
                *cursor,
                &self.quest_progress,
                &self.quest_done,
                self.pinned_quest.as_deref(),
                self.daily_progress,
                self.daily_completed,
                self.bounty.as_ref(),
            ),
            Scene::Map { cam } => {
                let empty = std::collections::HashSet::new();
                let set = self.seen_cells.get(&self.world.dim).unwrap_or(&empty);
                render_map(frame, &self.world, *cam, set);
            }
            Scene::Debug { cursor } => render_debug_console(
                frame,
                *cursor,
                self.player.valu,
                self.world.dim,
                &self.stats,
                &self.skills,
                &self.buffs,
                (self.player.x, self.player.y),
                &self.jump,
                crate::gametime::hour_of_day(self.total_play_secs()),
            ),
            Scene::LootPool { cursor } => {
                render_loot_pool(frame, *cursor, self.current_pool_override.as_deref())
            }
            Scene::Fishmonger { cursor, step } => {
                let cursor = *cursor;
                // own the step shape so we can drop the &mut self.scene
                // borrow before calling self.fishmonger_listing(&self)
                let step_snap: FishmongerStep = match step {
                    FishmongerStep::PickFish => FishmongerStep::PickFish,
                    FishmongerStep::PickQuantity { picked, max } => FishmongerStep::PickQuantity {
                        picked: picked.clone(),
                        max: *max,
                    },
                    FishmongerStep::EnterQuantity { picked, max, buf } => {
                        FishmongerStep::EnterQuantity {
                            picked: picked.clone(),
                            max: *max,
                            buf: buf.clone(),
                        }
                    }
                    FishmongerStep::Confirm { picked, qty, total } => FishmongerStep::Confirm {
                        picked: picked.clone(),
                        qty: *qty,
                        total: *total,
                    },
                };
                let listing = self.fishmonger_listing();
                render_fishmonger(frame, cursor, &step_snap, &listing, self.player.valu);
            }
            Scene::Mining(m) => render_mining(frame, m),
            Scene::Smelt { .. }
            | Scene::Forge { .. }
            | Scene::Blacksmith { .. }
            | Scene::SellGear { .. } => {
                // Handled below: these renderers need read access to
                // `self` for inventory/skill data which the `&mut self.scene`
                // borrow above forbids.
            }
            Scene::TackleShop { slot_idx, cursor } => {
                render_tackle_shop(
                    frame,
                    *slot_idx,
                    *cursor,
                    &self.player.tackle,
                    self.player.valu,
                );
            }
            Scene::CropStore { town, cursor } => {
                let (town, cursor) = (*town, *cursor);
                farms::render_crop_store(frame, self, town, cursor);
            }
            Scene::BaitShop { cursor, from } => {
                let (cursor, from) = (*cursor, *from);
                let rows = self.bait_rows(from);
                let who = from.map(|_| crate::wayfarer::Kind::Merchant.npc().name.as_str());
                render_bait_shop(frame, cursor, &rows, who, &self.player.bait, self.player.valu);
            }
            Scene::Shipwright { cursor } => {
                render_shipwright(
                    frame,
                    *cursor,
                    self.player.hull_tier,
                    self.player.valu,
                    self.player.wood,
                );
            }
            Scene::Chopping(c) => {
                render_chopping(frame, c, self.anim_tick);
            }
            Scene::Achievements { .. } => {
                // Handled below to side-step the &mut self.scene borrow that
                // prevents reading other fields of self.
            }
            Scene::BugCatch(b) => render_bug_catch(frame, b, self.anim_tick),
            Scene::Scales { cursor } => {
                render_scales(frame, *cursor, self.scales, &self.scales_spent)
            }
            Scene::LureBench { cursor } => {
                render_lure_bench(frame, *cursor, &self.player.bait, self.player.valu)
            }
            Scene::Perf => {
                // Never hit: we swap to Overworld above so the world keeps
                // rendering, then draw the perf panel as an overlay at the
                // bottom of this function.
            }
        }
        if let Some(s) = saved_scene {
            self.scene = s;
        }
        // camp hook: menu and minigame strips over the world.
        if matches!(self.scene, Scene::Overworld) {
            self.render_camp(frame, term);
        }

        // The object menu, beside the pointer, kept on screen.
        if matches!(self.scene, Scene::Overworld) {
            if let Some(m) = self.menu.as_mut() {
                let wide = m
                    .items
                    .iter()
                    .map(|a| a.label().len())
                    .max()
                    .unwrap_or(0)
                    .max(m.title.len() + 4) as u16
                    + 4;
                let tall = m.items.len() as u16 + 2;
                let x = (m.at.0 + 1).min(term.width.saturating_sub(wide));
                let y = m.at.1.min(term.height.saturating_sub(tall));
                let rect = Rect::new(x, y, wide.min(term.width), tall.min(term.height));
                m.rect = Some(rect);
                frame.render_widget(Clear, rect);
                let block = crate::theme::popup(m.title.clone());
                let inner = block.inner(rect);
                frame.render_widget(block, rect);
                let lines: Vec<ratatui::text::Line> = m
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        let st = if i == m.sel { crate::theme::sel_row() } else { crate::theme::row_style(i, false) };
                        ratatui::text::Line::styled(format!(" {:<w$}", a.label(), w = inner.width as usize - 1), st)
                    })
                    .collect();
                frame.render_widget(Paragraph::new(lines), inner);
            }
        }

        if matches!(self.scene, Scene::Pack(_)) {
            self.render_pack(frame);
        }
        if matches!(self.scene, Scene::Dialogue { .. }) {
            self.render_talk(frame);
        }
        if let Scene::SellGear { cursor } = &self.scene {
            let cursor = *cursor;
            let owned = self.player.gear.owned.clone();
            let equipped: std::collections::HashSet<String> = crate::gear::Slot::ALL
                .iter()
                .filter_map(|s| self.player.gear.equipped(*s).map(|x| x.to_string()))
                .collect();
            let mult = self.buffs.price_mult() * self.skill_tree.valu_mult() * self.tal_mult(crate::effects::Stat::SellValue);
            render_sell_gear(
                frame,
                cursor,
                &owned,
                &equipped,
                mult,
                self.ore_sold_today,
                self.blacksmith_daily_cap(),
            );
        }
        if let Scene::Blacksmith { cursor } = &self.scene {
            render_blacksmith_menu(
                frame,
                *cursor,
                self.smeltable_ores().len(),
                self.forgeable_gear().len(),
                self.player
                    .items
                    .iter()
                    .filter(|it| matches!(it.category, crate::item::Category::Mineral))
                    .count() as u32,
                self.player.ingots.values().sum::<u32>(),
                self.ore_sold_today,
                self.blacksmith_daily_cap(),
            );
        }
        if let Scene::Smelt { cursor, typed } = &self.scene {
            let typed = typed.clone();
            let cursor = *cursor;
            render_smelt(
                frame,
                cursor,
                &typed,
                self.smeltable_ores(),
                &self.player.ingots,
            );
        }
        if let Scene::Forge { cursor, typed } = &self.scene {
            let typed = typed.clone();
            let cursor = *cursor;
            render_forge(
                frame,
                cursor,
                &typed,
                self.forgeable_gear(),
                &self.player.ingots,
                self.player.valu,
                self.skills.blacksmithing_level(),
            );
        }

        if let Scene::Achievements { cursor } = self.scene {
            let snap = crate::achievements::Snapshot {
                catch_total: self.stats.fish_caught,
                casts: self.stats.casts,
                steps: self.stats.steps,
                valu_earned: self.stats.valu_earned,
                fish_sold: self.stats.fish_sold,
                unique_species: self.caught.iter().filter(|c| **c).count() as u32,
                mastery_total: self.mastery_milestones,
                rod_tier: self.player.rods.max_owned,
                mining_level: self.skills.mining_level(),
                fishing_level: self.skills.fishing_level(),
                play_hours: self.total_play_secs() / 3600,
                has_pickaxe: self.player.has_pickaxe,
                has_boat: self.player.has_boat,
                visited_mines: self.visited_mines,
                visited_atlantis: self.visited_atlantis,
                visited_inferno: self.visited_inferno,
                recipes_cooked: self.cooking_mastery.iter().map(|&m| m as u64).sum(),
                recipes_mastered: self.cooking_mastery.iter().filter(|&&m| m >= 5).count() as u32,
                recipes_discovered: self.recipe_discovered.iter().filter(|d| **d).count() as u32,
                wood_chopped: self.stats.wood_chopped,
                trees_felled: self.stats.trees_felled,
                encyclopedia_level: self.skills.encyclopedia_level(),
                cooking_level: self.skills.cooking_level(),
                woodcutting_level: self.skills.woodcutting_level(),
                hull_tier: self.player.hull_tier,
                max_catch_streak: self.stats.max_catch_streak,
                shiny_catches: self.stats.shiny_catches,
                fossils_caught: self.stats.fossils_caught,
                fossils_unearthed: self.stats.fossils_unearthed,
                already_unlocked: &self.achievements.unlocked,
            };
            render_achievements(frame, cursor, &snap, &self.achievements);
        }

        if matches!(self.scene, Scene::NamePrompt(_)) {
            return;
        }

        let full = viewport(frame);
        let effective_h = full.height;
        // The log/valu HUD belongs on the Overworld and inside houses
        // (so the player can read inspect output). Every other scene is a
        // full-screen menu and shouldn't have the log slab on it. Perf is
        // a transparent overlay over the live overworld, so treat it like
        // Overworld here · the player needs to see the full HUD beneath.
        let in_modal = !matches!(
            self.scene,
            Scene::Overworld | Scene::Perf
        );
        if in_modal {
            render_cmdline(frame, status_area(frame), &self.mode, None);
            if let Mode::Command(buf) = &self.mode {
                render_palette(frame, buf);
            }
            return;
        }

        let valu_str = format_valu(self.player.valu);
        let valu_w = (valu_str.len() as u16 + 4).max(14).min(full.width);
        let valu_h = 3u16.min(effective_h);
        let mut valu_w_taken = 0u16;
        if valu_w >= 8 && valu_h >= 3 {
            let valu_area = Rect {
                x: full.x + full.width - valu_w,
                y: full.y + effective_h - valu_h,
                width: valu_w,
                height: valu_h,
            };
            render_valu(
                frame,
                valu_area,
                &valu_str,
                self.valu_flash.intensity(),
                self.valu_flash_gain,
                self.anim_tick,
            );
            valu_w_taken = valu_w;
        }

        let log_w = 42u16.min(full.width.saturating_sub(valu_w_taken));
        let log_h = self.settings.log_lines.clamp(5, 15).min(effective_h);
        if log_w > 4 && log_h > 2 {
            let log_area = Rect {
                x: full.x,
                y: full.y + effective_h - log_h,
                width: log_w,
                height: log_h,
            };
            self.narrator.render(frame, log_area);
        }

        // Stamina bar: 1-row strip just above the log, spanning the same
        // horizontal slice. Always visible in the overworld and indoors.
        let stam_h = 1u16;
        if log_w > 4 && effective_h > log_h + stam_h {
            let stam_area = Rect {
                x: full.x,
                y: full.y + effective_h - log_h - stam_h,
                width: log_w,
                height: stam_h,
            };
            render_stamina_bar(
                frame,
                stam_area,
                self.stamina,
                self.stamina_max(),
                self.stamina_trail,
                self.anim_tick,
            );
        }

        // Boat HUD strip: shows hull tier, crew hunger, biofuel. Only
        // rendered while aboard so land play stays uncluttered.
        let boat_h = 1u16;
        if self.player.on_boat && log_w > 4 && effective_h > log_h + stam_h + boat_h {
            let boat_area = Rect {
                x: full.x,
                y: full.y + effective_h - log_h - stam_h - boat_h,
                width: log_w,
                height: boat_h,
            };
            // Surface-only: surface a current/max-depth pair so the player
            // can see how close the hull is to its gate. Off-surface we
            // just show 0/0 (depth isn't meaningful in the Mines etc.).
            let (cur_depth, max_depth) =
                if matches!(self.world.dim, crate::world::Dimension::Surface) {
                    (
                        ocean_depth_at(&self.world, self.player.x, self.player.y),
                        crate::player::ocean_depth_max(self.player.hull_tier),
                    )
                } else {
                    (0, 0)
                };
            render_boat_hud(
                frame,
                boat_area,
                self.player.hull_tier,
                self.player.crew_hunger,
                self.player.biofuel,
                self.player.wood,
                cur_depth,
                max_depth,
            );
        }

        {
            let cmd_area = status_area(frame);
            let biome_now = self.current_biome.map(|b| b.label()).unwrap_or("");
            render_cmdline(
                frame,
                cmd_area,
                &self.mode,
                Some(format!(
                    "{}{}{}, {} ",
                    biome_now,
                    if biome_now.is_empty() {
                        ""
                    } else {
                        "  \u{00b7}  "
                    },
                    self.player.x,
                    self.player.y
                )),
            );
        }

        if self.biome_popup_ticks > 0 {
            if let Some(ref name) = self.current_location {
                render_location_popup(frame, name);
            }
        }

        if !self.banners.is_empty() {
            render_banners(frame, &self.banners, self.anim_tick);
        }

        if let Some(id) = self.pinned_quest.as_deref() {
            if let Some(q) = quest::quests().iter().find(|q| q.id == id) {
                if !self.quest_done.contains(&q.id) {
                    let progress = self.quest_progress.get(&q.id).copied().unwrap_or(0);
                    render_pinned_task(frame, q, progress);
                }
            }
        }
        if self.stats.catch_streak > 0 {
            render_streak_chip(frame, self.stats.catch_streak, self.stats.max_catch_streak);
        }
        if matches!(self.scene, Scene::Overworld) && self.menu.is_none() && !self.popup_open() {
            let area = viewport(frame);
            self.testlist.render(frame, area, HUD_RAIL_H + 4);
        }
        // Perf overlay · drawn last so it sits above world + HUD without
        // pausing them. The world view above re-ran with all its scopes,
        // so the numbers reflect real ongoing render cost.
        if matches!(self.scene, Scene::Perf) {
            render_perf_overlay(frame);
        }
        if let Mode::Command(buf) = &self.mode {
            render_palette(frame, buf);
        }
    }
}

fn quest_title(id: &str) -> Option<&'static str> {
    quest::quests()
        .iter()
        .find(|q| q.id == id)
        .map(|q| q.title.as_str())
}

fn active_quest_ids(done: &[String]) -> Vec<String> {
    quest::quests()
        .iter()
        .filter(|q| !done.contains(&q.id))
        .map(|q| q.id.clone())
        .collect()
}

/// Spawn a worker thread that drains autosave snapshots and writes them
/// to disk. Coalesces: if multiple snapshots are pending, only the newest
/// is written. Thread exits cleanly when the sender (App) is dropped.
/// Spin a background thread that pre-warms the global world cache around
/// the origin so the player's first few thousand cell views hit cache.
/// Non-blocking · the game starts immediately and progressively speeds up
/// as the warm completes.
fn kick_off_pregen(seed: u32) {
    std::thread::spawn(move || {
        let w = crate::world::World::new(seed);
        let _sp = crate::spike::scope("pregen 1000x1000", 0.0);
        w.pregen_square(500);
    });
}

fn spawn_autosaver() -> mpsc::Sender<SaveData> {
    let (tx, rx) = mpsc::channel::<SaveData>();
    std::thread::spawn(move || {
        while let Ok(mut latest) = rx.recv() {
            // coalesce additional pending snapshots
            while let Ok(d) = rx.try_recv() {
                latest = d;
            }
            let _ = save::save_to_disk(&latest);
        }
    });
    tx
}

fn save_hash(data: &SaveData) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;
    let bytes = serde_json::to_vec(data).unwrap_or_default();
    let mut h = DefaultHasher::new();
    h.write(&bytes);
    h.finish()
}

pub const MAP_CELL_W: i32 = 8;
pub const MAP_CELL_H: i32 = 4;

pub fn coarse_cell(x: i32, y: i32) -> (i32, i32) {
    (x.div_euclid(MAP_CELL_W), y.div_euclid(MAP_CELL_H))
}

thread_local! {
    /// The map popup's inner cell rect this frame, where the relief goes.
    static MAP_RECT: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
}

/// The relief map's cell rect, if the map was drawn last frame.
pub fn map_rect() -> Option<Rect> {
    MAP_RECT.with(|m| m.get())
}

/// The map popup: a kitty surface the render thread fills with the
/// relief (`iso::relief`), and town names laid over it as text.
fn render_map(
    frame: &mut Frame,
    world: &World,
    cam: crate::iso::relief::MapCam,
    seen: &std::collections::HashSet<(i32, i32)>,
) {
    use crate::iso::relief;
    let area = popup::open(frame, u16::MAX, u16::MAX);
    let block = crate::theme::screen(
        format!("map  1:{}", cam.step()),
        "hjkl pan  ·  +/- zoom  ·  [ ] turn  ·  t/g tilt  ·  c centre  ·  q close",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    MAP_RECT.with(|m| m.set(Some(inner)));
    let buf = frame.buffer_mut();
    for y in inner.top()..inner.bottom() {
        for x in inner.left()..inner.right() {
            buf[(x, y)].set_char(' ').set_style(Style::default().bg(crate::kitty::SENTINEL));
        }
    }
    if world.dim != crate::world::Dimension::Surface {
        return;
    }
    // Town names, over each seen town's marker.
    let (cw, ch) = crate::kitty::cell_px();
    let (pw, ph) = (inner.width as i32 * cw, inner.height as i32 * ch);
    let span = relief::GRID * cam.step();
    let (fx, fy) = (cam.focus.0 as i32, cam.focus.1 as i32);
    let mut towns: Vec<((i32, i32), String)> =
        crate::world::villages_in_rect(fx - span / 2, fy - span / 2, fx + span / 2, fy + span / 2, world.seed)
            .into_iter()
            .map(|v| ((v.ax, v.ay), crate::world::village_name(v.hash)))
            .collect();
    towns.push((relief::home_centre(), "Home".to_string()));
    let style = Style::default().fg(crate::theme::TEXT).bg(Color::Rgb(14, 16, 22)).add_modifier(Modifier::BOLD);
    for (at, name) in towns {
        if !seen.contains(&coarse_cell(at.0, at.1)) {
            continue;
        }
        let Some((sx, sy)) = relief::label_px(&cam, pw, ph, world, seen, at, relief::TOWN_LIFT) else {
            continue;
        };
        let lw = name.chars().count() as i32;
        let (cx, cy) = ((sx / cw as f32) as i32 - lw / 2, (sy / ch as f32) as i32 - 1);
        if cy < 0 || cy >= inner.height as i32 || cx < 0 || cx + lw > inner.width as i32 {
            continue;
        }
        buf.set_string(inner.x + cx as u16, inner.y + cy as u16, name, style);
    }
}

/// Small chip pinned to the top-right of the viewport showing the current
/// catch streak. Sits one row below the weather/HUD panel so it stops
/// covering the season/time/date lines.
/// Rows the almanac chip occupies inside the world block (5 content rows
/// plus its rounded border). Anything else parked on the top-right rail
/// offsets by this so the panels stack instead of colliding.
const HUD_RAIL_H: u16 = 7;

fn render_streak_chip(frame: &mut Frame, current: u64, best: u64) {
    let area = viewport(frame);
    let body = if best > current {
        format!(" {current}  (best {best}) ")
    } else {
        format!(" {current} ")
    };
    let w = ((body.len() as u16 + 5).max(14)).min(area.width);
    let h = 3u16.min(area.height);
    if w < 6 || h < 3 {
        return;
    }
    // The almanac chip is 5 content rows inside a border, drawn from the
    // world block's inner origin · it covers viewport rows 1..=7. Park the
    // streak directly under it, sharing the same 1-column right inset so
    // the two read as one stacked rail.
    let y_off = HUD_RAIL_H + 1;
    if area.height <= y_off + h {
        return;
    }
    let rect = Rect {
        x: area.x + area.width.saturating_sub(w + 1),
        y: area.y + y_off,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, rect);
    // Low-sat fiery orange · close to a banked-coal tone, not a saturated
    // alert orange. Stands out from the cyan/yellow borders used elsewhere.
    let fire = Color::Rgb(224, 140, 70);
    let block = crate::theme::frame()
        .border_style(Style::default().fg(crate::theme::mix(fire, crate::theme::BG, 0.55)))
        .title(ratatui::text::Line::from(vec![
            ratatui::text::Span::raw(" "),
            ratatui::text::Span::styled(
                " streak ",
                Style::default().fg(fire).bg(crate::theme::BG_HEAD),
            ),
            ratatui::text::Span::raw(" "),
        ]));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let line = ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            "\u{25b8}\u{25b8} ",
            Style::default().fg(crate::theme::mix(fire, crate::theme::BG_PANEL, 0.45)),
        ),
        ratatui::text::Span::styled(body, Style::default().fg(fire).add_modifier(Modifier::BOLD)),
    ]);
    frame.render_widget(Paragraph::new(vec![line]), inner);
}

fn render_pinned_task(frame: &mut Frame, q: &quest::QuestDef, progress: u32) {
    let area = viewport(frame);
    let title_line = format!(" {} ", q.title);
    let progress_line = format!(" {}/{} ", progress, q.objective.count);
    let w = (title_line.len().max(progress_line.len()) as u16 + 2).min(area.width);
    let h = 4u16.min(area.height);
    if w < 6 || h < 4 {
        return;
    }
    let rect = Rect {
        x: area.x,
        y: area.y,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, rect);
    let block = crate::theme::screen("task", "");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let lines = vec![
        ratatui::text::Line::from(ratatui::text::Span::styled(
            title_line,
            Style::default()
                .fg(crate::theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )),
        ratatui::text::Line::from(ratatui::text::Span::styled(
            progress_line,
            Style::default().fg(Color::LightYellow),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_quests(
    frame: &mut Frame,
    cursor: usize,
    progress: &HashMap<String, u32>,
    done: &[String],
    pinned: Option<&str>,
    daily_progress: u32,
    daily_completed: bool,
    bounty: Option<&crate::procedural_quests::ProceduralQuest>,
) {
    use crate::theme;
    use ratatui::layout::{Constraint, Direction, Layout};
    use ratatui::text::{Line, Span};
    let area = popup::open(frame, 112, 36);
    let block = theme::screen("tasks", "j/k move  ·  p pin  ·  b bounty  ·  q close");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 40 || inner.height < 10 {
        return;
    }

    // Top strip: today's daily and the rolling bounty, side by side as
    // cards. Below: the quest log as a scrolling list with the selected
    // entry expanded in its own pane, so descriptions stop wrapping into
    // an undifferentiated wall of text.
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(4), Constraint::Min(5)])
        .split(inner);
    let cards = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[0]);

    // ---- daily card
    let daily_body: Vec<Line> = match crate::daily::today_def() {
        Some(def) => {
            let frac = (daily_progress as f32 / def.count.max(1) as f32).clamp(0.0, 1.0);
            let mut head = vec![Span::styled(
                def.title.clone(),
                Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
            )];
            if daily_completed {
                head.push(Span::styled(
                    "   done",
                    Style::default().fg(theme::GREEN),
                ));
            }
            let mut meter = theme::meter(frac, 16, theme::gauge_color(frac));
            meter.push(Span::styled(
                format!("  {}/{}", daily_progress, def.count),
                Style::default().fg(theme::DIM),
            ));
            meter.push(Span::styled(
                format!("   +{}$V  +{}sp", def.reward_valu, def.reward_points),
                Style::default().fg(theme::MUTE),
            ));
            vec![Line::from(head), Line::from(meter)]
        }
        None => vec![Line::from(Span::styled(
            "nothing today",
            Style::default().fg(theme::MUTE),
        ))],
    };
    frame.render_widget(
        Paragraph::new(daily_body)
            .block(theme::panel("today").padding(ratatui::widgets::Padding::horizontal(1))),
        cards[0],
    );

    // ---- bounty card
    let bounty_body: Vec<Line> = match bounty {
        Some(b) => {
            let frac = (b.progress as f32 / b.count.max(1) as f32).clamp(0.0, 1.0);
            let mut meter = theme::meter(frac, 16, theme::gauge_color(frac));
            meter.push(Span::styled(
                format!("  {}/{}", b.progress, b.count),
                Style::default().fg(theme::DIM),
            ));
            meter.push(Span::styled(
                format!("   +{}$V  +{}sp", b.reward_valu, b.reward_points),
                Style::default().fg(theme::MUTE),
            ));
            vec![
                Line::from(Span::styled(
                    b.title(),
                    Style::default().fg(theme::ORANGE).add_modifier(Modifier::BOLD),
                )),
                Line::from(meter),
            ]
        }
        None => vec![
            Line::from(Span::styled(
                "no bounty posted",
                Style::default().fg(theme::MUTE),
            )),
            Line::from(Span::styled(
                "press b to roll one",
                Style::default().fg(theme::MUTE),
            )),
        ],
    };
    frame.render_widget(
        Paragraph::new(bounty_body)
            .block(theme::panel("bounty").padding(ratatui::widgets::Padding::horizontal(1))),
        cards[1],
    );

    // ---- quest log
    let split = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(rows[1]);

    let active: Vec<&quest::QuestDef> = quest::quests()
        .iter()
        .filter(|q| !done.contains(&q.id))
        .collect();
    let done_n = quest::quests().len() - active.len();

    let list_block = theme::panel(format!("open  ({} left)", active.len()));
    let list_inner = list_block.inner(split[0]);
    frame.render_widget(list_block, split[0]);

    let view_h = list_inner.height as usize;
    let first = cursor.saturating_sub(view_h.saturating_sub(1) / 2).min(
        active.len().saturating_sub(view_h),
    );
    let name_w = (list_inner.width as usize).saturating_sub(20).max(8);
    let mut list_lines: Vec<Line> = Vec::with_capacity(view_h);
    for (i, q) in active.iter().enumerate().skip(first).take(view_h) {
        let cur = progress.get(&q.id).copied().unwrap_or(0);
        let frac = (cur as f32 / q.objective.count.max(1) as f32).clamp(0.0, 1.0);
        let selected = i == cursor;
        let base = theme::row_style(i, selected);
        let pin = if pinned == Some(q.id.as_str()) {
            Span::styled("\u{25c9}", Style::default().fg(theme::GOLD).bg(base.bg.unwrap_or(theme::BG_PANEL)))
        } else {
            Span::styled(" ", base)
        };
        let mut name = q.title.clone();
        if name.chars().count() > name_w {
            name = name.chars().take(name_w.saturating_sub(1)).collect::<String>() + "\u{2026}";
        }
        let mut spans = vec![
            theme::cursor_span(selected),
            pin,
            Span::styled(
                format!(" {:<w$} ", name, w = name_w),
                base.fg(if selected { Color::Rgb(235, 243, 250) } else { theme::TEXT }),
            ),
        ];
        spans.extend(theme::meter_on(
            frac,
            8,
            theme::gauge_color(frac),
            base.bg.unwrap_or(theme::BG_PANEL),
        ));
        spans.push(Span::styled(
            format!(" {:>3}/{:<3}", cur.min(999), q.objective.count.min(999)),
            base.fg(theme::DIM),
        ));
        list_lines.push(Line::from(spans));
    }
    if active.is_empty() {
        list_lines.push(Line::from(Span::styled(
            "  every task done.",
            Style::default().fg(theme::MUTE),
        )));
    }
    frame.render_widget(Paragraph::new(list_lines), list_inner);

    // ---- detail pane for the highlighted quest
    let detail_block =
        theme::panel("brief").padding(ratatui::widgets::Padding::horizontal(1));
    let detail_inner = detail_block.inner(split[1]);
    frame.render_widget(detail_block, split[1]);
    let mut detail: Vec<Line> = Vec::new();
    if let Some(q) = active.get(cursor) {
        let cur = progress.get(&q.id).copied().unwrap_or(0);
        let frac = (cur as f32 / q.objective.count.max(1) as f32).clamp(0.0, 1.0);
        detail.push(Line::from(Span::styled(
            q.title.clone(),
            Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
        )));
        detail.push(Line::from(""));
        let mut m = theme::meter(frac, 24, theme::gauge_color(frac));
        m.push(Span::styled(
            format!("  {}/{}", cur, q.objective.count),
            Style::default().fg(theme::DIM),
        ));
        detail.push(Line::from(m));
        detail.push(Line::from(""));
        detail.push(Line::from(Span::styled(
            q.description.clone(),
            Style::default().fg(theme::TEXT),
        )));
        if pinned == Some(q.id.as_str()) {
            detail.push(Line::from(""));
            detail.push(Line::from(Span::styled(
                "\u{25c9} pinned to the overworld",
                Style::default().fg(theme::GOLD),
            )));
        }
    }
    detail.push(Line::from(""));
    detail.push(Line::from(Span::styled(
        format!("{done_n} completed"),
        Style::default().fg(theme::MUTE),
    )));
    frame.render_widget(
        Paragraph::new(detail).wrap(ratatui::widgets::Wrap { trim: false }),
        detail_inner,
    );
}

fn render_rod_shop(frame: &mut Frame, cursor: u32, owned: u32, equipped: u32, valu: u64) {
    use crate::rod::rods;
    use ratatui::text::{Line, Span};
    let area = popup::open(frame, 112, popup::tall(rods().len(), 3).min(34));
    let block = crate::theme::screen(
        format!("rod shop  ·  {owned} owned  ·  #{equipped} equipped  ·  {valu}$V"),
        "j/k browse  ·  enter buy  ·  e equip  ·  q close",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (list, card) = preview::split(inner);

    let price_label = |tier: u32, p: u64| match tier {
        201 => "1M$V + THE FISH".to_string(),
        202 => "THE PANTHEON".to_string(),
        _ => format!("{p}$V"),
    };
    let status = |tier: u32, price: u64| -> (&'static str, Color) {
        if tier == equipped {
            ("EQUIPPED", crate::theme::GREEN)
        } else if tier <= owned {
            ("OWNED", Color::Green)
        } else if tier == owned + 1 && valu >= price {
            ("BUY", crate::theme::GOLD)
        } else if tier == owned + 1 {
            ("SHORT", crate::theme::RED)
        } else {
            ("LOCKED", crate::theme::MUTE)
        }
    };
    let name_w = (list.width as usize).saturating_sub(9 + 6 + 16).clamp(8, 30);
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        format!(" {:<8} {:>4}  {:<name_w$} {:>14} ", "", "tier", "rod", "price"),
        Style::default().fg(crate::theme::DIM).bg(crate::theme::BG_HEAD).add_modifier(Modifier::BOLD),
    ))];
    let visible = (list.height as usize).saturating_sub(1);
    let total = rods().len();
    let start = popup::scroll_for(cursor as usize, total, visible);
    for i in start..(start + visible).min(total) {
        let rod = &rods()[i];
        let sel = rod.tier == cursor + 1;
        let (tag, fg) = status(rod.tier, rod.price());
        let row = crate::theme::row_style(i, sel);
        let name: String = rod.name.chars().take(name_w).collect();
        lines.push(Line::from(vec![
            Span::styled(if sel { "\u{258c}" } else { " " }, row.fg(crate::theme::ACCENT)),
            Span::styled(format!("{tag:<8} "), row.fg(fg).add_modifier(Modifier::BOLD)),
            Span::styled(format!("#{:>3}  {name:<name_w$} ", rod.tier), if sel { row.add_modifier(Modifier::BOLD) } else { row }),
            Span::styled(format!("{:>14} ", price_label(rod.tier, rod.price())), row.fg(crate::theme::GOLD)),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), list);

    if let (Some(c), Some(rod)) = (card, rods().get(cursor as usize)) {
        let speed = |t: u32| 0.99f64.powi(t as i32) * 100.0;
        let (tag, fg) = status(rod.tier, rod.price());
        let mut body = vec![
            preview::stat("status", tag, fg),
            preview::stat("tier", format!("#{} of {}", rod.tier, total), crate::theme::TEXT),
            preview::versus("fish pace", (speed(rod.tier) * 10.0).round() / 10.0, (speed(equipped) * 10.0).round() / 10.0, "%", false),
            preview::versus("tier gap", rod.tier as f64, equipped as f64, "", true),
            preview::stat("price", price_label(rod.tier, rod.price()), crate::theme::GOLD),
        ];
        if rod.tier == owned + 1 && rod.tier <= 200 {
            let left = valu as i64 - rod.price() as i64;
            body.push(preview::stat(
                "after",
                if left >= 0 { format!("{left}$V left") } else { format!("{}$V short", -left) },
                if left >= 0 { crate::theme::TEXT } else { crate::theme::RED },
            ));
        }
        preview::card(frame, c, &rod.name, Some(preview::rod(rod.tier)), body);
    }
}

/// Render every active banner top-down, centered horizontally. Each
/// banner gets a bordered box sized to its content; the next banner
/// stacks immediately below the previous one so a burst of events all
/// stay visible at once.
fn render_banners(frame: &mut Frame, banners: &[Banner], tick: u64) {
    use crate::stats::level_to_xp;
    use crate::theme;
    let area = viewport(frame);
    let mut y = area.y + 1;
    for b in banners {
        // Each banner type gets a two-stop ramp; the text is painted with
        // a gradient sweeping along it so a discovery reads as an event
        // rather than another line of log.
        let (ramp_a, ramp_b, title) = match &b.kind {
            BannerKind::Discovery => (theme::GOLD, Color::Rgb(255, 236, 160), "new discovery"),
            BannerKind::Recipe => (theme::MAGENTA, Color::Rgb(240, 184, 255), "new recipe"),
            BannerKind::Achievement => (Color::Rgb(220, 180, 60), Color::Rgb(255, 228, 150), "achievement"),
            BannerKind::Xp { .. } => (theme::GREEN, Color::Rgb(190, 245, 180), "xp gained"),
        };
        let _ = &ramp_b;
        let h: u16 = match &b.kind {
            BannerKind::Xp { .. } => 4,
            _ => 3,
        };
        if y + h > area.y + area.height {
            break;
        }
        let inner_w_needed = (b.line.chars().count() as u16).saturating_add(2);
        let w = inner_w_needed
            .saturating_add(2)
            .clamp(20, area.width.saturating_sub(2));
        let x = area.x + area.width.saturating_sub(w) / 2;
        let rect = Rect {
            x,
            y,
            width: w,
            height: h,
        };
        frame.render_widget(Clear, rect);
        // Border breathes along the same ramp so the whole chip pulses.
        let glow = theme::pulse(tick, 34);
        let block = theme::panel(title).border_style(
            Style::default().fg(theme::mix(
                theme::mix(ramp_a, theme::BG, 0.45),
                ramp_b,
                glow * 0.55,
            )),
        );
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        match &b.kind {
            BannerKind::Xp {
                level, total_xp, ..
            } => {
                let cur_floor = level_to_xp(*level);
                let next = level_to_xp(level + 1);
                let span = (next - cur_floor).max(1);
                let progress = total_xp.saturating_sub(cur_floor);
                let bar_w = inner.width.saturating_sub(8) as usize;
                let frac = (progress as f32 / span as f32).clamp(0.0, 1.0);
                let mut meter = vec![ratatui::text::Span::raw(" ")];
                meter.extend(theme::meter(frac, bar_w, ramp_a));
                meter.push(ratatui::text::Span::styled(
                    format!("  Lv {level}"),
                    Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD),
                ));
                let lines = vec![
                    ratatui::text::Line::from(theme::gradient_sweep(
                        &b.line, ramp_a, ramp_b, Color::Rgb(255, 255, 255), tick, 0.5,
                    ))
                    .alignment(Alignment::Center),
                    ratatui::text::Line::from(meter),
                ];
                frame.render_widget(Paragraph::new(lines), inner);
            }
            _ => {
                let para = Paragraph::new(ratatui::text::Line::from(
                    theme::gradient_sweep(
                        &b.line, ramp_a, ramp_b, Color::Rgb(255, 255, 255), tick, 0.6,
                    ),
                ))
                .alignment(Alignment::Center);
                frame.render_widget(para, inner);
            }
        }
        y = y.saturating_add(h);
    }
}

fn render_location_popup(frame: &mut Frame, label: &str) {
    let area = viewport(frame);
    let w = (label.len() as u16 + 6).min(area.width);
    let h = 3u16.min(area.height);
    if w < 6 || h < 3 {
        return;
    }
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + 1;
    let popup = Rect {
        x,
        y,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, popup);
    let block = crate::theme::frame();
    let p = Paragraph::new(label)
        .style(
            Style::default()
                .fg(crate::theme::TEXT)
                .add_modifier(Modifier::BOLD),
        )
        .alignment(Alignment::Center)
        .block(block);
    frame.render_widget(p, popup);
}

// (weather visual overlay removed · HUD-only)
// ---- top-right HUD: date / time / weather ---------------------------

fn render_world_hud(
    frame: &mut Frame,
    inner: ratatui::layout::Rect,
    // Watch, weather glass, astrolabe: what the player can read.
    knows: [bool; 3],
    total_play_secs: u64,
    dim: crate::world::Dimension,
    biome: crate::world::Biome,
    seed: u32,
) {
    use crate::gametime;
    use crate::weather;
    let season = gametime::season(total_play_secs);
    let tod = gametime::time_of_day(total_play_secs);
    let day = gametime::day_of_month(total_play_secs);
    let month = gametime::month_of_year(total_play_secs) + 1;
    let yr = gametime::year(total_play_secs);
    let hour = gametime::hour_of_day(total_play_secs);
    let minute = gametime::minute_of_hour(total_play_secs);
    let game_day = gametime::game_days(total_play_secs);
    let w = weather::weather_for(game_day, dim, biome, seed);

    // Four aligned rows in a floating chip: glyph gutter, dim label,
    // bright value. Right-aligned labels keep the numbers in a column so
    // the HUD reads as a table rather than four ragged sentences.
    use ratatui::text::{Line, Span};
    fn hud_row(
        icon: char,
        icon_c: Color,
        label: &str,
        value: String,
        value_c: Color,
    ) -> Line<'static> {
        Line::from(vec![
            Span::styled(
                format!("{icon} "),
                Style::default().fg(icon_c).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<8}", label),
                Style::default().fg(crate::theme::DIM),
            ),
            Span::styled(
                value,
                Style::default().fg(value_c).add_modifier(Modifier::BOLD),
            ),
        ])
    }
    // Each row needs its instrument: a watch on the wrist for the time
    // and date, a weather glass in the bag for the weather, an astrolabe
    // in the bag for the season and moon. Without one the row says so.
    let [watch, glass, astro] = knows;
    let unknown = |label: &str| hud_row('?', crate::theme::MUTE, label, "unknown".into(), crate::theme::MUTE);
    let moon = crate::effects::Moon::of_day(day);
    let lines: Vec<Line> = vec![
        if astro {
            hud_row(
                season.icon(),
                season.color(),
                "season",
                season.label().to_string(),
                season.color(),
            )
        } else {
            unknown("season")
        },
        if astro {
            hud_row(moon.icon(), Color::Rgb(214, 206, 170), "moon", moon.label().to_string(), Color::Rgb(214, 206, 170))
        } else {
            unknown("moon")
        },
        if watch {
            hud_row(
                tod.icon(),
                tod.color(),
                "time",
                format!("{:02}:{:02}  {}", hour, minute, tod.label()),
                tod.color(),
            )
        } else {
            unknown("time")
        },
        if watch {
            hud_row(
                '\u{25cb}',
                crate::theme::MUTE,
                "date",
                format!("Y{yr}  M{month:02}  D{day:02}"),
                crate::theme::TEXT,
            )
        } else {
            unknown("date")
        },
        if glass {
            hud_row(
                w.icon(),
                w.value_color(),
                &w.category().to_lowercase(),
                w.value().to_string(),
                w.value_color(),
            )
        } else {
            unknown("weather")
        },
    ];
    let body_w = lines.iter().map(|l| l.width() as u16).max().unwrap_or(24);
    let panel_w = (body_w + 4).min(inner.width);
    let panel_h = (lines.len() as u16 + 2).min(inner.height);
    if panel_w < 10 || panel_h < 3 {
        return;
    }
    let rect = ratatui::layout::Rect {
        x: inner.x + inner.width.saturating_sub(panel_w + 1),
        y: inner.y,
        width: panel_w,
        height: panel_h,
    };
    use ratatui::widgets::{Clear, Paragraph};
    // Clear wipes each cell's style fully before drawing · otherwise the
    // HUD text inherits whatever modifiers (BOLD, etc.) the underlying
    // world cell had, so digits would flicker bold over tree/wall cells.
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines).block(
            crate::theme::popup("almanac").padding(ratatui::widgets::Padding::horizontal(1)),
        ),
        rect,
    );
}

// ---- Fishing School skill tree ----------------------------------------

/// Roman numeral for a tier row (1-based).
fn tier_numeral(t: u32) -> &'static str {
    const R: [&str; 10] = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    R.get(t as usize).copied().unwrap_or("+")
}

/// Ticks the unlock animation runs for.
const SKILL_FLASH_TICKS: f32 = 24.0;

#[allow(clippy::too_many_arguments)]
fn render_skill_tree(
    frame: &mut Frame,
    cursor: usize,
    tab: usize,
    tree: &crate::skill_tree::SkillTree,
    earned: u32,
    available: u32,
    flash: Option<(&str, u64)>,
    anim_tick: u64,
) {
    use crate::skill_art::{self as art, EdgeState, NodeState};
    use crate::skill_tree::{layout, nodes_in_tree, tier_gate, Blocker, TreeBranch};
    use ratatui::text::{Line, Span};
    use ratatui::widgets::{Paragraph, Wrap};

    let branches = TreeBranch::ALL;
    let tab = tab.min(branches.len() - 1);
    let branch = branches[tab];
    let tint = match tree_color(branch) {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [200, 200, 200],
    };
    let list = nodes_in_tree(branch);
    let seats = layout(branch);
    let cursor = if list.is_empty() { 0 } else { cursor.min(list.len() - 1) };
    let ntiers = seats.iter().map(|s| s.tier + 1).max().unwrap_or(1);
    let bspent = tree.branch_spent(branch);

    let area = popup::open(frame, 128, 44);
    let block = crate::theme::panel(" fishing school: skill tree ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 8 || inner.width < 40 {
        return;
    }

    // Header: branch tabs, then the purse of points.
    let mut tabs: Vec<Span> = vec![Span::raw(" ")];
    for (i, b) in branches.iter().enumerate() {
        let pts = tree.branch_spent(*b);
        let style = if i == tab {
            Style::default().fg(Color::Black).bg(tree_color(*b)).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(tree_color(*b))
        };
        tabs.push(Span::styled(format!(" {} {} {pts} ", i + 1, b.label()), style));
        tabs.push(Span::raw(" "));
    }
    let purse = Line::from(vec![
        Span::styled(" Skill points ", Style::default().fg(crate::theme::MUTE)),
        Span::styled(
            format!("{available}"),
            Style::default()
                .fg(if available > 0 { Color::LightYellow } else { crate::theme::MUTE })
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" to spend   {earned} earned, {} spent", tree.spent),
            Style::default().fg(crate::theme::MUTE),
        ),
    ]);
    frame.render_widget(Paragraph::new(vec![Line::from(tabs), purse]), Rect { height: 2, ..inner });
    let foot = Rect { y: inner.bottom() - 1, height: 1, ..inner };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " arrows/hjkl move   enter learn a rank   tab or 1-5 branch   q close",
            Style::default().fg(crate::theme::MUTE),
        ))),
        foot,
    );

    // Body: the drawn tree on the left, the selected skill on the right.
    let body = Rect { y: inner.y + 3, height: inner.height.saturating_sub(4), ..inner };
    let dw = if body.width >= 100 { 34 } else { 28 }.min(body.width / 2);
    let g = Rect { width: body.width - dw - 1, ..body };
    let d = Rect { x: g.right() + 1, width: dw, ..body };

    let (cw, ch) = crate::kitty::cell_px();
    let margin = 5u16;
    let nx0 = margin as f32;
    let nw = (g.width.saturating_sub(margin)) as f32;
    let rpt = (g.height as u32 / ntiers).max(2);
    let labels = rpt >= 3;
    let top = (g.height as u32).saturating_sub(rpt * ntiers) / 2;
    let node_rows = if labels { rpt - 1 } else { rpt } as f32;
    let max_of = seats.iter().map(|s| s.of).max().unwrap_or(1) as f32;
    let radius = (0.8 * node_rows / 2.0).min(0.34 * nw / max_of * cw as f32 / ch as f32).max(0.4);

    let progress = flash.and_then(|(id, t0)| {
        let p = anim_tick.wrapping_sub(t0) as f32 / SKILL_FLASH_TICKS;
        (p < 1.0).then_some((id, p))
    });

    let state_of = |i: usize| {
        let n = list[i];
        let rank = tree.rank(&n.id);
        if rank >= n.max_rank {
            NodeState::Mastered
        } else if rank > 0 {
            NodeState::Learned
        } else if tree.blocker(n, 1).is_none() {
            NodeState::Ready
        } else {
            NodeState::Locked
        }
    };

    let mut pos = vec![(0.0f32, 0.0f32, 0u32); list.len()];
    let mut art_nodes: Vec<art::Node> = Vec::with_capacity(list.len());
    let mut plate_text: Vec<(u16, u16, String, Style)> = Vec::new();
    // `art_nodes` is indexed like `list`.
    let mut by_idx: Vec<Option<art::Node>> = vec![None; list.len()];
    for s in &seats {
        let n = list[s.idx];
        let slotw = nw / s.of as f32;
        let cx = nx0 + (s.slot as f32 + 0.5) * slotw;
        let row0 = (top + s.tier * rpt) as f32;
        let cy = row0 + node_rows / 2.0;
        pos[s.idx] = (cx, cy, s.tier);
        let state = state_of(s.idx);
        let room = (slotw as usize).saturating_sub(2).max(3);
        let mut label: String = n.label.chars().take(room).collect();
        if label.chars().count() < n.label.chars().count() && room > 3 {
            label = label.chars().take(room - 1).collect::<String>() + ".";
        }
        let lw = label.chars().count() as f32;
        let ly = row0 + node_rows;
        let plate = if labels { ((cx - lw / 2.0 - 1.0).floor(), ly, lw + 2.0) } else { (cx, ly, 0.0) };
        if labels {
            let fg = match state {
                NodeState::Locked => Color::Rgb(110, 115, 130),
                NodeState::Ready => tree_color(branch),
                NodeState::Learned => Color::Rgb(235, 240, 250),
                NodeState::Mastered => Color::Rgb(255, 215, 120),
            };
            let mut st = Style::default().fg(fg);
            if s.idx == cursor {
                st = st.add_modifier(Modifier::BOLD).fg(Color::Rgb(255, 225, 150));
            }
            plate_text.push(((plate.0 + 1.0) as u16, ly as u16, label, st));
        }
        let fl = progress.and_then(|(id, p)| (id == n.id).then_some(p));
        by_idx[s.idx] = Some(art::Node {
            cx,
            cy,
            rank: tree.rank(&n.id),
            max: n.max_rank,
            state,
            icon: art::icon_for(&n.id, &n.effect),
            selected: s.idx == cursor,
            flash: fl,
            plate,
        });
    }
    art_nodes.extend(by_idx.into_iter().map(|n| n.expect("every node seated")));

    let mut edges = Vec::new();
    for (ci, child) in list.iter().enumerate() {
        for p in &child.parents {
            let Some(pi) = list.iter().position(|n| &n.id == p) else {
                continue;
            };
            let (pr, cr) = (tree.rank(p), tree.rank(&child.id));
            let state = match (pr > 0, cr > 0) {
                (true, true) => EdgeState::Lit,
                (true, false) => EdgeState::Primed,
                _ => EdgeState::Dark,
            };
            // Into the node just learned first, then on to what it opened.
            let flash = progress.and_then(|(id, p)| {
                if id == child.id && pr > 0 {
                    (p < 0.5).then_some(p * 2.0)
                } else if id == list[pi].id && tree.rank(id) == 1 && p > 0.35 {
                    Some((p - 0.35) / 0.65)
                } else {
                    None
                }
            });
            edges.push(art::Edge { from: pi, to: ci, state, flash });
        }
    }
    let bands = (0..ntiers)
        .map(|t| art::Band {
            y0: (top + t * rpt) as f32 - 0.5 * (t > 0) as u32 as f32,
            y1: (top + (t + 1) * rpt) as f32 - 0.5,
            open: tree.tier_open(branch, t),
        })
        .collect();
    let picture = art::Tree {
        cols: g.width,
        rows: g.height,
        tint,
        radius_cells: radius,
        bands,
        nodes: art_nodes,
        edges,
    };
    let key = picture.key(cw, ch);
    crate::kitty::request_panel(crate::kitty::Panel {
        x: g.x,
        y: g.y,
        cols: g.width,
        rows: g.height,
        key,
        draw: Box::new(move |px, _, _| art::draw(&picture, cw, ch, px)),
    });

    // Text over the picture: tier numerals and gates, nameplates.
    let buf = frame.buffer_mut();
    let mut put = |x: u16, y: u16, s: &str, st: Style| {
        if y >= g.y && y < g.bottom() && x >= g.x && x < g.right() {
            let w = (g.right() - x) as usize;
            buf.set_stringn(x, y, s, w, st);
        }
    };
    for t in 0..ntiers {
        let open = tree.tier_open(branch, t);
        let y = g.y + (top + t * rpt) as u16 + (node_rows / 2.0) as u16;
        let st = if open {
            Style::default().fg(tree_color(branch)).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Rgb(95, 100, 115))
        };
        put(g.x + 1, y.saturating_sub(1), tier_numeral(t), st);
        if !open {
            put(g.x + 1, y, &format!("{}p", tier_gate(t)), Style::default().fg(Color::Rgb(150, 120, 90)));
        }
    }
    for (x, y, s, st) in &plate_text {
        put(g.x + x, g.y + y, s, *st);
    }

    // Detail panel.
    let Some(node) = list.get(cursor) else {
        return;
    };
    let rank = tree.rank(&node.id);
    let tier = pos[cursor].2;
    let pips: String = (0..node.max_rank).map(|r| if r < rank { '\u{25c6}' } else { '\u{25c7}' }).collect();
    let mute = Style::default().fg(crate::theme::MUTE);
    let parents: Vec<&str> = node
        .parents
        .iter()
        .filter_map(|p| crate::skill_tree::node_by_id(p))
        .map(|p| p.label.as_str())
        .collect();
    let (status, scol) = match tree.blocker(node, available) {
        None if rank == 0 => ("Ready: enter learns rank 1.".to_string(), Color::LightGreen),
        None => (format!("Enter learns rank {}.", rank + 1), Color::LightGreen),
        Some(Blocker::Maxed) => ("Mastered.".to_string(), Color::Rgb(255, 215, 120)),
        Some(Blocker::NoPoints) => ("No points to spend: level up to earn more.".to_string(), Color::LightYellow),
        Some(Blocker::NeedsParent) => {
            (format!("Learn {} first.", parents.join(" or ")), Color::LightRed)
        }
        Some(Blocker::TierLocked { need, have }) => (
            format!("Tier {} opens at {need} {} points ({have} now).", tier_numeral(tier), branch.label()),
            Color::LightRed,
        ),
    };
    let next_gate = (0..ntiers).map(tier_gate).find(|&g| g > bspent);
    let mut lines = vec![
        Line::from(Span::styled(
            node.label.clone(),
            Style::default().fg(tree_color(branch)).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled(format!("Tier {}  ", tier_numeral(tier)), mute),
            Span::styled(pips, Style::default().fg(Color::Rgb(255, 215, 120))),
            Span::styled(format!("  {rank}/{}", node.max_rank), Style::default().fg(crate::theme::TEXT)),
        ]),
        Line::from(""),
        Line::from(Span::styled(node.description.clone(), Style::default().fg(crate::theme::TEXT))),
        Line::from(""),
        Line::from(vec![Span::styled("Cost  ", mute), Span::raw("1 point per rank")]),
    ];
    if !parents.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("From  ", mute),
            Span::raw(parents.join(", ")),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(status, Style::default().fg(scol).add_modifier(Modifier::BOLD))));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        match next_gate {
            Some(gt) => format!("{}: {bspent} points, next tier at {gt}.", branch.label()),
            None => format!("{}: {bspent} points, every tier open.", branch.label()),
        },
        mute,
    )));
    let sep = Rect { x: d.x - 1, width: 1, ..d };
    frame.render_widget(
        Paragraph::new(vec![Line::from(Span::styled("\u{2502}", mute)); sep.height as usize]),
        sep,
    );
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        Rect { x: d.x + 1, width: d.width.saturating_sub(1), ..d },
    );
}

fn tree_color(t: crate::skill_tree::TreeBranch) -> Color {
    use crate::skill_tree::TreeBranch::*;
    match t {
        Angler => Color::Rgb(120, 200, 240),
        Naturalist => Color::Rgb(140, 220, 130),
        Mariner => Color::Rgb(110, 170, 240),
        Prospector => Color::Rgb(230, 195, 120),
        Spirit => Color::Rgb(220, 160, 240),
    }
}

// ---- Fishmonger sell menu ---------------------------------------------

fn render_fishmonger(
    frame: &mut Frame,
    cursor: usize,
    step: &FishmongerStep,
    listing: &[(String, u64, u64)],
    valu: u64,
) {
    use ratatui::widgets::Paragraph;
    let rows = match step {
        FishmongerStep::PickFish => listing.len().max(1) + 2,
        _ => 8,
    };
    let area = popup::open(frame, 108, popup::tall(rows, 3).max(22));
    let block = crate::theme::screen(
        format!("fishmonger  ·  {} types in the basket  ·  {}$V", listing.len(), valu),
        "q/esc back",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (inner, card) = preview::split(inner);
    let focus = match step {
        FishmongerStep::PickFish => listing.get(cursor),
        FishmongerStep::PickQuantity { picked, .. }
        | FishmongerStep::EnterQuantity { picked, .. }
        | FishmongerStep::Confirm { picked, .. } => listing.iter().find(|(n, _, _)| n == picked),
    };
    if let (Some(c), Some((name, price, count))) = (card, focus) {
        let total: u64 = listing.iter().map(|(_, p, n)| p * n).sum();
        let body = vec![
            preview::stat("each", format!("{price}$V"), crate::theme::GOLD),
            preview::stat("in basket", format!("x{count}"), crate::theme::TEXT),
            preview::stat("lot", format!("{}$V", price * count), crate::theme::GOLD),
            preview::stat("share", format!("{:.0}% of basket", (price * count) as f64 * 100.0 / total.max(1) as f64), crate::theme::DIM),
        ];
        preview::card(frame, c, name, Some(preview::fish(name, *price >= 500)), body);
    }
    match step {
        FishmongerStep::PickFish => {
            let mut lines: Vec<ratatui::text::Line> = Vec::new();
            if listing.is_empty() {
                lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                    "  Basket is empty.",
                    Style::default().fg(crate::theme::MUTE),
                )));
            } else {
                for (i, (name, price, count)) in listing.iter().enumerate() {
                    let prefix = if i == cursor { "\u{258c} " } else { "  " };
                    let style = if i == cursor {
                        Style::default()
                            .bg(crate::theme::BG_SEL)
                            .fg(Color::LightYellow)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::TEXT)
                    };
                    let row = crate::theme::row_style(i, i == cursor);
                    let name_w = (inner.width as usize).saturating_sub(2 + 7 + 12).clamp(8, 32);
                    let name: String = name.chars().take(name_w).collect();
                    lines.push(ratatui::text::Line::from(vec![
                        ratatui::text::Span::styled(prefix, row.fg(crate::theme::ACCENT)),
                        ratatui::text::Span::styled(format!("{name:<name_w$} x{count:<5}"), if i == cursor { style } else { row }),
                        ratatui::text::Span::styled(format!("{:>11} ", format!("{price}$V")), row.fg(crate::theme::GOLD)),
                    ]));
                }
                lines.push(ratatui::text::Line::from(""));
                lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                    "  j/k navigate, enter to choose quantity, q/esc to leave",
                    Style::default().fg(crate::theme::MUTE),
                )));
            }
            let top = popup::scroll_for(cursor, lines.len(), inner.height as usize) as u16;
            frame.render_widget(Paragraph::new(lines).scroll((top, 0)), inner);
        }
        FishmongerStep::PickQuantity { picked, max } => {
            let opts = ["Sell ALL", "Sell ONE", "Sell X (type a number)", "Quit"];
            let mut lines: Vec<ratatui::text::Line> = vec![
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    format!("  How many {picked}? (you have {max})"),
                    Style::default()
                        .fg(crate::theme::TEXT)
                        .add_modifier(Modifier::BOLD),
                )),
                ratatui::text::Line::from(""),
            ];
            for (i, label) in opts.iter().enumerate() {
                let prefix = if i == cursor { "\u{258c} " } else { "  " };
                let style = if i == cursor {
                    Style::default()
                        .bg(crate::theme::BG_SEL)
                        .fg(Color::LightYellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(crate::theme::TEXT)
                };
                lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                    format!("{prefix}{label}"),
                    style,
                )));
            }
            lines.push(ratatui::text::Line::from(""));
            lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                "  j/k navigate, enter to confirm, q/esc to go back",
                Style::default().fg(crate::theme::MUTE),
            )));
            frame.render_widget(Paragraph::new(lines), inner);
        }
        FishmongerStep::EnterQuantity { picked, max, buf } => {
            let lines = vec![
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    format!("  How many {picked}? (max {max})"),
                    Style::default()
                        .fg(crate::theme::TEXT)
                        .add_modifier(Modifier::BOLD),
                )),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(vec![
                    ratatui::text::Span::raw("    "),
                    ratatui::text::Span::styled(
                        if buf.is_empty() {
                            "_".to_string()
                        } else {
                            buf.clone()
                        },
                        Style::default()
                            .fg(Color::LightYellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    "  digits to type, enter to confirm, backspace to delete, esc to go back",
                    Style::default().fg(crate::theme::MUTE),
                )),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        FishmongerStep::Confirm { picked, qty, total } => {
            let lines = vec![
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    format!("  Sell {qty} {picked} for {total}$V?"),
                    Style::default()
                        .fg(Color::LightYellow)
                        .add_modifier(Modifier::BOLD),
                )),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    "  y / enter to confirm    n / esc to cancel",
                    Style::default().fg(crate::theme::MUTE),
                )),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
    }
}

// ---- The Rod loot pool selector ---------------------------------------

/// (pool_id, label_shown_to_player). Empty pool_id = clear override.
const LOOT_POOLS: &[(&str, &str)] = &[
    ("", "Default (biome / water)"),
    ("forest", "Forest pool"),
    ("desert", "Desert pool"),
    ("tundra", "Tundra pool"),
    ("swamp", "Swamp pool"),
    ("cosmic", "Cosmic (Astral)"),
    ("infernal", "Divine - Infernal"),
    ("angelic", "Divine - Angelic"),
    (
        "mineral",
        "Mineral (Sapphire/Ruby/Topaz/Opal/Emerald/Onyx/Diamond)",
    ),
    ("mineral_pool", "Mineral pool (mines water)"),
    ("lava", "Lava (inferno only)"),
    ("atlantis", "Atlantis"),
];

fn render_loot_pool(frame: &mut Frame, cursor: usize, current: Option<&str>) {
    use ratatui::widgets::Paragraph;
    let area = popup::open(frame, 70, popup::tall(LOOT_POOLS.len(), 2));
    let block = crate::theme::screen(
        "THE ROD - select loot pool",
        "j/k browse, enter pick, q close",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<ratatui::text::Line> = LOOT_POOLS
        .iter()
        .enumerate()
        .map(|(i, (id, label))| {
            let selected = i == cursor;
            let active = current
                .map(|c| c == *id)
                .unwrap_or(id.is_empty() && current.is_none());
            let mark = if active { "* " } else { "  " };
            let prefix = if selected { "\u{258c} " } else { "  " };
            let style = if selected {
                crate::theme::sel_row()
            } else if active {
                Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::theme::TEXT)
            };
            ratatui::text::Line::from(ratatui::text::Span::styled(
                format!("{prefix}{mark}{label}"),
                style,
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

// ---- hidden debug console ---------------------------------------------

/// SHA-512 digest of the magic command string. Anyone reading this source
/// cannot recover the plaintext, only verify a guess. The guard threshold
/// `len > 5` keeps short common commands (`:w`, `:q!`, etc.) out of the
/// hashing path entirely.
/// Accepted phrases, hashed: the original and its later spelling.
const DEBUG_CMD_HASHES: [&str; 2] = [
    "806a0aa00b8dcdb0e91d9e2a637e3b9322617c1553b8098d473c2deba03feda2c1a612cb09e2a015f1edb8c5e4f3cbb12ef29398acf131fdfa44e1c85cd43374",
    "0d3793fad9237a4782b78a431be27eb8ede517670026151fbf94d6d0bbaadfade41aaf3396b325724d1e2d805616dd77ee9ef213392bccd5910cb09a33760e6b",
];

fn debug_command_matches(input: &str) -> bool {
    use sha2::{Digest, Sha512};
    let mut h = Sha512::new();
    h.update(input.as_bytes());
    let got = h.finalize();
    let hex: String = got.iter().map(|b| format!("{:02x}", b)).collect();
    DEBUG_CMD_HASHES.contains(&hex.as_str())
}

/// Editable / actionable rows in the debug console. Order is the row order
/// rendered + the cursor index. Adjust step values are tuned per-row.
#[derive(Clone, Copy)]
enum DebugEntry {
    BuildCamp,
    CookRecipe,
    FreeCook,
    GiveMaterials,
    Hour,
    WeatherCycle,
    Noclip,
    DimCycle,
    PlayerX,
    PlayerY,
    SnapToWalkable,
    Valu,
    LifetimeValu,
    FishCaught,
    FishEscaped,
    FishSold,
    Casts,
    Steps,
    NpcsTalked,
    QuestsCompleted,
    FishingXp,
    WalkingXp,
    NegotiationXp,
    MiningXp,
    WoodcuttingXp,
    BlacksmithingXp,
    Stamina,
    RodTier,
    MasteryMilestones,
    DailyBonusPoints,
    ChallengeBonusPoints,
    TutorialStep,
    GrantUniqueFish,
    GrantUniqueIsh,
    GrantUniqueFsh,
    GrantUniqueFih,
    GrantUniqueFis,
    GrantUniqueFallen,
    MarkAllSpecies,
    ClearAllSpecies,
    UnlockAllAchievements,
    ClearBounty,
    GrantPickaxe,
    GrantBoat,
    RefillStamina,
    StartBossFight,
    CompleteTutorial,
    ResetTutorial,
}

fn debug_entries() -> &'static [DebugEntry] {
    &[
        DebugEntry::BuildCamp,
        DebugEntry::CookRecipe,
        DebugEntry::FreeCook,
        DebugEntry::GiveMaterials,
        DebugEntry::Hour,
        DebugEntry::WeatherCycle,
        DebugEntry::Noclip,
        DebugEntry::DimCycle,
        DebugEntry::PlayerX,
        DebugEntry::PlayerY,
        DebugEntry::SnapToWalkable,
        DebugEntry::Valu,
        DebugEntry::LifetimeValu,
        DebugEntry::RodTier,
        DebugEntry::Stamina,
        DebugEntry::RefillStamina,
        DebugEntry::FishCaught,
        DebugEntry::FishEscaped,
        DebugEntry::FishSold,
        DebugEntry::Casts,
        DebugEntry::Steps,
        DebugEntry::NpcsTalked,
        DebugEntry::QuestsCompleted,
        DebugEntry::MasteryMilestones,
        DebugEntry::DailyBonusPoints,
        DebugEntry::ChallengeBonusPoints,
        DebugEntry::FishingXp,
        DebugEntry::WalkingXp,
        DebugEntry::NegotiationXp,
        DebugEntry::MiningXp,
        DebugEntry::WoodcuttingXp,
        DebugEntry::BlacksmithingXp,
        DebugEntry::GrantPickaxe,
        DebugEntry::GrantBoat,
        DebugEntry::GrantUniqueFish,
        DebugEntry::GrantUniqueIsh,
        DebugEntry::GrantUniqueFsh,
        DebugEntry::GrantUniqueFih,
        DebugEntry::GrantUniqueFis,
        DebugEntry::GrantUniqueFallen,
        DebugEntry::MarkAllSpecies,
        DebugEntry::ClearAllSpecies,
        DebugEntry::UnlockAllAchievements,
        DebugEntry::ClearBounty,
        DebugEntry::StartBossFight,
        DebugEntry::TutorialStep,
        DebugEntry::CompleteTutorial,
        DebugEntry::ResetTutorial,
    ]
}

/// The console's weather cycle; `auto` unpins.
const DEBUG_WEATHERS: &[&str] = &["auto", "clear", "cloudy", "rain", "snow", "fog", "windy", "thunderstorm"];

fn debug_entries_count() -> usize {
    debug_entries().len()
}

impl App {
    fn debug_adjust(&mut self, cursor: usize, step: i64) {
        use DebugEntry::*;
        let entry = match debug_entries().get(cursor) {
            Some(e) => *e,
            None => return,
        };
        // For value rows the step is a multiplier; for action rows it's a no-op.
        let bump = |v: &mut u64, s: i64, scale: i64| {
            let delta = s.saturating_mul(scale);
            if delta >= 0 {
                *v = v.saturating_add(delta as u64);
            } else {
                *v = v.saturating_sub((-delta) as u64);
            }
        };
        match entry {
            BuildCamp => {
                let max = crate::camp::Part::ALL.iter().map(|p| p.max_tier()).max().unwrap_or(1) as i64;
                self.jump.camp_tier = (self.jump.camp_tier.max(1) as i64 + step.signum()).clamp(1, max) as u8;
            }
            CookRecipe => {
                let n = crate::cooking::RECIPES.len() as i64;
                self.jump.recipe = (self.jump.recipe as i64 + step.signum()).rem_euclid(n.max(1)) as usize;
            }
            Hour => {
                let h = crate::gametime::hour_of_day(self.total_play_secs()) as i64;
                self.set_hour((h + step.signum()).rem_euclid(24) as f32);
            }
            WeatherCycle => {
                let i = DEBUG_WEATHERS
                    .iter()
                    .position(|n| crate::weather::pinned() == crate::weather::by_name(n))
                    .unwrap_or(0) as i64;
                let next = DEBUG_WEATHERS[(i + step.signum()).rem_euclid(DEBUG_WEATHERS.len() as i64) as usize];
                crate::weather::pin(crate::weather::by_name(next));
            }
            DimCycle => {
                if step != 0 {
                    self.world.dim = cycle_dim(self.world.dim, step);
                    self.snap_player_to_walkable();
                }
            }
            PlayerX => {
                self.player.x = self.player.x.saturating_add(step as i32);
            }
            PlayerY => {
                self.player.y = self.player.y.saturating_add(step as i32);
            }
            Valu => bump(&mut self.player.valu, step, 10_000),
            LifetimeValu => bump(&mut self.lifetime_valu, step, 10_000),
            FishCaught => bump(&mut self.stats.fish_caught, step, 1),
            FishEscaped => bump(&mut self.stats.fish_escaped, step, 1),
            FishSold => bump(&mut self.stats.fish_sold, step, 1),
            Casts => bump(&mut self.stats.casts, step, 1),
            Steps => bump(&mut self.stats.steps, step, 1),
            NpcsTalked => bump(&mut self.stats.npcs_talked, step, 1),
            QuestsCompleted => bump(&mut self.stats.quests_completed, step, 1),
            FishingXp => bump(&mut self.skills.fishing_xp, step, 100),
            WalkingXp => bump(&mut self.skills.walking_xp, step, 100),
            NegotiationXp => bump(&mut self.skills.negotiation_xp, step, 100),
            MiningXp => bump(&mut self.skills.mining_xp, step, 100),
            WoodcuttingXp => bump(&mut self.skills.woodcutting_xp, step, 100),
            BlacksmithingXp => bump(&mut self.skills.blacksmithing_xp, step, 100),
            Stamina => {
                let delta = (step as f32) * 10.0;
                let max = self.stamina_max();
                self.stamina = (self.stamina + delta).clamp(0.0, max);
            }
            RodTier => {
                let cur = self.player.rods.max_owned as i64;
                let next = (cur + step).clamp(1, crate::rod::rods().len() as i64) as u32;
                self.player.rods.max_owned = next;
                if self.player.rods.equipped > next {
                    self.player.rods.equipped = next;
                }
            }
            MasteryMilestones => {
                let v = self.mastery_milestones as i64 + step;
                self.mastery_milestones = v.max(0) as u32;
            }
            DailyBonusPoints => {
                let v = self.daily_bonus_points as i64 + step;
                self.daily_bonus_points = v.max(0) as u32;
            }
            ChallengeBonusPoints => {
                let v = self.challenge_bonus_points as i64 + step;
                self.challenge_bonus_points = v.max(0) as u32;
            }
            TutorialStep => {
                let v = self.tutorial_step as i64 + step;
                self.tutorial_step = v.clamp(0, TUTORIAL_STEPS as i64) as u32;
            }
            _ => {}
        }
    }

    fn debug_action(&mut self, cursor: usize) {
        use DebugEntry::*;
        let entry = match debug_entries().get(cursor) {
            Some(e) => *e,
            None => return,
        };
        match entry {
            BuildCamp => {
                self.scene = Scene::Overworld;
                self.camp_debug_build(self.jump.camp_tier.max(1));
            }
            CookRecipe => {
                let Some(r) = crate::cooking::RECIPES.get(self.jump.recipe) else { return };
                self.scene = Scene::Overworld;
                self.debug_cmd(&format!("cook {}", r.id));
            }
            FreeCook => {
                self.jump.free_cook = !self.jump.free_cook;
                self.narrator.say(format!(
                    "Debug: free cooking {}.",
                    if self.jump.free_cook { "on, any recipe, no ingredients" } else { "off" }
                ));
            }
            GiveMaterials => {
                for c in ["give wood 200", "give iron 20", "give copper 20", "give silver 20", "give gold 20", "give bait 50", "give fish 20", "give pebble 20", "give wildflower 20"] {
                    self.debug_cmd(c);
                }
            }
            Hour => self.set_hour(12.0),
            WeatherCycle => crate::weather::pin(None),
            Noclip => self.debug_cmd("noclip"),
            GrantUniqueFish => self.grant_unique("Fish", "Debug console"),
            GrantUniqueIsh => self.grant_unique("Ish", "Debug console"),
            GrantUniqueFsh => self.grant_unique("Fsh", "Debug console"),
            GrantUniqueFih => self.grant_unique("Fih", "Debug console"),
            GrantUniqueFis => self.grant_unique("Fis", "Debug console"),
            GrantUniqueFallen => self.grant_unique("Fallen Fish", "Debug console"),
            MarkAllSpecies => {
                for c in self.caught.iter_mut() {
                    *c = true;
                }
                self.narrator.say("Debug: marked every species caught.");
            }
            ClearAllSpecies => {
                for c in self.caught.iter_mut() {
                    *c = false;
                }
                for s in self.caught_at.iter_mut() {
                    *s = None;
                }
                self.narrator.say("Debug: cleared fishdex.");
            }
            DimCycle => {
                self.world.dim = cycle_dim(self.world.dim, 1);
                self.snap_player_to_walkable();
            }
            SnapToWalkable => {
                self.snap_player_to_walkable();
                self.narrator.say(format!(
                    "Debug: snapped to ({}, {}).",
                    self.player.x, self.player.y
                ));
            }
            PlayerX | PlayerY => {
                // adjust-only rows; Enter is a no-op so the user can dial in
                // coords without surprises. (SnapToWalkable handles unstucking.)
            }
            UnlockAllAchievements => {
                for chain in crate::achievements::chains() {
                    for (i, tier) in chain.tiers.iter().enumerate() {
                        let key = format!("{}:{}", chain.id, i + 1);
                        if !self.achievements.unlocked.contains(&key) {
                            self.achievements.unlocked.push(key);
                            self.achievements.points_granted = self
                                .achievements
                                .points_granted
                                .saturating_add(tier.reward_points);
                        }
                    }
                }
                self.narrator.say("Debug: every achievement tier unlocked.");
            }
            ClearBounty => {
                self.bounty = None;
                self.narrator.say("Debug: bounty cleared.");
            }
            GrantPickaxe => {
                self.player.has_pickaxe = true;
                self.narrator.say("Debug: pickaxe granted.");
            }
            GrantBoat => {
                self.player.has_boat = true;
                self.narrator.say("Debug: boat granted.");
            }
            RefillStamina => {
                self.stamina = self.stamina_max();
                self.narrator.say("Debug: stamina refilled.");
            }
            StartBossFight => {
                let pool: Vec<usize> = self
                    .caught
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c)
                    .map(|(i, _)| i)
                    .collect();
                if pool.len() < 2 {
                    // Fall back to the two hardest fish in the catalog.
                    let mut sorted: Vec<&'static crate::fish::FishDef> =
                        crate::fishlist::fish().iter().collect();
                    sorted.sort_by_key(|f| std::cmp::Reverse(f.difficulty));
                    if sorted.len() < 2 {
                        return;
                    }
                    self.scene = Scene::Boss(crate::boss::Boss::new(
                        sorted[0],
                        sorted[1],
                        self.rng_state,
                        self.skills.fishing_level(),
                    ));
                } else {
                    let r1 = crate::fish::next_rand_f32(&mut self.rng_state);
                    let r2 = crate::fish::next_rand_f32(&mut self.rng_state);
                    let a = pool[((r1 * pool.len() as f32) as usize).min(pool.len() - 1)];
                    let b = pool[((r2 * pool.len() as f32) as usize).min(pool.len() - 1)];
                    self.scene = Scene::Boss(crate::boss::Boss::new(
                        &crate::fishlist::fish()[a],
                        &crate::fishlist::fish()[b],
                        self.rng_state,
                        self.skills.fishing_level(),
                    ));
                }
                self.mode = Mode::Insert;
            }
            CompleteTutorial => {
                self.tutorial_step = TUTORIAL_STEPS;
                self.narrator.say("Debug: tutorial marked complete.");
            }
            ResetTutorial => {
                self.tutorial_step = 0;
                self.narrator.say("Debug: tutorial reset.");
            }
            _ => {}
        }
    }
}

/// Cycle through every Dimension in declaration order. Step direction picks
/// next (positive) or previous (negative).
fn cycle_dim(cur: crate::world::Dimension, step: i64) -> crate::world::Dimension {
    use crate::world::Dimension::*;
    const ORDER: &[crate::world::Dimension] = &[
        Surface,
        Mines,
        Atlantis,
        Inferno,
        Sewer,
        HotSpring,
        Pyramid,
        SwampCave,
        BogCathedral,
        MirrorLake,
        Iceshelf,
        Wreckage,
        Crater,
        Colosseum,
        AllBlue,
    ];
    let idx = ORDER.iter().position(|d| *d == cur).unwrap_or(0);
    let n = ORDER.len() as i64;
    let next = ((idx as i64 + step.signum()).rem_euclid(n)) as usize;
    ORDER[next]
}

fn render_debug_console(
    frame: &mut Frame,
    cursor: usize,
    valu: u64,
    dim: crate::world::Dimension,
    stats: &Stats,
    skills: &Skills,
    _buffs: &crate::buffs::Buffs,
    player_xy: (i32, i32),
    dbg: &testjump::State,
    hour: u32,
) {
    use ratatui::widgets::Paragraph;
    let area = popup::open(frame, 110, u16::MAX);
    let block = crate::theme::screen(
        "developer console - h/l adjust, H/L big step, enter action, q/esc close",
        "",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let dim_label = dim.label();
    let rows: Vec<(String, String)> = debug_entries()
        .iter()
        .map(|e| match e {
            DebugEntry::BuildCamp => (
                "[enter] Build camp here (h/l tier)".to_string(),
                format!("kit tier {}", dbg.camp_tier.max(1)),
            ),
            DebugEntry::CookRecipe => (
                "[enter] Cook at camp (h/l pick)".to_string(),
                crate::cooking::RECIPES.get(dbg.recipe).map(|r| format!("T{} {}", r.tier, r.name)).unwrap_or_default(),
            ),
            DebugEntry::FreeCook => (
                "[enter] Free cooking (no ingredients)".to_string(),
                if dbg.free_cook { "on" } else { "off" }.to_string(),
            ),
            DebugEntry::GiveMaterials => (
                "[enter] Grant materials bundle".to_string(),
                "wood, ingots, bait, fish".to_string(),
            ),
            DebugEntry::Hour => ("Hour (h/l, enter noon)".to_string(), format!("{hour:02}:00")),
            DebugEntry::WeatherCycle => (
                "Weather (h/l, enter auto)".to_string(),
                crate::weather::pinned().map(|w| w.value().to_lowercase()).unwrap_or_else(|| "auto".into()),
            ),
            DebugEntry::Noclip => (
                "[enter] Noclip".to_string(),
                if dbg.noclip { "on" } else { "off" }.to_string(),
            ),
            DebugEntry::DimCycle => (
                "Dimension (h/l/enter cycles)".to_string(),
                dim_label.to_string(),
            ),
            DebugEntry::PlayerX => (
                "Player X (h/l \u{00B1}1, H/L \u{00B1}100)".to_string(),
                player_xy.0.to_string(),
            ),
            DebugEntry::PlayerY => (
                "Player Y (h/l \u{00B1}1, H/L \u{00B1}100)".to_string(),
                player_xy.1.to_string(),
            ),
            DebugEntry::SnapToWalkable => (
                "[enter] Snap to nearest walkable".to_string(),
                String::new(),
            ),
            DebugEntry::Valu => ("Valu".to_string(), valu.to_string()),
            DebugEntry::LifetimeValu => (
                "Lifetime valu earned".to_string(),
                stats.valu_earned.to_string(),
            ),
            DebugEntry::FishCaught => ("Fish caught".to_string(), stats.fish_caught.to_string()),
            DebugEntry::FishEscaped => ("Fish escaped".to_string(), stats.fish_escaped.to_string()),
            DebugEntry::FishSold => ("Fish sold".to_string(), stats.fish_sold.to_string()),
            DebugEntry::Casts => ("Casts".to_string(), stats.casts.to_string()),
            DebugEntry::Steps => ("Steps walked".to_string(), stats.steps.to_string()),
            DebugEntry::NpcsTalked => ("NPCs talked".to_string(), stats.npcs_talked.to_string()),
            DebugEntry::QuestsCompleted => (
                "Quests completed".to_string(),
                stats.quests_completed.to_string(),
            ),
            DebugEntry::FishingXp => ("Fishing XP".to_string(), skills.fishing_xp.to_string()),
            DebugEntry::WalkingXp => ("Walking XP".to_string(), skills.walking_xp.to_string()),
            DebugEntry::NegotiationXp => (
                "Negotiation XP".to_string(),
                skills.negotiation_xp.to_string(),
            ),
            DebugEntry::MiningXp => ("Mining XP".to_string(), skills.mining_xp.to_string()),
            DebugEntry::WoodcuttingXp => (
                "Woodcutting XP".to_string(),
                skills.woodcutting_xp.to_string(),
            ),
            DebugEntry::BlacksmithingXp => (
                "Blacksmithing XP".to_string(),
                skills.blacksmithing_xp.to_string(),
            ),
            DebugEntry::GrantUniqueFish => ("[enter] Grant Fish".to_string(), String::new()),
            DebugEntry::GrantUniqueIsh => ("[enter] Grant Ish".to_string(), String::new()),
            DebugEntry::GrantUniqueFsh => ("[enter] Grant Fsh".to_string(), String::new()),
            DebugEntry::GrantUniqueFih => ("[enter] Grant Fih".to_string(), String::new()),
            DebugEntry::GrantUniqueFis => ("[enter] Grant Fis".to_string(), String::new()),
            DebugEntry::GrantUniqueFallen => {
                ("[enter] Grant Fallen Fish".to_string(), String::new())
            }
            DebugEntry::MarkAllSpecies => (
                "[enter] Mark every species caught".to_string(),
                String::new(),
            ),
            DebugEntry::ClearAllSpecies => ("[enter] Clear fishdex".to_string(), String::new()),
            DebugEntry::Stamina => ("Stamina".to_string(), "h/l \u{00B1} 10".to_string()),
            DebugEntry::RodTier => ("Rod tier (max owned)".to_string(), String::new()),
            DebugEntry::MasteryMilestones => ("Mastery milestones".to_string(), String::new()),
            DebugEntry::DailyBonusPoints => ("Daily bonus points".to_string(), String::new()),
            DebugEntry::ChallengeBonusPoints => {
                ("Challenge bonus points".to_string(), String::new())
            }
            DebugEntry::TutorialStep => ("Tutorial step (0..6)".to_string(), String::new()),
            DebugEntry::UnlockAllAchievements => {
                ("[enter] Unlock all achievements".to_string(), String::new())
            }
            DebugEntry::ClearBounty => ("[enter] Clear active bounty".to_string(), String::new()),
            DebugEntry::GrantPickaxe => ("[enter] Grant pickaxe".to_string(), String::new()),
            DebugEntry::GrantBoat => ("[enter] Grant boat".to_string(), String::new()),
            DebugEntry::RefillStamina => {
                ("[enter] Refill stamina to max".to_string(), String::new())
            }
            DebugEntry::StartBossFight => (
                "[enter] Start boss fight (2 random caught)".to_string(),
                String::new(),
            ),
            DebugEntry::CompleteTutorial => {
                ("[enter] Mark tutorial complete".to_string(), String::new())
            }
            DebugEntry::ResetTutorial => ("[enter] Reset tutorial".to_string(), String::new()),
        })
        .collect();
    let lines: Vec<ratatui::text::Line> = rows
        .into_iter()
        .enumerate()
        .map(|(i, (label, value))| {
            let prefix = if i == cursor { "\u{258c} " } else { "  " };
            let style = if i == cursor {
                crate::theme::sel_row()
            } else {
                Style::default().fg(crate::theme::TEXT)
            };
            ratatui::text::Line::from(vec![
                ratatui::text::Span::styled(format!("{prefix}{:<32}", label), style),
                ratatui::text::Span::styled(value, Style::default().fg(Color::LightYellow)),
            ])
        })
        .collect();
    // Slide the visible window so the cursor row stays on screen. Without
    // this, the bottom rows clip off any terminal shorter than ~40 lines.
    let total = lines.len();
    let visible = inner.height as usize;
    let scroll: u16 = if visible == 0 || total <= visible {
        0
    } else if cursor < visible / 2 {
        0
    } else if cursor + (visible - visible / 2) >= total {
        (total - visible) as u16
    } else {
        (cursor - visible / 2) as u16
    };
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
}

/// True if the player can ride a boat onto this tile. (Swimming isn't a
/// thing · fish are dangerous. Only a boat lets you cross water.)
/// Normalize an item-name string into the canonical ore name used in
/// `mining::ORES`. Ore items are pushed with `ore.name` already, so this
/// just lowercases and trims as a defensive measure against case drift.
fn canonical_ore_name(s: &str) -> &'static str {
    let lower = s.trim().to_ascii_lowercase();
    for ore in crate::mining::ORES.iter() {
        if ore.name == lower {
            return ore.name;
        }
    }
    ""
}

/// Said when a boat is pushed at frozen water.
const ICE_LINE: &str = "The water is frozen solid here. No boat goes in, but you can walk out on the ice.";

fn is_boatable(t: Tile) -> bool {
    matches!(
        t,
        Tile::Water | Tile::DeepWater | Tile::Seabed | Tile::Kelp | Tile::Anemone
    )
}

// Re-exported for legacy import paths inside this module.
use crate::world::ocean_depth_at;

fn water_kind_at(world: &World, x: i32, y: i32) -> &'static str {
    let t = world.get(x, y);
    if matches!(t, Tile::Well) {
        return "well";
    }
    if matches!(t, Tile::Dock) {
        // dock cells are over ocean
        return "ocean";
    }
    if matches!(t, Tile::MineralWater) {
        return "mineral_pool";
    }
    if matches!(t, Tile::Lava) {
        return "lava";
    }
    if matches!(
        t,
        Tile::DeepWater | Tile::Seabed | Tile::Kelp | Tile::Anemone
    ) {
        return "atlantis";
    }
    // A water cell sitting on a river is "moving water" · river fish
    // only spawn here. Check before the y-based ocean/lake fallback so
    // river segments on either side of y=5 still register correctly.
    if matches!(t, Tile::Water) && crate::world::river_at(x, y, world.seed).is_some() {
        return "river";
    }
    if y >= 5 {
        return "ocean";
    }
    "lake"
}

/// Derive (water_kind, biome_label) for a fishing cast at (x, y) in the
/// current dimension. Surface uses real biome+water. Mines and Atlantis
/// short-circuit to their own pseudo-biome labels.
/// Default pool to draw from based on the dim + tile + the day's weather.
/// In the Inferno the Temperature decides Hot/Burning/Infernal. In the
/// Mines, Tectonic High forces mineral; Medium gives a 50% mineral chance;
/// Low only yields mineral when fishing actual mineral water.
fn dim_default_pool(
    dim: crate::world::Dimension,
    tile: Tile,
    weather: crate::weather::Weather,
    rng: &mut u32,
    cell: (i32, i32),
    seed: u32,
) -> Option<&'static str> {
    use crate::weather::Weather;
    match dim {
        crate::world::Dimension::Mines => {
            // Lakebed cave water: route to the special "lakebed" pool
            // where the Fallen Fish swims. Strictly per-cell so the player
            // is rewarded for fishing in a flooded zone, not normal mines.
            if matches!(tile, Tile::MineralWater)
                && crate::world::lakebed_region(cell.0, cell.1, seed)
            {
                return Some("lakebed");
            }
            match weather {
                Weather::TectonicHigh => Some("mineral"),
                Weather::TectonicMedium => {
                    if crate::fish::next_rand_f32(rng) < 0.5 {
                        Some("mineral")
                    } else if matches!(tile, Tile::MineralWater) {
                        Some("mineral")
                    } else {
                        None
                    }
                }
                _ => {
                    if matches!(tile, Tile::MineralWater) {
                        Some("mineral")
                    } else {
                        None
                    }
                }
            }
        }
        crate::world::Dimension::Inferno => match weather {
            Weather::TempLow => Some("hot"),
            Weather::TempMedium => Some("burning"),
            Weather::TempHigh => Some("infernal"),
            _ => Some("hot"),
        },
        // ---- specialty dim → pool tag ----
        // On a "High" weather day the dim's weather can override the pool
        // (e.g. Cathedral on Supernatural-High routes to "divine" instead
        // of the default cathedral pool · see weather::weather_modifiers).
        crate::world::Dimension::Sewer => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("sewer"),
        ),
        crate::world::Dimension::HotSpring => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("hotspring"),
        ),
        crate::world::Dimension::Pyramid => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("pyramid"),
        ),
        crate::world::Dimension::SwampCave => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("swampcave"),
        ),
        crate::world::Dimension::BogCathedral => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("cathedral"),
        ),
        crate::world::Dimension::MirrorLake => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("mirrorlake"),
        ),
        crate::world::Dimension::Iceshelf => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("iceshelf"),
        ),
        crate::world::Dimension::Wreckage => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("wreckage"),
        ),
        crate::world::Dimension::Crater => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("crater"),
        ),
        crate::world::Dimension::Colosseum => Some(
            crate::weather::weather_modifiers(weather)
                .pool_override
                .unwrap_or("colosseum"),
        ),
        crate::world::Dimension::Lakebed => Some("lakebed"),
        // All Blue is the endgame "everything" pool · we route to "allblue"
        // for the rare apex fish AND occasionally fall back to None so the
        // entire fish list is reachable (the picker handles None).
        crate::world::Dimension::AllBlue => {
            if crate::fish::next_rand_f32(rng) < 0.3 {
                Some("allblue")
            } else {
                None
            }
        }
        _ => None,
    }
}

fn fishing_context(world: &World, x: i32, y: i32) -> (&'static str, String) {
    match world.dim {
        crate::world::Dimension::Surface => {
            let water = water_kind_at(world, x, y);
            // Far-offshore casts ride the Fog Sea pseudo-biome: anything
            // past the hull tier-5 depth limit. The picker treats this as
            // a unique biome label so future ghost-pool routing in
            // `dim_default_pool` can lock on.
            if water == "ocean" && ocean_depth_at(world, x, y) > 32 {
                (water, "Fog Sea".to_string())
            } else {
                (water, biome_at(x, y, world.seed).label().to_string())
            }
        }
        crate::world::Dimension::Mines => ("mineral_pool", "Mines".to_string()),
        crate::world::Dimension::Atlantis => ("atlantis", "Atlantis".to_string()),
        crate::world::Dimension::Inferno => ("lava", "Inferno".to_string()),
        // specialty dims: pass the dim label as the biome and let the fish
        // picker fall back to default water type filtering.
        other => ("any", other.label().to_string()),
    }
}

fn direction_for(code: KeyCode) -> Option<(i32, i32)> {
    match code {
        KeyCode::Char('a') | KeyCode::Left => Some((-1, 0)),
        KeyCode::Char('s') | KeyCode::Down => Some((0, 1)),
        KeyCode::Char('w') | KeyCode::Up => Some((0, -1)),
        KeyCode::Char('d') | KeyCode::Right => Some((1, 0)),
        _ => None,
    }
}

/// How far from the player a click can be routed.
///
/// Sized so that anything you can see, you can walk to. The isometric
/// view caps its tile window at 50 from the player, so the furthest
/// clickable tile is a corner of that square, about 71 away; 96 clears
/// it with room for a wider window later.
///
/// Not unbounded, and it cannot be: the world is infinite and generated
/// on demand, so a click on an unreachable islet makes the search
/// explore every tile it can reach before giving up. The bound is what
/// stops that generating terrain until it runs out of memory. What it
/// no longer does is refuse a destination that is plainly on screen.
/// Odds a forage finds anything, after `recent` forages in the last
/// two minutes: 55% fresh, a third of that after four, near nothing
/// after a dozen.
fn forage_chance(recent: usize) -> f32 {
    0.55 / (1.0 + 0.5 * recent as f32 * recent as f32 / 4.0)
}

const PATH_RADIUS: i32 = 96;

/// Search window for a goal `reach` tiles away: room for a detour of
/// about the same size again, not the whole `PATH_RADIUS` square. The
/// full window is 37k tiles, each a terrain lookup and an NPC scan, and
/// a click on somewhere unreachable used to search all of it.
fn path_window(reach: i32) -> i32 {
    (reach * 2 + 12).min(PATH_RADIUS)
}

/// Eight-connected breadth-first route from `start` to `goal`, confined to
/// a `r`-tile window around `start`, over tiles `passable` accepts. The
/// returned route excludes `start` and ends on `goal`.
///
/// Diagonals are first-class, weighed at what a diagonal step takes
/// (see `path_bfs_any`).
///
/// A diagonal step additionally requires both of the orthogonal tiles it
/// passes between: otherwise a route would squeeze through the touching
/// corners of two buildings, or between two rocks, which reads as walking
/// through a wall.
#[cfg(test)]
fn path_bfs(
    start: (i32, i32),
    goal: (i32, i32),
    r: i32,
    passable: impl Fn(i32, i32) -> bool,
) -> Option<Vec<(i32, i32)>> {
    path_bfs_with(start, goal, r, passable, |_, _, _, _| true, |_, _| None)
}

/// `path_bfs` that also asks `step(x, y, dx, dy)` of every move, and
/// counts a step onto a tile `road` puts on a road as `ROAD_STEP` of one
/// off it, plus `centre_cost` of how far it is off the road's crown.
fn path_bfs_with(
    start: (i32, i32),
    goal: (i32, i32),
    r: i32,
    passable: impl Fn(i32, i32) -> bool,
    step: impl Fn(i32, i32, i32, i32) -> bool,
    road: impl Fn(i32, i32) -> Option<f32>,
) -> Option<Vec<(i32, i32)>> {
    if goal == start {
        return None;
    }
    if (goal.0 - start.0).abs() > r || (goal.1 - start.1).abs() > r {
        return None;
    }
    if !passable(goal.0, goal.1) {
        return None;
    }
    path_bfs_any(start, r, passable, step, road, |x, y| (x, y) == goal)
}

/// `path_bfs_with` to the nearest tile `is_goal` accepts: one search for
/// "any side of this stall" instead of one per side.
///
/// Despite the name, a shortest-time search rather than a breadth-first
/// one: a step is weighed by what `step_time` charges for it (three
/// ticks straight, four diagonal, less onto a road), so a route keeps to
/// a road where the road is quicker. Since a road saves at most
/// `1 - ROAD_STEP` of the time, a route never strays more than
/// `1 / ROAD_STEP` (about 1.18) times the direct way's length to use one.
/// Still confined to the same window, so a click on somewhere
/// unreachable costs what it did.
/// What a route pays, in the search's twentieths of a tick, for a road
/// tile `d` tiles off the road's centre line: nothing within half a tile
/// (every column of a road has a tile that close, whatever its angle),
/// then a third of a straight step per tile. Enough that a walk which
/// joins a road at its edge works in to the middle within a couple of
/// tiles (the sideways step costs a diagonal's extra 17) and keeps to it
/// through bends and forks, where the nearest centre line is the one
/// being taken; too little to send a route out of its way to find a road
/// or keep it on one past where it should turn off.
fn centre_cost(d: f32) -> u32 {
    ((d - 0.5).max(0.0) * 20.0).round() as u32
}

fn path_bfs_any(
    start: (i32, i32),
    r: i32,
    passable: impl Fn(i32, i32) -> bool,
    step: impl Fn(i32, i32, i32, i32) -> bool,
    road: impl Fn(i32, i32) -> Option<f32>,
    is_goal: impl Fn(i32, i32) -> bool,
) -> Option<Vec<(i32, i32)>> {
    let span = (r * 2 + 1) as usize;
    let idx = |x: i32, y: i32| ((y - start.1 + r) as usize) * span + (x - start.0 + r) as usize;
    // Memoised: the corner rule re-probes tiles the expansion already
    // asked about, and `passable` is a terrain lookup plus two entity
    // scans, so each tile in the window is resolved at most once.
    let mut cache: Vec<Option<bool>> = vec![None; span * span];
    let open = |cache: &mut [Option<bool>], x: i32, y: i32| -> bool {
        let k = idx(x, y);
        match cache[k] {
            Some(v) => v,
            None => {
                let v = passable(x, y);
                cache[k] = Some(v);
                v
            }
        }
    };
    // u32::MAX is "unvisited"; the root gets its own marker so the
    // unwind knows where to stop.
    const UNVISITED: u32 = u32::MAX;
    const ROOT: u32 = u32::MAX - 1;
    let mut prev = vec![UNVISITED; span * span];
    prev[idx(start.0, start.1)] = ROOT;
    // Step weights in twentieths of a tick: 3 and 4 ticks off a road.
    const STRAIGHT: u32 = 60;
    const DIAG: u32 = 80;
    // A road tile: the road's discount, less for every tile of it off
    // the centre line past half a tile (`centre_cost`).
    let on_road = |w: u32, d: f32| (w as f32 * ROAD_STEP).round() as u32 + centre_cost(d);
    let mut cost = vec![u32::MAX; span * span];
    let mut done = vec![false; span * span];
    let mut fast: Vec<Option<Option<f32>>> = vec![None; span * span];
    cost[idx(start.0, start.1)] = 0;
    // Ties go to the tile queued first, which keeps the order below
    // meaningful.
    let mut q = std::collections::BinaryHeap::new();
    let mut seq = 0u32;
    q.push(std::cmp::Reverse((0u32, seq, start)));
    while let Some(std::cmp::Reverse((c, _, (x, y)))) = q.pop() {
        let here = idx(x, y);
        if done[here] {
            continue;
        }
        done[here] = true;
        if (x, y) != start && is_goal(x, y) {
            let mut out = vec![(x, y)];
            let mut cur = here;
            while prev[cur] != ROOT {
                cur = prev[cur] as usize;
                out.push((
                    start.0 - r + (cur % span) as i32,
                    start.1 - r + (cur / span) as i32,
                ));
            }
            out.pop(); // drop the start tile; we are already on it
            out.reverse();
            return Some(out);
        }
        // Orthogonals first, so a tie between two equally long routes
        // resolves to the one that sets off straight.
        for (dx, dy) in [
            (0, -1),
            (0, 1),
            (-1, 0),
            (1, 0),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ] {
            let (nx, ny) = (x + dx, y + dy);
            if (nx - start.0).abs() > r || (ny - start.1).abs() > r {
                continue;
            }
            let k = idx(nx, ny);
            if done[k] || !open(&mut cache, nx, ny) {
                continue;
            }
            // No corner-cutting. Both probes are inside the window:
            // (nx, y) and (x, ny) each pair an in-window coordinate with
            // an in-window one.
            if dx != 0 && dy != 0 && (!open(&mut cache, nx, y) || !open(&mut cache, x, ny)) {
                continue;
            }
            let w = if dx != 0 && dy != 0 { DIAG } else { STRAIGHT };
            let w = match *fast[k].get_or_insert_with(|| road(nx, ny)) {
                Some(d) => on_road(w, d),
                None => w,
            };
            if c + w >= cost[k] || !step(x, y, dx, dy) {
                continue;
            }
            cost[k] = c + w;
            prev[k] = here as u32;
            seq += 1;
            q.push(std::cmp::Reverse((c + w, seq, (nx, ny))));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn render_stats(
    frame: &mut Frame,
    name: &str,
    valu: u64,
    lifetime_valu: u64,
    unique_caught: usize,
    total_species: usize,
    fish_in_basket: usize,
    items_picked: usize,
    quests_done: usize,
    play_secs: u64,
    stats: &Stats,
    skills: &Skills,
    buffs: &crate::buffs::Buffs,
    gear: &crate::gear::EquippedGear,
    ingot_count: u32,
    fish_today: u32,
    fish_cap: u32,
    ore_today: u32,
    ore_cap: u32,
    recipes_discovered: usize,
    recipes_mastered: usize,
    total_recipes: usize,
    wood: u32,
    hull_tier: u32,
    biofuel: u32,
    crew_hunger: u32,
    skill_points_available: u32,
    skill_points_earned: u32,
    scroll: usize,
) {

    let h = play_secs / 3600;
    let m = (play_secs % 3600) / 60;
    let s = play_secs % 60;
    let play = if h > 0 {
        format!("{h}h {m}m {s}s")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    };

    let who = if name.is_empty() { "angler" } else { name };

    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(section("PROFILE"));
    lines.push(row("Name", who.to_string()));
    lines.push(row("Play time", play));
    lines.push(row("Valu", format_valu(valu)));
    lines.push(row("Lifetime valu earned", format_valu(lifetime_valu)));
    lines.push(row(
        "Skill points",
        format!(
            "{skill_points_available} available / {skill_points_earned} earned (visit the school)"
        ),
    ));

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("PROGRESS"));
    let fishdex_pct = if total_species > 0 {
        (unique_caught * 100) / total_species
    } else {
        0
    };
    let recipe_disc_pct = if total_recipes > 0 {
        (recipes_discovered * 100) / total_recipes
    } else {
        0
    };
    lines.push(row(
        "Fishdex",
        format!(
            "{}/{} species ({}%)",
            unique_caught, total_species, fishdex_pct
        ),
    ));
    lines.push(row(
        "Cookbook discovered",
        format!(
            "{}/{} recipes ({}%)",
            recipes_discovered, total_recipes, recipe_disc_pct
        ),
    ));
    lines.push(row(
        "Cookbook mastered",
        format!("{}/{} (≥5 cooks)", recipes_mastered, total_recipes),
    ));
    lines.push(row("Fish in basket", fish_in_basket.to_string()));
    lines.push(row("Items picked up", items_picked.to_string()));
    lines.push(row("Quests completed", quests_done.to_string()));

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("BOAT"));
    lines.push(row(
        "Hull",
        format!(
            "tier {} · {}",
            hull_tier,
            crate::player::hull_label(hull_tier)
        ),
    ));
    let max_depth = crate::player::ocean_depth_max(hull_tier);
    let depth_label = if max_depth == u32::MAX {
        "∞ (Fog Sea unlocked)".to_string()
    } else {
        format!("{} tiles offshore", max_depth)
    };
    lines.push(row("Reach", depth_label));
    lines.push(row("Biofuel", format!("{}/200", biofuel)));
    lines.push(row("Crew hunger", format!("{}/100", crew_hunger)));
    lines.push(row("Wood stash", wood.to_string()));

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("ACTIVITY"));
    lines.push(row("Steps taken", stats.steps.to_string()));
    lines.push(row("Casts", stats.casts.to_string()));
    lines.push(row("Fish caught (lifetime)", stats.fish_caught.to_string()));
    lines.push(row("Fish escaped", stats.fish_escaped.to_string()));
    lines.push(row("Fish sold", stats.fish_sold.to_string()));
    lines.push(row("NPCs talked to", stats.npcs_talked.to_string()));

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("SKILLS"));
    let entries = [
        ("Fishing", skills.fishing_level(), skills.fishing_xp),
        ("Walking", skills.walking_level(), skills.walking_xp),
        (
            "Negotiation",
            skills.negotiation_level(),
            skills.negotiation_xp,
        ),
        ("Mining", skills.mining_level(), skills.mining_xp),
        (
            "Woodcutting",
            skills.woodcutting_level(),
            skills.woodcutting_xp,
        ),
        (
            "Blacksmithing",
            skills.blacksmithing_level(),
            skills.blacksmithing_xp,
        ),
        ("Cooking", skills.cooking_level(), skills.cooking_xp),
        (
            "Encyclopedia",
            skills.encyclopedia_level(),
            skills.encyclopedia_xp,
        ),
    ];
    for (label, lvl, xp) in entries {
        let next = crate::stats::level_to_xp(lvl + 1);
        lines.push(row(label, format!("lv {lvl}  ({xp}/{next} xp)")));
    }

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("BUFFS"));
    lines.push(row(
        "Sell-price mult",
        format!("x{:.2}", buffs.price_mult()),
    ));
    lines.push(row("Free rods banked", buffs.free_rods.to_string()));
    lines.push(row(
        "Cast range bonus",
        format!("+{}", buffs.bobber_range_bonus),
    ));
    lines.push(row("Wait time mult", format!("x{:.2}", buffs.wait_mult())));
    // Walk-speed: combine buffs.walk_mult (skill-tree + tackle) with gear's
    // move_speed_mult (boots), since both shorten the per-step interval.
    let combined_walk = (buffs.walk_mult() * gear.combined_perks().move_speed_mult).max(0.01);
    lines.push(row(
        "Walk speed (overall)",
        format!("x{:.2} faster", 1.0 / combined_walk),
    ));
    lines.push(row(
        "Luck bonus",
        format!("+{:.0}%", buffs.luck_bonus * 100.0),
    ));

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("EQUIPPED GEAR"));
    let slots = [
        ("Feet", gear.feet.as_deref()),
        ("Neck", gear.neck.as_deref()),
        ("Ring", gear.ring.as_deref()),
        ("Pickaxe", gear.pickaxe.as_deref()),
        ("Cape", gear.cape.as_deref()),
    ];
    for (label, id_opt) in slots {
        let val = match id_opt {
            None => "(empty)".to_string(),
            Some(id) if id.starts_with("cape-of-") => {
                // synthetic cape id format: cape-of-{N}-memories
                let n = id
                    .strip_prefix("cape-of-")
                    .and_then(|r| r.strip_suffix("-memories"))
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                format!("Cape of {n} Memories")
            }
            Some(id) => crate::gear::def_by_id(id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| id.to_string()),
        };
        lines.push(row(label, val));
    }
    let perks = gear.combined_perks();
    // (combined walk-speed already shown in BUFFS · gear's component is folded in there)
    lines.push(row(
        "Stamina drain mult",
        format!("x{:.2}", perks.stamina_loss_mult),
    ));
    lines.push(row(
        "Double-fish chance",
        format!("{:.1}%", perks.double_fish_chance * 100.0),
    ));
    lines.push(row(
        "Bait-skip chance",
        format!("{:.0}%", perks.no_bait_consume_chance * 100.0),
    ));
    lines.push(row(
        "Ore letters prewritten",
        perks.ore_prewrite_letters.to_string(),
    ));
    lines.push(row("Owned ingots", ingot_count.to_string()));

    lines.push(ratatui::text::Line::from(""));
    lines.push(section("MERCHANT CAPS (today)"));
    lines.push(row("Fishmonger", format!("{fish_today}/{fish_cap} sold")));
    lines.push(row("Blacksmith", format!("{ore_today}/{ore_cap} sold")));

    let area = popup::open(frame, 96, popup::tall(lines.len(), 2));
    let block = crate::theme::screen("stats", "j/k scroll  ·  q/esc close");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let top = scroll.min(lines.len().saturating_sub(inner.height as usize)) as u16;
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).scroll((top, 0)),
        inner,
    );
}

fn section(title: &str) -> ratatui::text::Line<'static> {
    ratatui::text::Line::from(ratatui::text::Span::styled(
        format!("  {}", title),
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    ))
}

fn row(key: &str, val: String) -> ratatui::text::Line<'static> {
    ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            format!("    {:<22}", key),
            Style::default()
                .fg(Color::LightYellow)
                .add_modifier(Modifier::BOLD),
        ),
        ratatui::text::Span::raw(val),
    ])
}

fn render_settings(frame: &mut Frame, cursor: usize, s: &Settings) {
    use crate::theme;
    use ratatui::text::{Line, Span};
    // A short options list doesn't need the whole terminal. Dim the
    // backdrop and float a card, so the screen reads as a dialog instead
    // of three lines marooned in an empty frame.
    let rows: [(&str, String, &str); 4] = [
        (
            "autosave",
            format!("{}s", s.autosave_interval_secs),
            "how often progress is written to disk",
        ),
        (
            "log lines",
            s.log_lines.to_string(),
            "height of the overworld message log",
        ),
        (
            "high contrast",
            if s.high_contrast { "on" } else { "off" }.to_string(),
            "brighter glyphs, flatter backgrounds",
        ),
        (
            "refresh rate",
            s.refresh_label(),
            "overworld redraws per second (max = uncapped)",
        ),
    ];
    let card = popup::open(frame, 62, 15);
    let block = theme::panel_hint("settings", "j/k move  ·  h/l adjust  ·  q close")
        .border_style(Style::default().fg(theme::BORDER_HI))
        .padding(ratatui::widgets::Padding::new(2, 2, 1, 1));
    let inner = block.inner(card);
    frame.render_widget(block, card);

    let mut body: Vec<Line> = Vec::new();
    for (i, (k, v, note)) in rows.iter().enumerate() {
        let sel = i == cursor;
        let base = theme::row_style(i, sel);
        body.push(Line::from(vec![
            theme::cursor_span(sel),
            Span::styled(format!(" {:<18}", k), base),
            Span::styled(
                format!("\u{2039} {:^5} \u{203a}", v),
                base.fg(if sel { theme::ACCENT } else { theme::GOLD })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{:<width$}", "", width = 2), base),
        ]));
        body.push(Line::from(Span::styled(
            format!("   {note}"),
            Style::default().fg(theme::MUTE),
        )));
    }
    body.push(Line::from(""));
    body.push(Line::from(Span::styled(
        "saves keep the latest plus 3 backups and 3 redundancy copies.",
        Style::default().fg(theme::MUTE),
    )));
    frame.render_widget(
        Paragraph::new(body).wrap(ratatui::widgets::Wrap { trim: false }),
        inner,
    );
}

fn render_help(frame: &mut Frame, topic: HelpTopic, scroll: usize) {
    // The keys come from the bind table, so help cannot drift from them.
    let mut lines: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: &str| lines.push((k.to_string(), v.to_string()));
    let title = match topic {
        HelpTopic::Controls => {
            put("left click", "walk there, or up to a thing and use it");
            put("right click", "a thing's menu (talk, use, inspect); on bare ground, stop");
            for (_, cap, what) in keys::WORLD {
                put(cap, what);
            }
            put("", "");
            for b in keys::BINDS {
                put(b.cap, b.what);
            }
            put("", "");
            put("in a menu", "j/k or arrows move, enter picks, its own key or esc closes");
            put("click outside", "closes the menu; the wheel scrolls it");
            put("talking", "1-9 or j/k and enter pick a reply; enter also finishes the line");
            put("A / S / D", "building camp: tap the key shown, in a steady rhythm; esc pauses");
            put("space / click", "cooking: turn, fan, cut, flip, shake, pour (hold), pull out");
            put("circle the mouse", "cooking: stir round the pot; A or A D in rhythm mashes and kneads");
            put("esc while cooking", "plate the dish as it is (the steps left score nothing)");
            put("village cooking pot", "the cook: craft a camp set, buy pantry staples, sell dishes");
            put("lakebed entrance", "blue 'V' A-frame on a lake island. dry mineshafts are brown '#'");
            " keys  ·  h/l commands  ·  j/k scroll  ·  q close "
        }
        HelpTopic::Commands => {
            for (k, v) in [
                (":w", "save"),
                (":wq / :x / :q", "save and quit"),
                (":q!", "quit without saving"),
                (":camp / :cookbook", "the camp menu, the cookbook (c, b)"),
                (":cook <fish>", "quick: cook one fish for stamina (at a cooking pot)"),
                (":i :gear :acc :journal", "the pack, at a page (i, g, t, r)"),
                (":craft", "the pack's workbench"),
                (":t / :tasks", "quests (q)"),
                (":s / :stats", "stats (p)"),
                (":a / :achievements", "achievements (v)"),
                (":e", "fishdex (e)"),
                (":m / :map", "the explored world map (m)"),
                (":n / :notes", "notebook (n)"),
                (":o / :options", "settings (o)"),
                (":help / :c", "this help (?)"),
                (":scales", "spend scales"),
                (":bait / :tackle", "the bait and tackle counters"),
                (":smelt / :forge", "blacksmith: smelt ore, forge gear (near a smith)"),
                (":sellore", "dump ore + ingots to the smith (capped per day)"),
                (":chop", "chop the tree you're facing (woodcutting)"),
                (":feed [n]", "feed n fish to the crew (-3 hunger each)"),
                (":burn [n]", "burn n fish for biofuel (+5 x difficulty each)"),
                (":shipwright", "the hull-upgrade menu"),
                (":bounty / :abandon", "roll or drop a bounty"),
                (":travel <place> / :l", "go to a place your rod reaches / back to the surface"),
                (":k / :pool", "The Rod's loot pool (tier 202)"),
                (":perf", "the frame timing overlay"),
            ] {
                put(k, v);
            }
            " commands: : or / opens the palette  ·  h/l keys  ·  q close "
        }
    };
    let area = popup::open(frame, 104, popup::tall(lines.len(), 2));
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let key_w: u16 = 24;
    let body: Vec<ratatui::text::Line> = lines
        .into_iter()
        .map(|(k, v)| {
            ratatui::text::Line::from(vec![
                ratatui::text::Span::styled(
                    format!("  {:<width$}", k, width = key_w as usize),
                    Style::default()
                        .fg(Color::LightYellow)
                        .add_modifier(Modifier::BOLD),
                ),
                ratatui::text::Span::raw(v.to_string()),
            ])
        })
        .collect();
    let top = scroll.min(body.len().saturating_sub(inner.height as usize)) as u16;
    let p = Paragraph::new(body).wrap(ratatui::widgets::Wrap { trim: false }).scroll((top, 0));
    frame.render_widget(p, inner);
}

fn render_notes(frame: &mut Frame, buf: &NotesBuf) {
    let area = popup::open(frame, 96, 32);
    let block = crate::theme::screen("notebook", "esc to save & leave");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<ratatui::text::Line> = buf
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i == buf.cursor_row {
                let col = buf.cursor_col.min(l.chars().count());
                let mut chars: Vec<char> = l.chars().collect();
                if col >= chars.len() {
                    chars.push(' ');
                }
                let pre: String = chars[..col].iter().collect();
                let at = chars[col];
                let post: String = chars[col + 1..].iter().collect();
                ratatui::text::Line::from(vec![
                    ratatui::text::Span::raw(pre),
                    ratatui::text::Span::styled(
                        at.to_string(),
                        Style::default().fg(Color::Black).bg(Color::White),
                    ),
                    ratatui::text::Span::raw(post),
                ])
            } else {
                ratatui::text::Line::from(l.as_str())
            }
        })
        .collect();
    let top = popup::scroll_for(buf.cursor_row, lines.len(), inner.height as usize) as u16;
    let p = Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).scroll((top, 0));
    frame.render_widget(p, inner);
}


fn render_achievements(
    frame: &mut Frame,
    cursor: usize,
    snap: &crate::achievements::Snapshot,
    progress: &crate::achievements::AchievementProgress,
) {
    use ratatui::widgets::Paragraph;
    let area = popup::open(frame, 100, popup::tall(crate::achievements::chains().len() + 1, 2));
    let title = format!(
        " achievements - {} points earned, q to leave ",
        progress.points_granted
    );
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chains = crate::achievements::chains();
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    for (i, c) in chains.iter().enumerate() {
        let already = crate::achievements::tiers_unlocked(&progress.unlocked, &c.id);
        let total = c.tiers.len();
        let selected = i == cursor;
        let prefix = if selected { "\u{258c} " } else { "  " };
        let val = crate::achievements::counter_for(snap, &c.kind).unwrap_or(0);
        let row_style = if selected {
            Style::default()
                .bg(crate::theme::BG_SEL)
                .fg(crate::theme::TEXT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::TEXT)
        };
        if already >= total {
            // Maxed
            let suffix = if total == 1 {
                "(complete)".to_string()
            } else {
                format!("{} (MAX)", crate::achievements::roman(total as u32))
            };
            lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                format!("{prefix}{} {suffix}", c.title),
                row_style.fg(Color::Green),
            )));
        } else {
            let tier = &c.tiers[already];
            let next_n = (already + 1) as u32;
            let display_title = if total == 1 {
                c.title.clone()
            } else {
                format!("{} {}", c.title, crate::achievements::roman(next_n))
            };
            let bar_w = 24usize;
            let pct = if tier.target > 0 {
                (val as f32 / tier.target as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let filled = (pct * bar_w as f32) as usize;
            let bar: String = (0..bar_w)
                .map(|i| if i < filled { '=' } else { '.' })
                .collect();
            lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                format!(
                    "{prefix}{}  [{}]  {}/{}  +{}sp",
                    display_title, bar, val, tier.target, tier.reward_points
                ),
                row_style,
            )));
        }
        if selected {
            lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                format!("    kind: {}    unlocked: {}/{}", c.kind, already, total),
                Style::default().fg(crate::theme::MUTE),
            )));
        }
    }
    let top = popup::scroll_for(cursor, lines.len(), inner.height as usize) as u16;
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).scroll((top, 0)),
        inner,
    );
}

fn render_shipwright(frame: &mut Frame, cursor: usize, hull_tier: u32, valu: u64, wood: u32) {
    use ratatui::widgets::Paragraph;
    let area = popup::open(frame, 92, 16);
    let title = format!(" shipwright  j/k pick  enter buy  q close  |  {valu}$V  {wood}wood ");
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        format!(
            "  Current hull: tier {hull_tier} · {}",
            crate::player::hull_label(hull_tier)
        ),
        Style::default()
            .fg(Color::LightYellow)
            .add_modifier(Modifier::BOLD),
    )));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        format!(
            "  Ocean depth limit: {}  |  Wood stash: {wood}  |  Valu: {valu}",
            match crate::player::ocean_depth_max(hull_tier) {
                u32::MAX => "unlimited (Fog Sea)".to_string(),
                v => format!("{v} tiles"),
            }
        ),
        Style::default().fg(crate::theme::MUTE),
    )));
    lines.push(ratatui::text::Line::from(""));
    // Tier rows 0..=6 · show all upgrades + their state. cursor index is
    // the *from* tier, so cursor==hull_tier is the next buyable row.
    for from in 0u32..=5 {
        let selected = (from as usize) == cursor;
        let prefix = if selected { "\u{258c} " } else { "  " };
        let (state, fg) = if from < hull_tier {
            ("[owned]   ", crate::theme::MUTE)
        } else if from == hull_tier {
            ("[next]    ", Color::LightGreen)
        } else {
            ("[locked]  ", Color::Rgb(80, 80, 80))
        };
        let (cv, cw) = crate::player::hull_upgrade_cost(from).unwrap_or((0, 0));
        let to = from + 1;
        let line_str = format!(
            "{prefix}{state}tier {from} -> {to}  {}  ({cv}$V  + {cw}wood)",
            crate::player::hull_label(to)
        );
        let style = if selected {
            Style::default()
                .fg(fg)
                .bg(crate::theme::BG_SEL)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(fg)
        };
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            line_str, style,
        )));
    }
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        "  Crew Hunger ticks up 1 per catch made on the boat. :feed <n> drops 3 each.".to_string(),
        Style::default().fg(crate::theme::MUTE),
    )));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        "  Biofuel drains 1 per boat-step. :burn <n> yields 5 × difficulty per fish.".to_string(),
        Style::default().fg(crate::theme::MUTE),
    )));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        "  Empty tank = dumped back at the home pier.".to_string(),
        Style::default().fg(crate::theme::MUTE),
    )));
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }),
        inner,
    );
}

/// The bait counter: the village shop, or a merchant's pack when `who`
/// names the merchant. `rows` is `App::bait_rows`.
fn render_bait_shop(
    frame: &mut Frame,
    cursor: usize,
    rows: &[(&'static crate::bait::BaitDef, Option<u64>)],
    who: Option<&str>,
    stock: &crate::bait::BaitStock,
    valu: u64,
) {
    use crate::theme;
    use ratatui::text::{Line, Span};
    let area = popup::open(frame, 112, popup::tall(rows.len() + 1, 3).max(24));
    let active = stock.active.as_deref().and_then(crate::bait::def_by_id);
    let block = theme::screen(
        format!(
            "{}  ·  active: {}  ·  {valu}$V",
            who.unwrap_or("bait shop"),
            active.map(|d| d.name.as_str()).unwrap_or("none")
        ),
        "j/k pick  ·  enter buy  ·  e equip  ·  u unequip  ·  q close",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (list, card) = preview::split(inner);
    let name_w = (list.width as usize).saturating_sub(2 + 7 + 6 + 10 + 2).clamp(8, 24);
    let eff_w = (list.width as usize).saturating_sub(2 + 7 + name_w + 6 + 10 + 1);
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        format!("  {:<7}{:<name_w$} {:>5} {:>9} {:<eff_w$}", "", "bait", "own", "price", " effect"),
        Style::default().fg(theme::DIM).bg(theme::BG_HEAD).add_modifier(Modifier::BOLD),
    ))];
    let visible = (list.height as usize).saturating_sub(1);
    let start = popup::scroll_for(cursor, rows.len(), visible);
    for (i, &(d, price)) in rows.iter().enumerate().skip(start).take(visible) {
        let sel = i == cursor;
        let row = theme::row_style(i, sel);
        let owned = stock.count(&d.id);
        let is_active = stock.active.as_deref() == Some(d.id.as_str());
        let (tag, fg) = if is_active {
            ("ACTIVE", theme::GREEN)
        } else if price.is_some_and(|p| p > valu) {
            ("SHORT", theme::RED)
        } else if price.is_none() {
            ("WILD", theme::MAGENTA)
        } else {
            ("", theme::TEXT)
        };
        let name: String = d.name.chars().take(name_w).collect();
        let eff: String = format!(" +{:.0}% {}", d.magnitude * 100.0, d.effect.replace('_', " ")).chars().take(eff_w).collect();
        lines.push(Line::from(vec![
            Span::styled(if sel { "\u{258c} " } else { "  " }, row.fg(theme::ACCENT)),
            Span::styled(format!("{tag:<7}"), row.fg(fg).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{name:<name_w$} {owned:>5} "), if sel { row.add_modifier(Modifier::BOLD) } else { row }),
            Span::styled(format!("{:>9}", price.map(|c| format!("{c}$V")).unwrap_or_else(|| "-".into())), row.fg(theme::GOLD)),
            Span::styled(format!("{eff:<eff_w$}"), row.fg(theme::DIM)),
        ]));
    }
    if rows.is_empty() {
        lines.push(Line::from(Span::styled("  Nothing for sale.", Style::default().fg(theme::MUTE))));
    }
    frame.render_widget(Paragraph::new(lines), list);

    if let (Some(c), Some(&(d, price))) = (card, rows.get(cursor)) {
        let pct = |m: f32| (m as f64 * 100.0).round();
        let was = active.filter(|a| a.effect == d.effect).map(|a| pct(a.magnitude)).unwrap_or(0.0);
        let mut body = vec![
            preview::versus(&d.effect.replace('_', " "), pct(d.magnitude), was, "%", true),
            preview::stat("owned", format!("{}", stock.count(&d.id)), theme::TEXT),
            preview::stat("price", price.map(|p| format!("{p}$V each")).unwrap_or_else(|| "not sold".into()), theme::GOLD),
        ];
        if d.bite_speed > 0.0 {
            body.push(preview::stat("bite", format!("-{:.0}% wait", d.bite_speed * 100.0), theme::GREEN));
        }
        body.push(Line::from(""));
        body.extend(preview::blurb(&d.description, c.width.saturating_sub(2), 3));
        preview::card(frame, c, &d.name, Some(preview::bait(&d.id)), body);
    }
}

fn render_tackle_shop(
    frame: &mut Frame,
    slot_idx: usize,
    cursor: usize,
    equipped: &crate::tackle::EquippedTackle,
    valu: u64,
) {
    use crate::tackle::Slot;
    use crate::theme;
    use ratatui::text::{Line, Span};
    let slot = Slot::ALL[slot_idx % Slot::ALL.len()];
    let defs = crate::tackle::defs_for_slot(slot);
    let area = popup::open(frame, 112, popup::tall(defs.len() + 3, 3).max(24));
    let owned = equipped.tier(slot);
    let block = theme::screen(
        format!("tackle  ·  {}  ·  T{owned} worn  ·  {valu}$V", slot.label()),
        "h/l slot  ·  j/k pick  ·  enter buy  ·  q close",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (list, card) = preview::split(inner);
    let mut tabs: Vec<Span> = vec![Span::raw(" ")];
    for (i, s) in Slot::ALL.iter().enumerate() {
        let st = if i == slot_idx { theme::tab_active() } else { Style::default().fg(theme::MUTE) };
        tabs.push(Span::styled(format!(" {} ", s.label()), st));
        tabs.push(Span::raw(" "));
    }
    let name_w = (list.width as usize).saturating_sub(2 + 8 + 4 + 11 + 2).clamp(8, 26);
    let eff_w = (list.width as usize).saturating_sub(2 + 8 + 4 + name_w + 11 + 1);
    let mut lines: Vec<Line> = vec![
        Line::from(tabs),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {:<8}{:<4}{:<name_w$} {:>10} {:<eff_w$}", "", "tier", "piece", "price", " effect"),
            Style::default().fg(theme::DIM).bg(theme::BG_HEAD).add_modifier(Modifier::BOLD),
        )),
    ];
    let visible = (list.height as usize).saturating_sub(3);
    let start = popup::scroll_for(cursor, defs.len(), visible);
    for (i, d) in defs.iter().enumerate().skip(start).take(visible) {
        let sel = i == cursor;
        let row = theme::row_style(i, sel);
        let (tag, fg) = if d.tier <= owned {
            ("OWNED", theme::GREEN)
        } else if d.tier == owned + 1 && d.cost <= valu {
            ("BUY", theme::GOLD)
        } else if d.tier == owned + 1 {
            ("SHORT", theme::RED)
        } else {
            ("LOCKED", theme::MUTE)
        };
        let name: String = d.name.chars().take(name_w).collect();
        let eff: String = format!(" +{:.0}% {}", d.magnitude * 100.0, d.effect.replace('_', " ")).chars().take(eff_w).collect();
        lines.push(Line::from(vec![
            Span::styled(if sel { "\u{258c} " } else { "  " }, row.fg(theme::ACCENT)),
            Span::styled(format!("{tag:<8}"), row.fg(fg).add_modifier(Modifier::BOLD)),
            Span::styled(format!("T{:<3}{name:<name_w$} ", d.tier), if sel { row.add_modifier(Modifier::BOLD) } else { row }),
            Span::styled(format!("{:>10}", format!("{}$V", d.cost)), row.fg(theme::GOLD)),
            Span::styled(format!("{eff:<eff_w$}"), row.fg(theme::DIM)),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), list);

    if let (Some(c), Some(d)) = (card, defs.get(cursor)) {
        let pct = |m: f32| (m as f64 * 100.0).round();
        let worn = defs.iter().find(|w| w.tier == owned);
        let was = worn.filter(|w| w.effect == d.effect).map(|w| pct(w.magnitude)).unwrap_or(0.0);
        let mut body = vec![
            preview::versus(&d.effect.replace('_', " "), pct(d.magnitude), was, "%", true),
            preview::versus("tier", d.tier as f64, owned as f64, "", true),
            preview::stat("price", format!("{}$V", d.cost), theme::GOLD),
        ];
        if !d.set.is_empty() {
            body.push(preview::stat("set", d.set.clone(), theme::MAGENTA));
        }
        body.push(Line::from(""));
        body.extend(preview::blurb(&d.description, c.width.saturating_sub(2), 3));
        preview::card(frame, c, &d.name, Some(preview::tackle(slot, d.tier)), body);
    }
}

fn render_mining(frame: &mut Frame, m: &crate::mining::Mining) {
    let area = popup::open(frame, (m.ore.name.chars().count() as u16 + 8).max(48), 11);
    let block = crate::theme::screen("mining", "");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let typed_len = m.typed.chars().count();
    let mut spans: Vec<ratatui::text::Span> = Vec::new();
    for (i, c) in m.ore.name.chars().enumerate() {
        let style = if i < typed_len {
            Style::default()
                .fg(m.ore.color)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Rgb(60, 60, 60))
        };
        spans.push(ratatui::text::Span::styled(c.to_string(), style));
    }
    let title_line = ratatui::text::Line::from(spans).alignment(Alignment::Center);
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(""));
    lines.push(
        ratatui::text::Line::from(ratatui::text::Span::styled(
            "type the ore's name",
            Style::default().fg(crate::theme::MUTE),
        ))
        .alignment(Alignment::Center),
    );
    lines.push(ratatui::text::Line::from(""));
    lines.push(title_line);
    lines.push(ratatui::text::Line::from(""));
    lines.push(
        ratatui::text::Line::from(ratatui::text::Span::styled(
            "(esc to leave)",
            Style::default().fg(crate::theme::MUTE),
        ))
        .alignment(Alignment::Center),
    );
    let p = Paragraph::new(lines);
    frame.render_widget(p, inner);
}

fn render_perf_overlay(frame: &mut Frame) {
    let full = viewport(frame);
    let snap = crate::perf::snapshot();
    // Compact centered panel · leave the world visible around it.
    let w = 78u16.min(full.width.saturating_sub(4));
    let h = ((snap.len() as u16) + 6).min(full.height.saturating_sub(4));
    if w < 40 || h < 6 {
        return;
    }
    let area = Rect {
        x: full.x + (full.width.saturating_sub(w)) / 2,
        y: full.y + (full.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, area);
    let title = format!(" perf · {} phases · esc/q close ", snap.len());
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut rows: Vec<(&'static str, u64, u64, u64, u64)> = snap
        .iter()
        .map(|(name, r)| (*name, r.mean(), r.p95(), r.max(), r.last()))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        format!(
            "  {:<28} {:>9} {:>9} {:>9} {:>9}",
            "phase", "mean(us)", "p95(us)", "max(us)", "last(us)"
        ),
        Style::default()
            .fg(crate::theme::MUTE)
            .add_modifier(Modifier::BOLD),
    )));
    lines.push(ratatui::text::Line::from(""));
    for (name, mean, p95, max, last) in rows {
        let hot = mean >= 5_000;
        let style = if hot {
            Style::default()
                .fg(Color::Rgb(220, 110, 60))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::TEXT)
        };
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            format!("  {name:<28} {mean:>9} {p95:>9} {max:>9} {last:>9}"),
            style,
        )));
    }
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        "  hot rows highlighted (mean >= 5ms). budget = 50ms/frame at 20fps.",
        Style::default().fg(crate::theme::MUTE),
    )));
    let p = Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false });
    frame.render_widget(p, inner);
}

fn render_lure_bench(frame: &mut Frame, cursor: usize, stock: &crate::bait::BaitStock, valu: u64) {
    let area = popup::open(frame, 84, popup::tall(crate::lure_recipes::recipes().len() + 5, 2));
    let title = format!(" bait bench · j/k pick · enter craft · esc leave · {valu}$V ");
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let recipes = crate::lure_recipes::recipes();
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(""));
    for (i, r) in recipes.iter().enumerate() {
        let prefix = if i == cursor { "\u{258c} " } else { "  " };
        let style = if i == cursor {
            crate::theme::sel_row()
        } else {
            Style::default().fg(crate::theme::TEXT)
        };
        let out_label = crate::bait::def_by_id(&r.output_bait_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| r.output_bait_id.clone());
        let head = format!(
            "{prefix}{}  -> {} (x{})  [{}$V]",
            r.name, out_label, r.output_count, r.valu_cost
        );
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            head, style,
        )));
        if i == cursor {
            for inp in &r.inputs {
                let have = stock.count(&inp.bait_id);
                let label = crate::bait::def_by_id(&inp.bait_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| inp.bait_id.clone());
                let ok = have >= inp.count;
                let row = format!("    - {}x {} (have {})", inp.count, label, have);
                let row_color = if ok { crate::theme::MUTE } else { Color::Red };
                lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                    row,
                    Style::default().fg(row_color),
                )));
            }
        }
    }
    let top = popup::scroll_for(cursor + 1, lines.len(), inner.height as usize) as u16;
    let p = Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).scroll((top, 0));
    frame.render_widget(p, inner);
}

fn render_scales(
    frame: &mut Frame,
    cursor: usize,
    bank: u64,
    spent: &std::collections::BTreeMap<String, u32>,
) {
    let area = popup::open(frame, 76, popup::tall(App::SCALES_AXES.len() + 3, 2));
    let title = format!(" scales · j/k pick · enter spend 1 · esc leave · bank {bank} ");
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(""));
    for (i, axis) in App::SCALES_AXES.iter().enumerate() {
        let s = spent.get(*axis).copied().unwrap_or(0);
        let prefix = if i == cursor { "\u{258c} " } else { "  " };
        let pct = (s as f32) * 0.05;
        let line = format!("{prefix}{axis:14} {s:4}/1000  +{pct:.2}%");
        let style = if i == cursor {
            crate::theme::sel_row()
        } else {
            Style::default().fg(crate::theme::TEXT)
        };
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            line, style,
        )));
    }
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        "  each spent scale = +0.05% on the chosen axis. cap 1000 / axis.",
        Style::default().fg(crate::theme::MUTE),
    )));
    let p = Paragraph::new(lines);
    frame.render_widget(p, inner);
}

fn render_bug_catch(frame: &mut Frame, b: &crate::bug_catch::BugCatch, tick: u64) {
    let area = popup::open(frame, 84, 9);
    let secs_left = if b.deadline_tick > tick {
        ((b.deadline_tick - tick) as f32 / 20.0).ceil() as u32
    } else {
        0
    };
    let in_zone = b.in_target();
    let title = format!(
        " bug net · space/f to swing · esc to leave · {secs_left}s · {}/{} swings ",
        b.attempts_left,
        crate::bug_catch::MAX_ATTEMPTS,
    );
    let border = if in_zone {
        Color::LightGreen
    } else {
        Color::Yellow
    };
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let bar_width: usize = 60;
    let lo = (b.target_lo * bar_width as f32) as usize;
    let hi = ((b.target_hi * bar_width as f32) as usize).min(bar_width.saturating_sub(1));
    let cursor = (b.cursor * bar_width as f32) as usize;
    let mut spans: Vec<ratatui::text::Span> = Vec::with_capacity(bar_width + 2);
    spans.push(ratatui::text::Span::raw("["));
    for i in 0..bar_width {
        if i == cursor {
            spans.push(ratatui::text::Span::styled(
                "|",
                Style::default()
                    .fg(if in_zone {
                        Color::LightGreen
                    } else {
                        Color::White
                    })
                    .add_modifier(Modifier::BOLD),
            ));
        } else if i >= lo && i <= hi {
            spans.push(ratatui::text::Span::styled(
                "=",
                Style::default().fg(Color::Green),
            ));
        } else {
            spans.push(ratatui::text::Span::styled(
                "-",
                Style::default().fg(crate::theme::MUTE),
            ));
        }
    }
    spans.push(ratatui::text::Span::raw("]"));
    let bar_line = ratatui::text::Line::from(spans).alignment(Alignment::Center);

    let bug_name = crate::bugs::def_by_id(&b.bug_id)
        .map(|d| d.name.as_str())
        .unwrap_or(&b.bug_id);
    let label = ratatui::text::Line::from(ratatui::text::Span::styled(
        format!("after the {bug_name}"),
        Style::default().fg(crate::theme::MUTE),
    ))
    .alignment(Alignment::Center);

    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(""));
    lines.push(label);
    lines.push(ratatui::text::Line::from(""));
    lines.push(bar_line);
    let p = Paragraph::new(lines);
    frame.render_widget(p, inner);
}

fn render_chopping(frame: &mut Frame, c: &crate::chop::Chopping, tick: u64) {
    let area = popup::open(frame, (c.sequence.len() as u16 * 3 + 6).max(64), 12);
    let lockout_secs = if c.is_locked(tick) {
        ((c.lockout_until_tick - tick) as f32 / 20.0).ceil() as u32
    } else {
        0
    };
    let title_color = if lockout_secs > 0 {
        Color::Red
    } else {
        Color::LightGreen
    };
    let title = if lockout_secs > 0 {
        format!(" chopping · LOCKED OUT {lockout_secs}s · Esc to leave ")
    } else {
        " chopping · type the F/G/H/J sequence · Esc to leave ".to_string()
    };
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Sequence row: typed prefix bright green, current letter highlighted,
    // remaining dim gray.
    let mut spans: Vec<ratatui::text::Span> = Vec::with_capacity(c.sequence.len() * 2);
    for (i, ch) in c.sequence.iter().enumerate() {
        let label = format!(" {} ", ch.to_ascii_uppercase());
        let style = if i < c.typed {
            Style::default()
                .fg(Color::Black)
                .bg(Color::LightGreen)
                .add_modifier(Modifier::BOLD)
        } else if i == c.typed {
            if lockout_secs > 0 {
                Style::default()
                    .fg(crate::theme::TEXT)
                    .bg(Color::Red)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            }
        } else {
            Style::default().fg(crate::theme::MUTE)
        };
        spans.push(ratatui::text::Span::styled(label, style));
    }
    let seq_line = ratatui::text::Line::from(spans).alignment(Alignment::Center);

    let progress = format!(
        " {}/{}  (yield: +{} wood) ",
        c.typed,
        c.sequence.len(),
        c.wood_yield
    );

    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(""));
    lines.push(seq_line);
    lines.push(ratatui::text::Line::from(""));
    lines.push(
        ratatui::text::Line::from(ratatui::text::Span::styled(
            progress,
            Style::default().fg(crate::theme::MUTE),
        ))
        .alignment(Alignment::Center),
    );
    if lockout_secs > 0 {
        lines.push(ratatui::text::Line::from(""));
        lines.push(
            ratatui::text::Line::from(ratatui::text::Span::styled(
                format!("wrong key. keys ignored for {lockout_secs}s."),
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ))
            .alignment(Alignment::Center),
        );
    }
    let p = Paragraph::new(lines);
    frame.render_widget(p, inner);
}

fn render_sell_gear(
    frame: &mut Frame,
    cursor: usize,
    owned: &[String],
    equipped: &std::collections::HashSet<String>,
    valu_mult: f32,
    ore_sold_today: u32,
    cap: u32,
) {
    let area = popup::open(frame, 80, popup::tall(owned.len().max(1), 2));
    let block = crate::theme::screen(
        format!("sell forged gear  ·  today {ore_sold_today}/{cap}"),
        "j/k pick  ·  enter sell  ·  q back",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    if owned.is_empty() {
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            "you haven't forged anything yet",
            Style::default().fg(crate::theme::MUTE),
        )));
    } else {
        for (i, id) in owned.iter().enumerate() {
            let def = crate::gear::def_by_id(id);
            let name = def.map(|d| d.name.clone()).unwrap_or_else(|| id.clone());
            let ingot_total: u64 = def
                .map(|d| {
                    d.recipe
                        .ingots
                        .iter()
                        .map(|(n, q)| {
                            crate::mining::ore_by_name(n)
                                .map(|o| o.ingot_value() * (*q as u64))
                                .unwrap_or(0)
                        })
                        .sum::<u64>()
                })
                .unwrap_or(0);
            let price = ((ingot_total as f32) * 1.10 * valu_mult).round() as u64;
            let worn = if equipped.contains(id) {
                " (equipped · will unequip)"
            } else {
                ""
            };
            let prefix = if i == cursor { "\u{258c} " } else { "  " };
            let style = if i == cursor {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::LightRed)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::theme::TEXT)
            };
            lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                format!("{prefix}{:<28} {price}$V{}", name, worn),
                style,
            )));
        }
    }
    let top = popup::scroll_for(cursor, lines.len(), inner.height as usize) as u16;
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), inner);
}

fn render_blacksmith_menu(
    frame: &mut Frame,
    cursor: u8,
    _smeltable_rows: usize,
    _forgeable_rows: usize,
    raw_ore: u32,
    ingots: u32,
    ore_sold_today: u32,
    cap: u32,
) {
    let area = popup::open(frame, 88, 12);
    let block = crate::theme::screen("blacksmith", "j/k pick, Enter select, q/esc leave");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        format!(
            "  raw ore: {raw_ore}    ingots: {ingots}    today's cart: {ore_sold_today}/{cap}",
        ),
        Style::default().fg(crate::theme::MUTE),
    )));
    lines.push(ratatui::text::Line::from(""));
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        "  (smelt at the Smelter (S), forge at the Forge (F) · both next to the smith)",
        Style::default().fg(crate::theme::MUTE),
    )));
    lines.push(ratatui::text::Line::from(""));
    let options = [
        ("Sell ore + ingots (up to today's cap)".to_string()),
        ("Sell forged gear (10% over ingot value)".to_string()),
        ("Leave".to_string()),
    ];
    for (i, label) in options.iter().enumerate() {
        let prefix = if i as u8 == cursor { "> " } else { "  " };
        let style = if i as u8 == cursor {
            Style::default()
                .fg(Color::Black)
                .bg(Color::LightRed)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::TEXT)
        };
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            format!("{prefix}{label}"),
            style,
        )));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_smelt(
    frame: &mut Frame,
    cursor: usize,
    typed: &str,
    avail: Vec<(&'static crate::mining::OreDef, u32)>,
    ingots: &std::collections::BTreeMap<String, u32>,
) {
    let area = popup::open(frame, 96, popup::tall(avail.len().max(1) + 2, 2));
    let block = crate::theme::screen(
        "smelting",
        "j/k pick ore · type the ore's name to smelt one ingot · esc to leave",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    if avail.is_empty() {
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            "no ore stacks large enough to smelt",
            Style::default().fg(crate::theme::MUTE),
        )));
    } else {
        for (i, (ore, raw)) in avail.iter().enumerate() {
            let ing = ingots.get(ore.name).copied().unwrap_or(0);
            let prefix = if i == cursor { "\u{258c} " } else { "  " };
            let style = if i == cursor {
                Style::default()
                    .fg(Color::Black)
                    .bg(ore.color)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ore.color)
            };
            lines.push(ratatui::text::Line::from(vec![
                ratatui::text::Span::styled(
                    format!(
                        "{prefix}{:<10}  raw {:>4}  ingots {:>4}  (cost {} raw / ingot, tier {})",
                        ore.name, raw, ing, ore.ore_per_ingot, ore.tier,
                    ),
                    style,
                ),
            ]));
        }
    }
    lines.push(ratatui::text::Line::from(""));
    // typed-progress bar for the selected ore's name
    let target = avail
        .get(cursor.min(avail.len().saturating_sub(1)))
        .map(|(o, _)| o.name)
        .unwrap_or("");
    let typed_n = typed.chars().count();
    let mut spans: Vec<ratatui::text::Span> = Vec::new();
    spans.push(ratatui::text::Span::raw("type: "));
    for (i, c) in target.chars().enumerate() {
        let style = if i < typed_n {
            Style::default()
                .fg(Color::LightYellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::MUTE)
        };
        spans.push(ratatui::text::Span::styled(c.to_string(), style));
    }
    lines.push(ratatui::text::Line::from(spans));
    render_list_with_footer(frame, inner, lines, 2, cursor);
}

fn render_forge(
    frame: &mut Frame,
    cursor: usize,
    typed: &str,
    avail: Vec<&'static crate::gear::GearDef>,
    ingots: &std::collections::BTreeMap<String, u32>,
    valu: u64,
    bs_level: u32,
) {
    let area = popup::open(frame, 110, popup::tall(avail.len().max(1) + 2, 2));
    let block = crate::theme::screen(
        format!("forging  ·  blacksmithing lv {bs_level}"),
        "j/k pick  ·  type the item name  ·  esc leave",
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines: Vec<ratatui::text::Line> = Vec::new();
    if avail.is_empty() {
        lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
            "no eligible recipes · smelt ingots, level up Blacksmithing, or save valu",
            Style::default().fg(crate::theme::MUTE),
        )));
    } else {
        let _ = valu;
        let _ = ingots;
        for (i, def) in avail.iter().enumerate() {
            let prefix = if i == cursor { "\u{258c} " } else { "  " };
            let style = if i == cursor {
                crate::theme::sel_row()
            } else {
                Style::default().fg(crate::theme::TEXT)
            };
            let recipe = def
                .recipe
                .ingots
                .iter()
                .map(|(id, q)| format!("{q}x {id}"))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
                format!(
                    "{prefix}{:<28} t{}  bs≥{}  cost {}: {}",
                    def.name, def.tier, def.min_blacksmithing_level, def.recipe.valu, recipe,
                ),
                style,
            )));
        }
    }
    lines.push(ratatui::text::Line::from(""));
    // typed-progress bar for the selected def name
    let target = avail
        .get(cursor.min(avail.len().saturating_sub(1)))
        .map(|d| d.name.to_ascii_lowercase())
        .unwrap_or_default();
    let typed_n = typed.chars().count();
    let mut spans: Vec<ratatui::text::Span> = Vec::new();
    spans.push(ratatui::text::Span::raw("type: "));
    for (i, c) in target.chars().enumerate() {
        let style = if i < typed_n {
            Style::default()
                .fg(Color::LightMagenta)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::MUTE)
        };
        spans.push(ratatui::text::Span::styled(c.to_string(), style));
    }
    lines.push(ratatui::text::Line::from(spans));
    render_list_with_footer(frame, inner, lines, 2, cursor);
}

/// A cursor list whose last `foot` lines stay pinned under it while the
/// rest scrolls to keep row `cursor` in view.
fn render_list_with_footer(frame: &mut Frame, inner: Rect, mut lines: Vec<ratatui::text::Line<'static>>, foot: usize, cursor: usize) {
    let foot = foot.min(lines.len());
    let tail = lines.split_off(lines.len() - foot);
    let fh = (foot as u16).min(inner.height);
    let list = Rect { height: inner.height - fh, ..inner };
    let top = popup::scroll_for(cursor, lines.len(), list.height as usize) as u16;
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), list);
    frame.render_widget(Paragraph::new(tail), Rect { y: list.bottom(), height: fh, ..inner });
}

fn render_name_prompt(frame: &mut Frame, buf: &str) {
    let area = popup::open(frame, 64, 20);

    let outer = crate::theme::screen("fishcli", "");
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let mid_y = inner.y + inner.height / 2;
    let title = "    /\\___\\";
    let body_lines = [
        "",
        "          welcome.",
        "",
        "         what's your name, angler?",
        "",
        &format!("            > {buf}_"),
        "",
        "         (enter to confirm)",
    ];
    let title_p = Paragraph::new(title)
        .style(Style::default().fg(Color::Cyan))
        .alignment(Alignment::Center);
    let title_area = Rect {
        x: inner.x,
        y: mid_y.saturating_sub(8),
        width: inner.width,
        height: 1,
    };
    frame.render_widget(title_p, title_area);

    let body: Vec<ratatui::text::Line> = body_lines
        .iter()
        .map(|l| ratatui::text::Line::from(*l))
        .collect();
    let body_p = Paragraph::new(body)
        .style(Style::default().fg(crate::theme::TEXT))
        .alignment(Alignment::Center);
    let body_area = Rect {
        x: inner.x,
        y: mid_y.saturating_sub(6),
        width: inner.width,
        height: 10.min(inner.height.saturating_sub(2)),
    };
    frame.render_widget(body_p, body_area);
}

/// Tiny consonant-vowel name generator. Picks 2-3 CV pairs to make names
/// like "Tibo" or "Karuna". Used to give friendly faceless figures a name.
fn random_friendly_name(rng: &mut u32) -> String {
    const C: &[&str] = &[
        "b", "d", "f", "g", "h", "j", "k", "l", "m", "n", "p", "r", "s", "t", "v", "w", "z",
    ];
    const V: &[&str] = &["a", "e", "i", "o", "u"];
    let pairs = 2 + (crate::fish::next_rand_f32(rng) * 2.0) as usize;
    let mut s = String::new();
    for _ in 0..pairs {
        let ci = (crate::fish::next_rand_f32(rng) * C.len() as f32) as usize % C.len();
        let vi = (crate::fish::next_rand_f32(rng) * V.len() as f32) as usize % V.len();
        s.push_str(C[ci]);
        s.push_str(V[vi]);
    }
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => s,
    }
}

/// Vim-style status strip: a solid mode chip on the left, then the live
/// command buffer (or a muted key reminder) on the themed bar.
fn render_cmdline(frame: &mut Frame, area: Rect, mode: &Mode, right: Option<String>) {
    use crate::theme;
    frame.render_widget(Clear, area);
    // No modes: a key legend where the mode chip was. The palette is a
    // popup of its own (`render_palette`).
    let _ = mode;
    let (chip, chip_fg, chip_bg, rest, rest_style) = (
        " fishcli ",
        theme::BG,
        theme::ACCENT,
        format!("  {}", keys::legend()),
        Style::default().fg(theme::MUTE),
    );
    let right = right.unwrap_or_default();
    let used = chip.chars().count() + rest.chars().count() + right.chars().count();
    let pad = (area.width as usize).saturating_sub(used);
    let line = ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            chip,
            Style::default()
                .fg(chip_fg)
                .bg(chip_bg)
                .add_modifier(Modifier::BOLD),
        ),
        ratatui::text::Span::styled(rest, rest_style.bg(theme::BG_HEAD)),
        ratatui::text::Span::styled(" ".repeat(pad), Style::default().bg(theme::BG_HEAD)),
        ratatui::text::Span::styled(right, Style::default().fg(theme::DIM).bg(theme::BG_HEAD)),
    ]);
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme::BG_HEAD)),
        area,
    );
}

/// The command palette: a one-line popup prompt, centred over the world.
fn render_palette(frame: &mut Frame, buf: &str) {
    let area = popup::open(frame, 64, 3);
    let block = crate::theme::popup("command").title_bottom(crate::theme::hint("enter run  ·  esc close").alignment(Alignment::Right));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let line = ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(" :", Style::default().fg(crate::theme::GOLD).add_modifier(Modifier::BOLD)),
        ratatui::text::Span::styled(format!("{buf}\u{2588}"), Style::default().fg(crate::theme::TEXT).add_modifier(Modifier::BOLD)),
    ]);
    frame.render_widget(Paragraph::new(line), inner);
}

/// Purse chip. Gold on a dark slab so it reads as a coin counter rather
/// than another bordered menu.
///
/// When the balance moves it flashes: the border and the amount pick up a
/// travelling gradient sweep that fades out over about a second. Green
/// for income, red for spend. This is the one piece of permanent HUD that
/// animates, and only when there's news.
fn render_valu(
    frame: &mut Frame,
    area: Rect,
    text: &str,
    flash: f32,
    gain: bool,
    tick: u64,
) {
    use crate::theme;
    frame.render_widget(Clear, area);
    let hot = if gain { theme::GREEN } else { theme::RED };
    let amount: Vec<ratatui::text::Span> = if flash > 0.01 {
        theme::gradient_sweep(text, theme::GOLD, theme::GOLD, hot, tick, flash)
    } else {
        vec![ratatui::text::Span::styled(
            text.to_string(),
            Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
        )]
    };
    let mut body = vec![ratatui::text::Span::styled(
        "\u{25c8} ",
        Style::default()
            .fg(theme::mix(theme::GOLD, hot, flash))
            .add_modifier(Modifier::BOLD),
    )];
    body.extend(amount);

    let border_base = theme::mix(theme::GOLD, theme::BG, 0.55);
    let border = theme::mix(border_base, hot, flash * 0.9);
    let block = theme::frame()
        .border_style(Style::default().fg(border))
        .title(ratatui::text::Line::from(vec![
            ratatui::text::Span::raw(" "),
            ratatui::text::Span::styled(
                " purse ",
                Style::default()
                    .fg(theme::mix(theme::GOLD, hot, flash))
                    .bg(theme::BG_HEAD),
            ),
            ratatui::text::Span::raw(" "),
        ]));
    let p = Paragraph::new(ratatui::text::Line::from(body))
        .alignment(Alignment::Right)
        .block(block);
    frame.render_widget(p, area);
}

/// 1-row horizontal gauge: bracketed filled/empty cells and a centered
/// numeric readout. Colors shift green -> yellow -> red as stamina drops
/// so the player can read the bar at a glance.
fn render_boat_hud(
    frame: &mut Frame,
    area: Rect,
    hull_tier: u32,
    crew_hunger: u32,
    biofuel: u32,
    wood: u32,
    cur_depth: u32,
    max_depth: u32,
) {
    if area.width < 10 {
        return;
    }
    let hull = crate::player::hull_label(hull_tier);
    // Hunger ramps red-orange as it climbs; biofuel goes red as it drops.
    let hunger_color = if crew_hunger >= 80 {
        Color::Red
    } else if crew_hunger >= 50 {
        Color::Yellow
    } else {
        Color::LightGreen
    };
    let fuel_color = if biofuel <= 20 {
        Color::Red
    } else if biofuel <= 60 {
        Color::Yellow
    } else {
        Color::LightCyan
    };
    // Depth painted yellow as you approach the hull limit, red when you're
    // about to be refused the next step. Fog Sea (>=32, hull tier 6+) shows
    // as 'FOG' instead of a number since the limit is uncapped.
    let max_label = if max_depth == u32::MAX {
        "∞".to_string()
    } else {
        max_depth.to_string()
    };
    let in_fog = cur_depth >= 32;
    let depth_color = if in_fog {
        Color::Rgb(180, 180, 220)
    } else if max_depth != u32::MAX && cur_depth + 1 >= max_depth {
        Color::Red
    } else if max_depth != u32::MAX && cur_depth * 3 >= max_depth * 2 {
        Color::Yellow
    } else {
        Color::LightBlue
    };
    let line = ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            format!("[{hull}] "),
            Style::default()
                .fg(Color::LightYellow)
                .add_modifier(Modifier::BOLD),
        ),
        ratatui::text::Span::styled(
            format!("depth {cur_depth:>2}/{max_label} "),
            Style::default().fg(depth_color),
        ),
        ratatui::text::Span::styled(
            format!("hunger {crew_hunger:>3}/100 "),
            Style::default().fg(hunger_color),
        ),
        ratatui::text::Span::styled(
            format!("fuel {biofuel:>3}/200 "),
            Style::default().fg(fuel_color),
        ),
        ratatui::text::Span::styled(
            format!("wood {wood} "),
            Style::default().fg(Color::Rgb(180, 120, 60)),
        ),
    ]);
    let para = Paragraph::new(line).alignment(Alignment::Left);
    frame.render_widget(para, area);
}

/// Stamina fraction below which the fill leans amber.
const STAMINA_WARN: f32 = 0.4;
/// Below this it leans red and the slow breath fades in.
const STAMINA_LOW: f32 = 0.2;
/// Low-stamina breath period: 60 ticks, 3 s at 20 Hz.
const STAMINA_BREATH_TICKS: u64 = 60;
/// Empty part of the stamina bar, a step above the panel.
const STAMINA_TRACK: Color = Color::Rgb(32, 41, 53);
/// `stamina_trail_hold` while the ghost has caught up.
const TRAIL_IDLE: u8 = u8::MAX;
/// Ticks the ghost holds still after a fresh spend (0.4 s).
const TRAIL_HOLD: u8 = 8;

/// One tick of the stamina bar's ghost segment. Gains snap it up with the
/// fill; a fresh spend holds it for `TRAIL_HOLD` ticks, then it eases down
/// onto the fill (about a second for a typical spend).
fn ease_stamina_trail(trail: f32, hold: &mut u8, cur: f32, max: f32) -> f32 {
    if cur >= trail - max * 0.004 {
        *hold = TRAIL_IDLE;
        return cur;
    }
    if *hold == TRAIL_IDLE {
        *hold = TRAIL_HOLD;
    }
    if *hold > 0 {
        *hold -= 1;
        return trail;
    }
    (trail - ((trail - cur) * 0.15 + max * 0.002)).max(cur)
}

fn render_stamina_bar(
    frame: &mut Frame,
    area: Rect,
    current: f32,
    max: f32,
    trail: f32,
    tick: u64,
) {
    if area.width < 12 || max <= 0.0 {
        return;
    }
    use crate::theme::{mix, scale, ACCENT, BG_PANEL, DIM, MUTE, ORANGE, RED};
    use ratatui::text::Span;
    let pct = (current / max).clamp(0.0, 1.0);
    let ghost_pct = (trail / max).clamp(pct, 1.0);
    // Muted HUD palette: teal while healthy, easing to amber then red.
    let calm = mix(ACCENT, BG_PANEL, 0.25);
    let warn = mix(ORANGE, BG_PANEL, 0.2);
    let low = mix(RED, BG_PANEL, 0.2);
    let base = if pct >= STAMINA_WARN {
        calm
    } else if pct >= STAMINA_LOW {
        mix(warn, calm, (pct - STAMINA_LOW) / (STAMINA_WARN - STAMINA_LOW))
    } else {
        mix(low, warn, pct / STAMINA_LOW)
    };
    // Only cue below STAMINA_LOW: a slow 3 s breath, at most 12% dimmer,
    // fading in as the bar empties rather than switching on.
    let depth = ((STAMINA_LOW - pct) / STAMINA_LOW).clamp(0.0, 1.0);
    let phase = (tick % STAMINA_BREATH_TICKS) as f32 / STAMINA_BREATH_TICKS as f32;
    let breath = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    let fill = scale(base, 1.0 - 0.12 * depth * breath);
    let ghost = mix(fill, STAMINA_TRACK, 0.6);
    // Fixed-width label and readout keep the track length stable.
    let cur = format!(" {:>3}", current as u32);
    let of = format!("/{:<3}", max as u32);
    let bar_w = area.width.saturating_sub(7 + (cur.len() + of.len()) as u16) as usize;
    let panel = Style::default().bg(BG_PANEL);
    let mut spans = vec![Span::styled(" STAM ", panel.fg(MUTE))];
    spans.extend(crate::theme::meter_trail(
        pct,
        ghost_pct,
        bar_w,
        fill,
        ghost,
        STAMINA_TRACK,
    ));
    spans.push(Span::styled(" ", panel));
    let num = if pct < STAMINA_WARN { fill } else { DIM };
    spans.push(Span::styled(cur, panel.fg(num)));
    spans.push(Span::styled(of, panel.fg(MUTE)));
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(ratatui::text::Line::from(spans))
            .style(Style::default().bg(crate::theme::BG_PANEL)),
        area,
    );
}

pub fn format_valu(v: u64) -> String {
    fn short(n: f64, suffix: &str) -> String {
        let s = format!("{:.1}", n);
        let trimmed = s.strip_suffix(".0").unwrap_or(&s);
        format!("{}{}$V", trimmed, suffix)
    }
    if v < 1_000 {
        return format!("{}$V", v);
    }
    if v < 1_000_000 {
        return short(v as f64 / 1_000.0, "k");
    }
    if v < 1_000_000_000 {
        return short(v as f64 / 1_000_000.0, "M");
    }
    if v < 1_000_000_000_000 {
        return short(v as f64 / 1_000_000_000.0, "B");
    }
    short(v as f64 / 1_000_000_000_000.0, "T")
}

/// One tick of `App::step_air`, as a pure function of the drawn
/// weather, the lull counter and the weather wanted.
fn ease_air(air: Option<crate::iso::Air>, rest: &mut u32, want: crate::iso::Air) -> crate::iso::Air {
    // Per tick, at 20 ticks a second.
    const OFF: f32 = 1.0 / 120.0; // ~6 s from full to nothing
    const ON: f32 = 1.0 / 160.0; // ~8 s to full
    const LULL: u32 = 80; // 4 s with nothing falling
    const EASE: f32 = 1.0 / 100.0; // wind and haze, ~5 s
    const WET_UP: f32 = 1.0 / 600.0; // ~30 s to soaked
    const WET_DOWN: f32 = 1.0 / 2400.0; // ~2 min to dry
    // Easing off carries on below zero for this much more, so the
    // drops that set off just before it stopped still land (the
    // renderer draws a drop off the amount when it started; snow
    // takes about four seconds to come down).
    const TAIL: f32 = 0.8;
    let Some(mut a) = air else {
        *rest = LULL;
        return crate::iso::Air {
            rain: if want.rain > 0.0 { want.rain } else { -TAIL },
            snow: if want.snow > 0.0 { want.snow } else { -TAIL },
            wet: if want.rain > 0.0 { 1.0 } else { 0.0 },
            ..want
        };
    };
    let toward = |v: f32, to: f32, step: f32| {
        if v < to { (v + step).min(to) } else { (v - step).max(to) }
    };
    let (r0, s0) = (a.rain, a.snow);
    // Easing off is always allowed.
    let floor = |w: f32| if w > 0.0 { w } else { -TAIL };
    if a.rain > floor(want.rain) {
        a.rain = toward(a.rain, floor(want.rain), OFF);
    }
    if a.snow > floor(want.snow) {
        a.snow = toward(a.snow, floor(want.snow), OFF);
    }
    // Easing in: a kind already falling may get heavier at once; a
    // kind starting from nothing waits for the other to have landed
    // and for the lull, then starts at the top of the sky.
    let calm = a.rain <= -TAIL && a.snow <= -TAIL;
    *rest = if calm { rest.saturating_add(1) } else { 0 };
    let may_start = calm && *rest >= LULL;
    if want.rain > a.rain.max(0.0) && a.snow <= -TAIL && (a.rain > 0.0 || may_start) {
        a.rain = toward(a.rain.max(0.0), want.rain, ON);
    }
    if want.snow > a.snow.max(0.0) && a.rain <= -TAIL && (a.snow > 0.0 || may_start) {
        a.snow = toward(a.snow.max(0.0), want.snow, ON);
    }
    a.rain_trend = a.rain - r0;
    a.snow_trend = a.snow - s0;
    a.wind = toward(a.wind, want.wind, EASE);
    a.haze = toward(a.haze, want.haze, EASE);
    a.wet = if a.rain > 0.05 {
        toward(a.wet, 1.0, WET_UP * (0.5 + a.rain))
    } else {
        toward(a.wet, 0.0, WET_DOWN)
    };
    a
}


#[cfg(test)]
mod tests {
    use super::{format_valu, npc, path_bfs, path_window, App, ObjAction, Scene, ROAD_STEP};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    /// Rows of `#` (blocked) and `.` (open), with row 0 at y = 0 and
    /// column 0 at x = 0. Anything off the grid is blocked, which keeps a
    /// test's world exactly as big as it looks.
    fn grid(rows: &'static [&'static str]) -> impl Fn(i32, i32) -> bool {
        move |x: i32, y: i32| {
            rows.get(y as usize)
                .and_then(|r| r.as_bytes().get(x as usize))
                .is_some_and(|&c| c == b'.')
        }
    }

    #[test]
    fn walks_diagonally_in_single_steps() {
        let open = grid(&["....", "....", "....", "...."]);
        // One route tile per tick, so a 3x3 diagonal is three ticks, not six.
        assert_eq!(
            path_bfs((0, 0), (3, 3), 8, open),
            Some(vec![(1, 1), (2, 2), (3, 3)])
        );
    }

    #[test]
    fn straight_runs_stay_straight() {
        let open = grid(&["....", "....", "....", "...."]);
        assert_eq!(
            path_bfs((0, 0), (3, 0), 8, open),
            Some(vec![(1, 0), (2, 0), (3, 0)])
        );
    }

    #[test]
    fn refuses_to_cut_a_corner() {
        // The only way to (1, 1) is between the corners of two blockers.
        let boxed_in = grid(&[".#.", "#..", "..."]);
        assert_eq!(path_bfs((0, 0), (1, 1), 8, boxed_in), None);
    }

    #[test]
    fn walks_around_a_corner_it_cannot_cut() {
        // (1, 0) is open but (0, 1) is not, so the diagonal is still
        // refused · both orthogonal neighbours are required · and the
        // route goes the long way instead.
        let one_side = grid(&["..", "#."]);
        assert_eq!(
            path_bfs((0, 0), (1, 1), 8, one_side),
            Some(vec![(1, 0), (1, 1)])
        );
    }

    #[test]
    fn diagonal_through_an_open_gap_is_allowed() {
        // Mirror of the corner case: both orthogonals open, so the
        // diagonal is a legal single step.
        let open = grid(&["..", ".."]);
        assert_eq!(path_bfs((0, 0), (1, 1), 8, open), Some(vec![(1, 1)]));
    }

    #[test]
    fn rejects_goals_outside_the_window() {
        let open = grid(&["....", "....", "....", "...."]);
        assert_eq!(path_bfs((0, 0), (3, 0), 2, open), None);
    }

    #[test]
    fn a_clicked_diagonal_walk_arrives() {
        let mut app = App::fresh();
        let goal = (app.player.x + 2, app.player.y + 2);
        app.click_tile(goal);
        app.resolve_click();
        // Open dock south-east of the spawn, so the route is two diagonal
        // steps · not the four an orthogonal-only search would need.
        assert_eq!(app.walk_path.len(), 2, "route: {:?}", app.walk_path);
        let mut from = (app.player.x, app.player.y);
        for tile in app.walk_path.clone() {
            assert_eq!(
                ((tile.0 - from.0).abs(), (tile.1 - from.1).abs()),
                (1, 1),
                "step {tile:?} is not diagonal"
            );
            from = tile;
        }
        // Walking is paced in real time by `step_dispatch`, so the ticks
        // have to be spaced the way the game loop spaces them.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while app.walk_to.is_some() && std::time::Instant::now() < deadline {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!((app.player.x, app.player.y), goal);
    }

    fn sky(rain: f32, snow: f32) -> crate::iso::Air {
        crate::iso::Air {
            rain,
            snow,
            ..crate::iso::Air::wind(0.3)
        }
    }

    /// Run the drawn weather toward `want` for `ticks`, returning every
    /// step.
    fn run_air(from: crate::iso::Air, rest: &mut u32, want: crate::iso::Air, ticks: usize) -> Vec<crate::iso::Air> {
        let mut a = from;
        (0..ticks)
            .map(|_| {
                a = super::ease_air(Some(a), rest, want);
                a
            })
            .collect()
    }

    /// Weather changes ease rather than cut: no tick moves the rain or
    /// the snow by more than a sliver, rain stops before snow starts,
    /// with a lull of nothing falling between them, and the ground stays
    /// wet for a while after the rain.
    #[test]
    fn weather_changes_ease_with_a_lull_between() {
        let mut rest = 0;
        let start = super::ease_air(None, &mut rest, sky(0.6, 0.0));
        assert_eq!((start.rain, start.wet), (0.6, 1.0), "a game loaded in rain opens in it");
        let steps = run_air(start, &mut rest, sky(0.0, 0.55), 600);
        let mut prev = start;
        for a in &steps {
            assert!((a.rain - prev.rain).abs() < 0.81, "rain jumped");
            if a.rain > 0.0 && prev.rain > 0.0 {
                assert!((a.rain - prev.rain).abs() < 0.01, "rain cut");
            }
            assert!((a.snow.max(0.0) - prev.snow.max(0.0)).abs() < 0.01, "snow cut");
            assert!(!(a.rain > 0.0 && a.snow > 0.0), "rain and snow at once");
            prev = *a;
        }
        let rain_gone = steps.iter().position(|a| a.rain <= 0.0).expect("rain never stopped");
        let snow_on = steps.iter().position(|a| a.snow > 0.0).expect("snow never started");
        // At 20 ticks a second.
        // 0.6 of rain at 6 s for a full shower.
        assert!((60..=90).contains(&rain_gone), "rain eased off in {rain_gone} ticks");
        assert!(snow_on - rain_gone >= 80, "lull of only {} ticks", snow_on - rain_gone);
        assert!(steps[snow_on + 200].snow >= 0.55 - 1e-4, "snow never reached full");
        // Drying is slow: still damp a while after the last drop.
        assert!(steps[rain_gone + 200].wet > 0.8, "ground dried at once");
    }

    /// A shower that eases off keeps reporting the drops already in the
    /// air: the drawn amount goes below zero for a while with a falling
    /// trend, which is what lets the renderer land them.
    #[test]
    fn easing_off_lets_falling_drops_land() {
        let mut rest = 0;
        let start = super::ease_air(None, &mut rest, sky(0.0, 0.55));
        let steps = run_air(start, &mut rest, sky(0.0, 0.0), 400);
        let zero = steps.iter().position(|a| a.snow <= 0.0).unwrap();
        // Snow takes about 50 ticks to fall; the trend must still be
        // falling then.
        assert!(steps[zero + 50].snow_trend < 0.0, "tail too short");
        assert!(steps.last().unwrap().snow_trend == 0.0, "tail never ended");
    }

    /// Clearing a wood tree by tree does not fill the bag: a run of
    /// thirty forages in a couple of minutes finds a handful of things.
    #[test]
    fn foraging_a_whole_wood_runs_dry() {
        let expected: f32 = (0..30).map(super::forage_chance).sum();
        assert!(expected < 5.0, "about {expected:.1} finds from 30 trees");
        assert!(super::forage_chance(0) > 0.5, "a first search usually finds something");
    }

    /// Right-clicking a person opens a menu with Interact, Talk to and
    /// Inspect; Talk to walks over and starts a conversation, Inspect
    /// just describes them from where the player stands.
    #[test]
    fn the_object_menu_talks_and_inspects() {
        let mut app = App::fresh();
        let (px, py) = (app.player.x, app.player.y);
        let npc = (px - 12..=px + 12)
            .flat_map(|x| (py - 12..=py + 12).map(move |y| (x, y)))
            .filter(|&(x, y)| npc::npc_at_dim(x, y, app.world.dim, app.world.seed).is_some())
            .min_by_key(|&(x, y)| (x - px).abs() + (y - py).abs())
            .expect("nobody near the spawn");
        app.right_click(npc, (10, 10));
        let items = app.menu.as_ref().map(|m| m.items.clone());
        assert_eq!(items, Some(vec![ObjAction::Interact, ObjAction::TalkTo, ObjAction::Inspect]));
        assert_eq!(app.marks().focus, Some(npc), "the menu's object is lit");
        // Inspect: a line, no walking.
        let before = app.narrator.last().map(str::to_owned);
        app.choose(npc, ObjAction::Inspect);
        assert!(app.menu.is_none());
        assert_ne!(app.narrator.last().map(str::to_owned), before);
        assert!(app.pending_click.is_none() && app.walk_path.is_empty());
        // Talk to: walk over, then a conversation.
        app.choose(npc, ObjAction::TalkTo);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !matches!(app.scene, Scene::Dialogue { .. }) && std::time::Instant::now() < deadline {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(matches!(app.scene, Scene::Dialogue { .. }), "never got talking");
    }

    /// A signpost outside the home village's north gate can be read with
    /// `x`, with `f` and from the menu, and it names somewhere real.
    #[test]
    fn a_signpost_reads_out_its_fingers() {
        let mut app = App::fresh();
        let seed = app.world.seed;
        let (sx, sy) = (-30..=30)
            .flat_map(|x| (-90..=-60).map(move |y| (x, y)))
            .find(|&(x, y)| app.world.get(x, y) == crate::world::Tile::Signpost && app.world.get(x, y + 1).walkable())
            .expect("no signpost outside the north gate");
        assert!(app.interactable_at(sx, sy));
        let sign = crate::roads::signpost_at(sx, sy, seed).unwrap();
        assert!(!sign.targets.is_empty(), "a blank signpost");
        let want = crate::roads::sign_lines(&sign).last().cloned();
        app.player.x = sx;
        app.player.y = sy + 1;
        app.player.facing = (0, -1);
        app.player.on_boat = false;
        app.handle_overworld(KeyCode::Char('x'));
        let last = app.narrator.last().map(str::to_owned);
        assert!(last.as_deref().unwrap_or_default().contains("paces"), "{last:?}");
        assert_eq!(last, want);
        app.handle_overworld(KeyCode::Char('f'));
        assert!(app.narrator.last().unwrap_or_default().contains("paces"));
        app.choose((sx, sy), ObjAction::Inspect);
        assert!(app.narrator.last().unwrap_or_default().contains("paces"));
    }

    /// Right-clicking bare ground opens nothing and stops a walk.
    #[test]
    fn a_right_click_on_ground_stops() {
        let mut app = App::fresh();
        let goal = (app.player.x + 2, app.player.y + 2);
        app.left_click(goal);
        app.resolve_click();
        assert!(!app.walk_path.is_empty());
        let ground = (app.player.x + 1, app.player.y + 1);
        assert!(!app.has_object(ground.0, ground.1));
        app.right_click(ground, (5, 5));
        assert!(app.menu.is_none() && app.walk_path.is_empty());
    }

    /// A burst of clicks between two ticks plans one route, to the last
    /// one, and every click shows its target immediately.
    #[test]
    fn mashed_clicks_plan_once_for_the_last() {
        let mut app = App::fresh();
        let (px, py) = (app.player.x, app.player.y);
        for k in 0..50 {
            let t = (px + 1 + k % 3, py + 1);
            app.click_tile(t);
            assert_eq!(app.marks().target.or(app.marks().focus), Some(t));
        }
        let last = (px + 1 + 49 % 3, py + 1);
        app.resolve_click();
        assert_eq!(app.walk_path.back().copied(), Some(last), "route: {:?}", app.walk_path);
    }

    /// A clicked walk moves the view at one speed from tile to tile: no
    /// hold at any tile, however late the ticks run.
    #[test]
    fn a_walk_slides_without_stopping_at_tiles() {
        let mut app = App::fresh();
        app.stamina = 0.0;
        let (px, py) = (app.player.x, app.player.y);
        let goal = (1..12)
            .flat_map(|r| [(px + r, py), (px - r, py), (px, py + r), (px, py - r)])
            .filter(|&t| {
                let mut a = App::fresh();
                a.click_tile(t);
                a.resolve_click();
                a.walk_path.len() >= 4
                    && a.walk_path.iter().all(|&(x, y)| x == px || y == py)
            })
            .next()
            .expect("a straight walk near spawn");
        app.click_tile(goal);
        let mut last: Option<(f32, f32)> = None;
        let mut moves = Vec::new();
        for _ in 0..200 {
            app.tick();
            if app.walk_path.is_empty() {
                break;
            }
            for f in [0.0, 0.25, 0.5, 0.75] {
                let s = app.slide_at(f);
                let pos = (app.player.x as f32 + s.0, app.player.y as f32 + s.1);
                if let Some(l) = last {
                    moves.push(((pos.0 - l.0).abs() + (pos.1 - l.1).abs(), app.walk_path.len()));
                }
                last = Some(pos);
            }
        }
        assert!(moves.len() > 20, "walked {} samples", moves.len());
        // A quarter tick at three ticks a tile is 1/12 of a tile.
        for (i, &(d, left)) in moves.iter().enumerate().skip(1) {
            assert!(
                (0.04..0.13).contains(&d),
                "sample {i} (path {left} left) moved {d:.3}: {moves:?}"
            );
        }
    }

    /// A stretch of road near the home village that `ok` accepts: a
    /// tile on its centreline, the way it runs, and a centreline tile
    /// about `len` along it.
    fn road_stretch(
        app: &App,
        len: f32,
        ok: impl Fn((i32, i32), (f32, f32), (i32, i32)) -> bool,
    ) -> ((i32, i32), (f32, f32), (i32, i32)) {
        let seed = app.world.seed;
        let centre = |x: i32, y: i32| {
            app.on_road(x, y)
                && crate::roads::track_at(x, y, seed).is_some_and(|t| t.sd.abs() < 0.4 && t.s > 0.99)
        };
        for y in (-160..-75).rev() {
            for x in -80..80 {
                if !centre(x, y) {
                    continue;
                }
                let d = crate::roads::track_at(x, y, seed).unwrap().dir;
                // Away from home, whichever way the stored heading points.
                let d = if d.1 > 0.0 { (-d.0, -d.1) } else { d };
                let (gx, gy) = ((x as f32 + d.0 * len).round() as i32, (y as f32 + d.1 * len).round() as i32);
                let goal = (-2..=2)
                    .flat_map(|j| (-2..=2).map(move |i| (gx + i, gy + j)))
                    .filter(|&(a, b)| centre(a, b))
                    .min_by_key(|&(a, b)| (a - gx).abs() + (b - gy).abs());
                if let Some(goal) = goal.filter(|&g| ok((x, y), d, g)) {
                    return ((x, y), d, goal);
                }
            }
        }
        panic!("no road out of the home village");
    }

    /// A click a way along a road, from beside it to beside it, goes by
    /// the road: on it for most of the way, where a route blind to
    /// roads keeps to the straight line beside it.
    #[test]
    fn a_click_along_a_road_keeps_to_the_road() {
        let mut app = App::fresh();
        // Four tiles off the centreline, on the same side at both ends.
        let off = |p: (i32, i32), d: (f32, f32)| ((p.0 as f32 - d.1 * 4.0).round() as i32, (p.1 as f32 + d.0 * 4.0).round() as i32);
        // In open country: the straight line beside the road is clear.
        let blind = |s: (i32, i32), g: (i32, i32)| path_bfs(s, g, path_window(40), |x, y| app.can_walk(x, y));
        let (a, d, b) = road_stretch(&app, 30.0, |a, d, b| {
            let (s, g) = (off(a, d), off(b, d));
            let reach = (s.0 - g.0).abs().max((s.1 - g.1).abs()) as usize;
            [s, g].iter().all(|p| app.can_walk(p.0, p.1) && !app.on_road(p.0, p.1))
                && blind(s, g).is_some_and(|p| p.len() <= reach + 1)
        });
        let (s, g) = (off(a, d), off(b, d));
        let blind = blind(s, g).unwrap();
        (app.player.x, app.player.y) = s;
        let path = app.path_to(g).expect("a route along the road");
        let on = path.iter().filter(|p| app.on_road(p.0, p.1)).count();
        let blind_on = blind.iter().filter(|p| app.on_road(p.0, p.1)).count();
        assert!(on * 10 >= path.len() * 6, "{on} of {} tiles on the road: {path:?}", path.len());
        assert!(on > blind_on, "road-blind route was on the road as much ({blind_on})");
        // No long way round: within 1.3 of the direct route's tiles.
        assert!(path.len() * 10 <= blind.len() * 13, "{} tiles against {}", path.len(), blind.len());
        // And from on the road to on the road, all of it.
        (app.player.x, app.player.y) = a;
        let path = app.path_to(b).unwrap();
        let off_road: Vec<_> = path.iter().filter(|p| !app.on_road(p.0, p.1)).collect();
        assert!(off_road.is_empty(), "left the road at {off_road:?}: {path:?}");
    }

    /// A short click off the road beside it goes straight there.
    #[test]
    fn a_short_click_off_the_road_goes_direct() {
        let mut app = App::fresh();
        let at = |a: (i32, i32), d: (f32, f32), k: f32, m: f32| {
            ((a.0 as f32 - d.1 * k + d.0 * m).round() as i32, (a.1 as f32 + d.0 * k + d.1 * m).round() as i32)
        };
        let blind = |s: (i32, i32), g: (i32, i32)| path_bfs(s, g, path_window(12), |x, y| app.can_walk(x, y));
        let (a, d, _) = road_stretch(&app, 10.0, |a, d, _| {
            let (s, g) = (at(a, d, 4.0, 0.0), at(a, d, 10.0, 3.0));
            [s, g].iter().all(|p| app.can_walk(p.0, p.1)) && blind(s, g).is_some()
        });
        let (s, g) = (at(a, d, 4.0, 0.0), at(a, d, 10.0, 3.0));
        let blind = blind(s, g).unwrap();
        (app.player.x, app.player.y) = s;
        let path = app.path_to(g).unwrap();
        assert_eq!(path.len(), blind.len(), "{path:?}");
        assert!(path.iter().all(|p| !app.on_road(p.0, p.1)), "{path:?}");
    }

    /// A step onto a road takes less time than one off it, and a walk
    /// along a road slides at one speed: no stop at a tile, no jump.
    #[test]
    fn a_road_is_quicker_and_still_smooth() {
        let mut app = App::fresh();
        app.stamina = 100.0;
        let (a, _, b) = road_stretch(&app, 20.0, |a, _, b| {
            let mut app = App::fresh();
            (app.player.x, app.player.y) = a;
            app.path_to(b).is_some_and(|p| p.iter().all(|t| app.on_road(t.0, t.1)))
        });
        (app.player.x, app.player.y) = a;
        let next = app.path_to(b).unwrap()[0];
        let (dx, dy) = (next.0 - a.0, next.1 - a.1);
        let road = app.step_time(dx, dy, next);
        let grass = (1..20)
            .map(|k| (a.0 + k, a.1 + 6))
            .find(|&(x, y)| !app.on_road(x, y) && app.can_walk(x, y))
            .unwrap();
        let off = app.step_time(dx, dy, grass);
        assert!((road / off - ROAD_STEP).abs() < 1e-3, "{road} ticks on the road against {off}");

        // What the walk should take, and what it would off the road.
        let (mut want, mut grass) = (0.0, 0.0);
        let mut at = a;
        for p in app.path_to(b).unwrap() {
            let (dx, dy) = (p.0 - at.0, p.1 - at.1);
            want += app.step_time(dx, dy, p);
            grass += if dx != 0 && dy != 0 { 4.0 } else { 3.0 };
            at = p;
        }
        assert!(want < grass * 0.9, "{want} ticks against {grass}");
        app.click_tile(b);
        let mut last: Option<(f32, f32)> = None;
        let mut moves = Vec::new();
        let mut ticks = 0;
        for _ in 0..200 {
            app.tick();
            ticks += 1;
            if app.walk_path.is_empty() {
                break;
            }
            for f in [0.0, 0.25, 0.5, 0.75] {
                let s = app.slide_at(f);
                let pos = (app.player.x as f32 + s.0, app.player.y as f32 + s.1);
                if let Some(l) = last {
                    moves.push((pos.0 - l.0).hypot(pos.1 - l.1));
                }
                last = Some(pos);
            }
        }
        assert_eq!((app.player.x, app.player.y), b, "did not arrive");
        // A quarter tick at 2.55 ticks a tile is about 0.1 of a tile, and
        // the same along a diagonal.
        for (i, &m) in moves.iter().enumerate().skip(1) {
            assert!((0.07..0.13).contains(&m), "sample {i} moved {m:.3}: {moves:?}");
        }
        assert!((ticks as f32) <= want.ceil() + 2.0, "{ticks} ticks, {want} wanted");
    }

    /// Samples the player's stride every quarter tick until the walk is
    /// over and the gait has settled: (cycles walked, gait) per sample.
    fn stride_samples(app: &mut App, ticks: usize) -> Vec<(f64, f32)> {
        let tau = std::f32::consts::TAU;
        let mut out: Vec<(f64, f32)> = Vec::new();
        let mut last = 0.0f32;
        let mut total = 0.0f64;
        for _ in 0..ticks {
            app.tick();
            for f in [0.0, 0.25, 0.5, 0.75] {
                let w = app.walk_at(f);
                // Unwrapped: a sample never moves a whole cycle.
                total += ((w.phase - last) / tau).rem_euclid(1.0) as f64;
                last = w.phase;
                out.push((total, w.gait));
            }
        }
        out
    }

    /// Full cycles a second over the samples where the gait is full,
    /// and the largest step between two samples, in cycles.
    fn cadence_of(s: &[(f64, f32)]) -> (f64, f64) {
        let full: Vec<usize> = (1..s.len()).filter(|&i| s[i].1 >= 0.999 && s[i - 1].1 >= 0.999).collect();
        let cycles: f64 = full.iter().map(|&i| s[i].0 - s[i - 1].0).sum();
        let hz = cycles / (full.len() as f64 * 0.0125);
        let most = (1..s.len()).map(|i| s[i].0 - s[i - 1].0).fold(0.0, f64::max);
        (hz, most)
    }

    /// A clicked walk on grass at 60 frames a second, cropped round the
    /// player, to `FISHCLI_DUMP/walk-sheet.ppm` (12 frames a row), with
    /// each frame's stride phase and gait printed.
    #[test]
    #[ignore]
    fn dump_walk_frames() {
        let mut app = App::fresh();
        app.stamina = 0.0;
        let (px, py) = (app.player.x, app.player.y);
        // Up into the square: open ground, no wall to pass behind.
        let goal = (6..14)
            .rev()
            .flat_map(|r| [(px, py - r), (px - r, py), (px + r, py)])
            .find(|&t| {
                let mut a = App::fresh();
                a.click_tile(t);
                a.resolve_click();
                a.walk_path.len() >= 5 && a.walk_path.iter().all(|&(x, y)| x == px || y == py)
            })
            .expect("a straight walk near spawn");
        app.click_tile(goal);
        let (w, h, c, z) = (480, 320, 60, 4);
        let mut cells: Vec<Vec<u8>> = Vec::new();
        let mut settled = 0;
        for k in 0..80 {
            app.tick();
            for sub in 0..3 {
                let f = sub as f32 / 3.0;
                let walk = app.walk_at(f);
                let marks = crate::iso::Marks { slide: app.slide_at(f), walk, ..Default::default() };
                let img = crate::iso::render(&app.world, (app.player.x, app.player.y), w, h, (1.0, 1.0, 1.0), 13.0, (k as f64 + f as f64) * 0.05, crate::iso::Air::wind(0.3), marks);
                println!("frame {} tick {k} phase {:.3} gait {:.2} slide {:?}", cells.len(), walk.phase, walk.gait, app.slide_at(f));
                if cells.len() == 12 {
                    let mut full = format!("P6\n{w} {h}\n255\n").into_bytes();
                    full.extend(img.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                    let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
                    std::fs::write(format!("{dir}/walk-frame12.ppm"), full).unwrap();
                }
                let (x0, y0) = ((w - c) / 2, (h - c) / 2 - 14);
                let mut cell = Vec::with_capacity((c * c * 3) as usize);
                for y in 0..c {
                    for x in 0..c {
                        let i = (((y0 + y) * w + x0 + x) * 4) as usize;
                        cell.extend_from_slice(&img.px[i..i + 3]);
                    }
                }
                cells.push(cell);
            }
            if app.walk_path.is_empty() && walk_settled(&app) {
                settled += 1;
                if settled > 4 {
                    break;
                }
            }
        }
        let per = 12;
        let rows = cells.len().div_ceil(per);
        let (sw, sh) = (per as i32 * c * z, rows as i32 * c * z);
        let mut out = format!("P6\n{sw} {sh}\n255\n").into_bytes();
        for y in 0..sh {
            for x in 0..sw {
                let (cx, cy) = ((x / (c * z)) as usize, (y / (c * z)) as usize);
                let k = cy * per + cx;
                let (ix, iy) = ((x % (c * z)) / z, (y % (c * z)) / z);
                if k < cells.len() {
                    let i = ((iy * c + ix) * 3) as usize;
                    out.extend_from_slice(&cells[k][i..i + 3]);
                } else {
                    out.extend_from_slice(&[0, 0, 0]);
                }
            }
        }
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        std::fs::write(format!("{dir}/walk-sheet.ppm"), out).unwrap();
    }

    fn walk_settled(app: &App) -> bool {
        app.walk_at(0.0).gait == 0.0
    }

    /// The player's stride is calm on grass and on a road, runs on
    /// without a jump at any tile, and eases in and out.
    #[test]
    fn the_walk_keeps_a_calm_cadence() {
        let mut app = App::fresh();
        app.stamina = 0.0;
        let (px, py) = (app.player.x, app.player.y);
        let goal = (4..14)
            .flat_map(|r| [(px + r, py), (px - r, py), (px, py + r), (px, py - r)])
            .find(|&t| {
                let mut a = App::fresh();
                a.click_tile(t);
                a.resolve_click();
                a.walk_path.len() >= 4 && a.walk_path.iter().all(|&(x, y)| (x == px || y == py) && !a.on_road(x, y))
            })
            .expect("a straight grass walk near spawn");
        app.click_tile(goal);
        let s = stride_samples(&mut app, 60);
        let (hz, most) = cadence_of(&s);
        assert!((1.6..=2.5).contains(&hz), "{hz:.2} Hz on grass");
        // 2.5 Hz is 0.031 cycles a quarter tick; a jump is far more.
        assert!(most < 0.05, "a {most:.3} cycle jump on grass");
        // Eased: neither the first sample nor the last is at full gait,
        // and no quarter tick moves the gait by more than an eighth.
        assert!(s[0].1 < 0.5 && s.last().unwrap().1 == 0.0, "{:?} .. {:?}", s[0], s.last());
        for w in s.windows(2) {
            assert!((w[1].1 - w[0].1).abs() <= 0.13, "gait snapped: {w:?}");
        }

        let mut app = App::fresh();
        app.stamina = 100.0;
        let (a, _, b) = road_stretch(&app, 20.0, |a, _, b| {
            let mut app = App::fresh();
            (app.player.x, app.player.y) = a;
            app.path_to(b).is_some_and(|p| p.iter().all(|t| app.on_road(t.0, t.1)))
        });
        (app.player.x, app.player.y) = a;
        app.click_tile(b);
        let (hz, most) = cadence_of(&stride_samples(&mut app, 80));
        assert!((1.6..=2.5).contains(&hz), "{hz:.2} Hz on a road");
        assert!(most < 0.05, "a {most:.3} cycle jump on a road");
    }

    // ---- walking the crown of a road ----

    /// Distance from `p` to the nearest of `ways`' centre lines.
    fn way_dist(ways: &[crate::roads::Way], p: (f32, f32)) -> f32 {
        let mut best = f32::MAX;
        for w in ways {
            for s in w.pts.windows(2) {
                let (a, b) = (s[0], s[1]);
                let (vx, vy) = (b.0 - a.0, b.1 - a.1);
                let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / (vx * vx + vy * vy).max(1e-6)).clamp(0.0, 1.0);
                best = best.min((p.0 - a.0 - vx * t).hypot(p.1 - a.1 - vy * t));
            }
        }
        best
    }

    /// Road walks near the home village, one of each shape: a straight
    /// run along an axis, a diagonal, a bend and a fork taken from one
    /// road onto the other. Each is (shape, start, goal), both ends on a
    /// centre line, with the ways round them.
    fn road_walks(app: &App) -> (Vec<(&'static str, (i32, i32), (i32, i32))>, Vec<crate::roads::Way>) {
        let seed = app.world.seed;
        let ways = crate::roads::ways_near(-320, -420, 320, -20, seed);
        let tile = |p: (f32, f32)| (p.0.round() as i32, p.1.round() as i32);
        let good = |p: (f32, f32)| {
            let t = tile(p);
            app.on_road(t.0, t.1) && app.can_walk(t.0, t.1) && crate::roads::track_at(t.0, t.1, seed).is_some_and(|r| r.s > 0.99)
        };
        let head = |pts: &[(f32, f32)], i: usize| {
            let (a, b) = (pts[i.saturating_sub(3)], pts[(i + 3).min(pts.len() - 1)]);
            let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-3);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        let turn = |a: (f32, f32), b: (f32, f32)| (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos();
        const L: usize = 26;
        let mut out: Vec<(&'static str, (i32, i32), (i32, i32))> = Vec::new();
        let mut want = |k: &'static str, s: (f32, f32), g: (f32, f32), out: &mut Vec<_>| {
            if !out.iter().any(|o: &(&str, _, _)| o.0 == k) && good(s) && good(g) {
                out.push((k, tile(s), tile(g)));
            }
        };
        for w in &ways {
            let n = w.pts.len();
            let mut i = 4;
            while i + L + 4 < n {
                let h: Vec<(f32, f32)> = (i..=i + L).map(|k| head(&w.pts, k)).collect();
                let bend = h.iter().map(|&d| turn(h[0], d)).fold(0.0f32, f32::max);
                let (s, g) = (w.pts[i], w.pts[i + L]);
                // Made road all the way: no fade, no cut at water.
                if !w.pts[i..=i + L].iter().all(|&p| good(p)) {
                    i += 3;
                    continue;
                }
                if bend < 0.12 && h.iter().all(|d| d.0.abs() > 0.97 || d.1.abs() > 0.97) {
                    want("straight", s, g, &mut out);
                }
                if bend < 0.15 && h.iter().all(|d| (d.0.abs() - d.1.abs()).abs() < 0.18) {
                    want("diagonal", s, g, &mut out);
                }
                let total = turn(h[0], h[L]);
                if total > 0.6 && total < 1.6 {
                    want("bend", s, g, &mut out);
                }
                i += 3;
            }
        }
        // A fork. Near home the network forks only at a gate, where two
        // roads leave on one apron and part a few tiles out: walked from
        // the gate out along one, a route has to keep to the centre of
        // the road being taken, not the other's.
        let ends = |w: &crate::roads::Way| -> [Vec<(f32, f32)>; 2] { [w.pts.clone(), w.pts.iter().rev().copied().collect()] };
        'fork: for (ai, a) in ways.iter().enumerate() {
            for (bi, b) in ways.iter().enumerate() {
                if ai == bi {
                    continue;
                }
                for pa in ends(a) {
                    for pb in ends(b) {
                        if pa.len() < 24 || pb.len() < 24 || (pa[0].0 - pb[0].0).hypot(pa[0].1 - pb[0].1) > 1.0 {
                            continue;
                        }
                        // They part: twenty out, well off each other.
                        if way_dist(std::slice::from_ref(a), pb[20]) < 5.0 {
                            continue;
                        }
                        if pb[..=20].iter().all(|&p| good(p)) {
                            out.push(("fork", tile(pb[0]), tile(pb[20])));
                            break 'fork;
                        }
                    }
                }
            }
        }
        (out, ways)
    }

    /// A click-walk along a road keeps to the middle of it: past the
    /// first few tiles every tile of the route is within a tile of a
    /// centre line, on a straight, a diagonal, a bend and through a fork.
    #[test]
    fn a_road_walk_keeps_to_the_crown() {
        let mut app = App::fresh();
        let (walks, ways) = road_walks(&app);
        let kinds: Vec<&str> = walks.iter().map(|w| w.0).collect();
        for k in ["straight", "diagonal", "bend", "fork"] {
            assert!(kinds.contains(&k), "no {k} road found near home: {kinds:?}");
        }
        for &(kind, s, g) in &walks {
            (app.player.x, app.player.y) = s;
            let path = app.path_to(g).unwrap_or_else(|| panic!("{kind}: no route {s:?} to {g:?}"));
            for (i, p) in path.iter().enumerate().skip(3) {
                let d = way_dist(&ways, (p.0 as f32, p.1 as f32));
                assert!(d <= 1.0, "{kind} {s:?} to {g:?}: tile {i} {p:?} is {d:.2} off the centre line: {path:?}");
            }
        }
    }

    /// Walking a road, the figure is drawn on its centre line: within a
    /// quarter tile of it between the first and last road steps, on every
    /// shape of road. And it faces along the road: on a diagonal, where
    /// the tile route is a staircase, the facing never swings.
    #[test]
    fn a_road_walk_is_drawn_down_the_middle() {
        let (walks, ways) = road_walks(&App::fresh());
        for &(kind, s, g) in &walks {
            let mut app = App::fresh();
            app.stamina = 100.0;
            (app.player.x, app.player.y) = s;
            app.click_tile(g);
            let mut worst = (0.0f32, (0, 0));
            let mut faces: Vec<(f32, f32)> = Vec::new();
            let mut steps = 0;
            let mut last = s;
            for _ in 0..400 {
                app.tick();
                if (app.player.x, app.player.y) != last {
                    steps += 1;
                    last = (app.player.x, app.player.y);
                }
                if app.walk_path.is_empty() {
                    break;
                }
                // Well inside the walk: the ease on and off is the ends'.
                if steps < 2 || app.walk_path.len() < 2 {
                    continue;
                }
                for f in [0.0, 0.25, 0.5, 0.75] {
                    let sl = app.slide_at(f);
                    let look = app.road_glide(sl);
                    let p = (last.0 as f32 + sl.0 + look.glide.0, last.1 as f32 + sl.1 + look.glide.1);
                    let d = way_dist(&ways, p);
                    if d > worst.0 {
                        worst = (d, last);
                    }
                    faces.push(look.heading.expect("no facing while walking"));
                }
            }
            assert_eq!((app.player.x, app.player.y), g, "{kind}: did not arrive");
            assert!(faces.len() > 20, "{kind}: only {} samples", faces.len());
            if worst.0 > 0.25 {
                for y in worst.1 .1 - 3..=worst.1 .1 + 3 {
                    let row: Vec<String> = (worst.1 .0 - 3..=worst.1 .0 + 3)
                        .map(|x| match crate::roads::track_at(x, y, app.world.seed) {
                            Some(t) if app.on_road(x, y) => format!("{:+.1}/{:.1},{:.1}/{:.1}", t.sd, t.dir.0, t.dir.1, way_dist(&ways, (x as f32, y as f32))),
                            _ => "------".into(),
                        })
                        .collect();
                    eprintln!("{y}: {}", row.join(" "));
                }
            }
            assert!(worst.0 <= 0.25, "{kind} {s:?} to {g:?}: drawn {:.2} off the centre line at {:?}", worst.0, worst.1);
            // Never a swing of more than a few degrees between samples a
            // quarter tick apart, and on the straight and the diagonal
            // never far off where it started.
            for w in faces.windows(2) {
                let dot = w[0].0 * w[1].0 + w[0].1 * w[1].1;
                assert!(dot > 0.98, "{kind}: facing swung from {:?} to {:?}", w[0], w[1]);
            }
            if kind == "straight" || kind == "diagonal" {
                for f in &faces {
                    assert!(f.0 * faces[0].0 + f.1 * faces[0].1 > 0.97, "{kind}: facing {f:?} against {:?}", faces[0]);
                }
            }
        }
    }

    /// Standing still, nothing is added to the slide: the figure is on
    /// its tile, so the view stops redrawing and picking is exact.
    #[test]
    fn a_road_walk_settles_on_its_tile() {
        let (walks, _) = road_walks(&App::fresh());
        let &(_, s, g) = walks.iter().find(|w| w.0 == "diagonal").unwrap();
        let mut app = App::fresh();
        app.stamina = 100.0;
        (app.player.x, app.player.y) = s;
        app.click_tile(g);
        for _ in 0..400 {
            app.tick();
            if app.walk_path.is_empty() {
                break;
            }
        }
        for _ in 0..10 {
            app.tick();
        }
        assert_eq!((app.player.x, app.player.y), g);
        let look = app.road_glide(app.slide_at(0.5));
        assert_eq!(look, crate::iso::WalkLook::default());
        assert_eq!(app.view_slide(), (0.0, 0.0));
    }

    /// A walk to somewhere off the road beside it still leaves the road
    /// near the goal and goes straight there: the pull to the crown does
    /// not keep it on the road or send it the long way round.
    #[test]
    fn a_road_walk_leaves_by_a_sensible_exit() {
        let mut app = App::fresh();
        let (walks, _) = road_walks(&app);
        let &(_, s, g) = walks.iter().find(|w| w.0 == "straight").unwrap();
        let (dx, dy) = ((g.0 - s.0).signum(), (g.1 - s.1).signum());
        // Six to the side of the far end, on open ground.
        let off = (0..6)
            .flat_map(|k| [(g.0 + dy * (6 + k), g.1 + dx * (6 + k)), (g.0 - dy * (6 + k), g.1 - dx * (6 + k))])
            .find(|p| app.can_walk(p.0, p.1) && !app.on_road(p.0, p.1))
            .expect("open ground beside the road");
        (app.player.x, app.player.y) = s;
        let path = app.path_to(off).unwrap();
        let blind = path_bfs(s, off, path_window(60), |x, y| app.can_walk(x, y)).unwrap();
        assert!(path.len() <= blind.len() * 6 / 5 + 2, "{} tiles against {}", path.len(), blind.len());
        // Off once, for good: a ragged verge tile or two aside.
        let first_off = path.iter().position(|p| !app.on_road(p.0, p.1)).unwrap();
        let back_on = path[first_off..].iter().filter(|p| app.on_road(p.0, p.1)).count();
        assert!(back_on <= 2, "wandered off the road and back: {path:?}");
        let e = path[first_off.saturating_sub(1)];
        assert!((e.0 - off.0).abs().max((e.1 - off.1).abs()) <= 10, "left the road at {e:?} for {off:?}: {path:?}");
    }

    /// Clicking somewhere no route reaches is cheap: the search window
    /// follows the distance clicked rather than always being the whole
    /// 193-tile square.
    #[test]
    fn a_click_on_somewhere_unreachable_is_cheap() {
        let mut app = App::fresh();
        let (px, py) = (app.player.x, app.player.y);
        // Deep water a few tiles off the spawn's pier, walkable for
        // nobody on foot.
        // Untimed clicks build the road cells here, as pregen would.
        for k in 0..5 {
            app.click_tile((px - 6 - k, py + 8));
            app.resolve_click();
        }
        let t0 = std::time::Instant::now();
        for k in 0..40 {
            app.click_tile((px - 6 - k % 5, py + 8));
            app.resolve_click();
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / 40.0;
        println!("unreachable click: {per:.2} ms");
        assert!(per < 5.0, "{per:.2} ms per click");
    }

    /// Right-clicking something usable walks to the tile beside it and
    /// uses it on arrival, with the yellow focus on the object (not on
    /// the tile walked to) the whole way.
    /// Point at `p` (world x, height, z) with the player at `at`: what the
    /// cursor picks, and what the ground under it is.
    fn point(app: &App, at: (i32, i32), p: (f32, f32, f32)) -> ((i32, i32), (i32, i32)) {
        let (w, h) = (1184, 752);
        let (px, py) = crate::iso::screen_of(&app.world, at, w, h, (0.0, 0.0), p);
        (app.pick(at, w, h, (0.0, 0.0), px, py), crate::iso::pick(&app.world, at, w, h, (0.0, 0.0), px, py))
    }

    /// Pointing at the top of a tall thing picks the thing, not the tile
    /// behind it; ground beside it is still ground; and a right-click
    /// there opens the thing's menu.
    fn picks_by_its_top(app: &mut App, obj: (i32, i32), top: (f32, f32, f32), beside: &[(i32, i32)], what: &str) {
        let at = (obj.0, obj.1 + 6);
        (app.player.x, app.player.y) = at;
        let (got, ground) = point(app, at, top);
        assert_ne!(ground, obj, "{what}: the ground pick already lands on it, so this tests nothing");
        assert_eq!(got, obj, "{what} at {obj:?}: pointing at its top picked {got:?}");
        app.set_hover(Some(got));
        assert_eq!(app.marks().hover_obj, Some(obj), "{what}: outlined");
        app.right_click(got, (0, 0));
        assert_eq!(app.menu.as_ref().map(|m| m.tile), Some(obj), "{what}: right-click menu");
        app.menu = None;
        let mut checked = 0;
        for &b in beside {
            if app.has_object(b.0, b.1) {
                continue;
            }
            let (got, ground) = point(app, at, (b.0 as f32 + 0.5, ground_h(app, b), b.1 as f32 + 0.5));
            if ground != b {
                continue;
            }
            // Something else standing in front of it may hide it: fine,
            // as long as this one does not claim it.
            assert_ne!(got, obj, "{what}: ground beside it at {b:?} picked it");
            checked += (got == b) as usize;
        }
        assert!(beside.is_empty() || checked > 0, "{what}: no bare ground beside it to point at");
    }

    /// Height of the ground at a tile's middle, as the pick reads it.
    fn ground_h(app: &App, t: (i32, i32)) -> f32 {
        // The pick solves its way onto the ground; aim at the tile's own
        // height so the ground pick lands on it.
        let (w, h) = (1184, 752);
        let at = (app.player.x, app.player.y);
        (0..40)
            .map(|i| i as f32 * 0.05)
            .find(|&y| {
                let (px, py) = crate::iso::screen_of(&app.world, at, w, h, (0.0, 0.0), (t.0 as f32 + 0.5, y, t.1 as f32 + 0.5));
                crate::iso::pick(&app.world, at, w, h, (0.0, 0.0), px, py) == t
            })
            .unwrap_or(0.6)
    }

    #[test]
    fn pointing_at_a_portal_a_tree_or_a_wall_picks_it() {
        let mut app = App::fresh();
        let seed = app.world.seed;
        // An arched portal with its frame.
        let portal = (-600..0)
            .flat_map(|y| (-600..600).map(move |x| (x, y)))
            .find(|&(x, y)| {
                crate::world::dim_portal_for(x, y, seed).is_some_and(|d| d != crate::world::Dimension::Pyramid)
                    && app.world.get_cached(x, y) == crate::world::Tile::DimPortal
                    && app.world.get_cached(x - 2, y) == crate::world::Tile::PortalFrame
            })
            .expect("an arched portal");
        picks_by_its_top(
            &mut app,
            portal,
            (portal.0 as f32 + 0.5, 0.6 + 2.9, portal.1 as f32 - 1.0),
            &[(portal.0 + 4, portal.1 + 1), (portal.0 - 4, portal.1 + 1), (portal.0, portal.1 + 1), (portal.0 + 1, portal.1 + 1), (portal.0, portal.1 + 2)],
            "portal",
        );
        // A tree on its own, by its crown.
        let lone = |x: i32, y: i32| {
            matches!(app.world.get_cached(x, y), crate::world::Tile::TreeTrunk)
                && (-3..=3).all(|dy| {
                    (-3..=3).all(|dx| (dx, dy) == (0, 0) || !app.has_object(x + dx, y + dy) && !matches!(app.world.get_cached(x + dx, y + dy), crate::world::Tile::TreeCanopy | crate::world::Tile::TreeTrunk))
                })
        };
        let tree = (-600..-10).flat_map(|y| (-400..400).map(move |x| (x, y))).find(|&(x, y)| lone(x, y)).expect("a lone tree");
        picks_by_its_top(
            &mut app,
            tree,
            (tree.0 as f32 + 0.5, 0.6 + 1.6, tree.1 as f32 + 0.5),
            &[(tree.0 + 2, tree.1), (tree.0 - 2, tree.1), (tree.0, tree.1 + 2), (tree.0 + 1, tree.1 + 1)],
            "tree",
        );
        // A house, by its wall and by its roof: both pick its door.
        let b = (-120..120)
            .flat_map(|y| (-120..120).map(move |x| (x, y)))
            .filter(|&(x, y)| app.world.get_cached(x, y) == crate::world::Tile::DoorHouse)
            .filter_map(|(x, y)| crate::world::build_at(x, y, seed).filter(|b| b.door == (x, y) && b.door.1 == b.y1))
            .find(|b| {
                // Open ground off its east end, nothing standing in front.
                (b.y1 - 1..=b.y1 + 6).all(|y| (b.x1 + 1..=b.x1 + 7).all(|x| !app.has_object(x, y)))
            })
            .expect("a house with its door on the front and open ground beside it");
        let mid = (b.x0 + b.x1 + 1) as f32 * 0.5;
        let wall_x = if (b.door.0 as f32 + 0.5 - mid).abs() < 0.6 { b.x0 as f32 + 0.5 } else { mid };
        picks_by_its_top(
            &mut app,
            b.door,
            (wall_x, 0.6 + 1.2, b.y1 as f32 + 0.98),
            &[(b.x1 + 2, b.y1), (b.x0 - 2, b.y1), (b.door.0, b.y1 + 1), (b.door.0, b.y1 + 2)],
            "house wall",
        );
        picks_by_its_top(&mut app, b.door, (mid, 0.6 + 1.9, (b.y0 + b.y1 + 1) as f32 * 0.5), &[], "house roof");
    }

    /// A click across a river routes over the bridge, on at one end and
    /// off at the other, and a step at the deck from beside an end, which
    /// used to lift the player onto the arch, goes nowhere.
    #[test]
    fn a_route_crosses_a_bridge_end_to_end() {
        let mut app = App::fresh();
        let mut crossed = 0;
        let mut sides = 0;
        for y in -800..0 {
            for x in -500..500 {
                let h = crate::world::hydro_at(x, y, app.world.seed);
                if !(h.deck() && h.bk == 0 && h.bj == 0) || crossed >= 4 {
                    continue;
                }
                let (ax, ay) = if h.bridge & crate::hydro::BRIDGE_EW != 0 { (1, 0) } else { (0, 1) };
                let n = h.bhl as i32 + 1;
                let (a, b) = ((x - ax * n, y - ay * n), (x + ax * n, y + ay * n));
                if !app.world.get_cached(a.0, a.1).walkable() || !app.world.get_cached(b.0, b.1).walkable() {
                    continue;
                }
                (app.player.x, app.player.y) = a;
                app.player.on_boat = false;
                let path = app.path_to(b).unwrap_or_else(|| panic!("no route over the bridge at ({x}, {y})"));
                assert!(path.contains(&(x, y)), "went round the bridge at ({x}, {y}): {path:?}");
                let mut at = a;
                for &p in &path {
                    let (dx, dy) = (p.0 - at.0, p.1 - at.1);
                    assert!(crate::world::bridge_step_ok(&app.world, at.0, at.1, dx, dy), "{at:?} to {p:?} over a rail");
                    at = p;
                }
                crossed += 1;
                // Beside the near end, stepping across onto it.
                let end = (x - ax * (n - 1), y - ay * (n - 1));
                let side = (end.0 - ay, end.1 - ax);
                if app.world.get_cached(side.0, side.1).walkable() && crate::world::deck_at(&app.world, side.0, side.1).is_none() {
                    (app.player.x, app.player.y) = side;
                    app.step_tick = None;
                    app.step(ay, ax);
                    assert_eq!((app.player.x, app.player.y), side, "climbed onto ({x}, {y}) over the rail");
                    // And diagonally from beside the approach.
                    let off = (side.0 - ax, side.1 - ay);
                    if app.world.get_cached(off.0, off.1).walkable() {
                        (app.player.x, app.player.y) = off;
                        app.step(ay + ax, ax + ay);
                        assert_eq!((app.player.x, app.player.y), off, "cut the corner onto ({x}, {y})");
                    }
                    sides += 1;
                }
            }
        }
        assert!(crossed >= 4 && sides > 0, "crossed {crossed}, tried {sides} sides");
    }

    #[test]
    fn a_right_clicked_object_is_walked_to_and_used() {
        let mut app = App::fresh();
        let (px, py) = (app.player.x, app.player.y);
        // The nearest usable thing a few steps off that has a reachable
        // side, searched rather than hardcoded so a worldgen change moves
        // the test with it instead of breaking it.
        let mut found = None;
        'search: for r in 2..12 {
            for y in py - r..=py + r {
                for x in px - r..=px + r {
                    if (x - px).abs().max((y - py).abs()) != r || !app.interactable_at(x, y) {
                        continue;
                    }
                    let mut probe = App::fresh();
                    probe.click_tile((x, y));
                    probe.resolve_click();
                    if probe.interact_at == Some((x, y)) {
                        found = Some((x, y));
                        break 'search;
                    }
                }
            }
        }
        let obj = found.expect("nothing usable within reach of the spawn");
        let said = app.narrator.last().map(str::to_owned);
        app.click_tile(obj);
        // Outlined the moment it is clicked, before any tick plans the
        // route.
        assert_eq!(app.marks().focus, Some(obj));
        assert!(app.walk_path.is_empty(), "planned inside the click");
        app.resolve_click();
        assert_eq!(app.interact_at, Some(obj));
        let m = app.marks();
        assert_eq!(m.focus, Some(obj), "the object is outlined");
        assert_eq!(m.target, None, "not the tile beside it");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        while app.interact_at.is_some() && std::time::Instant::now() < deadline {
            app.tick();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(app.interact_at, None, "never arrived");
        let d = (obj.0 - app.player.x, obj.1 - app.player.y);
        assert_eq!(d.0.abs() + d.1.abs(), 1, "stopped beside it");
        assert_eq!(app.player.facing, d, "facing it");
        assert!(
            !matches!(app.scene, Scene::Overworld) || app.narrator.last().map(str::to_owned) != said,
            "arrived but nothing was used at {obj:?}"
        );
    }

    #[test]
    fn hovering_an_object_outlines_it() {
        let mut app = App::fresh();
        let (px, py) = (app.player.x, app.player.y);
        let obj = (px - 12..=px + 12)
            .flat_map(|x| (py - 12..=py + 12).map(move |y| (x, y)))
            .find(|&(x, y)| app.interactable_at(x, y))
            .expect("nothing usable near the spawn");
        app.set_hover(Some(obj));
        let m = app.marks();
        assert_eq!((m.hover_obj, m.hover), (Some(obj), None));
        let plain = (px + 1, py);
        if !app.has_object(plain.0, plain.1) {
            app.set_hover(Some(plain));
            let m = app.marks();
            assert_eq!((m.hover_obj, m.hover), (None, Some(plain)));
        }
    }

    #[test]
    fn formats_smartly() {
        assert_eq!(format_valu(0), "0$V");
        assert_eq!(format_valu(999), "999$V");
        assert_eq!(format_valu(2_500), "2.5k$V");
        assert_eq!(format_valu(29_000_000), "29M$V");
        assert_eq!(format_valu(1_200_000_000), "1.2B$V");
    }

    #[test]
    fn overworld_ignores_direction_keys() {
        let mut app = App::fresh();
        let at = (app.player.x, app.player.y);
        for code in [
            KeyCode::Char('h'),
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Char('l'),
            KeyCode::Char('w'),
            KeyCode::Char('a'),
            KeyCode::Char('s'),
            KeyCode::Char('d'),
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Up,
            KeyCode::Down,
        ] {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        assert_eq!((app.player.x, app.player.y), at);
        // And no key hold was recorded for the tick to act on later.
        app.tick();
        assert_eq!((app.player.x, app.player.y), at);
    }

    fn stamina_row(cur: f32, trail: f32, tick: u64) -> Vec<(String, ratatui::style::Color, ratatui::style::Color)> {
        use ratatui::{backend::TestBackend, layout::Rect, Terminal};
        let mut term = Terminal::new(TestBackend::new(42, 1)).unwrap();
        term.draw(|f| super::render_stamina_bar(f, Rect::new(0, 0, 42, 1), cur, 100.0, trail, tick))
            .unwrap();
        let buf = term.backend().buffer().clone();
        buf.content().iter().map(|c| (c.symbol().to_string(), c.fg, c.bg)).collect()
    }

    fn rgb(c: ratatui::style::Color) -> (i32, i32, i32) {
        match c {
            ratatui::style::Color::Rgb(r, g, b) => (r as i32, g as i32, b as i32),
            _ => (0, 0, 0),
        }
    }

    #[test]
    fn stamina_bar_calm_and_smooth() {
        for &cur in &[100.0f32, 60.0, 15.0, 0.0] {
            let rows: Vec<_> = [0u64, 15, 30, 45].iter().map(|&t| stamina_row(cur, cur, t)).collect();
            for (t, row) in [0u64, 15, 30, 45].iter().zip(&rows) {
                let text: String = row.iter().map(|c| c.0.as_str()).collect();
                let fill = row.iter().find(|c| c.0 == "█").map(|c| c.1);
                eprintln!("{cur:>5} t={t:>2} |{text}| fill={fill:?} track={:?}", row[7].2);
            }
            // No motion at all at or above the low threshold.
            if cur >= 20.0 {
                assert!(rows.iter().all(|r| r == &rows[0]), "bar moved at {cur}");
            }
            // Below it, only a small brightness drift, never glyph changes.
            for r in &rows {
                assert_eq!(r.iter().map(|c| &c.0).collect::<Vec<_>>(),
                    rows[0].iter().map(|c| &c.0).collect::<Vec<_>>());
                for (a, b) in r.iter().zip(&rows[0]) {
                    let (x, y) = (rgb(a.1), rgb(b.1));
                    assert!((x.0 - y.0).abs() <= 30 && (x.1 - y.1).abs() <= 30 && (x.2 - y.2).abs() <= 30);
                }
            }
        }
        // 60% of a 27-cell track lands mid-cell: an eighth block, not a jump.
        let row = stamina_row(60.0, 60.0, 0);
        assert!(row.iter().any(|c| "▏▎▍▌▋▊▉".contains(c.0.as_str())));
    }

    #[test]
    fn stamina_trail_holds_then_eases() {
        use super::{ease_stamina_trail, TRAIL_HOLD, TRAIL_IDLE};
        let mut hold = TRAIL_IDLE;
        let mut t = ease_stamina_trail(100.0, &mut hold, 100.0, 100.0);
        assert_eq!(t, 100.0);
        for _ in 0..TRAIL_HOLD {
            t = ease_stamina_trail(t, &mut hold, 80.0, 100.0);
            assert_eq!(t, 100.0);
        }
        let mut n = 0;
        while t > 80.0 {
            let next = ease_stamina_trail(t, &mut hold, 80.0, 100.0);
            assert!(next <= t);
            t = next;
            n += 1;
        }
        assert!(n > 5 && n < 40, "eased in {n} ticks");
        assert_eq!(hold, TRAIL_IDLE);
        // Ghost is drawn between fill and trail.
        let row = stamina_row(60.0, 80.0, 0);
        let text: String = row.iter().map(|c| c.0.as_str()).collect();
        eprintln!("ghost |{text}| {:?}", row.iter().map(|c| (c.1, c.2)).collect::<Vec<_>>()[6..34].to_vec());
        // Gains snap the ghost up.
        assert_eq!(ease_stamina_trail(80.0, &mut hold, 90.0, 100.0), 90.0);
    }

    /// Settlements move between versions. A save standing in a town's
    /// wall corner loads onto open ground nearby, and a camp pitched
    /// where a town now stands is rolled up with the set kept.
    #[test]
    fn a_save_inside_a_moved_town_loads_outside_it() {
        let mut app = App::fresh();
        let seed = app.world.seed;
        let v = crate::world::villages_in_rect(-600, -900, 600, -60, seed)
            .into_iter()
            .find(|v| v.kind == crate::world::VillageKind::Town)
            .expect("a town");
        let (hw, hh) = crate::world::town_half_extents(v.hash);
        let corner = (v.ax + hw, v.ay + hh);
        assert!(!app.world.get(corner.0, corner.1).walkable(), "corner is open");
        app.player.x = corner.0;
        app.player.y = corner.1;
        app.camp.craft_set();
        app.camp.pitch = Some(crate::camp::Pitch { x: v.ax, y: v.ay, built: [1.0; 3], doused: false });
        let data = app.current_save();
        let mut b = App::fresh();
        b.apply_save(&data);
        let (x, y) = (b.player.x, b.player.y);
        assert!(b.world.get(x, y).walkable(), "({x}, {y}) not walkable");
        assert!((x - corner.0).abs().max((y - corner.1).abs()) <= 12, "moved far: ({x}, {y})");
        assert!(b.camp.pitch.is_none(), "camp left standing in a town");
        assert!(b.camp.owned, "set lost");
    }
}
