use super::{
    Result,
    collect::Channel,
    fit::{Anchor, Fit},
};
use std::arch::x86_64::{__cpuid, __rdtscp, _mm_lfence};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
const PERIOD: Duration = Duration::from_millis(10);
const WINDOW: usize = 20;

fn ns(clock: libc::clockid_t) -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(unsafe { libc::clock_gettime(clock, &mut t) }, 0);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

fn anchor() -> (u32, Anchor) {
    let mut best = (u64::MAX, 0, Anchor { tick: 0, ns: 0 });
    for _ in 0..16 {
        let mut aux = 0;
        let lo = ns(libc::CLOCK_MONOTONIC);
        let tick = unsafe { __rdtscp(&mut aux) };
        unsafe { _mm_lfence() };
        let hi = ns(libc::CLOCK_MONOTONIC);
        if hi - lo < best.0 {
            best = (
                hi - lo,
                aux,
                Anchor {
                    tick,
                    ns: lo + (hi - lo) / 2,
                },
            );
        }
    }
    (best.1, best.2)
}

struct Cpu {
    mask: libc::cpu_set_t,
    aux: Option<u32>,
    samples: VecDeque<Anchor>,
}

fn worker(
    q: Arc<Channel>,
    ready: mpsc::Sender<()>,
    stop: mpsc::Receiver<()>,
    seed: usize,
) -> std::result::Result<(), String> {
    let start = Instant::now();
    let cpu_start = ns(libc::CLOCK_THREAD_CPUTIME_ID);
    let mut allowed = unsafe { std::mem::zeroed::<libc::cpu_set_t>() };
    let size = std::mem::size_of_val(&allowed);
    if unsafe { libc::sched_getaffinity(0, size, &mut allowed) } != 0 {
        return Err("cannot read affinity".into());
    }
    let mut cpus = Vec::new();
    for index in 0..libc::CPU_SETSIZE as usize {
        if unsafe { libc::CPU_ISSET(index, &allowed) } {
            let mut mask = unsafe { std::mem::zeroed::<libc::cpu_set_t>() };
            unsafe {
                libc::CPU_SET(index, &mut mask);
            }
            cpus.push(Cpu {
                mask,
                aux: None,
                samples: VecDeque::with_capacity(WINDOW),
            });
        }
    }
    if cpus.is_empty() {
        return Err("no CPU to calibrate".into());
    }
    let mut ids = BTreeSet::new();
    let mut next = start;
    let mut commits = Vec::new();
    let mut steps = Vec::new();
    let mut prior = vec![None::<Fit>; cpus.len()];
    let mut n = 0;
    let mut cpu_after_init = 0;
    loop {
        for (idx, c) in cpus.iter_mut().enumerate() {
            if unsafe { libc::sched_setaffinity(0, size, &c.mask) } != 0 {
                return Err("cannot pin calibrator".into());
            }
            if n == 0
                && (__cpuid(0x80000000).eax < 0x80000001
                    || __cpuid(0x80000001).edx & (1 << 27) == 0)
            {
                return Err("RDTSCP not supported".into());
            }
            let (aux, a) = anchor();
            if n == 0 {
                if !ids.insert(aux) {
                    return Err("ambiguous AUX mapping".into());
                }
                c.aux = Some(aux);
            }
            if Some(aux) != c.aux {
                return Err("AUX changed".into());
            }
            if n >= seed {
                let old = *c.samples.front().ok_or("missing calibration history")?;
                let fit = Fit::between(old, a).ok_or("invalid clock anchor")?;
                if let Some(last) = prior[idx] {
                    let projected = last.at(a.tick).ok_or("projection out of range")?;
                    steps.push(i128::from(fit.base.ns) - i128::from(projected));
                }
                prior[idx] = Some(fit);
                q.log().bank.publish(aux, fit)?;
            }
            if n >= WINDOW {
                c.samples.pop_front();
            }
            c.samples.push_back(a);
        }
        if n >= seed {
            let before = ns(libc::CLOCK_MONOTONIC);
            q.log().bank.commit();
            let after = ns(libc::CLOCK_MONOTONIC);
            if n > seed {
                commits.push((before, after));
            }
            if q.log().bank.stamp().is_none() {
                return Err("invalid calibration on publishing CPU".into());
            }
        }
        if n == seed {
            eprintln!(
                "study TSC init_ns={} cpus={}",
                start.elapsed().as_nanos(),
                cpus.len()
            );
            cpu_after_init = ns(libc::CLOCK_THREAD_CPUTIME_ID);
            ready.send(()).map_err(|_| "runner stopped")?;
        }
        n += 1;
        next = (next + PERIOD).max(Instant::now());
        match stop.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => break,
        }
    }
    let cpu_end = ns(libc::CLOCK_THREAD_CPUTIME_ID);
    eprintln!(
        "study TSC refreshes={} calibration_cpu_ns={} refresh_cpu_ns={}",
        commits.len(),
        cpu_end - cpu_start,
        cpu_end.saturating_sub(cpu_after_init)
    );
    for (begin, end) in commits {
        eprintln!("study publish {begin} {end}");
    }
    let backwards = steps.iter().filter(|&&x| x < 0).count();
    let jump = steps.iter().map(|x| x.abs()).max().unwrap_or(0);
    eprintln!(
        "study TSC changes={} negative_corrections={backwards} largest_correction_ns={jump}",
        steps.len()
    );
    Ok(())
}

pub struct Service {
    stop: mpsc::Sender<()>,
    handle: thread::JoinHandle<std::result::Result<(), String>>,
}
impl Service {
    pub fn start(channel: Arc<Channel>) -> Result<Self> {
        let (ready, rx) = mpsc::channel();
        let (tx, stop) = mpsc::channel();
        let seed = match std::env::var("PROF_STUDY_INIT_MS")?.as_str() {
            "10" => 1,
            "200" => WINDOW,
            _ => return Err("PROF_STUDY_INIT_MS must be 10 or 200".into()),
        };
        let handle = thread::spawn(move || worker(channel, ready, stop, seed));
        if rx.recv().is_err() {
            handle.join().map_err(|_| "worker panicked")??;
            return Err("no calibration".into());
        }
        Ok(Self { stop: tx, handle })
    }
    pub fn finish(self) -> Result<()> {
        let _ = self.stop.send(());
        self.handle.join().map_err(|_| "worker panicked")??;
        Ok(())
    }
}
