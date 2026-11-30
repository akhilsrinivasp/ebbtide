use serde::Serialize;
use std::collections::HashSet;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    Normal,
    Elevated,
    Critical,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    total: u64,
    available: u64,
    pressure: Pressure,
    /// Resident bytes summed over the browser's processes. Memory they share is
    /// counted once per process, so this overstates the true footprint.
    browser: u64,
    browser_processes: usize,
}

pub fn read() -> Reading {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    let total = sys.total_memory();
    // sysinfo subtracts compressed pages from the reclaimable ones on macOS,
    // which reads as zero on a machine that is merely busy.
    let available = if cfg!(target_os = "macos") {
        total.saturating_sub(sys.used_memory())
    } else {
        sys.available_memory()
    };
    let (browser, browser_processes) = browser_memory(&sys);
    Reading {
        total,
        available,
        pressure: os_pressure().unwrap_or_else(|| from_available(total, available)),
        browser,
        browser_processes,
    }
}

/// Our parent is the browser; count it and its other descendants.
fn browser_memory(sys: &System) -> (u64, usize) {
    let me = Pid::from_u32(std::process::id());
    let Some(root) = sys.process(me).and_then(|p| p.parent()) else {
        return (0, 0);
    };
    let mut family = HashSet::from([root]);
    loop {
        let before = family.len();
        for (pid, p) in sys.processes() {
            // Linux lists threads as processes; they share their leader's memory.
            let is_process = p.thread_kind().is_none();
            if is_process && *pid != me && p.parent().is_some_and(|pp| family.contains(&pp)) {
                family.insert(*pid);
            }
        }
        if family.len() == before {
            break;
        }
    }
    let bytes = family
        .iter()
        .filter_map(|p| sys.process(*p))
        .map(|p| p.memory())
        .sum();
    (bytes, family.len())
}

fn from_available(total: u64, available: u64) -> Pressure {
    match available as f64 / total.max(1) as f64 {
        r if r < 0.07 => Pressure::Critical,
        r if r < 0.15 => Pressure::Elevated,
        _ => Pressure::Normal,
    }
}

/// The kernel's own verdict, which knows about compression and reclaim.
#[cfg(target_os = "macos")]
fn os_pressure() -> Option<Pressure> {
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.memorystatus_vm_pressure_level"])
        .output()
        .ok()?;
    match std::str::from_utf8(&out.stdout).ok()?.trim() {
        "1" => Some(Pressure::Normal),
        "2" => Some(Pressure::Elevated),
        "4" => Some(Pressure::Critical),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn os_pressure() -> Option<Pressure> {
    parse_psi(&std::fs::read_to_string("/proc/pressure/memory").ok()?)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn os_pressure() -> Option<Pressure> {
    None
}

/// `some avg10=0.00 ...` and `full avg10=0.00 ...`: the share of the last ten
/// seconds that some, or all, tasks were stalled on memory.
#[cfg(any(target_os = "linux", test))]
fn parse_psi(text: &str) -> Option<Pressure> {
    let avg10 = |kind: &str| -> Option<f64> {
        let line = text.lines().find(|l| l.starts_with(kind))?;
        line.split_whitespace()
            .find_map(|f| f.strip_prefix("avg10="))?
            .parse()
            .ok()
    };
    let (some, full) = (avg10("some")?, avg10("full").unwrap_or(0.0));
    Some(if full > 5.0 {
        Pressure::Critical
    } else if some > 10.0 {
        Pressure::Elevated
    } else {
        Pressure::Normal
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn available_thresholds() {
        assert_eq!(from_available(100, 50), Pressure::Normal);
        assert_eq!(from_available(100, 10), Pressure::Elevated);
        assert_eq!(from_available(100, 5), Pressure::Critical);
    }

    #[test]
    fn psi() {
        let t = |s, f| format!("some avg10={s} avg60=0 total=1\nfull avg10={f} avg60=0 total=1\n");
        assert_eq!(parse_psi(&t("0.00", "0.00")), Some(Pressure::Normal));
        assert_eq!(parse_psi(&t("20.5", "1.0")), Some(Pressure::Elevated));
        assert_eq!(parse_psi(&t("40.0", "9.1")), Some(Pressure::Critical));
        assert_eq!(parse_psi("garbage"), None);
    }
}
