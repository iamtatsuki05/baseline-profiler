//! Standalone x86-64 Linux diagnostic. None of these TSC estimates enter a trace.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("This diagnostic requires Linux x86-64");

mod periodic;

use std::{
    arch::x86_64::{__cpuid, __rdtscp, _mm_lfence, _rdtsc},
    collections::BTreeMap,
    hint::black_box,
    mem::{MaybeUninit, size_of_val},
    thread,
    time::{Duration, Instant},
};

const CLOCK_MONOTONIC: i32 = 1;
const READS: usize = 2_000_000;
const SAMPLES: usize = 30_000;

unsafe extern "C" {
    fn clock_gettime(clock: i32, ts: *mut [i64; 2]) -> i32;
    fn sched_getaffinity(pid: i32, len: usize, cpus: *mut u64) -> i32;
    fn sched_setaffinity(pid: i32, len: usize, cpus: *const u64) -> i32;
}

#[inline(always)]
fn now() -> u64 {
    let mut ts = MaybeUninit::uninit();
    // Linux x86-64 fills both signed fields on success.
    assert_eq!(
        unsafe { clock_gettime(CLOCK_MONOTONIC, ts.as_mut_ptr()) },
        0
    );
    let [s, n] = unsafe { ts.assume_init() };
    s as u64 * 1_000_000_000 + n as u64
}

#[inline(always)]
fn counter() -> (u64, u32) {
    let mut aux = 0;
    // The executable checks both CPUID flags before reading the counter.
    let cycles = unsafe { __rdtscp(&mut aux) };
    (cycles, aux)
}

fn duration(f: impl Fn() -> u64) -> u128 {
    let start = Instant::now();
    for _ in 0..READS {
        black_box(f());
    }
    start.elapsed().as_nanos()
}

fn throughput() {
    println!("round,monotonic_ns,rdtsc_ns,rdtscp_ns");
    for i in 0..16 {
        let mut times = [0; 3];
        for k in 0..3 {
            let j = if i % 2 == 0 {
                (i + k) % 3
            } else {
                (i + 2 - k) % 3
            };
            times[j] = match j {
                0 => duration(now),
                1 => duration(|| unsafe { _rdtsc() }),
                _ => duration(|| {
                    let (cycles, aux) = counter();
                    black_box(aux);
                    cycles
                }),
            };
        }
        if i > 0 {
            println!("{i},{},{},{}", times[0], times[1], times[2]);
        }
    }
}

fn bracket() -> (u64, u64, u64, u32) {
    let before = now();
    let (cycles, aux) = counter();
    // RDTSCP orders earlier loads. Keep the second clock read after it.
    unsafe { _mm_lfence() };
    (before, cycles, now(), aux)
}

fn pin(cpu: usize) {
    let mut mask = [0u64; 16];
    mask[cpu / 64] = 1 << (cpu % 64);
    assert_eq!(
        unsafe { sched_setaffinity(0, size_of_val(&mask), mask.as_ptr()) },
        0
    );
}

fn cpus() -> Vec<usize> {
    let mut mask = [0u64; 16];
    assert_eq!(
        unsafe { sched_getaffinity(0, size_of_val(&mask), mask.as_mut_ptr()) },
        0
    );
    let cpus: Vec<_> = (0..1024)
        .filter(|i| mask[i / 64] & (1 << (i % 64)) != 0)
        .collect();
    assert!(cpus.len() > 1, "allocate at least two logical CPUs");
    cpus
}

fn calibration() {
    let cpus = cpus();
    // This standalone process only pins itself to CPUs already in its mask.
    pin(cpus[0]);
    let best = || {
        (0..128)
            .map(|_| bracket())
            .min_by_key(|(a, _, b, _)| b - a)
            .unwrap()
    };
    let (lo0, t0, hi0, _) = best();
    thread::sleep(Duration::from_millis(200));
    let (lo1, t1, hi1, _) = best();
    let n0 = lo0 + (hi0 - lo0) / 2;
    let n1 = lo1 + (hi1 - lo1) / 2;
    assert!(n1 > n0 && t1 > t0);
    let mut stats = BTreeMap::new();
    for i in 0..SAMPLES {
        let cpu = cpus[i % cpus.len()];
        pin(cpu);
        let (lo, cycles, hi, aux) = bracket();
        let delta =
            (i128::from(cycles) - i128::from(t0)) * i128::from(n1 - n0) / i128::from(t1 - t0);
        let prediction = i128::from(n0) + delta;
        let gap = (i128::from(lo) - prediction)
            .max(prediction - i128::from(hi))
            .max(0);
        let row = stats.entry((cpu, aux)).or_insert((0, 0, 0));
        row.0 += 1;
        row.1 += usize::from(gap > 0);
        row.2 = row.2.max(gap);
        thread::sleep(Duration::from_millis(1));
    }
    println!("cpu,aux,samples,outside,largest_gap_ns,calibration_ns,width0_ns,width1_ns");
    for ((cpu, aux), (samples, outside, gap)) in stats {
        println!(
            "{cpu},{aux},{samples},{outside},{gap},{},{},{}",
            n1 - n0,
            hi0 - lo0,
            hi1 - lo1
        );
    }
}

fn main() {
    assert!(__cpuid(0x80000000).eax >= 0x80000001);
    assert_ne!(__cpuid(1).edx & (1 << 4), 0);
    assert_ne!(__cpuid(0x80000001).edx & (1 << 27), 0);
    match std::env::args().nth(1).as_deref() {
        Some("throughput") => throughput(),
        Some("calibration") => calibration(),
        Some("periodic") => periodic::run(),
        _ => panic!("usage: clock throughput|calibration|periodic"),
    }
}
