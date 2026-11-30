use crate::rules::{Rule, RuleAction};
use crate::{HOUR, MINUTE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Timings follow Chromium's Memory Saver modes
/// (`memory_saver_mode_policy.cc`: 6, 4 and 2 hours).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Manual sweeps only.
    Off,
    Gentle,
    #[default]
    Balanced,
    Maximum,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub mode: Mode,
    pub custom_minutes: u32,
    /// Nothing is unloaded automatically sooner than this after use. Firefox's
    /// own unloader uses 10 minutes.
    pub min_inactive_minutes: u32,
    /// How much an hour away from the machine ages a tab, 0 to 1.
    pub away_weight: f64,
    /// This long without browsing starts a new session.
    pub session_gap_minutes: u32,
    /// Keep at most this many tabs loaded. 0 means no limit.
    pub max_loaded: u32,
    /// Most tabs one automatic pass unloads.
    pub batch: u32,
    pub protect_pinned: bool,
    pub protect_pdf: bool,
    pub protect_attention: bool,
    pub protect_forms: bool,
    pub protect_paused_media: bool,
    /// Sound stopped less than this long ago still counts.
    pub audio_grace_minutes: u32,
    /// React to pressure reported by the native companion.
    pub use_pressure: bool,
    /// Under elevated pressure, unload tabs idle this long. Under critical
    /// pressure the minimum above is the only limit.
    pub pressure_minutes: u32,
    pub show_badge: bool,
    pub rules: Vec<Rule>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::Balanced,
            custom_minutes: 60,
            min_inactive_minutes: 10,
            away_weight: 0.25,
            session_gap_minutes: 30,
            max_loaded: 0,
            batch: 5,
            protect_pinned: true,
            protect_pdf: true,
            protect_attention: true,
            protect_forms: true,
            protect_paused_media: true,
            audio_grace_minutes: 1,
            use_pressure: true,
            pressure_minutes: 20,
            show_badge: true,
            rules: Vec::new(),
        }
    }
}

impl Settings {
    /// Forces every value into range, so a hand-edited import cannot produce a
    /// configuration that unloads everything at once.
    pub fn sanitized(mut self) -> Self {
        self.custom_minutes = self.custom_minutes.clamp(1, 7 * 24 * 60);
        self.min_inactive_minutes = self.min_inactive_minutes.clamp(1, 24 * 60);
        self.away_weight = if self.away_weight.is_finite() {
            self.away_weight.clamp(0.0, 1.0)
        } else {
            0.25
        };
        self.session_gap_minutes = self.session_gap_minutes.clamp(5, 24 * 60);
        self.pressure_minutes = self.pressure_minutes.clamp(1, 24 * 60);
        self.max_loaded = self.max_loaded.min(10_000);
        self.batch = self.batch.clamp(1, 50);
        self.audio_grace_minutes = self.audio_grace_minutes.min(24 * 60);
        // Later duplicates replace earlier ones.
        let mut seen = BTreeMap::new();
        for rule in self.rules.drain(..) {
            if let Some(p) = Rule::normalize(&rule.pattern) {
                let action = match rule.action {
                    RuleAction::After { minutes } => RuleAction::After {
                        minutes: minutes.clamp(1, 7 * 24 * 60),
                    },
                    a => a,
                };
                seen.insert(p, action);
            }
        }
        self.rules = seen
            .into_iter()
            .map(|(pattern, action)| Rule { pattern, action })
            .collect();
        self
    }

    /// Allowance before modifiers. `Off` still grades tabs, as Balanced would.
    pub fn base_allowance(&self) -> i64 {
        match self.mode {
            Mode::Gentle => 6 * HOUR,
            Mode::Balanced | Mode::Off => 4 * HOUR,
            Mode::Maximum => 2 * HOUR,
            Mode::Custom => self.custom_minutes as i64 * MINUTE,
        }
    }

    /// Revisits at which a tab earns its full habit bonus. Chromium's caps.
    pub fn revisit_cap(&self) -> u32 {
        match self.mode {
            Mode::Gentle => 5,
            _ => 15,
        }
    }

    pub fn min_inactive(&self) -> i64 {
        self.min_inactive_minutes as i64 * MINUTE
    }
    pub fn session_gap(&self) -> i64 {
        self.session_gap_minutes as i64 * MINUTE
    }
}
