//! What must survive a restart.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Unix time the running break ends; 0 when no break is running.
    pub break_until: u64,
    pub day: u32,
    pub exits_used: u32,
    pub day_screen_secs: u32,
    /// Screen time since the last long rest.
    pub since_long_secs: u32,
    pub breaks_done: u32,
}

impl State {
    /// A missing or damaged file reads as a fresh state.
    pub fn parse(text: &str) -> State {
        toml::from_str(text).unwrap_or_default()
    }

    pub fn to_text(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trips_and_tolerates_missing_fields() {
        let state = State {
            break_until: 1_800_000_000,
            day: 753_999,
            exits_used: 1,
            day_screen_secs: 12_345,
            since_long_secs: 6_000,
            breaks_done: 4,
        };
        assert_eq!(State::parse(&state.to_text()), state);
        assert_eq!(State::parse("day = 5").day, 5);
        assert_eq!(State::parse(""), State::default());
        assert_eq!(State::parse("not toml at all ["), State::default());
    }
}
