//! What the browser looks like right now.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type TabId = i64;

/// One open tab. Field names match Firefox's `tabs.Tab`, so the shell can hand
/// the API's objects over unchanged.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tab {
    pub id: TabId,
    pub window_id: i64,
    pub url: String,
    pub title: String,
    pub active: bool,
    pub pinned: bool,
    pub audible: bool,
    pub discarded: bool,
    pub incognito: bool,
    pub attention: bool,
    pub auto_discardable: Option<bool>,
    /// "loading" or "complete".
    pub status: String,
    pub last_accessed: Option<f64>,
    pub opener_tab_id: Option<TabId>,
    /// -1 when ungrouped.
    pub group_id: Option<i64>,
    /// -1 when not in a split view. Both halves of a split are on screen, but
    /// only one of them is `active`.
    pub split_view_id: Option<i64>,
    pub sharing_state: Sharing,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sharing {
    pub camera: bool,
    pub microphone: bool,
    /// Firefox reports the kind of surface as a string, or nothing.
    pub screen: Option<String>,
}

impl Sharing {
    pub fn any(&self) -> bool {
        self.camera || self.microphone || self.screen.is_some()
    }
}

impl Tab {
    pub fn group(&self) -> Option<i64> {
        self.group_id.filter(|g| *g >= 0)
    }
    pub fn split(&self) -> Option<i64> {
        self.split_view_id.filter(|s| *s >= 0)
    }
}

/// What a page said about itself just now.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Probe {
    pub unsaved: bool,
    pub paused_media: bool,
}

/// System memory pressure, as measured by the optional native companion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    #[default]
    Normal,
    Elevated,
    Critical,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct World {
    pub tabs: Vec<Tab>,
    /// Tab groups the user has collapsed.
    pub collapsed_groups: Vec<i64>,
    /// The focused window, if Firefox has focus.
    pub focused_window: Option<i64>,
    pub pressure: Pressure,
    pub probes: BTreeMap<TabId, Probe>,
}
