#![allow(clippy::type_complexity)]

use ebbtide_core::*;

const T0: i64 = 1_800_000_000_000;

struct Sim {
    e: Engine,
    w: World,
    now: i64,
}

impl Sim {
    /// Tab 0 is active; tabs 1..n are in the background, just used.
    fn new(n: i64) -> Self {
        Self::with(Settings::default(), n)
    }
    fn with(s: Settings, n: i64) -> Self {
        let tabs = (0..n)
            .map(|id| Tab {
                id,
                window_id: 1,
                url: format!("https://site{id}.example/"),
                active: id == 0,
                status: "complete".into(),
                last_accessed: Some(T0 as f64),
                ..Tab::default()
            })
            .collect();
        let w = World {
            tabs,
            focused_window: Some(1),
            ..World::default()
        };
        let mut sim = Sim {
            e: Engine::new(s, None, None, T0),
            w,
            now: T0,
        };
        sim.report();
        sim
    }
    /// Uses the machine for `ms`, ticking each minute as the shell does.
    fn run(&mut self, ms: i64) -> &mut Self {
        let end = self.now + ms;
        while self.now < end {
            self.now = (self.now + MINUTE).min(end);
            self.report();
        }
        self
    }
    fn report(&mut self) -> Report {
        self.e.evaluate(&self.w, self.now)
    }
    fn tab(&mut self, id: i64) -> TabReport {
        self.report().tabs.into_iter().find(|t| t.id == id).unwrap()
    }
    fn auto(&mut self) -> Vec<i64> {
        self.e
            .plan(&self.w, &Trigger::Auto, &Scope::All, self.now)
            .unload
    }
    fn sweep(&mut self, n: u8) -> Vec<i64> {
        self.sweep_in(n, Scope::All)
    }
    fn sweep_in(&mut self, n: u8, scope: Scope) -> Vec<i64> {
        let t = Trigger::Sweep {
            depth: Sweep::try_from(n).unwrap(),
        };
        let mut v = self.e.plan(&self.w, &t, &scope, self.now).unload;
        v.sort();
        v
    }
    fn select(&mut self, id: i64) -> &mut Self {
        let prev = self.w.tabs.iter().find(|t| t.active).map(|t| t.id);
        for t in &mut self.w.tabs {
            t.active = t.id == id;
        }
        self.e.handle(
            Event::Activated {
                tab: id,
                previous: prev,
            },
            self.now,
        );
        self
    }
    fn event(&mut self, e: Event) -> &mut Self {
        self.e.handle(e, self.now);
        self
    }
    fn at(&mut self, i: usize) -> &mut Tab {
        &mut self.w.tabs[i]
    }
}

#[test]
fn tabs_cool_in_order_then_unload() {
    let mut s = Sim::new(2);
    // Balanced 4h x 1.5 (this session) x 0.75 (never viewed) = 4.5h.
    assert_eq!(s.tab(1).allowance, 4.5 * HOUR as f64);
    let mut seen = vec![s.tab(1).level];
    for _ in 0..300 {
        s.run(MINUTE);
        let l = s.tab(1).level;
        if *seen.last().unwrap() != l {
            seen.push(l);
        }
        assert_eq!(s.auto().is_empty(), l != Level::Stale);
    }
    assert_eq!(seen, [Level::Warm, Level::Cool, Level::Cold, Level::Stale]);
    assert_eq!(s.auto(), [1]);
}

#[test]
fn modes_match_chromium_timings() {
    for (mode, hours) in [(Mode::Gentle, 6), (Mode::Balanced, 4), (Mode::Maximum, 2)] {
        let s = Settings {
            mode,
            ..Settings::default()
        };
        assert_eq!(s.base_allowance(), hours * HOUR);
    }
}

#[test]
fn off_never_unloads_automatically_but_sweeps_work() {
    let mut s = Sim::with(
        Settings {
            mode: Mode::Off,
            ..Settings::default()
        },
        3,
    );
    s.run(20 * HOUR);
    assert!(s.auto().is_empty());
    assert_eq!(s.sweep(1), [1, 2]);
}

#[test]
fn the_tab_on_screen_never_ages() {
    let mut s = Sim::new(1);
    s.run(48 * HOUR);
    assert_eq!(s.tab(0).level, Level::Active);
    assert!(s.auto().is_empty() && s.sweep(5).is_empty());
}

#[test]
fn both_halves_of_a_split_view_are_on_screen() {
    let mut s = Sim::new(3);
    s.at(0).split_view_id = Some(7);
    s.at(1).split_view_id = Some(7);
    s.run(20 * HOUR);
    assert_eq!(s.tab(1).level, Level::Active);
    assert_eq!(s.sweep(5), [2]);
}

#[test]
fn sleep_counts_at_a_quarter() {
    let mut s = Sim::new(2);
    s.now += 8 * HOUR; // lid closed: no ticks
    let t = s.tab(1);
    assert_eq!(t.idle, 2.0 * HOUR as f64);
    assert_ne!(t.level, Level::Stale);
}

#[test]
fn stepping_away_counts_at_a_quarter() {
    let mut s = Sim::new(2);
    s.event(Event::Presence { present: false }).run(4 * HOUR);
    assert_eq!(s.tab(1).idle, HOUR as f64);
}

#[test]
fn clock_set_backwards_is_harmless() {
    let mut s = Sim::new(2);
    s.run(30 * MINUTE);
    let before = s.tab(1).idle;
    s.now -= 10 * HOUR;
    assert_eq!(s.tab(1).idle, before);
    s.run(MINUTE);
    assert_eq!(s.tab(1).idle, before + MINUTE as f64);
}

#[test]
fn a_gap_starts_a_session_and_older_ones_shrink() {
    let mut s = Sim::new(2);
    s.run(20 * MINUTE);
    let allowance = |s: &mut Sim| s.tab(1).allowance;
    assert_eq!(s.e.current_session().id, 1);
    let mut last = allowance(&mut s);
    for id in 2..=4 {
        s.now += 2 * HOUR;
        s.report();
        assert_eq!(s.e.current_session().id, id);
        assert!(allowance(&mut s) < last);
        last = allowance(&mut s);
    }
    assert_eq!(s.tab(1).session, 1);
}

#[test]
fn sweeps_can_target_one_session() {
    let mut s = Sim::new(4);
    s.select(1).run(5 * MINUTE).select(0);
    s.now += 2 * HOUR;
    s.select(2).run(5 * MINUTE).select(0);
    assert_eq!(s.sweep_in(4, Scope::Session { id: 2 }), [2]);
    assert_eq!(s.sweep_in(4, Scope::Session { id: 1 }), [1, 3]);
}

#[test]
fn quick_restart_continues_the_session() {
    let mut s = Sim::new(1);
    s.run(40 * MINUTE);
    let prev = s.e.current_session().clone();
    let soon = Engine::new(
        Settings::default(),
        None,
        Some(prev.clone()),
        s.now + MINUTE,
    );
    assert_eq!(soon.current_session().id, 1);
    let late = Engine::new(Settings::default(), None, Some(prev), s.now + 2 * HOUR);
    assert_eq!(late.current_session().id, 2);
}

#[test]
fn sweeps_nest_by_depth() {
    let mut s = Sim::new(5);
    s.at(4).pinned = true;
    s.run(3 * HOUR + 30 * MINUTE)
        .select(3)
        .run(MINUTE)
        .select(0);
    s.run(2 * HOUR);
    s.select(2).run(MINUTE).select(0);
    let r = s.report();
    let got: Vec<_> = (1..=5).map(|n| s.sweep(n)).collect();
    for (a, b) in got.iter().zip(&got[1..]) {
        assert!(a.iter().all(|id| b.contains(id)), "{got:?}");
    }
    assert_eq!(got.iter().map(Vec::len).collect::<Vec<_>>(), r.sweeps);
    assert_eq!(got[0], [1]);
    assert_eq!(got[3], [1, 2, 3]);
    assert_eq!(got[4], [1, 2, 3, 4]);
}

#[test]
fn hard_protections_survive_the_deepest_sweep() {
    let cases: [(&str, fn(&mut Sim)); 9] = [
        ("audible", |s| s.at(1).audible = true),
        ("camera", |s| s.at(1).sharing_state.camera = true),
        ("screen", |s| {
            s.at(1).sharing_state.screen = Some("Window".into())
        }),
        ("private", |s| s.at(1).incognito = true),
        ("about", |s| s.at(1).url = "about:config".into()),
        ("opted out", |s| s.at(1).auto_discardable = Some(false)),
        ("locked", |s| {
            s.event(Event::Lock {
                tab: 1,
                locked: true,
            });
        }),
        ("unsaved", |s| {
            s.w.probes.insert(
                1,
                Probe {
                    unsaved: true,
                    ..Probe::default()
                },
            );
        }),
        ("rule", |s| {
            s.e.settings.rules = vec![Rule {
                pattern: "site1.example".into(),
                action: RuleAction::Keep,
            }]
        }),
    ];
    for (name, setup) in cases {
        let mut s = Sim::new(2);
        setup(&mut s);
        s.run(30 * HOUR);
        assert!(s.sweep(5).is_empty() && s.auto().is_empty(), "{name}");
    }
}

#[test]
fn soft_protections_yield_only_to_the_deepest_sweep() {
    let cases: [(&str, fn(&mut Sim)); 5] = [
        ("pinned", |s| s.at(1).pinned = true),
        ("pdf", |s| s.at(1).url = "https://x.org/a.PDF?dl=1".into()),
        ("attention", |s| s.at(1).attention = true),
        ("loading", |s| s.at(1).status = "loading".into()),
        ("paused", |s| {
            s.w.probes.insert(
                1,
                Probe {
                    paused_media: true,
                    ..Probe::default()
                },
            );
        }),
    ];
    for (name, setup) in cases {
        let mut s = Sim::new(2);
        setup(&mut s);
        s.run(30 * HOUR);
        assert!(s.auto().is_empty() && s.sweep(4).is_empty(), "{name}");
        assert_eq!(s.sweep(5), [1], "{name}");
    }
}

#[test]
fn sound_that_just_stopped_still_protects() {
    let mut s = Sim::new(2);
    s.run(20 * HOUR).event(Event::Audible { tab: 1 });
    assert!(s.auto().is_empty());
    s.run(2 * MINUTE);
    assert_eq!(s.auto(), [1]);
}

#[test]
fn a_glance_does_not_reset_the_timer() {
    let mut s = Sim::new(2);
    s.run(HOUR);
    s.select(1);
    s.now += 500;
    s.select(0);
    assert!(s.tab(1).idle > HOUR as f64);
    assert_eq!(s.tab(1).revisits, 0);
    s.select(1);
    s.now += 5_000;
    s.select(0);
    assert_eq!(s.tab(1).idle, 0.0);
}

#[test]
fn habits_and_engagement_lengthen_the_allowance_within_bounds() {
    let mut s = Sim::new(2);
    let fresh = s.tab(1).allowance;
    let mut last = fresh;
    for _ in 0..40 {
        s.select(1).run(MINUTE).select(0).run(MINUTE);
        let a = s.tab(1).allowance;
        assert!(a >= last);
        last = a;
    }
    assert!(last > 2.0 * fresh);
    assert!(last <= 4.0 * 4.0 * HOUR as f64);
}

#[test]
fn working_set_gets_longer() {
    let mut s = Sim::new(4);
    s.at(0).group_id = Some(5);
    s.at(1).group_id = Some(5);
    s.at(2).opener_tab_id = Some(0);
    let plain = s.tab(3).allowance;
    assert_eq!(s.tab(1).allowance, 2.0 * plain);
    assert_eq!(s.tab(2).allowance, 2.0 * plain);
}

#[test]
fn collapsed_groups_go_sooner() {
    let mut s = Sim::new(3);
    s.at(1).group_id = Some(5);
    s.w.collapsed_groups = vec![5];
    assert_eq!(s.tab(1).allowance * 2.0, s.tab(2).allowance);
}

impl Sim {
    /// One automatic pass after the page on screen reported `ms` of lag.
    fn lagging(&mut self, ms: f64) -> Vec<i64> {
        self.event(Event::Lag { ms });
        self.auto()
    }
}

#[test]
fn lag_prices_out_idle_tabs_and_calm_brings_it_back() {
    let mut s = Sim::new(3);
    s.run(15 * MINUTE);
    assert!(
        s.lagging(10.0).is_empty(),
        "no strain, and the timer is hours away"
    );
    let first = s.lagging(300.0);
    assert!(
        !first.is_empty() && first.iter().all(|id| [1, 2].contains(id)),
        "{first:?}"
    );
    assert!(s.report().strain.price > 0.0);
    let mut calm = 0;
    while !s.lagging(5.0).is_empty() {
        calm += 1;
        assert!(calm < 30, "calm never lowered the price");
    }
    assert!(s.report().strain.priced_out == 0);
}

#[test]
fn strain_is_ignored_when_opted_out_or_off() {
    for settings in [
        Settings {
            use_pressure: false,
            ..Settings::default()
        },
        Settings {
            mode: Mode::Off,
            ..Settings::default()
        },
    ] {
        let mut s = Sim::with(settings, 3);
        s.run(15 * MINUTE);
        s.event(Event::Discarded {
            tab: 9,
            ours: false,
        });
        assert!(s.lagging(500.0).is_empty());
    }
}

#[test]
fn firefox_unloading_on_its_own_raises_the_price_and_ours_does_not() {
    let mut s = Sim::new(3);
    s.run(15 * MINUTE);
    s.event(Event::Discarded { tab: 9, ours: true });
    assert!(s.auto().is_empty());
    s.event(Event::Discarded {
        tab: 9,
        ours: false,
    });
    assert!(!s.auto().is_empty());
    // With nothing measuring lag, the alarm fades by itself.
    let mut passes = 0;
    while !s.auto().is_empty() {
        passes += 1;
        assert!(passes < 60, "the price never relaxed");
    }
}

#[test]
fn strain_respects_the_minimum_protection_and_site_times() {
    let rule = Rule {
        pattern: "site2.example".into(),
        action: RuleAction::After { minutes: 120 },
    };
    let mut s = Sim::with(
        Settings {
            rules: vec![rule],
            ..Settings::default()
        },
        4,
    );
    s.at(1).pinned = true;
    s.run(5 * MINUTE);
    assert!(s.lagging(500.0).is_empty(), "inside the minimum");
    s.run(10 * MINUTE);
    assert_eq!(s.lagging(500.0), [3]);
}

#[test]
fn slow_sites_and_the_working_set_are_kept_longest() {
    let mut s = Sim::new(4);
    s.at(3).opener_tab_id = Some(0);
    s.event(Event::Reloaded {
        tab: 1,
        ms: 20_000.0,
    });
    s.run(15 * MINUTE);
    // The slow site's reload is worth ten of the others; the working set's two.
    assert_eq!(s.lagging(500.0), [2, 3]);
}

#[test]
fn a_tab_with_a_rhythm_is_kept_when_it_is_due() {
    let mut s = Sim::new(3);
    // Tab 1 is used every two hours; tab 2 once.
    for _ in 0..6 {
        s.select(1).run(5 * MINUTE).select(0).run(115 * MINUTE);
    }
    s.select(1).run(5 * MINUTE).select(0);
    s.select(2).run(5 * MINUTE).select(0).run(85 * MINUTE);
    // Tab 1 has sat 90 minutes of its usual 120; tab 2 85.
    let r = s.report();
    let chance = |id| r.tabs.iter().find(|t| t.id == id).unwrap().return_chance;
    assert!(
        chance(1) > 2.0 * chance(2),
        "{} vs {}",
        chance(1),
        chance(2)
    );
    assert_eq!(s.lagging(500.0).first(), Some(&2));
}

#[test]
fn older_saved_settings_still_load() {
    let s: Settings = serde_json::from_str(r#"{"mode":"gentle","pressureMinutes":20}"#).unwrap();
    assert_eq!(s.mode, Mode::Gentle);
    assert!(s.use_pressure);
}

#[test]
fn older_saved_state_still_loads() {
    let mut s = Sim::new(2);
    s.run(MINUTE);
    let mut json = serde_json::to_value(s.e.state()).unwrap();
    json.as_object_mut().unwrap().remove("market");
    for r in json["records"].as_object_mut().unwrap().values_mut() {
        r.as_object_mut().unwrap().remove("habit");
    }
    let state: State = serde_json::from_value(json).unwrap();
    let mut e = Engine::new(Settings::default(), Some(state), None, s.now);
    assert_eq!(e.evaluate(&s.w, s.now).tabs.len(), 2);
}

#[test]
fn nothing_automatic_inside_the_minimum_even_under_strain() {
    let cfg = Settings {
        mode: Mode::Custom,
        custom_minutes: 1,
        max_loaded: 1,
        ..Settings::default()
    };
    let mut s = Sim::with(cfg, 6);
    s.run(9 * MINUTE);
    assert!(s.lagging(800.0).is_empty());
    s.run(MINUTE);
    assert_eq!(s.lagging(800.0).len(), 5);
}

#[test]
fn budget_takes_the_coldest_over_the_cap() {
    let mut s = Sim::with(
        Settings {
            max_loaded: 3,
            ..Settings::default()
        },
        5,
    );
    s.run(15 * MINUTE)
        .select(1)
        .run(MINUTE)
        .select(0)
        .run(15 * MINUTE);
    let mut got = s.auto();
    got.sort();
    assert_eq!(got.len(), 2);
    assert!(!got.contains(&1) && !got.contains(&0));
    s.at(2).discarded = true;
    s.at(3).discarded = true;
    assert!(s.auto().is_empty());
}

#[test]
fn automatic_passes_are_batched() {
    let mut s = Sim::new(30);
    s.run(20 * HOUR);
    assert_eq!(s.auto().len(), 5);
    assert_eq!(s.sweep(1).len(), 29);
}

#[test]
fn refusals_back_off_then_retry_and_navigation_clears_them() {
    let mut s = Sim::new(2);
    s.run(20 * HOUR);
    let refuse = || Event::Outcome {
        unloaded: vec![],
        refused: vec![1],
    };
    s.event(refuse());
    assert!(s.auto().is_empty());
    s.run(31 * MINUTE);
    assert_eq!(s.auto(), [1]);
    s.event(refuse()).run(31 * MINUTE);
    assert!(s.auto().is_empty(), "second wait is doubled");
    s.event(Event::Navigated { tab: 1 });
    assert_eq!(s.auto(), [1]);
    for _ in 0..200 {
        s.event(refuse()); // must not overflow
    }
}

#[test]
fn time_rules_replace_the_allowance() {
    let rule = Rule {
        pattern: "site1.example".into(),
        action: RuleAction::After { minutes: 3 },
    };
    let mut s = Sim::with(
        Settings {
            rules: vec![rule],
            ..Settings::default()
        },
        3,
    );
    s.run(2 * MINUTE);
    assert!(s.auto().is_empty());
    s.run(MINUTE);
    assert_eq!(s.auto(), [1]);
}

#[test]
fn woken_tabs_are_not_taken_straight_back() {
    let mut s = Sim::new(2);
    s.run(20 * HOUR);
    assert_eq!(s.auto(), [1]);
    s.event(Event::Woken { tab: 1 });
    assert!(s.auto().is_empty());
}

#[test]
fn unloaded_tabs_are_not_planned_again() {
    let mut s = Sim::new(2);
    s.run(20 * HOUR);
    s.at(1).discarded = true;
    assert_eq!(s.tab(1).level, Level::Unloaded);
    assert!(s.auto().is_empty() && s.sweep(5).is_empty());
}

#[test]
fn tabs_older_than_us_are_aged_from_last_access() {
    let mut s = Sim::new(2);
    s.w.tabs.push(Tab {
        id: 9,
        url: "https://old.example/".into(),
        last_accessed: Some((T0 - 3 * 24 * HOUR) as f64),
        ..Tab::default()
    });
    let t = s.tab(9);
    assert_eq!((t.level, t.session), (Level::Stale, 0));
}

#[test]
fn closed_tabs_are_forgotten() {
    let mut s = Sim::new(3);
    s.w.tabs.pop();
    s.report();
    let json = serde_json::to_value(s.e.state()).unwrap();
    assert_eq!(json["records"].as_object().unwrap().len(), 2);
}

#[test]
fn state_round_trips_through_json() {
    let mut s = Sim::new(4);
    s.select(2).run(17 * MINUTE).select(0).run(HOUR);
    let json = serde_json::to_string(s.e.state()).unwrap();
    let state: State = serde_json::from_str(&json).unwrap();
    let before = serde_json::to_value(s.report()).unwrap();
    s.e = Engine::new(Settings::default(), Some(state), None, s.now);
    assert_eq!(serde_json::to_value(s.report()).unwrap(), before);
}

#[test]
fn hostile_settings_are_clamped() {
    let s: Settings = serde_json::from_str(
        r#"{"mode":"custom","customMinutes":0,"minInactiveMinutes":0,"awayWeight":99,
            "batch":0,"unknown":1,"rules":[{"pattern":" https://A.com/ ","action":{"kind":"after","minutes":0}},
            {"pattern":"*","action":{"kind":"keep"}}]}"#,
    )
    .unwrap();
    let s = s.sanitized();
    assert_eq!(
        (s.custom_minutes, s.min_inactive_minutes, s.batch),
        (1, 1, 1)
    );
    assert_eq!(s.away_weight, 1.0);
    assert_eq!(s.rules.len(), 1);
    assert_eq!(s.rules[0].pattern, "a.com");
    assert_eq!(s.rules[0].action, RuleAction::After { minutes: 1 });
}

#[test]
fn firefox_tab_objects_deserialize() {
    // A trimmed real tabs.Tab, including fields we ignore.
    let t: Tab = serde_json::from_str(
        r#"{"id":3,"index":0,"windowId":1,"highlighted":true,"active":true,"attention":false,
        "pinned":false,"status":"complete","hidden":false,"discarded":false,"incognito":false,
        "width":1,"height":1,"lastAccessed":1800000000000,"audible":false,"autoDiscardable":true,
        "mutedInfo":{"muted":false},"isArticle":false,"isInReaderMode":false,
        "sharingState":{"camera":false,"microphone":false},"successorTabId":-1,
        "cookieStoreId":"firefox-default","url":"https://a.b/","title":"t","groupId":-1,"splitViewId":-1}"#,
    )
    .unwrap();
    assert_eq!(
        (t.id, t.window_id, t.group(), t.split()),
        (3, 1, None, None)
    );
    assert!(!t.sharing_state.any());
}
