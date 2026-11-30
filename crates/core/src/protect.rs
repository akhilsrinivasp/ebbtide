//! Reasons not to unload a tab.

use crate::rules::{RuleAction, Url};
use crate::settings::Settings;
use crate::world::Tab;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Strength {
    /// Never overridden: unloading would interrupt or lose something, or the
    /// user said no.
    Hard,
    /// Skipped by everything except the deepest sweep.
    Soft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protection {
    OnScreen,
    Audible,
    Sharing,
    Private,
    NotWeb,
    OptedOut,
    Locked,
    KeepRule,
    UnsavedInput,
    Pinned,
    /// Firefox declined to unload it recently.
    Refused,
    RecentlyAudible,
    PausedMedia,
    Pdf,
    Attention,
    Loading,
}

impl Protection {
    pub fn strength(self) -> Strength {
        use Protection::*;
        match self {
            Pinned | Refused | RecentlyAudible | PausedMedia | Pdf | Attention | Loading => {
                Strength::Soft
            }
            _ => Strength::Hard,
        }
    }
}

/// What the engine knows that the snapshot does not say.
pub struct Context<'a> {
    pub on_screen: bool,
    pub locked: bool,
    pub unsaved: bool,
    pub paused_media: bool,
    pub audible_ms_ago: Option<i64>,
    pub in_backoff: bool,
    pub rule: Option<&'a RuleAction>,
}

pub fn protections(tab: &Tab, url: &Url, cx: &Context, s: &Settings) -> Vec<Protection> {
    use Protection::*;
    let audio_grace = s.audio_grace_minutes as i64 * crate::MINUTE;
    let recently_audible = !tab.audible && cx.audible_ms_ago.is_some_and(|ago| ago < audio_grace);
    [
        (cx.on_screen, OnScreen),
        (tab.audible, Audible),
        (tab.sharing_state.any(), Sharing),
        // Firefox cannot restore a private tab's state, and never unloads one.
        (tab.incognito, Private),
        (!url.is_web(), NotWeb),
        (tab.auto_discardable == Some(false), OptedOut),
        (cx.locked, Locked),
        (cx.rule == Some(&RuleAction::Keep), KeepRule),
        (s.protect_forms && cx.unsaved, UnsavedInput),
        (cx.in_backoff, Refused),
        (s.protect_pinned && tab.pinned, Pinned),
        (recently_audible, RecentlyAudible),
        (s.protect_paused_media && cx.paused_media, PausedMedia),
        (s.protect_pdf && url.is_pdf(), Pdf),
        (s.protect_attention && tab.attention, Attention),
        (tab.status == "loading", Loading),
    ]
    .into_iter()
    .filter_map(|(hit, p)| hit.then_some(p))
    .collect()
}
