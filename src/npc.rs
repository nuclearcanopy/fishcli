use crate::world::Dimension;
use ratatui::style::Color;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

const NPCS_JSON: &str = include_str!("../assets/npcs.json");

#[derive(Clone, Debug, Deserialize)]
pub struct Npc {
    #[allow(dead_code)]
    pub id: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub dialogue: Vec<String>,
    /// Which plane this NPC lives in. Defaults to the Surface for
    /// back-compat with the original village NPCs.
    #[serde(default)]
    pub dim: Dimension,
    /// Transactional response strings keyed by short event id. Format
    /// placeholders like `{cost}`, `{have}`, `{need}`, `{count}` are
    /// substituted by the caller. All gameplay-visible NPC text lives
    /// here or in `dialogue` · never hardcoded in source.
    #[serde(default)]
    pub responses: HashMap<String, String>,
}

fn default_color() -> String {
    "white".to_string()
}

impl Npc {

    /// Look up a transactional response by key, applying `{name}`-style
    /// placeholder substitution. Returns a fallback if the key is missing
    /// so the player always sees *something* rather than silence.
    pub fn response(&self, key: &str, vars: &[(&str, String)]) -> String {
        let mut s = self
            .responses
            .get(key)
            .cloned()
            .unwrap_or_else(|| format!("({}: missing response '{key}')", self.name));
        for (k, v) in vars {
            s = s.replace(&format!("{{{k}}}"), v);
        }
        s
    }

    pub fn render_color(&self) -> Color {
        match self.color.as_str() {
            "red" => Color::Red,
            "green" => Color::Green,
            "yellow" => Color::Yellow,
            "blue" => Color::Blue,
            "magenta" => Color::Magenta,
            "cyan" => Color::Cyan,
            "gray" => Color::Gray,
            "darkgray" => Color::DarkGray,
            "lightgreen" => Color::LightGreen,
            "lightblue" => Color::LightBlue,
            "lightyellow" => Color::LightYellow,
            "lightred" => Color::LightRed,
            "lightcyan" => Color::LightCyan,
            "lightmagenta" => Color::LightMagenta,
            _ => Color::White,
        }
    }
}

static NPC_CACHE: OnceLock<Vec<Npc>> = OnceLock::new();

pub fn npcs() -> &'static [Npc] {
    NPC_CACHE.get_or_init(|| {
        let raw: Vec<serde_json::Value> = serde_json::from_str(NPCS_JSON)
            .expect("assets/npcs.json failed to parse");
        raw.into_iter()
            .filter(|v| v.get("id").and_then(|n| n.as_str()).is_some())
            .map(|v| serde_json::from_value(v).expect("npc entry malformed"))
            .collect()
    })
}

/// Dim-aware lookup. Surface NPCs only show on Surface, mines NPCs only
/// in mines, etc. Procedural villages on the Surface also get a
/// blacksmith and a fishmonger, looked up by the world generator.
pub fn npc_at_dim(x: i32, y: i32, dim: Dimension, seed: u32) -> Option<&'static Npc> {
    // Indexed by cell: the renderer asks for every tile in view on every
    // frame, and the walk planner for every tile it searches, so a scan
    // of the whole list per call was a million comparisons a frame. The
    // first NPC listed at a cell wins, as the scan's `find` did.
    static AT: OnceLock<HashMap<(i32, i32, Dimension), &'static Npc>> = OnceLock::new();
    let at = AT.get_or_init(|| {
        let mut m = HashMap::new();
        for n in npcs() {
            m.entry((n.x, n.y, n.dim)).or_insert(n);
        }
        m
    });
    if let Some(n) = at.get(&(x, y, dim)) {
        return Some(n);
    }
    if matches!(dim, Dimension::Surface) {
        if let Some(id) = crate::world::proc_village_merchant_id_at(x, y, seed) {
            return template_by_id(id);
        }
    }
    None
}

/// Look up an NPC by its id (used for the proc-village template merchants,
/// whose static x/y are sentinel values that never match a position query).
pub fn template_by_id(id: &str) -> Option<&'static Npc> {
    npcs().iter().find(|n| n.id == id)
}
