//! Standalone replay for the three fixed reader revisions in replay.sh.
use std::{
    env,
    fs::File,
    hint::black_box,
    io::{Read, Seek},
    time::Instant,
};

trait Runner {
    fn ingest(&mut self, data: &[u8]);
    fn snapshot(&self) -> (u64, Vec<(u64, u64, u64)>);
    fn finish(&mut self);
}

macro_rules! reader {
    ($name:ident, $file:literal, $parent:ident: $root:expr, $decode:expr) => {
        mod $name {
            include!($file);

            impl super::Runner for Timeline {
                fn ingest(&mut self, data: &[u8]) {
                    for row in data.chunks_exact(24) {
                        let number = |i| u64::from_le_bytes(row[i..i + 8].try_into().unwrap());
                        let (id, start, own) = (number(0), number(8), number(16));
                        self.push(Call {
                            id,
                            start,
                            own,
                            // Selection reads only id, start and own. No code addresses or source
                            // text are needed for this experiment.
                            $parent: $root,
                            pc: id.checked_add(1).expect("invalid entry ID"),
                            thread: (id % 5 + 1) as usize,
                            elapsed: Some(own),
                        });
                    }
                }
                fn snapshot(&self) -> (u64, Vec<(u64, u64, u64)>) {
                    let decode: fn(&Call) -> Option<u64> = $decode;
                    let items = self.calls.iter().map(|c| {
                        assert_eq!(decode(c), None);
                        assert_eq!(c.pc, c.id + 1);
                        assert_eq!(c.thread, (c.id % 5 + 1) as usize);
                        assert_eq!(c.elapsed, Some(c.own));
                        (c.id, c.start, c.own)
                    });
                    (self.stride, items.collect())
                }
                fn finish(&mut self) {
                    // into_calls consumes the timeline. Finalize the stride while
                    // the state is still available to the comparison.
                    let mut old = std::mem::replace(self, Timeline::new(20_000));
                    old.compact();
                    self.stride = old.stride;
                    self.calls = std::hint::black_box(old.into_calls());
                }
            }
            pub fn new() -> Box<dyn super::Runner> {
                Box::new(Timeline::new(20_000))
            }
        }
    };
}

reader!(ordered, "ordered.rs", parent: None, |c| c.parent);
reader!(edges, "edges.rs", parent: None, |c| c.parent);
reader!(small, "small.rs", parent_gap: 0, Call::parent);

fn check(states: &[Box<dyn Runner>; 3]) {
    let first = states[0].snapshot();
    for other in &states[1..] {
        assert!(
            other.snapshot() == first,
            "different stride or retained calls"
        );
    }
}

fn main() {
    let files: Vec<_> = env::args_os().skip(1).collect();
    assert_eq!(
        files.len(),
        2,
        "expected the Tokio and dependency input paths"
    );
    println!("input,round,mode,n,selected,work_ns,final_stride");
    for (label, path) in ["tokio", "deps"].into_iter().zip(files) {
        let mut input = File::open(path).unwrap();
        let n = usize::try_from(input.metadata().unwrap().len()).unwrap();
        assert!(n != 0 && n.is_multiple_of(24), "invalid stream length");
        let mut buf = vec![0; 24 * 131072];
        for pass in -1i32..12 {
            input.rewind().unwrap();
            let mut order = [0, 1, 2];
            order.rotate_left(pass.rem_euclid(3) as usize);
            if pass.div_euclid(3).rem_euclid(2) == 1 {
                order.reverse();
            }
            let mut states = [ordered::new(), edges::new(), small::new()];
            let mut totals = [0u128; 3];
            let mut remaining = n;
            while remaining > 0 {
                let size = remaining.min(buf.len());
                input.read_exact(&mut buf[..size]).unwrap();
                for m in order {
                    let begin = Instant::now();
                    states[m].ingest(black_box(&buf[..size]));
                    totals[m] += begin.elapsed().as_nanos();
                }
                check(&states);
                remaining -= size;
            }
            for m in order {
                let begin = Instant::now();
                states[m].finish();
                totals[m] += begin.elapsed().as_nanos();
            }
            check(&states);
            if pass >= 0 {
                let (stride, retained) = states[0].snapshot();
                let kept = retained.len();
                for m in order {
                    println!(
                        "{label},{pass},{},{},{kept},{},{stride}",
                        ["ordered", "edges", "small"][m],
                        n / 24,
                        totals[m]
                    );
                }
            }
        }
    }
}
