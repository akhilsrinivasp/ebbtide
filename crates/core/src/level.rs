//! Levels a tab moves through as it goes unused, and the sweeps that unload them.

use serde::{Deserialize, Serialize};

/// How far a tab has drifted from being in use. Ordered: later is colder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// On screen right now.
    Active,
    /// Used a moment ago, or well inside its allowance.
    Warm,
    Cool,
    Cold,
    /// Allowance spent: the timer unloads it.
    Stale,
    /// Already unloaded.
    Unloaded,
}

impl Level {
    /// `ratio` is the share of its allowance a background tab has spent.
    pub fn from_ratio(ratio: f64) -> Self {
        match ratio {
            r if r >= 1.0 => Level::Stale,
            r if r >= 0.6 => Level::Cold,
            r if r >= 0.25 => Level::Cool,
            _ => Level::Warm,
        }
    }
}

/// How deep a manual sweep cuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Sweep {
    /// 1: stale tabs only.
    Skim,
    /// 2: cold and stale.
    Ebb,
    /// 3: cool and colder.
    LowTide,
    /// 4: every background tab that is not protected.
    Drain,
    /// 5: also pinned tabs and other soft protections.
    Seabed,
}

impl Sweep {
    /// The warmest level this sweep will unload.
    pub fn floor(self) -> Level {
        match self {
            Sweep::Skim => Level::Stale,
            Sweep::Ebb => Level::Cold,
            Sweep::LowTide => Level::Cool,
            Sweep::Drain | Sweep::Seabed => Level::Warm,
        }
    }
    pub fn overrides_soft(self) -> bool {
        self == Sweep::Seabed
    }
}

impl TryFrom<u8> for Sweep {
    type Error = String;
    fn try_from(n: u8) -> Result<Self, String> {
        Ok(match n {
            1 => Sweep::Skim,
            2 => Sweep::Ebb,
            3 => Sweep::LowTide,
            4 => Sweep::Drain,
            5 => Sweep::Seabed,
            _ => return Err(format!("sweep depth must be 1 to 5, got {n}")),
        })
    }
}

impl From<Sweep> for u8 {
    fn from(s: Sweep) -> u8 {
        s as u8 + 1
    }
}
