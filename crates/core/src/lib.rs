//! Ebbtide's policy engine.
//!
//! Pure and deterministic: it never reads a clock or calls a browser. The host
//! feeds it events, a snapshot of the open tabs and the current time; it answers
//! with a level for every tab and a plan of which ones to unload.

mod clock;
mod engine;
mod level;
pub mod market;
mod protect;
mod rules;
mod settings;
mod world;

pub use engine::{Engine, Event, Plan, Report, Scope, State, TabReport, Trigger};
pub use level::{Level, Sweep};
pub use protect::{Protection, Strength};
pub use rules::{Rule, RuleAction};
pub use settings::{Mode, Settings};
pub use world::{Pressure, Probe, Tab, TabId, World};

pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;
