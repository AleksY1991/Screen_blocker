//! Everything Screen Blocker decides, with no Windows calls in it: when a
//! break is due, how long it lasts, what the evidence says, how the config
//! file reads. The Windows shell in `../src` only measures and draws.

pub mod calendar;
pub mod config;
pub mod icon;
pub mod schedule;
pub mod science;
pub mod state;
