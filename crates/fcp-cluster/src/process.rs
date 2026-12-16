//! What this process uses (`docs/SNMP.md` §2.4), for the service beacon:
//! read from `/proc/self` and the cgroup it runs in. Linux only; elsewhere
//! nothing is reported.

use std::time::Instant;

use fcp_core::service_health::ProcessUsage;

/// `/proc`'s clock ticks a second (`USER_HZ`), 100 on every Linux build
/// FCP runs on.
const TICKS_PER_SEC: u64 = 100;

/// Keeps the last CPU reading, so each beat says what was used since.
#[derive(Default)]
pub struct ProcessMeter {
    last: Option<(Instant, u64)>,
}

impl ProcessMeter {
    /// What the process uses now; none where `/proc/self` cannot be read.
    pub fn measure(&mut self) -> Option<ProcessUsage> {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let (ticks, threads) = parse_stat(&stat)?;
        let now = Instant::now();
        let cpu_percent = match self.last.replace((now, ticks)) {
            Some((at, before)) => {
                let wall = now.duration_since(at).as_millis() as u64;
                // Ticks are hundredths of a second: used × 100 / wall.
                (ticks.saturating_sub(before) * 1000 / TICKS_PER_SEC)
                    .saturating_mul(100)
                    .checked_div(wall)
                    .unwrap_or(0)
            }
            None => 0,
        };
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let limits = std::fs::read_to_string("/proc/self/limits").unwrap_or_default();
        let (tasks, queue_depth) = tokio::runtime::Handle::try_current()
            .map(|h| {
                let m = h.metrics();
                (m.num_alive_tasks() as u64, m.global_queue_depth() as u64)
            })
            .unwrap_or_default();
        Some(ProcessUsage {
            cpu_percent,
            cpus: std::thread::available_parallelism()
                .map(|n| n.get() as u64)
                .unwrap_or(1),
            rss_bytes: kib(&status, "VmRSS:").unwrap_or(0) * 1024,
            memory_limit_bytes: memory_limit(),
            open_fds: std::fs::read_dir("/proc/self/fd")
                .map(|d| d.count() as u64)
                .unwrap_or(0),
            max_fds: parse_max_fds(&limits),
            threads,
            tasks,
            queue_depth,
        })
    }
}

/// User plus system CPU ticks, and threads, from `/proc/self/stat`. The
/// command name may hold spaces and parentheses, so fields are counted
/// from the last `)`.
fn parse_stat(stat: &str) -> Option<(u64, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the name: state is field 3, utime 14, stime 15, threads 20.
    let at = |n: usize| fields.get(n - 3)?.parse::<u64>().ok();
    Some((at(14)? + at(15)?, at(20)?))
}

fn kib(status: &str, key: &str) -> Option<u64> {
    status
        .lines()
        .find(|l| l.starts_with(key))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// The soft limit on open files.
fn parse_max_fds(limits: &str) -> Option<u64> {
    let line = limits.lines().find(|l| l.starts_with("Max open files"))?;
    line["Max open files".len()..]
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The cgroup's memory limit (v2, then v1), else the machine's memory.
fn memory_limit() -> Option<u64> {
    let read = |p: &str| {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
    };
    // An unlimited cgroup says `max` (v2) or a huge number (v1).
    let machine = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| kib(&m, "MemTotal:"))
        .map(|k| k * 1024);
    let cgroup = read("/sys/fs/cgroup/memory.max")
        .or_else(|| read("/sys/fs/cgroup/memory/memory.limit_in_bytes"));
    match (cgroup, machine) {
        (Some(c), Some(m)) if c < m => Some(c),
        (Some(c), None) => Some(c),
        (_, m) => m,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_is_read_past_a_name_with_spaces() {
        let stat = "1234 (fcp (call) mgr) S 1 1234 1234 0 -1 4194560 5000 0 0 0 \
                    250 50 0 0 20 0 17 0 100 2000000 3000 18446744073709551615";
        assert_eq!(parse_stat(stat), Some((300, 17)));
    }

    #[test]
    fn the_open_files_limit_is_the_soft_one() {
        let limits = "Limit                     Soft Limit           Hard Limit           Units\n\
                      Max open files            65536                1048576              files\n";
        assert_eq!(parse_max_fds(limits), Some(65536));
    }

    #[tokio::test]
    async fn this_process_is_measured() {
        let mut meter = ProcessMeter::default();
        let first = meter.measure().expect("/proc/self");
        assert!(first.rss_bytes > 0 && first.open_fds > 0 && first.threads > 0);
        assert!(first.max_fds.is_some() && first.memory_limit_bytes.is_some());
        // Busy for a while: the second reading says so.
        let until = Instant::now() + std::time::Duration::from_millis(300);
        let mut x = 0u64;
        while Instant::now() < until {
            x = x.wrapping_add(1);
        }
        std::hint::black_box(x);
        let second = meter.measure().unwrap();
        assert!(second.cpu_percent >= 20, "{second:?}");
    }
}
