//! Deterministic disjoint binary64 domain partitioning. Bounds are finite;
//! numerical zero (either sign) belongs to one region, not two.
use super::Interval;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DomainSplit {
    /// Index in the request's available input ABI.
    pub axis: usize,
    /// Left child owns all values <= threshold. Right starts at next_up.
    pub threshold: f64,
}

fn bisect(interval: Interval) -> Option<(Interval, Interval)> {
    let (lo, hi) = (interval.min(), interval.max());
    if lo == hi {
        return None;
    }
    let width = hi - lo;
    let midpoint = if width.is_finite() {
        lo + width * 0.5
    } else {
        lo * 0.5 + hi * 0.5
    };
    // Midpoint can round to the upper endpoint (adjacent floats), or to
    // either endpoint at subnormal precision. Always make strict progress.
    let cut = if midpoint >= hi { lo } else { midpoint.max(lo) };
    Some((
        Interval::new(lo, cut).expect("finite lower child"),
        Interval::new(cut.next_up(), hi).expect("next representable upper child"),
    ))
}

/// Explicit split-axis order, cycled by tree depth; singleton axes skipped.
/// No comparison of magnitudes across unlike nominal units.
fn split_domain(
    domain: &[Interval],
    axes: &[usize],
    depth: usize,
) -> Option<(DomainSplit, Vec<Interval>, Vec<Interval>)> {
    for offset in 0..axes.len() {
        let axis = axes[(depth + offset) % axes.len()];
        if let Some((lower, upper)) = bisect(domain[axis]) {
            let mut left = domain.to_vec();
            let mut right = domain.to_vec();
            left[axis] = lower;
            right[axis] = upper;
            return Some((
                DomainSplit {
                    axis,
                    threshold: lower.max(),
                },
                left,
                right,
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interval(lo: f64, hi: f64) -> Interval {
        Interval::new(lo, hi).unwrap()
    }
    #[test]
    fn exact_cover_at_extremes_adjacent_and_signed_zero() {
        let tiny = f64::from_bits(1);
        for (lo, hi) in [
            (-f64::MAX, f64::MAX),
            (-f64::MAX, -f64::MAX.next_down()),
            (-tiny, tiny),
            (-tiny, 0.0),
            (-0.0, tiny),
            (0.0, tiny),
            (1.0, 1.0f64.next_up()),
            (-1.0, -1.0f64.next_up()),
            (f64::MAX.next_down(), f64::MAX),
        ] {
            let (lo, hi) = (lo.min(hi), lo.max(hi));
            if lo == hi {
                continue;
            }
            let (left, right) = bisect(interval(lo, hi)).unwrap();
            assert_eq!(left.min(), lo);
            assert_eq!(right.max(), hi);
            assert_eq!(left.max().next_up(), right.min());
            assert!(left.max() < right.min());
            for value in [lo, hi, left.max(), right.min(), -0.0, 0.0] {
                assert_eq!(
                    usize::from(left.contains(value)) + usize::from(right.contains(value)),
                    usize::from(interval(lo, hi).contains(value))
                );
            }
        }
        assert!(bisect(interval(-0.0, 0.0)).is_none());
    }
    #[test]
    fn sampled_bit_patterns_always_split_without_gap() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            f64::from_bits(seed)
        };
        for _ in 0..8192 {
            let (a, b) = (next(), next());
            if !a.is_finite() || !b.is_finite() || a == b {
                continue;
            }
            let root = interval(a.min(b), a.max(b));
            let (left, right) = bisect(root).unwrap();
            for x in [a, b, next(), left.max(), right.min()] {
                assert_eq!(
                    usize::from(left.contains(x)) + usize::from(right.contains(x)),
                    usize::from(root.contains(x))
                );
            }
            assert_eq!(left.max().next_up(), right.min());
        }
    }
    #[test]
    fn axes_cycle_without_splitting_singletons() {
        let root = [
            interval(0.0, 0.0),
            interval(-1.0, 1.0),
            interval(10.0, 20.0),
        ];
        let (split, left, right) = split_domain(&root, &[0, 2, 1], 0).unwrap();
        assert_eq!(
            split,
            DomainSplit {
                axis: 2,
                threshold: 15.0
            }
        );
        assert_eq!(left[1], root[1]);
        assert_eq!(right[0], root[0]);
        assert_eq!(split_domain(&root, &[0, 2, 1], 2).unwrap().0.axis, 1);
        assert!(split_domain(&root, &[], 0).is_none());
        assert!(split_domain(&root, &[0], 0).is_none());
    }
}
