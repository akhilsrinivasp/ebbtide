use crate::clock::{Clock, Mark};
use crate::level::{Level, Sweep};
use crate::market::{Habit, Price, PriceConfig, Prior};
use crate::protect::{protections, Context, Protection, Strength};
use crate::rules::{self, RuleAction, Url};
use crate::settings::{Mode, Settings};
use crate::world::{Tab, TabId, World};
use crate::{HOUR, MINUTE};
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

// --- unloading under strain (see market.rs) ---

/// Visits closer together than this are one return, not several.
const RETURN_GAP: i64 = 30 * MINUTE;
const HALF_LIFE: f64 = (72 * HOUR) as f64;
/// A tab's chance of return is judged over this horizon.
const HORIZON: f64 = HOUR as f64;
/// How much the shared prior counts against a tab's own gaps.
const CONCENTRATION: f64 = 2.0;
/// Reload time assumed for a site not yet seen reloading, in ms.
const DEFAULT_RELOAD: f64 = 2_000.0;
const RELOAD_SITES_KEPT: usize = 500;
/// Lag on screen the price steers toward, in ms. With Firefox's own unloader
/// as a backstop, Ebbtide waits for clearer signs; without one it acts early.
/// Both from simulation (examples/tidesim.rs).
const TARGET_WITH_BACKSTOP: f64 = 80.0;
const TARGET_ALONE: f64 = 30.0;
/// Each pass without a lag sample, the price keeps this share: it halves in
/// about ten minutes.
const RELAX: f64 = 0.93;
/// Tabs in the working set bid this much more to stay.
const WORKING_SET_BID: f64 = 2.0;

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
    /// When it was used, as gaps between returns.
    #[serde(default)]
    habit: Habit,
    /// A reload time, in ms, waiting to be credited to the tab's site.
    #[serde(default)]
    reloaded: Option<f64>,
}

/// What Ebbtide has learned for unloading under strain.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Market {
    price: Price,
    prior: Prior,
    fitted_at: i64,
    /// Smoothed reload time per host, in ms.
    reload: BTreeMap<String, f64>,
    /// A lag sample waiting for the next automatic pass.
    lag: Option<f64>,
    /// Firefox unloaded a tab on its own since the last pass.
    shock: bool,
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
    #[serde(default)]
    market: Market,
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
    /// Input delay in the page on screen over the last minute, in ms.
    Lag {
        ms: f64,
    },
    /// A tab was unloaded. Unless `ours`, Firefox unloaded it, usually because
    /// memory ran out; a person unloading it by hand looks the same.
    Discarded {
        tab: TabId,
        ours: bool,
    },
    /// An unloaded tab finished loading again, `ms` after it started.
    Reloaded {
        tab: TabId,
        ms: f64,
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
    /// Milliseconds of use until the timer takes it.
    pub due_in: f64,
    /// Chance it is used again within the hour, from its own gaps between
    /// returns.
    pub return_chance: f64,
    /// Firefox is under strain, and keeping this tab is worth less than the
    /// memory it holds: the next automatic pass takes it.
    pub priced_out: bool,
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
    /// Expected reload wait saved by keeping it: return chance × reload time.
    #[serde(skip)]
    value: f64,
    /// A site rule names its own time, which strain does not shorten.
    #[serde(skip)]
    timed_rule: bool,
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
    pub strain: Strain,
    /// How many tabs a sweep of depth 1 to 5 would unload.
    pub sweeps: [usize; 5],
    /// Newest first. Id 0 stands for anything before the oldest one kept.
    pub sessions: Vec<Session>,
}

/// How strained Firefox looks, and what that is doing.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Strain {
    /// The price of memory; 0 when there is no strain.
    pub price: f64,
    /// Smoothed input delay on screen, in ms, if any page has reported one.
    pub lag: Option<f64>,
    /// Tabs the next automatic pass takes because of strain.
    pub priced_out: usize,
    /// Firefox's own low-memory unloader is there to fall back on.
    pub backstop: bool,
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
                market: Market::default(),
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
            Event::Lag { ms } => {
                if ms.is_finite() {
                    self.state.market.lag = Some(ms.clamp(0.0, 10_000.0));
                }
            }
            Event::Discarded { ours, .. } => {
                if !ours {
                    self.state.market.shock = true;
                }
            }
            Event::Reloaded { tab, ms } => {
                if let (true, Some(r)) = (
                    ms.is_finite() && ms >= 0.0,
                    self.state.records.get_mut(&tab),
                ) {
                    r.reloaded = Some(ms.min(120_000.0));
                }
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
        let price = &self.state.market.price;
        Report {
            loaded: tabs.len() - unloaded,
            unloaded,
            strain: Strain {
                price: price.mu,
                lag: price.lag,
                priced_out: tabs.iter().filter(|t| t.priced_out).count(),
                backstop: world.backstop,
            },
            sweeps,
            sessions: self.state.sessions.iter().rev().cloned().collect(),
            tabs,
        }
    }

    /// Decides what to unload.
    pub fn plan(&mut self, world: &World, trigger: &Trigger, scope: &Scope, now: i64) -> Plan {
        self.sync(world, now);
        let mut tabs = self.grade(world, now);
        if matches!(trigger, Trigger::Auto) {
            self.reprice(&tabs, world, now);
            for t in &mut tabs {
                t.priced_out = self.priced(t);
            }
        }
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
        // Due tabs first, then those strain prices out, least valuable first,
        // then the coldest others if still over budget.
        let (due, others): (Vec<_>, Vec<_>) = candidates.into_iter().partition(|t| t.due_in <= 0.0);
        let (mut priced, rest): (Vec<_>, Vec<_>) = others.into_iter().partition(|t| t.priced_out);
        priced.sort_by(|a, b| a.value.total_cmp(&b.value).then(a.id.cmp(&b.id)));
        let extra = over_budget.saturating_sub(due.len() + priced.len());
        due.into_iter()
            .chain(priced)
            .chain(rest.into_iter().take(extra))
            .take(s.batch as usize)
            .map(|t| t.id)
            .collect()
    }

    // --- strain ---

    /// A tab the timer could take now, were it due.
    fn eligible(&self, t: &TabReport) -> bool {
        !matches!(t.level, Level::Active | Level::Unloaded)
            && !t.blocked(false)
            && t.idle >= t.floor
            && !t.timed_rule
    }

    /// Keeping it is worth less than the memory it holds. Every tab weighs
    /// the same: Firefox says nothing about one tab's memory.
    fn priced(&self, t: &TabReport) -> bool {
        let s = &self.settings;
        let mu = self.state.market.price.mu;
        s.use_pressure && s.mode != Mode::Off && mu > 0.0 && self.eligible(t) && t.value <= mu
    }

    /// Updates the price of memory from what was seen since the last pass.
    fn reprice(&mut self, tabs: &[TabReport], world: &World, now: i64) {
        let cheapest = tabs
            .iter()
            .filter(|t| self.eligible(t))
            .map(|t| t.value)
            .min_by(f64::total_cmp);
        if now - self.state.market.fitted_at >= HOUR {
            let habits: Vec<Habit> = self.state.records.values().map(|r| r.habit).collect();
            if let Some(p) = Prior::fit(&habits, now, HALF_LIFE) {
                self.state.market.prior = p;
            }
            self.state.market.fitted_at = now;
        }
        let m = &mut self.state.market;
        let config = PriceConfig {
            target: if world.backstop {
                TARGET_WITH_BACKSTOP
            } else {
                TARGET_ALONE
            },
            ..PriceConfig::default()
        };
        match m.lag.take() {
            Some(lag) => m.price.update(lag, cheapest, &config),
            None => m.price.relax(RELAX),
        }
        if std::mem::take(&mut m.shock) {
            m.price.browser_unloaded(cheapest, &config);
        }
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
            habit: Habit::new(now),
            reloaded: None,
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
                if shown.as_ref().is_some_and(|s| s.viewed) {
                    r.revisits += 1;
                }
                if shown.is_some() {
                    r.habit.visit(now, HALF_LIFE, RETURN_GAP);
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
            if let Some(ms) = self
                .state
                .records
                .get_mut(&tab.id)
                .and_then(|r| r.reloaded.take())
            {
                // Private sites are not remembered, even in memory.
                if !tab.incognito {
                    self.learn_reload(&Url::parse(&tab.url).host, ms);
                }
            }
        }
    }

    fn learn_reload(&mut self, host: &str, ms: f64) {
        if host.is_empty() {
            return;
        }
        let reload = &mut self.state.market.reload;
        if !reload.contains_key(host) && reload.len() >= RELOAD_SITES_KEPT {
            if let Some(k) = reload.keys().next().cloned() {
                reload.remove(&k);
            }
        }
        let e = reload.entry(host.to_string()).or_insert(ms);
        *e += 0.3 * (ms - *e);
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
        r.habit = Habit::new(used_at);
        r.habit.visit(used_at, HALF_LIFE, RETURN_GAP);
    }

    // --- grading ---

    fn grade(&self, world: &World, now: i64) -> Vec<TabReport> {
        let on_screen = on_screen(world);
        let working = working_set(world);
        let mut tabs: Vec<TabReport> = world
            .tabs
            .iter()
            .map(|t| self.grade_tab(t, world, &on_screen, &working, now))
            .collect();
        for t in &mut tabs {
            t.priced_out = self.priced(t);
        }
        tabs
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
        let market = &self.state.market;
        let return_chance = r
            .habit
            .p_return_gaps(market.prior, HORIZON, now, CONCENTRATION);
        let reload = market
            .reload
            .get(&url.host)
            .copied()
            .unwrap_or(DEFAULT_RELOAD);
        let bid = if working_set { WORKING_SET_BID } else { 1.0 };
        TabReport {
            id: tab.id,
            level,
            ratio,
            idle,
            allowance,
            due_in: (allowance.max(floor) - idle).max(0.0),
            return_chance,
            priced_out: false,
            used_at: r.used_at,
            session: r.session,
            revisits: r.revisits,
            engaged: r.engaged,
            working_set,
            locked: r.locked,
            protections: protections(tab, &url, &cx, s),
            host: url.host,
            floor,
            value: return_chance * reload * bid,
            timed_rule: matches!(rule, Some(RuleAction::After { .. })),
            window: tab.window_id,
            group: tab.group(),
        }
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
