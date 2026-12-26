//! Compare conversion policies on identical, held-out boundary readings.
mod fit;

use super::{bracket, cpus, now, pin};
use fit::{Anchor, Fit};
use std::{collections::BTreeSet, hint::black_box, thread, time::Duration};

const LEAD: usize = 1000;
const N: usize = 30_000;
const STEP: u64 = 1_000_000;
const BASELINE: usize = 200;
const PERIODS: [usize; 4] = [1, 10, 100, 1000];

#[derive(Clone, Copy)]
struct Reading {
    cpu: usize,
    tick: u64,
    lo: u64,
    hi: u64,
}

impl Reading {
    fn take(cpu: usize, expected_aux: u32) -> Self {
        let (lo, tick, hi, aux) = bracket();
        assert_eq!(aux, expected_aux, "CPU changed during a pinned reading");
        assert!(lo <= hi);
        Self { cpu, tick, lo, hi }
    }

    fn midpoint(self) -> Anchor {
        Anchor {
            tick: self.tick,
            ns: self.lo + (self.hi - self.lo) / 2,
        }
    }
}

fn wait_until(deadline: u64) {
    if let Some(ns) = deadline.checked_sub(now()) {
        thread::sleep(Duration::from_nanos(ns));
    }
}

struct Data {
    anchors: Vec<Vec<Reading>>,
    // Entry and return on one CPU, then entry and return across a CPU switch.
    checks: Vec<[Reading; 4]>,
}

fn collect() -> Data {
    let mask = cpus();
    let aux: Vec<_> = mask
        .iter()
        .map(|&cpu| {
            pin(cpu);
            super::counter().1
        })
        .collect();
    assert_eq!(
        aux.iter().collect::<BTreeSet<_>>().len(),
        mask.len(),
        "ambiguous AUX mapping"
    );
    eprintln!("affinity: {mask:?}, AUX: {aux:?}");
    let mut anchors = vec![Vec::with_capacity(LEAD + N + 1); mask.len()];
    let mut checks = Vec::with_capacity(N);
    let mut deadline = now();
    for i in 0..=LEAD + N {
        wait_until(deadline);
        let begin = now();
        for (index, values) in anchors.iter_mut().enumerate() {
            pin(mask[index]);
            let sample = (0..16)
                .map(|_| Reading::take(index, aux[index]))
                .min_by_key(|r| r.hi - r.lo)
                .unwrap();
            values.push(sample);
        }
        if (LEAD..LEAD + N).contains(&i) {
            // Sampling at several phases avoids always checking immediately after a refresh.
            wait_until(begin + [250_000, 500_000, 750_000][i % 3]);
            // Rotate the starting CPU at the coarsest update interval too.
            // Otherwise each 1,000th sample would use the same CPU.
            let a = (i + i / 1000) % mask.len();
            let b = (a + 1) % mask.len();
            pin(mask[a]);
            let read = |idx: usize| Reading::take(idx, aux[idx]);
            let enter = read(a);
            black_box((i..i + 256).map(black_box).sum::<usize>());
            let leave = read(a);
            let start = read(a);
            pin(mask[b]);
            checks.push([enter, leave, start, read(b)]);
        }
        // Skip missed deadlines instead of taking a burst of catch-up samples.
        deadline = (deadline + STEP).max(now());
    }
    Data { anchors, checks }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Method {
    Fixed,
    Rebase,
    Rolling,
    Interpolate,
}

struct Policy {
    method: Method,
    local: bool,
    period: usize,
}

impl Policy {
    fn line(&self, records: &[Reading], epoch: usize) -> Fit {
        let sample = |k: usize| records[k].midpoint();
        let init = || Fit::between(sample(LEAD - BASELINE), sample(LEAD)).unwrap();
        let i = LEAD + (epoch - LEAD) / self.period * self.period;
        match self.method {
            Method::Fixed => init(),
            Method::Rebase => Fit {
                base: sample(i),
                ..init()
            },
            Method::Rolling => {
                Fit::between(sample(i - self.period.max(BASELINE)), sample(i)).unwrap()
            }
            // Only this method has access to an anchor from the future.
            Method::Interpolate => Fit::between(sample(i), sample(i + self.period)).unwrap(),
        }
    }
}

#[derive(Default)]
struct Gaps {
    widths: Vec<u64>,
    gaps: Vec<u64>,
    reversed: usize,
}

impl Gaps {
    fn push(&mut self, estimate: i128, low: u64, high: u64) {
        self.widths.push(high - low);
        let gap = (i128::from(low) - estimate)
            .max(estimate - i128::from(high))
            .max(0);
        self.gaps.push(u64::try_from(gap).unwrap());
        self.reversed += usize::from(estimate < 0);
    }
    fn interval(&mut self, a: Reading, b: Reading, x: u64, y: u64) {
        assert!(a.hi <= b.lo);
        self.push(i128::from(y) - i128::from(x), b.lo - a.hi, b.hi - a.lo);
    }
    fn print(mut self, policy: &Policy, kind: &str, timing: [u64; 3]) {
        self.widths.sort_unstable();
        self.gaps.sort_unstable();
        let quantile = |v: &[u64], p: usize| v[(p * v.len()).div_ceil(100) - 1];
        let outside = self.gaps.len() - self.gaps.partition_point(|&x| x == 0);
        let scope = if policy.local { "cpu" } else { "global" };
        let period = if policy.method == Method::Fixed {
            0
        } else {
            policy.period
        };
        let [p50, p99, max] = timing;
        println!(
            "{:?},{scope},{period},{kind},{},{outside},{},{},{},{},{},{},{},{p50},{p99},{max}",
            policy.method,
            self.gaps.len(),
            self.reversed,
            quantile(&self.widths, 50),
            quantile(&self.widths, 99),
            quantile(&self.gaps, 50),
            quantile(&self.gaps, 95),
            quantile(&self.gaps, 99),
            self.gaps.last().unwrap()
        );
    }
}

fn score(data: &Data, policy: Policy) {
    let mut boundaries = Gaps::default();
    let mut same = Gaps::default();
    let mut moving = Gaps::default();
    let mut across = Gaps::default();
    let mut updates: Vec<Gaps> = (0..data.anchors.len()).map(|_| Gaps::default()).collect();
    let mut previous = None;
    let scope = if policy.local { data.anchors.len() } else { 1 };
    let timing = if policy.method == Method::Fixed {
        [0; 3]
    } else {
        let mut intervals = Vec::new();
        for cpu in &data.anchors[..scope] {
            let mut prev = cpu[LEAD].midpoint().ns;
            for a in cpu[LEAD + policy.period..].iter().step_by(policy.period) {
                let next = a.midpoint().ns;
                intervals.push(next - prev);
                prev = next;
            }
        }
        intervals.sort_unstable();
        let n = intervals.len();
        [
            intervals[n.div_ceil(2) - 1],
            intervals[(99 * n).div_ceil(100) - 1],
            intervals[n - 1],
        ]
    };
    for (j, readings) in data.checks.iter().enumerate() {
        let epoch = LEAD + j;
        let [w, x, y, z] = readings.map(|r| {
            let cpu = if policy.local { r.cpu } else { 0 };
            let estimate = policy.line(&data.anchors[cpu], epoch).at(r.tick).unwrap();
            boundaries.push(i128::from(estimate), r.lo, r.hi);
            estimate
        });
        same.interval(readings[0], readings[1], w, x);
        moving.interval(readings[2], readings[3], y, z);
        if let Some((a, t)) = previous {
            across.interval(a, readings[0], t, w);
            if policy.method != Method::Fixed && j.is_multiple_of(policy.period) {
                updates[readings[0].cpu].interval(a, readings[0], t, w);
            }
        }
        previous = Some((readings[3], z));
    }
    boundaries.print(&policy, "point", timing);
    same.print(&policy, "same", timing);
    moving.print(&policy, "switch", timing);
    across.print(&policy, "between", timing);
    for (cpu, events) in updates.into_iter().enumerate() {
        if !events.gaps.is_empty() {
            events.print(&policy, &format!("update_to_{cpu}"), timing);
        }
    }
}

pub(super) fn run() {
    let data = collect();
    for (cpu, anchors) in data.anchors.iter().enumerate() {
        let mut spacing: Vec<u64> = anchors.windows(2).map(|w| w[1].lo - w[0].lo).collect();
        spacing.sort_unstable();
        eprintln!(
            "index={cpu} step_ns p50={} p99={} max={}",
            spacing[spacing.len() / 2],
            spacing[spacing.len() * 99 / 100],
            spacing.last().unwrap()
        );
    }
    println!(
        "method,scope,period_samples,kind,n,outside,reversed,width_p50_ns,width_p99_ns,gap_p50_ns,gap_p95_ns,gap_p99_ns,gap_max_ns,period_p50_ns,period_p99_ns,period_max_ns"
    );
    for local in [false, true] {
        score(
            &data,
            Policy {
                method: Method::Fixed,
                local,
                period: 1,
            },
        );
        for period in PERIODS {
            for method in [Method::Rebase, Method::Rolling, Method::Interpolate] {
                score(
                    &data,
                    Policy {
                        method,
                        local,
                        period,
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(i: usize) -> Reading {
        let tick = 10_000 + i as u64 * 3;
        Reading {
            cpu: 0,
            tick,
            lo: tick / 3,
            hi: tick / 3 + 2,
        }
    }

    #[test]
    fn rolling_does_not_fit_against_future_readings() {
        let mut anchors: Vec<_> = (0..=LEAD + 20).map(sample).collect();
        let policy = Policy {
            method: Method::Rolling,
            local: true,
            period: 10,
        };
        let timestamp = anchors[LEAD + 9].tick;
        let predicted = policy.line(&anchors, LEAD + 9).at(timestamp);
        anchors[LEAD + 10].lo += 200;
        anchors[LEAD + 10].hi += 200;
        assert_eq!(policy.line(&anchors, LEAD + 9).at(timestamp), predicted);
        let offline = Policy {
            method: Method::Interpolate,
            ..policy
        };
        assert_ne!(offline.line(&anchors, LEAD + 9).at(timestamp), predicted);
    }

    #[test]
    fn reversed_intervals_are_counted_instead_of_clipped() {
        let mut g = Gaps::default();
        let mut a = sample(0);
        a.lo = 101;
        a.hi = 104;
        let mut b = sample(1);
        b.lo = 109;
        b.hi = 112;
        g.interval(a, b, 107, 106);
        g.interval(a, b, 103, 108);
        g.interval(a, b, 102, 114);
        assert_eq!(g.reversed, 1);
        assert_eq!(g.gaps, [6, 0, 1]);
    }
}
