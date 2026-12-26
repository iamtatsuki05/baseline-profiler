//! Fixed-point conversion shared by the replay and the research-only probe.
pub const FRACTION: u32 = 48;

#[derive(Clone, Copy)]
pub struct Anchor {
    pub tick: u64,
    pub ns: u64,
}

#[derive(Clone, Copy)]
pub struct Fit {
    pub base: Anchor,
    pub scale: u64,
}

impl Fit {
    pub fn between(first: Anchor, last: Anchor) -> Option<Self> {
        let dt = last.tick.checked_sub(first.tick)?;
        let ns = last.ns.checked_sub(first.ns)?;
        if dt == 0 || ns == 0 {
            return None;
        }
        let ratio = ((u128::from(ns) << FRACTION) + u128::from(dt / 2)) / u128::from(dt);
        let scale = u64::try_from(ratio).ok()?;
        (scale != 0).then_some(Self { base: last, scale })
    }

    pub fn at(self, tick: u64) -> Option<u64> {
        let distance = u128::from(tick.abs_diff(self.base.tick)) * u128::from(self.scale);
        let ns = u64::try_from(distance.checked_add(1 << (FRACTION - 1))? >> FRACTION).ok()?;
        if tick >= self.base.tick {
            self.base.ns.checked_add(ns)
        } else {
            self.base.ns.checked_sub(ns)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_and_extrapolation_keep_large_absolute_ticks() {
        let origin = 1 << 60;
        let first = Anchor {
            tick: origin,
            ns: 1000,
        };
        let last = Anchor {
            tick: origin + 300,
            ns: 1100,
        };
        let f = Fit::between(first, last).unwrap();
        assert_eq!(f.at(first.tick), Some(first.ns));
        assert_eq!(f.at(last.tick), Some(last.ns));
        assert_eq!(f.at(origin + 150), Some(1050));
        assert_eq!(f.at(origin + 450), Some(1150));
        assert_eq!(f.at(0), None);
        assert!(Fit::between(last, first).is_none());
        assert!(Fit::between(last, last).is_none());
    }
}
