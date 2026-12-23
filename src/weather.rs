//! Regional weather per dimension/biome.
//!
//! Surface weather varies per biome (a desert won't see snow; a tundra
//! won't see a sandstorm). Other dimensions have their own "weather":
//!   - Mines:    Tectonic Activity (Low / Medium / High)
//!   - Inferno:  Temperature       (Low / Medium / High)
//!   - Atlantis: Population        (Low / Medium / High)
//!
//! Weather changes daily · the same in-game day produces the same weather
//! everywhere (so you can rely on it for the day).

use crate::gametime::Season;
use crate::world::{Biome, Dimension};
use ratatui::style::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weather {
    // Surface
    Clear,
    Cloudy,
    Rain,
    Snow,
    Blizzard,
    Sandstorm,
    Scorching,
    Fog,
    Windy,
    Thunderstorm,
    /// Summer-only extreme: even hotter than Scorching.
    HeatWave,
    // Mines: Tectonic Activity
    TectonicLow,
    TectonicMedium,
    TectonicHigh,
    // Inferno: Temperature
    TempLow,
    TempMedium,
    TempHigh,
    // Atlantis: Population
    PopLow,
    PopMedium,
    PopHigh,
    // Sewer: Drain Activity
    DrainLow,
    DrainMedium,
    DrainHigh,
    // Pyramid: Sandstorm Activity
    SandstormActLow,
    SandstormActMedium,
    SandstormActHigh,
    // Hot Spring: Heat
    HeatLow,
    HeatMedium,
    HeatHigh,
    // Swamp Cave: Sulphur
    SulphurLow,
    SulphurMedium,
    SulphurHigh,
    // Bog Cathedral: Supernatural Activity
    SupernaturalLow,
    SupernaturalMedium,
    SupernaturalHigh,
    // Mirror Lake: Light
    LightLow,
    LightMedium,
    LightHigh,
    // Iceshelf: Cold
    ColdLow,
    ColdMedium,
    ColdHigh,
    // Wreckage: Creaking
    CreakingLow,
    CreakingMedium,
    CreakingHigh,
    // Crater: Stardust
    StardustLow,
    StardustMedium,
    StardustHigh,
    // Colosseum: Sound
    SoundLow,
    SoundMedium,
    SoundHigh,
    // All Blue: no weather (use a Calm sentinel for rendering)
    Calm,
}

impl Weather {
    /// The category label shown in the HUD, always white.
    pub fn category(self) -> &'static str {
        match self {
            Weather::TectonicLow | Weather::TectonicMedium | Weather::TectonicHigh => "Tectonic",
            Weather::TempLow | Weather::TempMedium | Weather::TempHigh => "Temperature",
            Weather::PopLow | Weather::PopMedium | Weather::PopHigh => "Population",
            Weather::DrainLow | Weather::DrainMedium | Weather::DrainHigh => "Drain Activity",
            Weather::SandstormActLow | Weather::SandstormActMedium | Weather::SandstormActHigh => "Sandstorm",
            Weather::HeatLow | Weather::HeatMedium | Weather::HeatHigh => "Heat",
            Weather::SulphurLow | Weather::SulphurMedium | Weather::SulphurHigh => "Sulphur",
            Weather::SupernaturalLow | Weather::SupernaturalMedium | Weather::SupernaturalHigh => "Supernatural",
            Weather::LightLow | Weather::LightMedium | Weather::LightHigh => "Light",
            Weather::ColdLow | Weather::ColdMedium | Weather::ColdHigh => "Cold",
            Weather::CreakingLow | Weather::CreakingMedium | Weather::CreakingHigh => "Creaking",
            Weather::StardustLow | Weather::StardustMedium | Weather::StardustHigh => "Stardust",
            Weather::SoundLow | Weather::SoundMedium | Weather::SoundHigh => "Sound",
            Weather::Calm => "Stillness",
            _ => "Weather",
        }
    }
    /// The value label (Low/Clear/etc.), tinted with `value_color`.
    pub fn value(self) -> &'static str {
        match self {
            Weather::Clear => "Clear",
            Weather::Cloudy => "Cloudy",
            Weather::Rain => "Rain",
            Weather::Snow => "Snow",
            Weather::Blizzard => "Blizzard",
            Weather::Sandstorm => "Sandstorm",
            Weather::Scorching => "Scorching",
            Weather::Fog => "Fog",
            Weather::Windy => "Windy",
            Weather::Thunderstorm => "Thunderstorm",
            Weather::HeatWave => "Heat Wave",
            Weather::TectonicLow | Weather::TempLow | Weather::PopLow
            | Weather::DrainLow | Weather::SandstormActLow | Weather::HeatLow
            | Weather::SulphurLow | Weather::SupernaturalLow | Weather::LightLow
            | Weather::ColdLow | Weather::CreakingLow | Weather::StardustLow
            | Weather::SoundLow => "Low",
            Weather::TectonicMedium | Weather::TempMedium | Weather::PopMedium
            | Weather::DrainMedium | Weather::SandstormActMedium | Weather::HeatMedium
            | Weather::SulphurMedium | Weather::SupernaturalMedium | Weather::LightMedium
            | Weather::ColdMedium | Weather::CreakingMedium | Weather::StardustMedium
            | Weather::SoundMedium => "Medium",
            Weather::TectonicHigh | Weather::TempHigh | Weather::PopHigh
            | Weather::DrainHigh | Weather::SandstormActHigh | Weather::HeatHigh
            | Weather::SulphurHigh | Weather::SupernaturalHigh | Weather::LightHigh
            | Weather::ColdHigh | Weather::CreakingHigh | Weather::StardustHigh
            | Weather::SoundHigh => "High",
            Weather::Calm => "calm",
        }
    }
    /// Color of the value text in the HUD.
    pub fn value_color(self) -> Color {
        match self {
            Weather::Clear => Color::LightYellow,
            Weather::Cloudy => Color::Gray,
            Weather::Rain => Color::LightBlue,
            Weather::Snow => Color::White,
            Weather::Blizzard => Color::LightCyan,
            Weather::Sandstorm => Color::Rgb(220, 180, 120),
            Weather::Scorching => Color::Rgb(255, 130, 50),
            Weather::Fog => Color::Rgb(170, 180, 180),
            Weather::Windy => Color::Rgb(180, 200, 220),
            Weather::Thunderstorm => Color::Rgb(200, 200, 255),
            Weather::HeatWave => Color::Rgb(255, 100, 30),
            Weather::TectonicLow | Weather::TempLow | Weather::PopLow
            | Weather::DrainLow | Weather::SandstormActLow | Weather::HeatLow
            | Weather::SulphurLow | Weather::SupernaturalLow | Weather::LightLow
            | Weather::ColdLow | Weather::CreakingLow | Weather::StardustLow
            | Weather::SoundLow => Color::Yellow,
            Weather::TectonicMedium | Weather::TempMedium | Weather::PopMedium
            | Weather::DrainMedium | Weather::SandstormActMedium | Weather::HeatMedium
            | Weather::SulphurMedium | Weather::SupernaturalMedium | Weather::LightMedium
            | Weather::ColdMedium | Weather::CreakingMedium | Weather::StardustMedium
            | Weather::SoundMedium => Color::Rgb(255, 150, 60),
            Weather::TectonicHigh | Weather::TempHigh | Weather::PopHigh
            | Weather::DrainHigh | Weather::SandstormActHigh | Weather::HeatHigh
            | Weather::SulphurHigh | Weather::SupernaturalHigh | Weather::LightHigh
            | Weather::ColdHigh | Weather::CreakingHigh | Weather::StardustHigh
            | Weather::SoundHigh => Color::Red,
            Weather::Calm => Color::Gray,
        }
    }
    pub fn icon(self) -> char {
        match self {
            Weather::Clear => '*',
            Weather::Cloudy => '~',
            Weather::Rain => '/',
            Weather::Snow => '+',
            Weather::Blizzard => '#',
            Weather::Sandstorm => '~',
            Weather::Scorching => '*',
            Weather::Fog => '=',
            Weather::Windy => '>',
            Weather::Thunderstorm => '!',
            Weather::HeatWave => '*',
            Weather::TectonicLow | Weather::TempLow | Weather::PopLow
            | Weather::DrainLow | Weather::SandstormActLow | Weather::HeatLow
            | Weather::SulphurLow | Weather::SupernaturalLow | Weather::LightLow
            | Weather::ColdLow | Weather::CreakingLow | Weather::StardustLow
            | Weather::SoundLow => '.',
            Weather::TectonicMedium | Weather::TempMedium | Weather::PopMedium
            | Weather::DrainMedium | Weather::SandstormActMedium | Weather::HeatMedium
            | Weather::SulphurMedium | Weather::SupernaturalMedium | Weather::LightMedium
            | Weather::ColdMedium | Weather::CreakingMedium | Weather::StardustMedium
            | Weather::SoundMedium => '~',
            Weather::TectonicHigh | Weather::TempHigh | Weather::PopHigh
            | Weather::DrainHigh | Weather::SandstormActHigh | Weather::HeatHigh
            | Weather::SulphurHigh | Weather::SupernaturalHigh | Weather::LightHigh
            | Weather::ColdHigh | Weather::CreakingHigh | Weather::StardustHigh
            | Weather::SoundHigh => '#',
            Weather::Calm => '*',
        }
    }

    /// How hard the air is moving, 0 for dead still and 1 for the worst
    /// the day can throw. Not a gameplay modifier: this is what the
    /// renderer drives the mill sails off, and anything else that has
    /// to be blown about should read the same number rather than
    /// matching against the enum on its own.
    ///
    /// Nothing is ever zero except the All Blue, which is a sentinel
    /// for "no weather here": a mill that stops dead reads as broken,
    /// and a still day still turns one slowly.
    pub fn wind(self) -> f32 {
        match self {
            Weather::Thunderstorm | Weather::Blizzard => 1.0,
            Weather::Sandstorm => 0.9,
            Weather::Windy => 0.8,
            Weather::Rain => 0.45,
            Weather::Snow => 0.35,
            Weather::Cloudy => 0.25,
            Weather::Clear => 0.15,
            Weather::Scorching | Weather::HeatWave => 0.08,
            Weather::Fog => 0.05,
            Weather::Calm => 0.0,
            // The other dimensions measure something that is not
            // weather at all - tectonics, sulphur, how loud it is - and
            // none of them has a windmill in it. The tier still reads
            // as how agitated the place is, which is the closest thing
            // to an answer there is.
            Weather::TectonicHigh | Weather::TempHigh | Weather::PopHigh
            | Weather::DrainHigh | Weather::SandstormActHigh | Weather::HeatHigh
            | Weather::SulphurHigh | Weather::SupernaturalHigh | Weather::LightHigh
            | Weather::ColdHigh | Weather::CreakingHigh | Weather::StardustHigh
            | Weather::SoundHigh => 0.6,
            Weather::TectonicMedium | Weather::TempMedium | Weather::PopMedium
            | Weather::DrainMedium | Weather::SandstormActMedium | Weather::HeatMedium
            | Weather::SulphurMedium | Weather::SupernaturalMedium | Weather::LightMedium
            | Weather::ColdMedium | Weather::CreakingMedium | Weather::StardustMedium
            | Weather::SoundMedium => 0.3,
            _ => 0.12,
        }
    }

    /// How hard liquid water is falling, 0 for dry and 1 for the worst a
    /// day can throw.
    ///
    /// Same contract as `wind`, and for the same reason: the renderer
    /// draws falling water, wets the ground under it and puts rings
    /// where it lands, and none of those want to know that a swamp
    /// thunders oftener than a tundra does. One number covers all three,
    /// so they cannot disagree about whether it is raining.
    pub fn rain(self) -> f32 {
        match self {
            Weather::Thunderstorm => 1.0,
            Weather::Rain => 0.60,
            _ => 0.0,
        }
    }

    /// The same for snow, which is a separate number rather than `rain`
    /// with a temperature beside it.
    ///
    /// They share a renderer and almost none of its figures: snow falls
    /// at a fraction of the speed, wanders sideways on the way down
    /// instead of leaning one way, and leaves nothing behind to splash
    /// or to shine. Folding the two together would mean every one of
    /// those differences becoming a branch on a temperature the
    /// renderer would then also have to be told.
    pub fn snow(self) -> f32 {
        match self {
            Weather::Blizzard => 1.0,
            Weather::Snow => 0.55,
            _ => 0.0,
        }
    }

    /// How little of the distance is still visible, 0 for clear air and
    /// 1 for a wall of white a few tiles off.
    ///
    /// Nothing for a sandstorm, which wants the same effect in a sandy
    /// colour and would need the renderer told what colour to use. One
    /// number cannot say that and the field for it is not worth adding
    /// until something else needs it too.
    pub fn haze(self) -> f32 {
        match self {
            Weather::Fog => 0.80,
            Weather::Blizzard => 0.45,
            Weather::Snow => 0.12,
            Weather::Rain => 0.10,
            Weather::Thunderstorm => 0.22,
            _ => 0.0,
        }
    }
}

/// Every surface weather, in the order the HUD names them. Only here to
/// give `forced` something to match a name against.
const SURFACE: [Weather; 11] = [
    Weather::Clear,
    Weather::Cloudy,
    Weather::Rain,
    Weather::Snow,
    Weather::Blizzard,
    Weather::Sandstorm,
    Weather::Scorching,
    Weather::Fog,
    Weather::Windy,
    Weather::Thunderstorm,
    Weather::HeatWave,
];

/// Pin the day's weather, as `FISHCLI_WEATHER=thunderstorm`.
///
/// The companion to `FISHCLI_HOUR`, and there for the same reason. The
/// weather turns over once a game day and is deliberately hard to
/// predict, so the only way to look at rain was to roll days until it
/// rained; that is not a loop anyone can work in, and a renderer whose
/// rain cannot be summoned is a renderer whose rain nobody checks.
///
/// The debug tools' `pin` wins over this (see `app/testjump.rs`).
///
/// Matched against `value()` with the case and the spaces taken out, so
/// the name in the HUD is the name to type ("heatwave" for Heat Wave).
/// An unknown name is ignored rather than fatal: this is a debugging
/// handle, not a setting.
pub fn forced() -> Option<Weather> {
    let want = std::env::var("FISHCLI_WEATHER").ok()?;
    let want = want.trim().to_ascii_lowercase().replace([' ', '-', '_'], "");
    SURFACE
        .into_iter()
        .find(|w| w.value().to_ascii_lowercase().replace(' ', "") == want)
}

// ---- test-jump pin (see `app/testjump.rs`) ----

#[cfg(not(test))]
static PIN: std::sync::Mutex<Option<Weather>> = std::sync::Mutex::new(None);
#[cfg(test)]
thread_local! {
    static PIN: std::cell::Cell<Option<Weather>> = const { std::cell::Cell::new(None) };
}

/// Pin the surface weather from the debug tools; `None` lets the day's
/// own weather back. Per thread under test, so one test cannot leak it
/// into another.
pub fn pin(w: Option<Weather>) {
    #[cfg(not(test))]
    {
        *PIN.lock().unwrap_or_else(|e| e.into_inner()) = w;
    }
    #[cfg(test)]
    PIN.with(|p| p.set(w));
}

pub fn pinned() -> Option<Weather> {
    #[cfg(not(test))]
    {
        *PIN.lock().unwrap_or_else(|e| e.into_inner())
    }
    #[cfg(test)]
    PIN.with(|p| p.get())
}

/// A surface weather by its HUD name, case, spaces and dashes ignored.
pub fn by_name(name: &str) -> Option<Weather> {
    let want = name.trim().to_ascii_lowercase().replace([' ', '-', '_'], "");
    SURFACE.into_iter().find(|w| w.value().to_ascii_lowercase().replace(' ', "") == want)
}

// ---- end test-jump pin ----

/// Stable hash of (day, dim, biome, seed) for daily-deterministic weather.
fn hash_day(day: u64, salt: u32, seed: u32) -> u32 {
    let mut h = seed.wrapping_add(0x517E_517E);
    h = h.wrapping_add((day as u32).wrapping_mul(2_654_435_761));
    h = h.wrapping_add(salt.wrapping_mul(374_761_393));
    h ^= h >> 13;
    h.wrapping_mul(1_274_126_177) ^ (h >> 16)
}

pub fn weather_for(day: u64, dim: Dimension, biome: Biome, seed: u32) -> Weather {
    weather_for_season(day, dim, biome, seed, Season::Spring)
}

/// Variant that takes the current season into account. Surface weather is
/// filtered: no rain in winter, no scorching outside summer, etc.
pub fn weather_for_with_season(
    day: u64,
    dim: Dimension,
    biome: Biome,
    seed: u32,
    season: Season,
) -> Weather {
    weather_for_season(day, dim, biome, seed, season)
}

fn weather_for_season(
    day: u64,
    dim: Dimension,
    biome: Biome,
    seed: u32,
    season: Season,
) -> Weather {
    let _ = season; // currently only the surface branch uses it
    match dim {
        Dimension::Mines => {
            let h = hash_day(day, 0x111, seed) % 3;
            match h {
                0 => Weather::TectonicLow,
                1 => Weather::TectonicMedium,
                _ => Weather::TectonicHigh,
            }
        }
        Dimension::Inferno => {
            let h = hash_day(day, 0x222, seed) % 3;
            match h {
                0 => Weather::TempLow,
                1 => Weather::TempMedium,
                _ => Weather::TempHigh,
            }
        }
        Dimension::Atlantis => {
            let h = hash_day(day, 0x333, seed) % 3;
            match h {
                0 => Weather::PopLow,
                1 => Weather::PopMedium,
                _ => Weather::PopHigh,
            }
        }
        Dimension::Surface => surface_weather_with_season(day, biome, seed, season),
        Dimension::Sewer => three_tier(day, 0x501, seed, [Weather::DrainLow, Weather::DrainMedium, Weather::DrainHigh]),
        Dimension::HotSpring => three_tier(day, 0x502, seed, [Weather::HeatLow, Weather::HeatMedium, Weather::HeatHigh]),
        Dimension::Pyramid => three_tier(day, 0x503, seed, [Weather::SandstormActLow, Weather::SandstormActMedium, Weather::SandstormActHigh]),
        Dimension::SwampCave => three_tier(day, 0x504, seed, [Weather::SulphurLow, Weather::SulphurMedium, Weather::SulphurHigh]),
        Dimension::BogCathedral => three_tier(day, 0x505, seed, [Weather::SupernaturalLow, Weather::SupernaturalMedium, Weather::SupernaturalHigh]),
        Dimension::MirrorLake => three_tier(day, 0x506, seed, [Weather::LightLow, Weather::LightMedium, Weather::LightHigh]),
        Dimension::Iceshelf => three_tier(day, 0x507, seed, [Weather::ColdLow, Weather::ColdMedium, Weather::ColdHigh]),
        Dimension::Wreckage => three_tier(day, 0x508, seed, [Weather::CreakingLow, Weather::CreakingMedium, Weather::CreakingHigh]),
        Dimension::Crater => three_tier(day, 0x509, seed, [Weather::StardustLow, Weather::StardustMedium, Weather::StardustHigh]),
        Dimension::Colosseum => three_tier(day, 0x50A, seed, [Weather::SoundLow, Weather::SoundMedium, Weather::SoundHigh]),
        Dimension::AllBlue => Weather::Calm,
        // Lakebed runs on the same tectonic cycle as the Mines · both are
        // subterranean and share the cave-bottom rumble.
        Dimension::Lakebed => {
            let h = hash_day(day, 0x50B, seed) % 3;
            match h {
                0 => Weather::TectonicLow,
                1 => Weather::TectonicMedium,
                _ => Weather::TectonicHigh,
            }
        }
        // Mountain caves run on the cold cycle · alpine wind seasons.
        Dimension::MountainCave => {
            let h = hash_day(day, 0x50C, seed) % 3;
            match h {
                0 => Weather::ColdLow,
                1 => Weather::ColdMedium,
                _ => Weather::ColdHigh,
            }
        }
    }
}

fn three_tier(day: u64, salt: u32, seed: u32, opts: [Weather; 3]) -> Weather {
    let h = hash_day(day, salt, seed) % 3;
    opts[h as usize]
}

/// Modifiers applied when the day's weather "spikes high" in a specialty
/// dim. Default: no bonus. Only the High tier triggers (per user choice).
pub struct WeatherMods {
    pub valu_pct: f32,
    pub rare_pct: f32,
    /// Catch-progress speed bonus during the fishing minigame (additive).
    pub catch_speed_pct: f32,
    pub pool_override: Option<&'static str>,
}

pub fn weather_modifiers(w: Weather) -> WeatherMods {
    use Weather::*;
    let mut m = WeatherMods {
        valu_pct: 0.0,
        rare_pct: 0.0,
        catch_speed_pct: 0.0,
        pool_override: None,
    };
    match w {
        DrainHigh | SoundHigh => m.catch_speed_pct = 0.30,
        HeatHigh | SulphurHigh | LightHigh => m.rare_pct = 0.30,
        SandstormActHigh | ColdHigh => m.valu_pct = 0.25,
        SupernaturalHigh => m.pool_override = Some("divine"),
        StardustHigh => m.pool_override = Some("cosmic"),
        CreakingHigh => m.pool_override = Some("wreckage"),
        _ => {}
    }
    m
}

fn surface_weather_with_season(day: u64, biome: Biome, seed: u32, season: Season) -> Weather {
    // Only the surface honours the pin. The other dimensions measure
    // something that is not weather - tectonics, sulphur, how loud it is
    // - and "FISHCLI_WEATHER=rain" has no reading there at all.
    if let Some(w) = pinned().or_else(forced) {
        return w;
    }
    // Two-stage roll. Per-season Clear chance: Summer 40%, Spring/Autumn 25%,
    // Winter 25%. Otherwise pick from the (biome, season) weighted table.
    let salt = 0x444 + biome_salt(biome) + season_salt(season);
    let h = hash_day(day, salt, seed);
    let clear_pct = match season {
        Season::Summer => 400,
        _ => 250,
    };
    if h % 1000 < clear_pct {
        return Weather::Clear;
    }
    let table = weather_table(biome, season);
    if table.is_empty() {
        return Weather::Clear;
    }
    let total: u32 = table.iter().map(|(_, w)| *w).sum();
    if total == 0 {
        return Weather::Clear;
    }
    let pick = (h / 1000) % total;
    let mut acc = 0;
    for (w, weight) in table {
        acc += weight;
        if pick < acc {
            return w;
        }
    }
    Weather::Clear
}

/// Per-(biome, season) weighted weather table. Higher weight = more likely.
/// Heat Wave only shows in Summer; Blizzard only in Winter; etc.
fn weather_table(biome: Biome, season: Season) -> Vec<(Weather, u32)> {
    use Season::*;
    use Weather::*;
    let base: Vec<(Weather, u32)> = match (biome, season) {
        // ---- Desert ----
        (Biome::Desert, Summer) => vec![
            (HeatWave, 30),
            (Scorching, 30),
            (Sandstorm, 25),
            (Windy, 15),
            (Cloudy, 5),
        ],
        (Biome::Desert, Spring) | (Biome::Desert, Autumn) => vec![
            (Sandstorm, 30),
            (Windy, 25),
            (Cloudy, 15),
            (Rain, 5),
        ],
        (Biome::Desert, Winter) => vec![
            (Sandstorm, 20),
            (Windy, 30),
            (Cloudy, 30),
            (Snow, 5),
        ],

        // ---- Tundra ----
        (Biome::Tundra, Winter) => vec![
            (Blizzard, 35),
            (Snow, 35),
            (Cloudy, 20),
            (Windy, 10),
        ],
        (Biome::Tundra, Autumn) | (Biome::Tundra, Spring) => vec![
            (Snow, 35),
            (Cloudy, 30),
            (Windy, 15),
            (Rain, 10),
            (Fog, 10),
        ],
        (Biome::Tundra, Summer) => vec![
            (Cloudy, 35),
            (Windy, 20),
            (Rain, 20),
            (Fog, 15),
        ],

        // ---- Swamp ----
        (Biome::Swamp, Summer) => vec![
            (Rain, 30),
            (Thunderstorm, 5),
            (Fog, 25),
            (Cloudy, 20),
            (HeatWave, 5),
            (Scorching, 10),
        ],
        (Biome::Swamp, Spring) | (Biome::Swamp, Autumn) => vec![
            (Rain, 35),
            (Thunderstorm, 10),
            (Fog, 30),
            (Cloudy, 15),
            (Windy, 5),
        ],
        (Biome::Swamp, Winter) => vec![
            (Snow, 35),
            (Fog, 30),
            (Cloudy, 25),
            (Blizzard, 5),
        ],

        // ---- Forest ----
        (Biome::Forest, Summer) => vec![
            (Rain, 25),
            (Thunderstorm, 5),
            (Cloudy, 25),
            (Windy, 15),
            (HeatWave, 5),
            (Scorching, 10),
        ],
        (Biome::Forest, Spring) | (Biome::Forest, Autumn) => vec![
            (Rain, 30),
            (Thunderstorm, 15),
            (Cloudy, 25),
            (Windy, 20),
            (Fog, 10),
        ],
        (Biome::Forest, Winter) => vec![
            (Snow, 35),
            (Blizzard, 10),
            (Cloudy, 30),
            (Windy, 15),
            (Fog, 10),
        ],

        // ---- Meadow ----
        (Biome::Meadow, Summer) => vec![
            (Rain, 25),
            (Thunderstorm, 5),
            (Cloudy, 25),
            (Windy, 15),
            (HeatWave, 10),
            (Scorching, 10),
        ],
        (Biome::Meadow, Spring) | (Biome::Meadow, Autumn) => vec![
            (Rain, 35),
            (Thunderstorm, 15),
            (Cloudy, 20),
            (Windy, 20),
        ],
        (Biome::Meadow, Winter) => vec![
            (Snow, 40),
            (Blizzard, 10),
            (Cloudy, 25),
            (Windy, 15),
        ],

        // ---- Rocky / Scrub (catch-all, similar to meadow but drier) ----
        (Biome::Rocky, s) | (Biome::Scrub, s) => match s {
            Summer => vec![(Cloudy, 30), (Windy, 30), (Rain, 15), (Scorching, 10)],
            Spring | Autumn => vec![(Cloudy, 30), (Windy, 25), (Rain, 25), (Fog, 10)],
            Winter => vec![(Snow, 35), (Cloudy, 30), (Windy, 20), (Blizzard, 5)],
        },
    };
    base
}

fn season_salt(s: Season) -> u32 {
    match s {
        Season::Spring => 0x10,
        Season::Summer => 0x20,
        Season::Autumn => 0x30,
        Season::Winter => 0x40,
    }
}

fn biome_salt(b: Biome) -> u32 {
    match b {
        Biome::Meadow => 1,
        Biome::Forest => 2,
        Biome::Rocky => 3,
        Biome::Scrub => 4,
        Biome::Desert => 5,
        Biome::Tundra => 6,
        Biome::Swamp => 7,
    }
}
