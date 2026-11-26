//! The settings file: its fields, its default text, and how it turns into
//! scheduler rules. Reading the file from disk is the shell's job.

use serde::Deserialize;

use crate::schedule::Rules;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub work_minutes: u32,
    pub rest_ratio: u32,
    pub rest_min_minutes: u32,
    pub rest_max_minutes: u32,
    pub long_break_every_minutes: u32,
    pub long_break_minutes: u32,
    pub wait_for_start: bool,
    pub daily_load_hours: f32,
    pub warn_at_minutes: Vec<u32>,
    pub countdown_seconds: u32,
    pub snooze_minutes: u32,
    pub snoozes_per_break: u32,
    pub pause_minutes: Vec<u32>,
    pub away_after_minutes: u32,
    pub emergency_exits_per_day: u32,
    pub count_video_as_screen_time: bool,
    pub ignore_mic_apps: Vec<String>,
    pub calendar_ics_url: String,
    pub calendar_all_events: bool,
    pub badge_corner: String,
    pub sound: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            work_minutes: 50,
            rest_ratio: 5,
            rest_min_minutes: 5,
            rest_max_minutes: 20,
            long_break_every_minutes: 150,
            long_break_minutes: 25,
            wait_for_start: true,
            daily_load_hours: 4.5,
            warn_at_minutes: vec![5, 3, 1],
            countdown_seconds: 60,
            snooze_minutes: 5,
            snoozes_per_break: 1,
            pause_minutes: vec![30, 60],
            away_after_minutes: 5,
            emergency_exits_per_day: 2,
            count_video_as_screen_time: true,
            ignore_mic_apps: Vec::new(),
            calendar_ics_url: String::new(),
            calendar_all_events: false,
            badge_corner: String::from("bottom-right"),
            sound: true,
        }
    }
}

/// The file written on first run. A test keeps it equal to `Config::default()`.
pub const DEFAULT_TEXT: &str = r#"# Screen Blocker settings. Saved changes apply within a few seconds.
# Tray menu -> "Evidence behind the rules" lists every study with its numbers.
#
# What the research does NOT give: a proven block length, a proven work-to-rest
# ratio, or a tested daily limit. The values below are conventions inside the
# bounds the studies do give. Change them freely.

# --- Rhythm ---------------------------------------------------------------

# Screen time that makes a break due, in minutes.
# Bound: under 120. Injury risk in the last half-hour of 2 h of unbroken work
# was 2.08x the first (Tucker 2003). Markers of time-on-task appear within
# 20-45 min: frontal blood flow -5.4 % after 20 min (Lim 2010), sleep-like
# frontal EEG after 45 min (Ordali 2024). No trial favours 25, 52 or 90.
# For the sitting data use 30 with rest_ratio 6: 2-5 min of walking every
# 30 min kept cerebral blood velocity from falling (Carter 2018, n = 15).
work_minutes = 50

# Rest earned: 1 minute per this many minutes of screen time.
# Breaks of 10 min or less move fatigue (d = 0.35) and vigor (d = 0.36), not
# performance (d = 0.16, n.s.); longer breaks do more (Albulescu 2022).
# An added 5 min per hour cost no output (Galinsky 2000, 2007).
rest_ratio = 5
rest_min_minutes = 5
rest_max_minutes = 20

# After this much screen time without a long rest, the next break is long.
# A 20-30 min break gave +1.7 % SD against -0.9 % SD per hour of the day
# (Sievertsen 2016, two million school tests). 0 switches long breaks off.
long_break_every_minutes = 150
long_break_minutes = 25

# true: when a break has run its length the break screen stays up until you
# click Start (or press Enter), and screen time counts from that click.
# false: the screen lifts by itself and counting starts at once.
wait_for_start = true

# Hours of screen time per day after which the tray and break screen flag it.
# After about 4.5 h of hard control work, choices drifted to the impulsive
# option while accuracy held (Blain 2016, one lab). A marker, not a limit.
daily_load_hours = 4.5

# --- Warnings ---------------------------------------------------------------

# Badges before the break, in minutes, then the seconds countdown.
warn_at_minutes = [5, 3, 1]
countdown_seconds = 60

# "+5 min" on the badge: how long, and how many times per break (0 = never).
snooze_minutes = 5
snoozes_per_break = 1

# --- Pause ------------------------------------------------------------------

# Lengths offered as "Pause" in the tray menu, in minutes: at most 5 of them,
# each up to 600. Screen time keeps counting while paused.
# [] removes pausing. The macOS menu offers the shortest length only.
pause_minutes = [30, 60]

# --- What counts as screen time ---------------------------------------------

# No input for this long, with no call and no video, counts as away.
# Time away pays back screen time at rest_ratio.
away_after_minutes = 5

# A video playing with no input still counts as screen time.
count_video_as_screen_time = true

# --- Escape hatch -----------------------------------------------------------

# Typing the code on the break screen ends the break early. Per day.
emergency_exits_per_day = 2

# --- Calls ------------------------------------------------------------------

# Programs whose microphone or camera use is not a call, e.g. ["obs64.exe"].
ignore_mic_apps = []

# Calendar feed (.ics) for scheduled calls. Google Calendar: Settings ->
# your calendar -> Integrate calendar -> Secret address in iCal format.
calendar_ics_url = ""
# false: only events with a meeting link or attendees count as calls.
calendar_all_events = false

# --- Look -------------------------------------------------------------------

# bottom-right, bottom-left, top-right or top-left.
badge_corner = "bottom-right"

sound = true
"#;

impl Config {
    /// Text that does not parse leaves the defaults in force and returns the
    /// first line of the error.
    pub fn parse(text: &str) -> (Config, Option<String>) {
        match toml::from_str::<Config>(text) {
            Ok(config) => (config, None),
            Err(e) => (Config::default(), Some(e.to_string().lines().next().unwrap_or("").to_string())),
        }
    }

    /// The pause lengths the menu offers, in minutes: shortest first, no
    /// repeats, none over 10 h, five at most. Empty switches pausing off.
    pub fn pause_choices(&self) -> Vec<u32> {
        let mut minutes: Vec<u32> = self.pause_minutes.iter().filter(|m| **m > 0).map(|m| (*m).min(600)).collect();
        minutes.sort_unstable();
        minutes.dedup();
        minutes.truncate(5);
        minutes
    }

    /// The scheduler rules, with every value forced into a sane range.
    pub fn rules(&self) -> Rules {
        let work = self.work_minutes.clamp(1, 600) * 60;
        let rest_min = self.rest_min_minutes.clamp(1, 120) * 60;
        let rest_max = (self.rest_max_minutes.clamp(1, 240) * 60).max(rest_min);
        let mut warn: Vec<u32> = self.warn_at_minutes.iter().map(|m| (*m).clamp(1, 120) * 60).filter(|s| *s < work).collect();
        warn.sort_unstable_by(|a, b| b.cmp(a));
        warn.dedup();
        let long_rest = self.long_break_minutes.clamp(1, 240) * 60;
        let long_every = if self.long_break_minutes == 0 { 0 } else { self.long_break_every_minutes.min(1440) * 60 };
        Rules {
            work_secs: work,
            rest_ratio: self.rest_ratio.clamp(1, 60),
            rest_min_secs: rest_min,
            rest_max_secs: rest_max,
            warn_at_secs: warn,
            countdown_secs: self.countdown_seconds.clamp(5, 600).min(work),
            snooze_secs: self.snooze_minutes.clamp(1, 60) * 60,
            snoozes_per_break: self.snoozes_per_break.min(5),
            away_after_secs: self.away_after_minutes.clamp(1, 60) * 60,
            exits_per_day: self.emergency_exits_per_day.min(20),
            count_video: self.count_video_as_screen_time,
            long_every_secs: long_every,
            long_rest_secs: long_rest,
            wait_for_start: self.wait_for_start,
            ..Rules::default()
        }
    }
}

/// A pause length as the menus word it: "30 min", "1 h", "1 h 30 min".
pub fn pause_label(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_file_matches_the_defaults() {
        let parsed: Config = toml::from_str(DEFAULT_TEXT).unwrap();
        assert_eq!(parsed, Config::default());
        assert_eq!(parsed.rules(), Rules::default());
    }

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let parsed: Config = toml::from_str("work_minutes = 25\nwarn_at_minutes = [2]").unwrap();
        assert_eq!(parsed.work_minutes, 25);
        assert_eq!(parsed.rest_ratio, 5);
        assert_eq!(parsed.rules().warn_at_secs, vec![120]);
    }

    #[test]
    fn a_broken_file_falls_back_to_defaults_and_says_why() {
        let (config, error) = Config::parse("work_minutes = \"fifty\"");
        assert_eq!(config, Config::default());
        assert!(error.is_some_and(|e| !e.is_empty()));
        assert_eq!(Config::parse(DEFAULT_TEXT), (Config::default(), None));
    }

    #[test]
    fn long_breaks_switch_off_with_a_zero() {
        let off_by_length = Config { long_break_minutes: 0, ..Config::default() };
        assert_eq!(off_by_length.rules().long_every_secs, 0);
        let off_by_interval = Config { long_break_every_minutes: 0, ..Config::default() };
        assert_eq!(off_by_interval.rules().long_every_secs, 0);
    }

    #[test]
    fn wild_values_are_forced_into_range() {
        let config = Config {
            work_minutes: 0,
            rest_ratio: 0,
            rest_min_minutes: 30,
            rest_max_minutes: 10,
            warn_at_minutes: vec![1, 5, 5, 900],
            countdown_seconds: 0,
            ..Config::default()
        };
        let rules = config.rules();
        assert_eq!(rules.work_secs, 60);
        assert_eq!(rules.rest_ratio, 1);
        assert_eq!(rules.rest_max_secs, rules.rest_min_secs);
        assert!(rules.warn_at_secs.is_empty());
        assert_eq!(rules.countdown_secs, 5);
    }

    #[test]
    fn waiting_for_start_is_on_unless_the_file_says_otherwise() {
        assert!(Config::default().rules().wait_for_start);
        let auto: Config = toml::from_str("wait_for_start = false").unwrap();
        assert!(!auto.rules().wait_for_start);
    }

    #[test]
    fn pause_lengths_are_sorted_bounded_and_can_be_switched_off() {
        assert_eq!(Config::default().pause_choices(), vec![30, 60]);
        let messy = Config { pause_minutes: vec![60, 0, 15, 60, 9000], ..Config::default() };
        assert_eq!(messy.pause_choices(), vec![15, 60, 600]);
        let many = Config { pause_minutes: (1..=9).collect(), ..Config::default() };
        assert_eq!(many.pause_choices(), vec![1, 2, 3, 4, 5]);
        let off: Config = toml::from_str("pause_minutes = []").unwrap();
        assert!(off.pause_choices().is_empty());
    }

    #[test]
    fn pause_labels_read_as_minutes_or_hours() {
        assert_eq!(pause_label(30), "30 min");
        assert_eq!(pause_label(60), "1 h");
        assert_eq!(pause_label(90), "1 h 30 min");
    }
}
