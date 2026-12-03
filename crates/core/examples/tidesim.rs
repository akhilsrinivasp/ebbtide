//! Replays synthetic browsing traces against today's engine and the market
//! policy, on a small and a large machine, and prints what each costs.
//!
//!     cargo run -p ebbtide-core --example tidesim --release [seeds]
//!     … --replay ebbtide-log.json      a log exported from Ebbtide's settings
//!     … --write-log out.json [seed]    a synthetic trace in the same format
//!
//! A replayed log supplies the person: when they open, switch to and close
//! tabs, when they are away, and how long each site takes to reload. It can't
//! supply the machine, so memory per site is still made up (the same for every
//! policy), and so is lag.
//!
//! The person and the machine are made up; the numbers say how the policies
//! compare under these assumptions, not how Firefox behaves.
//!
//! * Person: present 9:00–18:00 for five days. Each present minute they switch
//!   tab with chance ½. They open a new tab one switch in eight, otherwise pick
//!   an open tab weighted by a long-term interest that fades over days plus a
//!   self-exciting term that fades over twenty minutes (bursty, heavy-tailed
//!   gaps). They close their least interesting tab a few times an hour.
//! * Machine: Firefox needs 400 MB plus each loaded tab's memory, which grows
//!   with time loaded; an unloaded tab costs 5 MB. Input delay on screen is
//!   about 8 ms until memory passes 85% of capacity, then grows with the
//!   square of the excess, with noise and occasional page-load spikes.
//! * Market sees only that delay and a noisy weight per tab in arbitrary
//!   units (true memory × lognormal noise × an unknown scale). The engine
//!   runs on timers alone, or (as "engine") also gets what the extension
//!   sends it: lag on screen while present, Firefox's own unloads, and
//!   reload times. It weighs every tab the same.

use ebbtide_core::market::{self, Bid, Habit, Price, PriceConfig, Prior};
use ebbtide_core::*;
use std::collections::BTreeMap;

const DAYS: i64 = 5;
const DAY: i64 = 24 * HOUR;
const START: i64 = 1_800_000_000_000 - 1_800_000_000_000 % DAY;
const HALF_LIFE: f64 = 72.0 * HOUR as f64;
const HORIZON: f64 = HOUR as f64;

// --- randomness, without dependencies ---

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        let u = self.unit().max(1e-12);
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
    fn lognormal(&mut self, median: f64, sigma: f64) -> f64 {
        median * (sigma * self.normal()).exp()
    }
    fn weighted(&mut self, w: &[f64]) -> usize {
        let total: f64 = w.iter().sum();
        let mut x = self.unit() * total;
        for (i, v) in w.iter().enumerate() {
            x -= v;
            if x <= 0.0 {
                return i;
            }
        }
        w.len() - 1
    }
}

// --- the trace: what the person does, fixed before any policy runs ---

struct Site {
    mem: f64,
    reload: f64,
}

#[derive(Clone)]
struct Spec {
    id: TabId,
    site: usize,
    opened: i64,
    last: i64,
    /// Fixed error in the weight estimate.
    noise: f64,
    /// Checked on a rhythm. Policies never see this.
    habit: bool,
    /// Loaded at the start, when a log says; otherwise what was used in the
    /// last four hours, as Firefox restores a session lazily.
    loaded: Option<bool>,
}

enum Action {
    /// Opened and selected.
    Open(Spec),
    /// Opened in the background, loaded but not selected.
    Add(Spec),
    /// Already open after a browser restart, loaded or not as `spec.loaded`.
    Adopt(Spec),
    Switch(TabId),
    Close(TabId),
    /// The tab moved to another site.
    Navigate(TabId, usize),
}

struct Minute {
    present: bool,
    actions: Vec<Action>,
    lag_noise: f64,
    spike: bool,
}

struct Trace {
    begin: i64,
    sites: Vec<Site>,
    initial: Vec<Spec>,
    first_active: TabId,
    minutes: Vec<Minute>,
}

fn trace(seed: u64, habits: bool) -> Trace {
    let mut rng = Rng(seed);
    let sites: Vec<Site> = (0..60)
        .map(|_| {
            let mem = rng.lognormal(150.0, 0.7);
            let reload = 1.2 * (mem / 150.0).sqrt() * rng.lognormal(1.0, 0.4);
            Site { mem, reload }
        })
        .collect();
    let popularity: Vec<f64> = (0..sites.len()).map(|k| 1.0 / (k as f64 + 1.0)).collect();

    struct UTab {
        spec: Spec,
        interest: f64,
        /// A tab checked on a rhythm (mail, a dashboard, a chat): how often,
        /// and when next.
        habit: Option<(i64, i64)>,
    }
    // Hours between checks, for a tab that becomes a habit.
    let period = |rng: &mut Rng| (rng.lognormal(3.0, 0.6).clamp(0.75, 24.0) * HOUR as f64) as i64;
    let mut next_id = 0;
    let mut new_tab = |rng: &mut Rng, now: i64| {
        next_id += 1;
        UTab {
            spec: Spec {
                id: next_id,
                site: rng.weighted(&popularity),
                opened: now,
                last: now,
                noise: rng.lognormal(1.0, 0.35),
                habit: false,
                loaded: None,
            },
            interest: rng.lognormal(0.3, 1.2),
            habit: None,
        }
    };

    let begin = START + 9 * HOUR;
    let mut open: Vec<UTab> = (0..30)
        .map(|_| {
            let opened = begin - (rng.unit() * 2.0 * DAY as f64) as i64;
            let mut t = new_tab(&mut rng, opened);
            t.spec.last = opened + (rng.unit() * (begin - opened) as f64) as i64;
            if habits && rng.unit() < 0.25 {
                let every = period(&mut rng);
                t.habit = Some((every, begin + (rng.unit() * every as f64) as i64));
                t.spec.habit = true;
            }
            t
        })
        .collect();
    let initial: Vec<Spec> = open.iter().map(|t| t.spec.clone()).collect();
    let mut current = open.iter().max_by_key(|t| t.spec.last).unwrap().spec.id;
    let first_active = current;

    let pull = |t: &UTab, now: i64| {
        let age = (now - t.spec.opened) as f64;
        let idle = (now - t.spec.last) as f64;
        t.interest * (-age / (72.0 * HOUR as f64)).exp()
            + 4.0 * (-idle / (20.0 * MINUTE as f64)).exp()
    };

    let mut minutes = Vec::new();
    let mut now = begin;
    while now < begin + DAYS * DAY {
        let hour = (now - START) % DAY / HOUR;
        let present = (9..18).contains(&hour);
        let mut actions = Vec::new();
        let due = open
            .iter()
            .position(|t| t.spec.id != current && t.habit.is_some_and(|(_, at)| at <= now));
        if let (true, Some(i)) = (present, due) {
            if rng.unit() < 0.6 {
                let (every, _) = open[i].habit.unwrap();
                open[i].habit = Some((
                    every,
                    now + (every as f64 * rng.lognormal(1.0, 0.25)) as i64,
                ));
                open[i].spec.last = now;
                current = open[i].spec.id;
                actions.push(Action::Switch(current));
            }
        } else if present && rng.unit() < 0.5 {
            if rng.unit() < 0.125 || open.len() < 2 {
                let mut t = new_tab(&mut rng, now);
                if habits && rng.unit() < 0.08 {
                    let every = period(&mut rng);
                    t.habit = Some((every, now + every));
                    t.spec.habit = true;
                }
                actions.push(Action::Open(t.spec.clone()));
                current = t.spec.id;
                open.push(t);
            } else {
                let w: Vec<f64> = open
                    .iter()
                    .map(|t| {
                        if t.spec.id == current {
                            0.0
                        } else {
                            pull(t, now)
                        }
                    })
                    .collect();
                let i = rng.weighted(&w);
                open[i].spec.last = now;
                current = open[i].spec.id;
                actions.push(Action::Switch(current));
            }
        }
        if present && rng.unit() < 0.03 && open.len() > 5 {
            let i = (0..open.len())
                .filter(|&i| open[i].spec.id != current && open[i].habit.is_none())
                .min_by(|&a, &b| pull(&open[a], now).total_cmp(&pull(&open[b], now)))
                .unwrap();
            actions.push(Action::Close(open.remove(i).spec.id));
        }
        minutes.push(Minute {
            present,
            actions,
            lag_noise: rng.lognormal(1.0, 0.3),
            spike: rng.unit() < 0.05,
        });
        now += MINUTE;
    }
    Trace {
        begin,
        sites,
        initial,
        first_active,
        minutes,
    }
}

// --- policies ---

#[derive(Clone, Copy)]
enum Policy {
    Today {
        strain: bool,
        cap: u32,
    },
    Market {
        scale: f64,
        cap: usize,
        bid: BidKind,
        opts: Opts,
    },
}

/// Extras on the market, each tested on its own.
#[derive(Clone, Copy, Default)]
struct Opts {
    /// Raise the price when Firefox unloads a tab by itself.
    loss: bool,
    /// Measure gaps on the presence-weighted clock: away time counts ¼.
    clock: bool,
    /// With no pressure, still unload tabs idle 4 h+ with return chance < 1%.
    tidy: bool,
    /// Every tab weighs the same, as when nothing about its memory is known.
    uniform: bool,
}

/// Which parts of the bid are on, to see what each is worth.
#[derive(Clone, Copy, PartialEq)]
enum BidKind {
    /// Bayesian return chance × learned reload cost.
    Full,
    /// Bayesian return chance, every reload costing the same.
    NoCost,
    /// Recency only: 1 / (1 + hours idle), every reload costing the same.
    Recency,
    /// Full, but counting every switch as a visit, bursts included.
    RawCounts,
    /// Return chance from the tab's own gaps (Dirichlet process), × cost.
    Gaps,
}

impl Policy {
    fn market(bid: BidKind) -> Self {
        Policy::Market {
            scale: 1.0,
            cap: 0,
            bid,
            opts: Opts::default(),
        }
    }
    fn gaps(loss: bool, clock: bool, tidy: bool) -> Self {
        Policy::Market {
            scale: 1.0,
            cap: 0,
            bid: BidKind::Gaps,
            opts: Opts {
                loss,
                clock,
                tidy,
                uniform: false,
            },
        }
    }
    fn name(&self) -> String {
        match *self {
            Policy::Today {
                strain: false,
                cap: 0,
            } => "engine, timers only".into(),
            Policy::Today {
                strain: true,
                cap: 0,
            } => "engine".into(),
            Policy::Today { cap, .. } => format!("engine + cap {cap}"),
            Policy::Market {
                scale,
                cap,
                bid,
                opts,
            } => {
                let mut n = match bid {
                    BidKind::Full => "market".to_string(),
                    BidKind::NoCost => "market, no reload cost".into(),
                    BidKind::Recency => "market, recency bid".into(),
                    BidKind::RawCounts => "market, raw switch counts".into(),
                    BidKind::Gaps => "market, gap model".into(),
                };
                if scale != 1.0 {
                    n += &format!(", weights ×{scale}");
                }
                if cap != 0 {
                    n += &format!(" + cap {cap}");
                }
                if opts.loss {
                    n += " +loss";
                }
                if opts.clock {
                    n += " +clock";
                }
                if opts.tidy {
                    n += " +tidy";
                }
                if opts.uniform {
                    n += " +uniform";
                }
                n
            }
        }
    }
}

struct Live {
    spec: Spec,
    loaded: bool,
    loaded_at: i64,
    used: i64,
}

#[derive(Default, Clone)]
struct Metrics {
    misses: f64,
    habit_misses: f64,
    /// Tabs Firefox unloaded by itself.
    fx_unloads: f64,
    wait: f64,
    over: f64,
    loaded: f64,
    present: f64,
    lags: Vec<f64>,
}

/// `firefox_unloads`: Firefox's own unloader is on, as by default on Windows
/// and macOS. It unloads the least recently used tab while memory is full.
fn run(trace: &Trace, capacity: f64, policy: Policy, firefox_unloads: bool) -> Metrics {
    let begin = trace.begin;
    let mut tabs: BTreeMap<TabId, Live> = trace
        .initial
        .iter()
        .map(|s| {
            // Lazy session restore: only what was used in the last 4 hours.
            let loaded = s
                .loaded
                .unwrap_or(begin - s.last < 4 * HOUR || s.id == trace.first_active);
            (
                s.id,
                Live {
                    spec: s.clone(),
                    loaded,
                    loaded_at: begin,
                    used: s.last,
                },
            )
        })
        .collect();
    let mut active = trace.first_active;

    let settings = match policy {
        Policy::Today { strain, cap } => Settings {
            use_pressure: strain,
            max_loaded: cap,
            ..Settings::default()
        },
        _ => Settings::default(),
    };
    let mut engine = Engine::new(settings, None, None, begin);
    let gap = match policy {
        Policy::Market {
            bid: BidKind::RawCounts,
            ..
        } => 0,
        _ => 30 * MINUTE,
    };
    let opts = match policy {
        Policy::Market { opts, .. } => opts,
        _ => Opts::default(),
    };
    // Habits run on wall time, or on the presence-weighted clock. Before the
    // trace starts, assume the average weighting of a workday.
    let mut clock = begin;
    let at = |wall: i64, clock: i64| if opts.clock { clock } else { wall };
    let before = |wall: i64| {
        if opts.clock {
            begin - ((begin - wall) as f64 * 0.53) as i64
        } else {
            wall
        }
    };
    let mut habits: BTreeMap<TabId, Habit> = BTreeMap::new();
    for s in &trace.initial {
        let mut h = Habit::new(before(s.opened));
        h.visit(before(s.opened), HALF_LIFE, gap);
        if s.last > s.opened {
            h.visit(before(s.last), HALF_LIFE, gap);
        }
        habits.insert(s.id, h);
    }
    let mut prior = Prior::default();
    let mut reload_seen: BTreeMap<usize, f64> = BTreeMap::new();
    // PFLOOR: also unload tabs below this return chance with no pressure at all.
    let p_floor: f64 = std::env::var("PFLOOR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let mut price = Price::default();
    let pc = PriceConfig {
        target: std::env::var("TARGET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30.0),
        ..PriceConfig::default()
    };
    // TARGET (ms) overrides the lag target, to sweep it.

    let mut m = Metrics::default();
    let mut was_present = true;
    let mut foreign = false;

    for (i, minute) in trace.minutes.iter().enumerate() {
        let now = begin + i as i64 * MINUTE;
        if i > 0 {
            clock += if minute.present { MINUTE } else { MINUTE / 4 };
        }
        let hnow = at(now, clock);
        if minute.present != was_present {
            engine.handle(
                Event::Presence {
                    present: minute.present,
                },
                now,
            );
            was_present = minute.present;
        }
        for a in &minute.actions {
            match a {
                Action::Open(spec) => {
                    tabs.insert(
                        spec.id,
                        Live {
                            spec: spec.clone(),
                            loaded: true,
                            loaded_at: now,
                            used: now,
                        },
                    );
                    let mut h = Habit::new(hnow);
                    h.visit(hnow, HALF_LIFE, gap);
                    habits.insert(spec.id, h);
                    engine.handle(
                        Event::Activated {
                            tab: spec.id,
                            previous: Some(active),
                        },
                        now,
                    );
                    active = spec.id;
                }
                Action::Add(spec) | Action::Adopt(spec) => {
                    let adopted = matches!(a, Action::Adopt(_));
                    tabs.insert(
                        spec.id,
                        Live {
                            spec: spec.clone(),
                            loaded: if adopted {
                                spec.loaded.unwrap_or(false)
                            } else {
                                true
                            },
                            loaded_at: now,
                            used: if adopted { spec.last } else { now },
                        },
                    );
                    let mut h = Habit::new(hnow);
                    if adopted {
                        h.visit(hnow, HALF_LIFE, gap);
                    }
                    habits.insert(spec.id, h);
                }
                Action::Navigate(id, site) => {
                    if let Some(t) = tabs.get_mut(id) {
                        t.spec.site = *site;
                    }
                }
                Action::Switch(id) => {
                    let Some(t) = tabs.get_mut(id) else { continue };
                    t.used = now;
                    if !t.loaded {
                        let cost = trace.sites[t.spec.site].reload;
                        m.misses += 1.0;
                        if t.spec.habit {
                            m.habit_misses += 1.0;
                        }
                        m.wait += cost;
                        engine.handle(
                            Event::Reloaded {
                                tab: *id,
                                ms: cost * 1000.0,
                            },
                            now,
                        );
                        let e = reload_seen.entry(t.spec.site).or_insert(cost);
                        *e += 0.3 * (cost - *e);
                        t.loaded = true;
                        t.loaded_at = now;
                    }
                    habits.get_mut(id).unwrap().visit(hnow, HALF_LIFE, gap);
                    engine.handle(
                        Event::Activated {
                            tab: *id,
                            previous: Some(active),
                        },
                        now,
                    );
                    active = *id;
                }
                Action::Close(id) => {
                    tabs.remove(id);
                    habits.remove(id);
                    engine.handle(Event::Removed { tab: *id }, now);
                }
            }
        }

        let mem_of = |t: &Live| {
            if t.loaded {
                let days = (now - t.loaded_at) as f64 / DAY as f64;
                trace.sites[t.spec.site].mem * (1.0 + 0.3 * days)
            } else {
                5.0
            }
        };
        let used = 400.0 + tabs.values().map(mem_of).sum::<f64>();
        let u = used / capacity;
        let lag = 8.0 * minute.lag_noise
            + 2000.0 * (u - 0.85).max(0.0).powi(2)
            + if minute.spike { 150.0 } else { 0.0 };
        if minute.present {
            m.present += 1.0;
            m.lags.push(lag);
            m.loaded += tabs.values().filter(|t| t.loaded).count() as f64;
            if u > 1.0 {
                m.over += 1.0;
            }
        }

        let unload: Vec<TabId> = match policy {
            Policy::Today { .. } => {
                let world = World {
                    tabs: tabs
                        .values()
                        .map(|t| Tab {
                            id: t.spec.id,
                            window_id: 1,
                            url: format!("https://site{}.example/", t.spec.site),
                            active: t.spec.id == active,
                            discarded: !t.loaded,
                            status: "complete".into(),
                            last_accessed: Some(t.used as f64),
                            ..Tab::default()
                        })
                        .collect(),
                    focused_window: Some(1),
                    backstop: firefox_unloads,
                    ..World::default()
                };
                if minute.present {
                    engine.handle(Event::Lag { ms: lag }, now);
                }
                if foreign {
                    engine.handle(
                        Event::Discarded {
                            tab: 0,
                            ours: false,
                        },
                        now,
                    );
                }
                engine.plan(&world, &Trigger::Auto, &Scope::All, now).unload
            }
            Policy::Market {
                scale,
                cap,
                bid,
                opts,
            } => {
                if i % 60 == 0 {
                    let all: Vec<Habit> = habits.values().copied().collect();
                    if let Some(p) = Prior::fit(&all, hnow, HALF_LIFE) {
                        prior = p;
                    }
                }
                let bids: Vec<Bid> = tabs
                    .values()
                    .filter(|t| t.loaded)
                    .map(|t| {
                        let h = &habits[&t.spec.id];
                        let idle_h = (now - t.used) as f64 / HOUR as f64;
                        Bid {
                            id: t.spec.id,
                            p: match bid {
                                BidKind::Recency => 1.0 / (1.0 + idle_h),
                                BidKind::Gaps => h.p_return_gaps(prior, HORIZON, hnow, 2.0),
                                _ => h.p_return(prior, HORIZON, hnow, HALF_LIFE),
                            },
                            reload: match bid {
                                BidKind::Full | BidKind::RawCounts | BidKind::Gaps => {
                                    *reload_seen.get(&t.spec.site).unwrap_or(&2.0)
                                }
                                _ => 2.0,
                            },
                            weight: if opts.uniform {
                                1.0
                            } else {
                                mem_of(t) * t.spec.noise * scale
                            },
                            eligible: t.spec.id != active && now - t.used >= 10 * MINUTE,
                        }
                    })
                    .collect();
                // Delay is measured in the page on screen, so only while present.
                if minute.present {
                    price.update(lag, market::cheapest(&bids), &pc);
                }
                // Firefox's discards reach the extension whether or not anyone
                // is at the machine.
                if opts.loss && foreign {
                    price.browser_unloaded(market::cheapest(&bids), &pc);
                }
                let mut out = market::choose(&bids, price.mu, p_floor, cap, 5);
                if opts.tidy {
                    // TIDY_H / TIDY_P: horizon in hours and the chance of
                    // return within it below which an idle tab goes anyway.
                    let env = |k: &str, d: f64| {
                        std::env::var(k)
                            .ok()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(d)
                    };
                    let (horizon, floor) = (env("TIDY_H", 24.0) * HOUR as f64, env("TIDY_P", 0.05));
                    for b in &bids {
                        let idle = now - tabs[&b.id].used;
                        let p = habits[&b.id].p_return_gaps(prior, horizon, hnow, 2.0);
                        if out.len() < 5
                            && b.eligible
                            && p < floor
                            && idle >= 4 * HOUR
                            && !out.contains(&b.id)
                        {
                            out.push(b.id);
                        }
                    }
                }
                out
            }
        };
        for id in &unload {
            if let Some(t) = tabs.get_mut(id) {
                t.loaded = false;
            }
        }
        // Firefox's own unloader: one least recently used tab per minute while
        // memory is full.
        foreign = false;
        if firefox_unloads {
            let used = 400.0 + tabs.values().map(mem_of).sum::<f64>();
            if used > capacity {
                if let Some(t) = tabs
                    .values_mut()
                    .filter(|t| t.loaded && t.spec.id != active)
                    .min_by_key(|t| t.used)
                {
                    t.loaded = false;
                    foreign = true;
                    m.fx_unloads += 1.0;
                }
            }
        }
        if matches!(policy, Policy::Today { .. }) && !unload.is_empty() {
            engine.handle(
                Event::Outcome {
                    unloaded: unload,
                    refused: vec![],
                },
                now,
            );
        }
    }
    m
}

fn percentile(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * q).round() as usize]
}

// --- logs exported from the extension ---

/// A memory size for a site seen only as a code: the same draw for the same
/// code, from the same distribution as synthetic sites.
fn made_up_memory(code: &str) -> f64 {
    let seed = code.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    Rng(seed).lognormal(150.0, 0.7)
}

/// Turns an exported browsing log into a trace.
fn from_log(path: &str) -> Result<Trace, String> {
    use serde_json::Value;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let log: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    if log["format"] != "ebbtide-trace" || log["version"] != 1 {
        return Err(format!("{path}: not an Ebbtide browsing log (version 1)"));
    }
    let mut events: Vec<&Value> = log["events"]
        .as_array()
        .ok_or("no events")?
        .iter()
        .collect();
    events.sort_by_key(|e| e["t"].as_i64().unwrap_or(0));
    let first = events
        .iter()
        .position(|e| e["e"] == "s")
        .ok_or("the log has no snapshot of open tabs")?;
    let events = &events[first..];
    let t0 = events[0]["t"].as_i64().ok_or("bad time")?;
    let begin = t0 - t0.rem_euclid(MINUTE);
    let end = events.last().unwrap()["t"].as_i64().unwrap_or(t0);

    let mut codes: BTreeMap<String, usize> = BTreeMap::new();
    let mut reloads: Vec<Vec<f64>> = Vec::new();
    let mut site = |code: &str, reloads: &mut Vec<Vec<f64>>| {
        let n = codes.len();
        *codes.entry(code.to_string()).or_insert_with(|| {
            reloads.push(Vec::new());
            n
        })
    };
    // Firefox numbers tabs afresh at each start, so ids are per snapshot.
    let mut epoch = 0;
    let mut ids: BTreeMap<(u32, i64), TabId> = BTreeMap::new();
    let mut next_id: TabId = 0;
    let mut sim_id = |epoch: u32, tab: i64, ids: &mut BTreeMap<(u32, i64), TabId>| {
        *ids.entry((epoch, tab)).or_insert_with(|| {
            next_id += 1;
            next_id
        })
    };
    let mut open: BTreeMap<TabId, usize> = BTreeMap::new();
    let mut rng = Rng(0x0106);
    let minutes_total = ((end - begin) / MINUTE + 1) as usize;
    let mut minutes: Vec<Minute> = (0..minutes_total)
        .map(|_| Minute {
            present: true,
            actions: Vec::new(),
            lag_noise: rng.lognormal(1.0, 0.3),
            spike: rng.unit() < 0.05,
        })
        .collect();
    let mut presence: Vec<(usize, bool)> = Vec::new();
    let mut initial = Vec::new();
    let mut first_active = 0;
    let spec = |id, site, last: i64, loaded| Spec {
        id,
        site,
        opened: last,
        last,
        noise: 1.0,
        habit: false,
        loaded: Some(loaded),
    };

    for (n, e) in events.iter().enumerate() {
        let t = e["t"].as_i64().unwrap_or(begin);
        let m = ((t - begin) / MINUTE) as usize;
        let tab = e["tab"].as_i64();
        let kind = e["e"].as_str().unwrap_or("");
        let mut push = |a: Action| minutes[m].actions.push(a);
        match kind {
            "s" => {
                if n > 0 {
                    epoch += 1;
                    for id in std::mem::take(&mut open).into_keys() {
                        push(Action::Close(id));
                    }
                }
                let mut newest = (i64::MIN, 0);
                for t in e["tabs"].as_array().into_iter().flatten() {
                    let Some(raw) = t["tab"].as_i64() else {
                        continue;
                    };
                    let id = sim_id(epoch, raw, &mut ids);
                    let s = site(t["site"].as_str().unwrap_or("-"), &mut reloads);
                    let last = t["last"].as_i64().unwrap_or(begin).min(begin.max(t0));
                    let tab = spec(id, s, last, t["discarded"] != true);
                    if t["active"] == true && last > newest.0 {
                        newest = (last, id);
                    }
                    open.insert(id, s);
                    if n == 0 {
                        initial.push(tab);
                    } else {
                        push(Action::Adopt(tab));
                    }
                }
                if n == 0 {
                    first_active = newest.1;
                } else if newest.1 != 0 {
                    push(Action::Switch(newest.1));
                }
            }
            "o" => {
                let Some(raw) = tab else { continue };
                let id = sim_id(epoch, raw, &mut ids);
                let s = site(e["site"].as_str().unwrap_or("-"), &mut reloads);
                open.insert(id, s);
                let mut new = spec(id, s, t, true);
                new.loaded = None;
                push(Action::Add(new));
            }
            "a" | "c" | "n" | "r" => {
                let Some(id) = tab.and_then(|raw| ids.get(&(epoch, raw)).copied()) else {
                    continue;
                };
                if !open.contains_key(&id) {
                    continue;
                }
                match kind {
                    "a" => push(Action::Switch(id)),
                    "c" => {
                        open.remove(&id);
                        push(Action::Close(id));
                    }
                    "n" => {
                        let s = site(e["site"].as_str().unwrap_or("-"), &mut reloads);
                        open.insert(id, s);
                        push(Action::Navigate(id, s));
                    }
                    _ => {
                        if let Some(ms) = e["ms"].as_f64() {
                            reloads[open[&id]].push(ms / 1000.0);
                        }
                    }
                }
            }
            "p" => presence.push((m, e["present"] == true)),
            _ => {}
        }
    }
    let mut present = true;
    let mut next = presence.into_iter().peekable();
    for (i, minute) in minutes.iter_mut().enumerate() {
        while let Some(&(_, p)) = next.peek().filter(|(at, _)| *at <= i) {
            present = p;
            next.next();
        }
        minute.present = present;
    }
    let mut by_index: Vec<(usize, String)> = codes.into_iter().map(|(c, i)| (i, c)).collect();
    by_index.sort();
    let sites = by_index
        .into_iter()
        .map(|(i, code)| {
            let mut r = std::mem::take(&mut reloads[i]);
            r.sort_by(f64::total_cmp);
            Site {
                mem: made_up_memory(&code),
                reload: if r.is_empty() { 2.0 } else { r[r.len() / 2] },
            }
        })
        .collect();
    Ok(Trace {
        begin,
        sites,
        initial,
        first_active,
        minutes,
    })
}

/// Writes a synthetic trace as a browsing log, to check `from_log` against.
fn write_log(trace: &Trace, path: &str) -> std::io::Result<()> {
    use serde_json::json;
    let begin = trace.begin;
    let code = |s: usize| format!("s{s:03}");
    let mut events = vec![json!({
        "t": begin, "e": "s",
        "tabs": trace.initial.iter().map(|s| json!({
            "tab": s.id, "site": code(s.site),
            "discarded": !(begin - s.last < 4 * HOUR || s.id == trace.first_active),
            "active": s.id == trace.first_active, "last": s.last,
        })).collect::<Vec<_>>(),
    })];
    let mut present = true;
    for (i, m) in trace.minutes.iter().enumerate() {
        let mut t = begin + i as i64 * MINUTE;
        if m.present != present {
            present = m.present;
            events.push(json!({ "t": t, "e": "p", "present": present }));
        }
        for a in &m.actions {
            t += 1;
            match a {
                Action::Open(s) => {
                    events.push(json!({ "t": t, "e": "o", "tab": s.id, "site": code(s.site) }));
                    events.push(json!({ "t": t, "e": "a", "tab": s.id }));
                }
                Action::Switch(id) => events.push(json!({ "t": t, "e": "a", "tab": id })),
                Action::Close(id) => events.push(json!({ "t": t, "e": "c", "tab": id })),
                _ => {}
            }
        }
    }
    let log = json!({ "format": "ebbtide-trace", "version": 1, "events": events });
    std::fs::write(path, serde_json::to_string(&log)?)
}

// --- reporting ---

fn compare(traces: &[Trace], policies: &[Policy], pairs: &[(&str, &str)]) {
    let days_of = |t: &Trace| t.minutes.len() as f64 / (DAY / MINUTE) as f64;
    let days: f64 = traces.iter().map(days_of).sum();
    for (platform, fx) in [
        ("Windows/macOS: Firefox unloads on low memory", true),
        ("Linux: Firefox does not", false),
    ] {
        for (machine, capacity) in [("6 GB", 6_000.0), ("24 GB", 24_000.0)] {
            println!(
                "\n{platform}; {machine} for Firefox; {} trace(s), {days:.1} days",
                traces.len()
            );
            println!(
                "{:<32} {:>9} {:>8} {:>9} {:>9} {:>9} {:>8} {:>7}",
                "policy",
                "reloads/d",
                "of habit",
                "wait s/d",
                "over min/d",
                "fx unl/d",
                "p95 lag",
                "loaded"
            );
            let mut per_trace: Vec<Vec<f64>> = Vec::new();
            for p in policies {
                let mut sum = Metrics::default();
                let mut lags = Vec::new();
                let mut waits = Vec::new();
                for t in traces {
                    let m = run(t, capacity, *p, fx);
                    waits.push(m.wait / days_of(t));
                    sum.misses += m.misses;
                    sum.habit_misses += m.habit_misses;
                    sum.fx_unloads += m.fx_unloads;
                    sum.wait += m.wait;
                    sum.over += m.over;
                    sum.loaded += m.loaded;
                    sum.present += m.present;
                    lags.extend(m.lags);
                }
                println!(
                    "{:<32} {:>9.1} {:>8.1} {:>9.1} {:>9.1} {:>9.1} {:>6.0}ms {:>7.1}",
                    p.name(),
                    sum.misses / days,
                    sum.habit_misses / days,
                    sum.wait / days,
                    sum.over / days,
                    sum.fx_unloads / days,
                    if lags.is_empty() {
                        0.0
                    } else {
                        percentile(&mut lags, 0.95)
                    },
                    sum.loaded / sum.present.max(1.0),
                );
                per_trace.push(waits);
            }
            if traces.len() < 2 {
                continue;
            }
            let named = |n: &str| policies.iter().position(|p| p.name() == n);
            for &(a, b) in pairs {
                let (Some(ia), Some(ib)) = (named(a), named(b)) else {
                    continue;
                };
                let d: Vec<f64> = per_trace[ia]
                    .iter()
                    .zip(&per_trace[ib])
                    .map(|(x, y)| x - y)
                    .collect();
                let n = d.len() as f64;
                let mean = d.iter().sum::<f64>() / n;
                let sd = (d.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
                let wins = d.iter().filter(|x| **x < 0.0).count();
                println!(
                    "  {a} vs {b}: {mean:+.1} s/day wait (±{:.1} s.e.), lower on {wins}/{}",
                    sd / n.sqrt(),
                    d.len()
                );
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut policies = vec![
        Policy::Today {
            strain: false,
            cap: 0,
        },
        Policy::Today {
            strain: true,
            cap: 0,
        },
        Policy::market(BidKind::Recency),
        Policy::gaps(false, false, false),
        Policy::gaps(true, false, false),
        Policy::gaps(true, true, false),
        Policy::gaps(true, false, true),
        Policy::Market {
            scale: 1.0,
            cap: 0,
            bid: BidKind::Gaps,
            opts: Opts {
                loss: true,
                uniform: true,
                ..Opts::default()
            },
        },
    ];
    if std::env::var("ABLATE").is_ok() {
        policies.extend([
            Policy::Today {
                strain: false,
                cap: 30,
            },
            Policy::market(BidKind::Full),
            Policy::Market {
                scale: 1000.0,
                cap: 0,
                bid: BidKind::Full,
                opts: Opts::default(),
            },
            Policy::market(BidKind::NoCost),
            Policy::market(BidKind::RawCounts),
        ]);
    }
    let pairs = [
        ("market, gap model", "market, recency bid"),
        ("market, gap model +loss", "market, gap model"),
        ("market, gap model +loss +clock", "market, gap model +loss"),
        ("market, gap model +loss +tidy", "market, gap model +loss"),
        (
            "market, gap model +loss +uniform",
            "market, gap model +loss",
        ),
    ];

    match args.first().map(String::as_str) {
        Some("--replay") => {
            let traces: Vec<Trace> = args[1..]
                .iter()
                .map(|p| from_log(p))
                .collect::<Result<_, _>>()
                .unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1)
                });
            if traces.is_empty() {
                eprintln!("usage: tidesim --replay LOG.json [LOG.json …]");
                std::process::exit(2);
            }
            for t in &traces {
                let actions: usize = t.minutes.iter().map(|m| m.actions.len()).sum();
                println!(
                    "log: {} tabs at start, {} sites, {actions} actions over {:.1} days",
                    t.initial.len(),
                    t.sites.len(),
                    t.minutes.len() as f64 / (DAY / MINUTE) as f64
                );
            }
            compare(&traces, &policies, &pairs);
        }
        Some("--write-log") => {
            let path = args
                .get(1)
                .expect("usage: tidesim --write-log OUT.json [seed]");
            let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            write_log(&trace(0xEB_B71D_E000 + seed, true), path).expect("writing the log");
        }
        _ => {
            let seeds: u64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(10);
            let scenarios: &[bool] = if std::env::var("BOTH").is_ok() {
                &[false, true]
            } else {
                &[true]
            };
            for &habits in scenarios {
                let traces: Vec<Trace> = (0..seeds)
                    .map(|s| trace(0xEB_B71D_E000 + s, habits))
                    .collect();
                println!(
                    "\n#### {}",
                    if habits {
                        "bursty browsing + habitual tabs"
                    } else {
                        "bursty browsing only"
                    }
                );
                compare(&traces, &policies, &pairs);
            }
        }
    }
}
