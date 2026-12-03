//! Experimental policy: tabs bid to stay loaded, and memory has a price.
//!
//! Not wired into the extension yet. `examples/tidesim.rs` compares it with
//! [`Engine`](crate::Engine) on synthetic traces.
//!
//! * **Bid.** `p · r`: the chance the person returns to the tab within a
//!   horizon, times what a reload would cost them. `p` is the posterior
//!   predictive of a Poisson process whose rate has a Gamma prior: after `n`
//!   visits over `T` of exposure, `p = 1 − ((b+T)/(b+T+τ))^(a+n)`. Marginally
//!   the gaps are Lomax (Pareto II), so the chance of return falls off as a
//!   power law with idle time. Counts and exposure decay with a half-life, so
//!   old habits fade without leaving the closed form. [`Habit::p_return_gaps`]
//!   goes further: a Dirichlet-process posterior over the tab's own gaps
//!   between returns, with that Lomax as base measure, so it also learns
//!   rhythms (a tab checked every few hours). In simulation it is the only
//!   bid that beats plain recency.
//! * **Price.** One number, `μ`, per unit of tab weight, raised while the page
//!   on screen lags and lowered while it does not: a dual (shadow-price)
//!   update in the spirit of Kelly, Maulloo and Tan (1998), done in log space
//!   so it carries no units. It is anchored to the cheapest bid the first time
//!   lag rises, which makes the whole policy invariant to the scale of the
//!   weights: they only need to be right relative to each other.
//! * **Rule.** Unload a tab when its bid no longer covers its rent,
//!   `p · r ≤ μ · w`, cheapest `p·r / w` first: the density order of
//!   GreedyDual-Size (Cao and Irani, 1997).

use crate::world::TabId;
use serde::{Deserialize, Serialize};

const LN_2: f64 = std::f64::consts::LN_2;
/// Gaps between returns remembered per tab, newest replacing oldest.
const GAPS: usize = 16;

/// Gamma(a, b) prior on a tab's return rate; `b` is in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prior {
    pub a: f64,
    pub b: f64,
}

impl Default for Prior {
    /// A weak prior: half a visit per hour, worth half an hour of evidence.
    fn default() -> Self {
        Prior {
            a: 0.25,
            b: 0.5 * HOUR_MS,
        }
    }
}

const HOUR_MS: f64 = 3_600_000.0;

impl Prior {
    /// Empirical Bayes by the method of moments over many tabs' habits, so the
    /// prior describes this person. Returns `None` with too little to go on.
    pub fn fit(habits: &[Habit], now: i64, half_life: f64) -> Option<Prior> {
        let seen: Vec<(f64, f64)> = habits
            .iter()
            .map(|h| h.at(now, half_life))
            .filter(|(_, t)| *t >= 60_000.0)
            .collect();
        if seen.len() < 8 {
            return None;
        }
        let k = seen.len() as f64;
        let (n, t): (f64, f64) = seen
            .iter()
            .fold((0.0, 0.0), |(n, t), (a, b)| (n + a, t + b));
        let mean = n / t;
        if mean.is_nan() || mean <= 0.0 {
            return None;
        }
        let spread = seen
            .iter()
            .map(|(n, t)| (n / t - mean).powi(2))
            .sum::<f64>()
            / k;
        // Part of the spread is Poisson noise, not difference between tabs.
        let noise = mean * seen.iter().map(|(_, t)| 1.0 / t).sum::<f64>() / k;
        let between = spread - noise;
        let a = if between > 0.0 {
            mean * mean / between
        } else {
            20.0
        };
        let a = a.clamp(0.05, 20.0);
        Some(Prior { a, b: a / mean })
    }
}

/// What a tab's history says about its return rate: returns and exposure,
/// both decayed with a half-life.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Habit {
    visits: f64,
    exposure: f64,
    at: i64,
    #[serde(default)]
    last: Option<i64>,
    /// The last few gaps between returns, in ms, as a ring.
    #[serde(default)]
    gaps: [i64; GAPS],
    #[serde(default)]
    gap_count: u32,
}

impl Default for Habit {
    fn default() -> Self {
        Habit::new(0)
    }
}

impl Habit {
    pub fn new(now: i64) -> Self {
        Habit {
            visits: 0.0,
            exposure: 0.0,
            at: now,
            last: None,
            gaps: [0; GAPS],
            gap_count: 0,
        }
    }

    /// Decayed (visits, exposure in ms) as of `now`.
    fn at(&self, now: i64, half_life: f64) -> (f64, f64) {
        let dt = (now - self.at).max(0) as f64;
        if dt == 0.0 {
            return (self.visits, self.exposure);
        }
        let k = LN_2 / half_life;
        if k <= 0.0 || !k.is_finite() {
            return (self.visits, self.exposure + dt);
        }
        let f = (-k * dt).exp();
        // ∫₀^dt e^{-k s} ds: exposure gained since, itself decayed.
        (self.visits * f, self.exposure * f + (1.0 - f) / k)
    }

    /// Notes a visit. Only one at least `gap` ms after the previous visit
    /// counts: switching back and forth within one burst of work is one
    /// return, not many, or a burst would look like a habit. A Poisson count
    /// assumes visits arrive independently, and within a burst they do not.
    pub fn visit(&mut self, now: i64, half_life: f64, gap: i64) {
        let (n, t) = self.at(now, half_life);
        let counts = self.last.is_none_or(|l| now - l >= gap);
        if let (true, Some(l)) = (counts, self.last) {
            self.gaps[self.gap_count as usize % GAPS] = now - l;
            self.gap_count += 1;
        }
        self.visits = n + if counts { 1.0 } else { 0.0 };
        self.exposure = t;
        self.at = now.max(self.at);
        self.last = Some(now);
    }

    /// Chance of a return within `horizon` ms given how long the tab has sat
    /// idle, from its own gaps between returns.
    ///
    /// The gap distribution has a Dirichlet-process prior whose base measure
    /// is the Lomax the Gamma prior implies, `S₀(t) = (b/(b+t))^a`, with
    /// concentration `c`. The posterior predictive, conditioned on the gap
    /// already exceeding the idle time `t`, is
    ///
    /// ```text
    ///     c·(S₀(t) − S₀(t+τ)) + #{gaps in (t, t+τ]}
    ///     ─────────────────────────────────────────
    ///            c·S₀(t) + #{gaps > t}
    /// ```
    ///
    /// With no history it is the Lomax hazard. With a rhythm it learns that a
    /// tab checked every three hours, idle for two and a half, is about to be
    /// wanted, which no rate model can say. The gap still open is ignored
    /// rather than treated as censored.
    pub fn p_return_gaps(&self, prior: Prior, horizon: f64, now: i64, c: f64) -> f64 {
        let idle = self.last.map_or(0, |l| (now - l).max(0)) as f64;
        let survival = |t: f64| (prior.b / (prior.b + t)).powf(prior.a);
        let known = (self.gap_count as usize).min(GAPS);
        let gaps = &self.gaps[..known];
        let within = gaps
            .iter()
            .filter(|&&g| (g as f64) > idle && (g as f64) <= idle + horizon)
            .count() as f64;
        let longer = gaps.iter().filter(|&&g| (g as f64) > idle).count() as f64;
        let num = c * (survival(idle) - survival(idle + horizon)) + within;
        let den = c * survival(idle) + longer;
        if den > 0.0 {
            (num / den).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Chance of at least one return within `horizon` ms.
    pub fn p_return(&self, prior: Prior, horizon: f64, now: i64, half_life: f64) -> f64 {
        let (n, t) = self.at(now, half_life);
        let rate = prior.b + t;
        1.0 - (rate / (rate + horizon)).powf(prior.a + n)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PriceConfig {
    /// Input delay on screen, in ms, that the price steers toward.
    pub target: f64,
    /// Relative error inside which the price holds still.
    pub deadband: f64,
    /// Log-price change per tick at 100% error.
    pub gain: f64,
    /// Weight of a new lag sample in the moving average.
    pub smoothing: f64,
}

impl Default for PriceConfig {
    fn default() -> Self {
        PriceConfig {
            target: 30.0,
            deadband: 0.2,
            gain: 0.5,
            smoothing: 0.3,
        }
    }
}

/// The shadow price of memory, in bid units per weight unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub mu: f64,
    pub lag: Option<f64>,
    /// Last few raw samples; their median ignores one-off spikes such as a
    /// page loading.
    recent: [f64; 5],
    seen: usize,
}

impl Price {
    /// Feeds one lag sample. `cheapest` is the lowest bid density `p·r / w`
    /// among tabs that may be unloaded: the least the price is while lag is
    /// high, so it acts at once instead of climbing back from a calm spell.
    pub fn update(&mut self, sample: f64, cheapest: Option<f64>, c: &PriceConfig) {
        self.recent[self.seen % 5] = sample;
        self.seen += 1;
        let mut window: Vec<f64> = self.recent[..self.seen.min(5)].to_vec();
        window.sort_by(f64::total_cmp);
        let sample = window[window.len() / 2];
        let lag = match self.lag {
            Some(l) => l + c.smoothing * (sample - l),
            None => sample,
        };
        self.lag = Some(lag);
        let err = (lag - c.target) / c.target;
        if err.abs() <= c.deadband {
            return;
        }
        if err > 0.0 {
            // A price that decayed during a calm spell would take many ticks to
            // matter again; start from where the first tab goes.
            self.mu = self.mu.max(cheapest.unwrap_or(0.0));
        }
        if self.mu <= 0.0 {
            return;
        }
        self.mu *= (c.gain * err.clamp(-1.0, 2.0)).exp();
        if self.mu < f64::MIN_POSITIVE {
            self.mu = 0.0;
        }
    }

    /// No sign either way this tick, as when nothing measures lag: the price
    /// eases off by `factor`, so a single alarm does not last.
    pub fn relax(&mut self, factor: f64) {
        self.mu *= factor;
        if self.mu < 1e-9 {
            self.mu = 0.0;
        }
    }

    /// The browser unloaded a tab on its own because memory ran out. Firefox
    /// does this on Windows and macOS, and the extension sees it as a discard
    /// it did not ask for. Lag is the early, noisy signal (like delay in TCP
    /// Vegas); this is the late, certain one (like packet loss), so the price
    /// takes the largest step lag could cause.
    pub fn browser_unloaded(&mut self, cheapest: Option<f64>, c: &PriceConfig) {
        self.mu = self.mu.max(cheapest.unwrap_or(0.0));
        self.mu *= (2.0 * c.gain).exp();
    }
}

/// One loaded tab's offer to stay loaded.
#[derive(Clone, Copy, Debug)]
pub struct Bid {
    pub id: TabId,
    /// Chance of return within the horizon.
    pub p: f64,
    /// What a reload would cost, e.g. in seconds.
    pub reload: f64,
    /// Estimated memory, in any unit.
    pub weight: f64,
    /// False for tabs on screen, protected, or used too recently.
    pub eligible: bool,
}

impl Bid {
    pub fn value(&self) -> f64 {
        self.p * self.reload
    }
    pub fn density(&self) -> f64 {
        self.value() / self.weight.max(f64::MIN_POSITIVE)
    }
}

/// Lowest density among the tabs that may go.
pub fn cheapest(bids: &[Bid]) -> Option<f64> {
    bids.iter()
        .filter(|b| b.eligible)
        .map(Bid::density)
        .min_by(f64::total_cmp)
}

/// Which loaded tabs to unload, cheapest first: those whose bid no longer
/// covers their rent, those nobody is likely to come back to, then more if
/// still over `max_loaded` (0 means no cap).
pub fn choose(bids: &[Bid], mu: f64, p_floor: f64, max_loaded: usize, batch: usize) -> Vec<TabId> {
    let mut candidates: Vec<&Bid> = bids.iter().filter(|b| b.eligible).collect();
    candidates.sort_by(|a, b| a.density().total_cmp(&b.density()).then(a.id.cmp(&b.id)));
    let over = match max_loaded {
        0 => 0,
        cap => bids.len().saturating_sub(cap),
    };
    let mut out = Vec::new();
    for (i, b) in candidates.iter().enumerate() {
        let priced_out = mu > 0.0 && b.value() <= mu * b.weight;
        if priced_out || b.p < p_floor || i < over {
            out.push(b.id);
        }
    }
    out.truncate(batch);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = HOUR_MS;
    const HL: f64 = 72.0 * H;

    #[test]
    fn return_chance_falls_with_idle_and_rises_with_visits() {
        let prior = Prior::default();
        let mut h = Habit::new(0);
        h.visit(0, HL, 0);
        let soon = h.p_return(prior, H, 10 * 60_000, HL);
        let later = h.p_return(prior, H, 24 * 3_600_000, HL);
        assert!(soon > later, "{soon} > {later}");

        let mut busy = Habit::new(0);
        for i in 0..10 {
            busy.visit(i * 600_000, HL, 0);
        }
        let now = 2 * 3_600_000;
        assert!(busy.p_return(prior, H, now, HL) > h.p_return(prior, H, now, HL));
    }

    #[test]
    fn a_rhythm_is_learned() {
        let prior = Prior::default();
        let every = 3 * 3_600_000;
        let mut rhythm = Habit::new(0);
        for i in 0..8 {
            rhythm.visit(i * every, HL, 30 * 60_000);
        }
        let last = 7 * every;
        let early = rhythm.p_return_gaps(prior, H, last + 30 * 60_000, 2.0);
        let due = rhythm.p_return_gaps(prior, H, last + 150 * 60_000, 2.0);
        assert!(due > 0.6 && due > 2.0 * early, "due {due}, early {early}");
        // Without history it is the prior's hazard, which only falls.
        let mut fresh = Habit::new(0);
        fresh.visit(0, HL, 0);
        let a = fresh.p_return_gaps(prior, H, 30 * 60_000, 2.0);
        let b = fresh.p_return_gaps(prior, H, 150 * 60_000, 2.0);
        assert!(a > b);
    }

    #[test]
    fn a_burst_counts_as_one_return() {
        let mut burst = Habit::new(0);
        for i in 0..10 {
            burst.visit(i * 60_000, HL, 30 * 60_000);
        }
        let mut habit = Habit::new(0);
        for i in 0..3 {
            habit.visit(i * 3 * 3_600_000, HL, 30 * 60_000);
        }
        let now = 7 * 3_600_000;
        let prior = Prior::default();
        assert!(habit.p_return(prior, H, now, HL) > burst.p_return(prior, H, now, HL));
    }

    #[test]
    fn decay_is_consistent_in_steps() {
        let h = Habit {
            visits: 4.0,
            exposure: 1e6,
            ..Habit::new(0)
        };
        let (n1, t1) = h.at(2_000_000, HL);
        let mid = {
            let (n, t) = h.at(1_000_000, HL);
            Habit {
                visits: n,
                exposure: t,
                at: 1_000_000,
                ..Habit::new(0)
            }
        };
        let (n2, t2) = mid.at(2_000_000, HL);
        assert!((n1 - n2).abs() < 1e-9 && (t1 - t2).abs() < 1e-3);
    }

    #[test]
    fn prior_fit_recovers_mean_rate() {
        // Tabs with rates spread around one visit per hour.
        let habits: Vec<Habit> = (0..40)
            .map(|i| Habit {
                visits: 2.0 + (i % 7) as f64 * 2.0,
                exposure: 8.0 * H,
                ..Habit::new(0)
            })
            .collect();
        let p = Prior::fit(&habits, 0, f64::INFINITY).unwrap();
        let mean = p.a / p.b * H;
        assert!((mean - 1.0).abs() < 0.05, "mean rate {mean}/h");
    }

    #[test]
    fn decisions_ignore_the_scale_of_weights() {
        let bids = |scale: f64| -> Vec<Bid> {
            (0..20)
                .map(|i| Bid {
                    id: i,
                    p: 0.05 + 0.04 * i as f64,
                    reload: 1.0 + (i % 3) as f64,
                    weight: scale * (50.0 + 13.0 * (i % 5) as f64),
                    eligible: i != 0,
                })
                .collect()
        };
        let c = PriceConfig::default();
        let run = |scale: f64| {
            let b = bids(scale);
            let mut price = Price::default();
            let mut picks = Vec::new();
            for lag in [30.0, 90.0, 120.0, 120.0, 80.0] {
                price.update(lag, cheapest(&b), &c);
                picks.push(choose(&b, price.mu, 0.0, 0, 50));
            }
            picks
        };
        assert_eq!(run(1.0), run(1e6));
        assert!(!run(1.0).last().unwrap().is_empty());
    }

    #[test]
    fn calm_lag_unloads_nothing_and_price_decays() {
        let c = PriceConfig::default();
        let mut price = Price {
            mu: 1.0,
            ..Price::default()
        };
        for _ in 0..50 {
            price.update(10.0, Some(1.0), &c);
        }
        assert!(price.mu < 1e-3);
        let mut never = Price::default();
        never.update(10.0, Some(1.0), &c);
        assert_eq!(never.mu, 0.0);
    }

    #[test]
    fn cap_takes_cheapest_first() {
        let bids: Vec<Bid> = (0..6)
            .map(|i| Bid {
                id: i,
                p: 0.5,
                reload: i as f64 + 1.0,
                weight: 1.0,
                eligible: true,
            })
            .collect();
        assert_eq!(choose(&bids, 0.0, 0.0, 4, 10), vec![0, 1]);
    }
}
