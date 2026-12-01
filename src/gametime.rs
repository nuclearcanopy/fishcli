//! Game time and calendar.
//!
//! Real-time pacing: 6 real seconds = 1 game minute. So 6 real minutes =
//! 1 game hour, ~2.4 real hours = 1 game day. 28 days = 1 game month.
//! 10 months = 1 game year. Seasons: Spring(2) Summer(3) Autumn(2) Winter(3).

use ratatui::style::Color;

/// Game minutes since session start. 6 real seconds = 1 game minute.
pub fn game_minutes(total_play_secs: u64) -> u64 {
    total_play_secs / 6
}

pub fn game_hours(total_play_secs: u64) -> u64 {
    game_minutes(total_play_secs) / 60
}

pub fn game_days(total_play_secs: u64) -> u64 {
    game_hours(total_play_secs) / 24
}

/// Hour of day (0..24).
pub fn hour_of_day(total_play_secs: u64) -> u32 {
    (game_hours(total_play_secs) % 24) as u32
}

/// Minute of hour (0..60).
pub fn minute_of_hour(total_play_secs: u64) -> u32 {
    (game_minutes(total_play_secs) % 60) as u32
}

/// Pin the clock for testing, as `FISHCLI_HOUR=13.5`.
///
/// A full day is 2.4 real hours and night is 66 real minutes of it, so
/// waiting for the right light to look at something is not a reasonable
/// way to work on the renderer.
fn hour_override() -> Option<f32> {
    static H: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *H.get_or_init(|| {
        std::env::var("FISHCLI_HOUR")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .map(|h| h.rem_euclid(24.0))
    })
}

/// Hour of day as a fraction, honouring the debug override.
///
/// The single source for "what time is it" as far as anything visual is
/// concerned. The sun's colour and the direction it throws shadows are
/// read in different places, and if they derived the hour separately an
/// override would move one and not the other.
pub fn hour_f(total_play_secs: u64) -> f32 {
    hour_override().unwrap_or_else(|| {
        hour_of_day(total_play_secs) as f32 + minute_of_hour(total_play_secs) as f32 / 60.0
    })
}

pub const DAYS_PER_MONTH: u64 = 28;
pub const MONTHS_PER_YEAR: u64 = 10;

/// 1-indexed day of month (1..=28).
pub fn day_of_month(total_play_secs: u64) -> u32 {
    (game_days(total_play_secs) % DAYS_PER_MONTH + 1) as u32
}

/// 0-indexed month (0..10).
pub fn month_of_year(total_play_secs: u64) -> u32 {
    ((game_days(total_play_secs) / DAYS_PER_MONTH) % MONTHS_PER_YEAR) as u32
}

pub fn year(total_play_secs: u64) -> u64 {
    game_days(total_play_secs) / (DAYS_PER_MONTH * MONTHS_PER_YEAR)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    pub fn label(self) -> &'static str {
        match self {
            Season::Spring => "Spring",
            Season::Summer => "Summer",
            Season::Autumn => "Autumn",
            Season::Winter => "Winter",
        }
    }
    pub fn color(self) -> Color {
        match self {
            Season::Spring => Color::LightGreen,
            Season::Summer => Color::LightYellow,
            Season::Autumn => Color::Rgb(220, 130, 60),
            Season::Winter => Color::LightCyan,
        }
    }
    pub fn icon(self) -> char {
        match self {
            Season::Spring => '*', // flower
            Season::Summer => '#', // sun
            Season::Autumn => '%', // leaf
            Season::Winter => '+', // snowflake
        }
    }
}

pub fn season_for_month(month: u32) -> Season {
    // 10-month year: Spring 0-1, Summer 2-4, Autumn 5-6, Winter 7-9
    match month % MONTHS_PER_YEAR as u32 {
        0 | 1 => Season::Spring,
        2 | 3 | 4 => Season::Summer,
        5 | 6 => Season::Autumn,
        _ => Season::Winter,
    }
}

pub fn season(total_play_secs: u64) -> Season {
    season_for_month(month_of_year(total_play_secs))
}

/// Phase of the day. Dusk and Midnight are *special* phases: rare-fish
/// rarity weights are amplified 10x during them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeOfDay {
    Morning,
    Day,
    Evening,
    /// Special: rare fish 10x more likely
    Dusk,
    Night,
    /// Special: rare fish 10x more likely
    Midnight,
}

impl TimeOfDay {
    pub fn label(self) -> &'static str {
        match self {
            TimeOfDay::Morning => "Morning",
            TimeOfDay::Day => "Day",
            TimeOfDay::Evening => "Evening",
            TimeOfDay::Dusk => "Dusk",
            TimeOfDay::Night => "Night",
            TimeOfDay::Midnight => "Midnight",
        }
    }
    pub fn color(self) -> Color {
        match self {
            TimeOfDay::Morning => Color::Rgb(255, 200, 150),
            TimeOfDay::Day => Color::LightYellow,
            TimeOfDay::Evening => Color::Rgb(220, 130, 90),
            TimeOfDay::Dusk => Color::Rgb(220, 80, 150),
            TimeOfDay::Night => Color::Rgb(120, 150, 220),
            TimeOfDay::Midnight => Color::Rgb(180, 130, 255),
        }
    }
    pub fn icon(self) -> char {
        match self {
            TimeOfDay::Morning => '/',
            TimeOfDay::Day => '#',
            TimeOfDay::Evening => '\\',
            TimeOfDay::Dusk => '~',
            TimeOfDay::Night => '.',
            TimeOfDay::Midnight => '*',
        }
    }
    /// Whether this time slot bumps rare-fish probability.
    pub fn is_rare_window(self) -> bool {
        matches!(self, TimeOfDay::Dusk | TimeOfDay::Midnight)
    }
}

pub fn time_of_day(total_play_secs: u64) -> TimeOfDay {
    match hour_of_day(total_play_secs) {
        5 | 6 | 7 => TimeOfDay::Morning,
        8..=16 => TimeOfDay::Day,
        17 | 18 => TimeOfDay::Evening,
        19 | 20 => TimeOfDay::Dusk,
        21 | 22 | 23 | 1 | 2 | 3 | 4 => TimeOfDay::Night,
        _ => TimeOfDay::Midnight, // hour 0
    }
}

/// Colour, saturation and brightness of the sun at this moment, as a
/// `(tint, amount, gain)` triple for `world::set_light`.
///
/// Keyframed on the hour and interpolated, so dawn and dusk arrive as a
/// slow wash rather than a snap between the coarse `TimeOfDay` buckets.
/// Night is a dim blue multiply; noon is near-white at full gain.
pub fn sun_light(total_play_secs: u64) -> ((u8, u8, u8), f32, f32) {
    // (hour, tint, amount, gain)
    const KEYS: &[(f32, (u8, u8, u8), f32, f32)] = &[
        (0.0, (74, 104, 190), 0.82, 0.24),
        (4.0, (80, 112, 192), 0.80, 0.26),
        (5.5, (168, 130, 150), 0.60, 0.40),
        (6.5, (255, 158, 118), 0.46, 0.66),
        (8.0, (255, 224, 188), 0.18, 0.93),
        (12.0, (255, 250, 240), 0.05, 1.00),
        (16.0, (255, 234, 200), 0.15, 0.96),
        (18.5, (255, 168, 110), 0.40, 0.78),
        (19.5, (232, 126, 104), 0.56, 0.52),
        (21.0, (86, 114, 194), 0.78, 0.30),
        (24.0, (74, 104, 190), 0.82, 0.24),
    ];
    let h = hour_f(total_play_secs);
    let mut i = 0;
    while i + 1 < KEYS.len() && KEYS[i + 1].0 <= h {
        i += 1;
    }
    let (h0, c0, a0, g0) = KEYS[i];
    let (h1, c1, a1, g1) = KEYS[(i + 1).min(KEYS.len() - 1)];
    let span = (h1 - h0).max(0.0001);
    let t = ((h - h0) / span).clamp(0.0, 1.0);
    let lerp8 = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    (
        (lerp8(c0.0, c1.0), lerp8(c0.1, c1.1), lerp8(c0.2, c1.2)),
        a0 + (a1 - a0) * t,
        g0 + (g1 - g0) * t,
    )
}
