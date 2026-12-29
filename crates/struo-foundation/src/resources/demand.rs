//! How much processor time other work wants, for work that gives way to it.

use std::time::Instant;

/// Measures processor demand between two calls of [`CpuDemand::sample`].
#[derive(Debug)]
pub struct CpuDemand {
    last: Option<(Instant, Times)>,
}

/// Seconds since the computer started, summed over its processors.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Times {
    /// Programs at normal or raised priority.
    normal: f64,
    /// Everything that ran, at any priority.
    ran: f64,
    /// Time a virtual machine wanted to run and its host gave to someone else.
    withheld: f64,
}

impl CpuDemand {
    #[must_use]
    pub fn new() -> Self {
        Self {
            last: Times::read().map(|times| (Instant::now(), times)),
        }
    }

    /// Processors that programs at normal priority wanted since the last call.
    /// A caller that lowered its own priority is not part of it. `None` where
    /// the system does not tell priorities apart.
    pub fn sample(&mut self) -> Option<f64> {
        let now = (Instant::now(), Times::read()?);
        let last = self.last.replace(now)?;
        let elapsed = now.0.duration_since(last.0).as_secs_f64();
        (elapsed > 0.0).then(|| now.1.wanted_since(&last.1) / elapsed)
    }
}

impl Default for CpuDemand {
    fn default() -> Self {
        Self::new()
    }
}

impl Times {
    /// A host that is short of processors slows everything down alike, so what
    /// a program got understates what it asked for by the withheld share.
    fn wanted_since(&self, last: &Self) -> f64 {
        let normal = (self.normal - last.normal).max(0.0);
        let ran = (self.ran - last.ran).max(0.0);
        let withheld = (self.withheld - last.withheld).max(0.0);
        if ran > 0.0 {
            normal * (ran + withheld) / ran
        } else {
            0.0
        }
    }

    fn read() -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        Self::parse(&std::fs::read_to_string("/proc/stat").ok()?)
    }

    fn parse(stat: &str) -> Option<Self> {
        /// The unit Linux reports processor time in, whatever its own clock.
        const TICKS_PER_SECOND: f64 = 100.0;
        let fields = stat
            .lines()
            .next()?
            .strip_prefix("cpu ")?
            .split_whitespace()
            .map(|field| field.parse::<f64>().map(|ticks| ticks / TICKS_PER_SECOND))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let [user, nice, system, _idle, _iowait, irq, softirq, steal, ..] = fields[..] else {
            return None;
        };
        // The kernel does not split system time by priority, so it only counts
        // towards what ran.
        Some(Self {
            normal: user,
            ran: user + nice + system + irq + softirq,
            withheld: steal,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Times;

    fn times(stat: &str) -> Times {
        Times::parse(stat).unwrap()
    }

    #[test]
    fn demand_leaves_out_low_priority_work_and_adds_what_the_host_withheld() {
        let before = times("cpu  1000 500 100 9000 0 0 0 0 0 0\ncpu0 1 2 3\n");
        let low_priority = times("cpu  1000 900 100 9000 0 0 0 300 0 0\n");
        assert!(low_priority.wanted_since(&before).abs() < 1e-9);

        // One second of normal work next to three of low priority, while the
        // host withheld as much as it gave.
        let contended = times("cpu  1100 800 100 9000 0 0 0 400 0 0\n");
        assert!((contended.wanted_since(&before) - 2.0).abs() < 1e-9);
    }
}
