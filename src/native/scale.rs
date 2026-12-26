// The 64-bit product covers ordinary macOS uptime. Keep the full product when
// it would overflow, so every timestamp rounds down exactly as before.
#[inline(always)]
pub fn nanoseconds(ticks: u64, numerator: u64, denominator: u64) -> u64 {
    match ticks.checked_mul(numerator) {
        Some(product) => product / denominator,
        None => (u128::from(ticks) * u128::from(numerator) / u128::from(denominator)) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_wide_conversion_at_boundaries() {
        for (n, d) in [
            (1, 1),
            (125, 3),
            (1_000_000_000, 10_000_000),
            (12_345, 67_890),
        ] {
            let bound = u64::MAX / n;
            for t in [
                0,
                1,
                2,
                3,
                1023,
                bound - 1,
                bound,
                bound.saturating_add(1),
                u64::MAX,
            ] {
                let expected = (u128::from(t) * u128::from(n) / u128::from(d)) as u64;
                assert_eq!(nanoseconds(t, n, d), expected);
            }
        }
    }
}
