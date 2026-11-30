use crate::clock::{Clock, Mark};
use crate::level::{Level, Sweep};
use crate::protect::{protections, Context, Protection, Strength};
use crate::rules::{self, RuleAction, Url};
use crate::settings::{Mode, Settings};
use crate::world::{Pressure, Tab, TabId, World};
use crate::MINUTE;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Passing over a tab for less than this is not using it. Cycling with Ctrl+Tab,
/// or Firefox selecting a neighbour after a close, must not reset its timer.
const GLANCE: i64 = 2_000;
/// Viewing time that earns a tab its full engagement bonus.
const FULL_ENGAGEMENT: f64 = (10 * MINUTE) as f64;
/// First wait after Firefox refuses to unload a tab; doubles up to the cap.
const BACKOFF: i64 = 30 * MINUTE;
const MAX_BACKOFF_DOUBLINGS: u32 = 5;
const SESSIONS_KEPT: usize = 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    mark: Mark,
    /// Wall time of last use, for display and for assigning a session.
    used_at: i64,
    session: u32,
    engaged: i64,
    revisits: u32,
    viewed: bool,
    audible_at: Option<i64>,
    locked: bool,
    refusals: u32,
    retry_at: i64,
    /// Set while the tab is selected: when that began, and what to go back to
    /// if it turns out to have been a glance.
    shown: Option<Shown>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shown {
    at: i64,
    mark: Mark,
    used_at: i64,
    session: u32,
    viewed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: u32,
    pub started: i64,
    pub last_activity: i64,
}

/// Everything that must survive the background page being suspended.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    clock: Clock,
    records: BTreeMap<TabId, Record>,
    /// Oldest first; the last one is current. Never empty.
    sessions: Vec<Session>,
    focused: Option<TabId>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Activated {
        tab: TabId,
        previous: Option<TabId>,
    },
    /// The page in this tab changed.
    Navigated {
        tab: TabId,
    },
    Audible {
        tab: TabId,
    },
    /// Whether the person is at the machine.
    Presence {
        present: bool,
    },
    Removed {
        tab: TabId,
    },
    Lock {
        tab: TabId,
        locked: bool,
    },
    /// Reloaded on purpose, without being selected.
    Woken {
        tab: TabId,
    },
    /// What happened when the shell carried out a plan.
    Outcome {
        unloaded: Vec<TabId>,
        refused: Vec<TabId>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Trigger {
    Auto,
    Sweep { depth: Sweep },
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Scope {
    #[default]
    All,
    Window {
        id: i64,
    },
    Session {
        id: u32,
    },
    Group {
        id: i64,
    },
    Site {
        host: String,
    },
    Tabs {
        ids: Vec<TabId>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Plan {
    /// Coldest first.
    pub unload: Vec<TabId>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabReport {
    pub id: TabId,
    pub level: Level,
    /// Share of the allowance spent; past 1 it is due.
    pub ratio: f64,
    /// Weighted milliseconds since use.
    pub idle: f64,
    pub allowance: f64,
    /// Milliseconds of use until the timer takes it, at the current pressure.
    pub due_in: f64,
    pub used_at: i64,
    pub session: u32,
    pub revisits: u32,
    pub engaged: i64,
    pub working_set: bool,
    pub locked: bool,
    pub protections: Vec<Protection>,
    pub host: String,
    #[serde(skip)]
    floor: f64,
    #[serde(skip)]
    window: i64,
    #[serde(skip)]
    group: Option<i64>,
}

impl TabReport {
    fn blocked(&self, override_soft: bool) -> bool {
        self.protections
            .iter()
            .any(|p| !override_soft || p.strength() == Strength::Hard)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub tabs: Vec<TabReport>,
    pub loaded: usize,
    pub unloaded: usize,
    pub pressure: Pressure,
    /// How many tabs a sweep of depth 1 to 5 would unload.
    pub sweeps: [usize; 5],
    /// Newest first. Id 0 stands for anything before the oldest one kept.
    pub sessions: Vec<Session>,
}

pub struct Engine {
    pub settings: Settings,
    state: State,
}

impl Engine {
    /// `previous` is the last session of an earlier browser run, so that a quick
    /// restart continues it.
    pub fn new(
        settings: Settings,
        state: Option<State>,
        previous: Option<Session>,
        now: i64,
    ) -> Self {
        let settings = settings.sanitized();
        let gap = settings.session_gap();
        let state = state
            .filter(|s| !s.sessions.is_empty())
            .unwrap_or_else(|| State {
                clock: Clock::new(now),
                records: BTreeMap::new(),
                sessions: match previous {
                    Some(p) if now - p.last_activity <= gap => vec![p],
                    Some(p) => {
                        let next = Session {
                            id: p.id + 1,
                            started: now,
                            last_activity: now,
                        };
                        vec![p, next]
                    }
                    // First run: whatever was in use within the gap is this session.
                    None => vec![Session {
                        id: 1,
                        started: now - gap,
                        last_activity: now,
                    }],
                },
                focused: None,
            });
        Engine { settings, state }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn current_session(&self) -> &Session {
        self.state.sessions.last().expect("sessions is never empty")
    }

    pub fn handle(&mut self, event: Event, now: i64) {
        self.advance(now);
        match event {
            Event::Activated { tab, previous } => {
                self.activity(now);
                if let Some(p) = previous {
                    self.leave(p, now);
                }
                // `previous` is absent when that tab was closed; the new one is
                // selected in its place either way.
                if self.state.focused.is_none() || self.state.focused == previous {
                    self.state.focused = Some(tab);
                }
                self.show(tab, now);
            }
            Event::Navigated { tab } => {
                if self.state.focused == Some(tab) {
                    self.activity(now);
                }
                // A new page: earlier refusals were about the old one.
                if let Some(r) = self.state.records.get_mut(&tab) {
                    r.refusals = 0;
                    r.retry_at = 0;
                }
            }
            Event::Audible { tab } => {
                if let Some(r) = self.state.records.get_mut(&tab) {
                    r.audible_at = Some(now);
                }
            }
            Event::Presence { present } => {
                self.state.clock.present = present;
                if present {
                    self.activity(now);
                }
            }
            Event::Removed { tab } => {
                self.state.records.remove(&tab);
                if self.state.focused == Some(tab) {
                    self.state.focused = None;
                }
            }
            Event::Lock { tab, locked } => {
                self.record(tab, now).locked = locked;
            }
            Event::Woken { tab } => {
                let mark = self.state.clock.mark();
                let r = self.record(tab, now);
                r.mark = mark;
                r.used_at = now;
            }
            Event::Outcome { unloaded, refused } => {
                for id in unloaded {
                    let r = self.record(id, now);
                    r.refusals = 0;
                    r.retry_at = 0;
                }
                for id in refused {
                    let r = self.record(id, now);
                    let wait = BACKOFF << r.refusals.min(MAX_BACKOFF_DOUBLINGS);
                    r.refusals += 1;
                    r.retry_at = now + wait;
                }
            }
        }
    }

    /// Brings the engine up to date with a snapshot, then grades every tab.
    pub fn evaluate(&mut self, world: &World, now: i64) -> Report {
        self.sync(world, now);
        let tabs = self.grade(world, now);
        let sweeps = [
            Sweep::Skim,
            Sweep::Ebb,
            Sweep::LowTide,
            Sweep::Drain,
            Sweep::Seabed,
        ]
        .map(|depth| sweep(&tabs, depth, &Scope::All).len());
        let unloaded = tabs.iter().filter(|t| t.level == Level::Unloaded).count();
        Report {
            loaded: tabs.len() - unloaded,
            unloaded,
            pressure: world.pressure,
            sweeps,
            sessions: self.state.sessions.iter().rev().cloned().collect(),
            tabs,
        }
    }

    /// Decides what to unload.
    pub fn plan(&mut self, world: &World, trigger: &Trigger, scope: &Scope, now: i64) -> Plan {
        self.sync(world, now);
        let tabs = self.grade(world, now);
        let unload = match trigger {
            Trigger::Sweep { depth } => sweep(&tabs, *depth, scope),
            Trigger::Auto => self.auto(&tabs),
        };
        Plan { unload }
    }

    fn auto(&self, tabs: &[TabReport]) -> Vec<TabId> {
        let s = &self.settings;
        if s.mode == Mode::Off {
            return Vec::new();
        }
        let candidates: Vec<&TabReport> = coldest_first(tabs)
            .into_iter()
            .filter(|t| !t.blocked(false) && t.idle >= t.floor)
            .collect();
        let loaded = tabs.iter().filter(|t| t.level != Level::Unloaded).count();
        let over_budget = match s.max_loaded as usize {
            0 => 0,
            max => loaded.saturating_sub(max),
        };
        // Due tabs first, then the coldest others if still over budget.
        let (due, others): (Vec<_>, Vec<_>) = candidates.into_iter().partition(|t| t.due_in <= 0.0);
        let extra = over_budget.saturating_sub(due.len());
        due.into_iter()
            .chain(others.into_iter().take(extra))
            .take(s.batch as usize)
            .map(|t| t.id)
            .collect()
    }

    // --- tracking ---

    fn advance(&mut self, now: i64) {
        let used = self.state.clock.advance(now);
        if let Some(r) = self
            .state
            .focused
            .and_then(|id| self.state.records.get_mut(&id))
        {
            r.engaged += used;
        }
    }

    /// Notes browsing, starting a new session if the last was long enough ago.
    fn activity(&mut self, now: i64) {
        let gap = self.settings.session_gap();
        let current = self
            .state
            .sessions
            .last_mut()
            .expect("sessions is never empty");
        if now - current.last_activity <= gap {
            current.last_activity = current.last_activity.max(now);
            return;
        }
        let id = current.id + 1;
        self.state.sessions.push(Session {
            id,
            started: now,
            last_activity: now,
        });
        if self.state.sessions.len() > SESSIONS_KEPT {
            self.state.sessions.remove(0);
        }
    }

    fn record(&mut self, id: TabId, now: i64) -> &mut Record {
        let mark = self.state.clock.mark();
        let session = self.current_session().id;
        self.state.records.entry(id).or_insert(Record {
            mark,
            used_at: now,
            session,
            engaged: 0,
            revisits: 0,
            viewed: false,
            audible_at: None,
            locked: false,
            refusals: 0,
            retry_at: 0,
            shown: None,
        })
    }

    fn show(&mut self, id: TabId, now: i64) {
        let mark = self.state.clock.mark();
        let session = self.current_session().id;
        let r = self.record(id, now);
        if r.shown.is_none() {
            r.shown = Some(Shown {
                at: now,
                mark: r.mark,
                used_at: r.used_at,
                session: r.session,
                viewed: r.viewed,
            });
        }
        r.mark = mark;
        r.used_at = now;
        r.session = session;
        r.viewed = true;
    }

    fn leave(&mut self, id: TabId, now: i64) {
        let mark = self.state.clock.mark();
        let session = self.current_session().id;
        let Some(r) = self.state.records.get_mut(&id) else {
            return;
        };
        match r.shown.take() {
            Some(s) if now - s.at < GLANCE => {
                r.mark = s.mark;
                r.used_at = s.used_at;
                r.session = s.session;
                r.viewed = s.viewed;
            }
            shown => {
                if shown.is_some_and(|s| s.viewed) {
                    r.revisits += 1;
                }
                r.mark = mark;
                r.used_at = now;
                r.session = session;
            }
        }
    }

    fn sync(&mut self, world: &World, now: i64) {
        self.advance(now);
        let focused = world
            .tabs
            .iter()
            .find(|t| t.active && Some(t.window_id) == world.focused_window);
        self.state.focused = focused.map(|t| t.id);
        if focused.is_some() && self.state.clock.present {
            self.activity(now);
        }

        let open: BTreeSet<TabId> = world.tabs.iter().map(|t| t.id).collect();
        self.state.records.retain(|id, _| open.contains(id));

        let on_screen = on_screen(world);
        for tab in &world.tabs {
            if !self.state.records.contains_key(&tab.id) {
                self.adopt(tab, now);
            }
            if on_screen.contains(&tab.id) {
                self.show(tab.id, now);
            } else if self.state.records[&tab.id].shown.is_some() {
                // Covers a missed event, and the unselected half of a split.
                self.leave(tab.id, now);
            }
            if tab.audible {
                self.record(tab.id, now).audible_at = Some(now);
            }
        }
    }

    /// Starts tracking a tab that was open before we were.
    fn adopt(&mut self, tab: &Tab, now: i64) {
        let used_at = tab.last_accessed.map_or(now, |t| t as i64).min(now);
        let mark = self.state.clock.mark_before(now - used_at);
        let session = self
            .state
            .sessions
            .iter()
            .rev()
            .find(|s| s.started <= used_at)
            .map_or(0, |s| s.id);
        let r = self.record(tab.id, now);
        r.mark = mark;
        r.used_at = used_at;
        r.session = session;
    }

    // --- grading ---

    fn grade(&self, world: &World, now: i64) -> Vec<TabReport> {
        let on_screen = on_screen(world);
        let working = working_set(world);
        world
            .tabs
            .iter()
            .map(|t| self.grade_tab(t, world, &on_screen, &working, now))
            .collect()
    }

    fn grade_tab(
        &self,
        tab: &Tab,
        world: &World,
        on_screen: &BTreeSet<TabId>,
        working: &BTreeSet<TabId>,
        now: i64,
    ) -> TabReport {
        let s = &self.settings;
        let r = &self.state.records[&tab.id];
        let url = Url::parse(&tab.url);
        let rule = rules::best(&s.rules, &url);
        let visible = on_screen.contains(&tab.id);
        let working_set = working.contains(&tab.id);
        let probe = world.probes.get(&tab.id).copied().unwrap_or_default();

        let allowance = match rule {
            Some(RuleAction::After { minutes }) => (*minutes as i64 * MINUTE) as f64,
            _ => {
                let collapsed = tab
                    .group()
                    .is_some_and(|g| world.collapsed_groups.contains(&g));
                s.base_allowance() as f64 * self.stretch(r, working_set, collapsed)
            }
        };
        // A rule naming a shorter time is an explicit request for it.
        let floor = match rule {
            Some(RuleAction::After { .. }) => allowance.min(s.min_inactive() as f64),
            _ => s.min_inactive() as f64,
        };
        let idle = if visible {
            0.0
        } else {
            self.state.clock.since(r.mark, s.away_weight).max(0.0)
        };
        let ratio = idle / allowance;
        let level = if tab.discarded {
            Level::Unloaded
        } else if visible {
            Level::Active
        } else if idle < floor {
            Level::Warm
        } else {
            Level::from_ratio(ratio)
        };
        let cx = Context {
            on_screen: visible,
            locked: r.locked,
            unsaved: probe.unsaved,
            paused_media: probe.paused_media,
            audible_ms_ago: r.audible_at.map(|t| now - t),
            in_backoff: now < r.retry_at,
            rule,
        };
        TabReport {
            id: tab.id,
            level,
            ratio,
            idle,
            allowance,
            due_in: (self.limit(allowance, floor, working_set, rule, world.pressure) - idle)
                .max(0.0),
            used_at: r.used_at,
            session: r.session,
            revisits: r.revisits,
            engaged: r.engaged,
            working_set,
            locked: r.locked,
            protections: protections(tab, &url, &cx, s),
            host: url.host,
            floor,
            window: tab.window_id,
            group: tab.group(),
        }
    }

    /// Idle time at which the timer takes a tab. Memory pressure brings it
    /// forward, but never inside the floor, and never against a site's own time.
    fn limit(
        &self,
        allowance: f64,
        floor: f64,
        working_set: bool,
        rule: Option<&RuleAction>,
        pressure: Pressure,
    ) -> f64 {
        let limit = allowance.max(floor);
        if !self.settings.use_pressure || matches!(rule, Some(RuleAction::After { .. })) {
            return limit;
        }
        let pressed = match pressure {
            Pressure::Normal => return limit,
            Pressure::Elevated => {
                let working = if working_set { 1.5 } else { 1.0 };
                (self.settings.pressure_minutes as i64 * MINUTE) as f64 * working
            }
            Pressure::Critical => 0.0,
        };
        limit.min(pressed.max(floor))
    }

    /// How much longer or shorter than the mode's allowance this tab gets.
    fn stretch(&self, r: &Record, working_set: bool, collapsed: bool) -> f64 {
        let ago = self
            .state
            .sessions
            .iter()
            .filter(|s| s.id > r.session)
            .count() as i32;
        let session = match ago {
            0 => 1.5,
            1 => 1.0,
            n => 0.6f64.powi(n - 1),
        };
        // Chromium exempts a tab outright past its revisit cap; here habit
        // lengthens the allowance, so nothing is immortal.
        let habit = 1.0 + (r.revisits as f64 / self.settings.revisit_cap() as f64).min(1.0);
        let engagement = 1.0 + (r.engaged as f64 / FULL_ENGAGEMENT).min(1.0) * 0.5;
        let unseen = if r.viewed || r.revisits > 0 {
            1.0
        } else {
            0.75
        };
        let working = if working_set { 2.0 } else { 1.0 };
        let folded = if collapsed { 0.5 } else { 1.0 };
        (session * habit * engagement * unseen * working * folded).clamp(0.25, 4.0)
    }
}

fn coldest_first(tabs: &[TabReport]) -> Vec<&TabReport> {
    let mut v: Vec<_> = tabs.iter().filter(|t| t.level != Level::Unloaded).collect();
    // A tab under its floor can have a high ratio; level comes first.
    v.sort_by(|a, b| b.level.cmp(&a.level).then(b.ratio.total_cmp(&a.ratio)));
    v
}

fn sweep(tabs: &[TabReport], depth: Sweep, scope: &Scope) -> Vec<TabId> {
    coldest_first(tabs)
        .into_iter()
        .filter(|t| t.level >= depth.floor() && !t.blocked(depth.overrides_soft()))
        .filter(|t| match scope {
            Scope::All => true,
            Scope::Window { id } => t.window == *id,
            Scope::Session { id } => t.session == *id,
            Scope::Group { id } => t.group == Some(*id),
            Scope::Site { host } => t.host == *host,
            Scope::Tabs { ids } => ids.contains(&t.id),
        })
        .map(|t| t.id)
        .collect()
}

/// Selected tabs, plus the other half of any split they are in.
fn on_screen(world: &World) -> BTreeSet<TabId> {
    let splits: BTreeSet<i64> = world
        .tabs
        .iter()
        .filter(|t| t.active)
        .filter_map(Tab::split)
        .collect();
    world
        .tabs
        .iter()
        .filter(|t| t.active || t.split().is_some_and(|s| splits.contains(&s)))
        .map(|t| t.id)
        .collect()
}

/// Tabs tied to what is on screen: same group, or linked by opener.
fn working_set(world: &World) -> BTreeSet<TabId> {
    let active: Vec<&Tab> = world.tabs.iter().filter(|t| t.active).collect();
    let groups: BTreeSet<i64> = active.iter().filter_map(|t| t.group()).collect();
    let ids: BTreeSet<TabId> = active.iter().map(|t| t.id).collect();
    let openers: BTreeSet<TabId> = active.iter().filter_map(|t| t.opener_tab_id).collect();
    world
        .tabs
        .iter()
        .filter(|t| {
            t.group().is_some_and(|g| groups.contains(&g))
                || t.opener_tab_id.is_some_and(|o| ids.contains(&o))
                || openers.contains(&t.id)
        })
        .map(|t| t.id)
        .collect()
}
