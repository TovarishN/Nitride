//! Bounded sparse affine enclosures of *rounded* binary64 values.
//! An atom denotes one immutable finite computed value, not an independent
//! random variable. Equal atom IDs denote the same value. Coefficients are
//! exact small integers; all real residual arithmetic is outward rounded.
//! Unsupported operations/overflow/capacity loss re-anchor at an opaque atom.
use super::{Interval, UnknownReason, transfer};
use crate::numeric::Intrinsic;

const MAX_ATOMS: usize = 4;
#[derive(Clone, Copy, Debug)]
struct Atom {
    id: usize,
    coefficient: i32,
    bound: Interval,
}
#[derive(Clone, Copy, Debug)]
struct Affine {
    atoms: [Option<Atom>; MAX_ATOMS],
    residual: Interval,
}

fn point(x: f64) -> Interval {
    Interval::singleton(x).expect("finite point")
}
fn negate(x: Interval) -> Interval {
    Interval {
        min: -x.max,
        max: -x.min,
    }
}
fn zero(x: Interval) -> bool {
    x.min == 0.0 && x.max == 0.0
}
// These enclose REAL arithmetic, unlike transfer which encloses rounded
// arithmetic. One adjacent float in either direction safely encloses exact
// real endpoints, including underflow. Overflow drops the affine fact.
fn real_add(a: Interval, b: Interval) -> Option<Interval> {
    if zero(a) {
        return Some(b);
    }
    if zero(b) {
        return Some(a);
    }
    Interval::new((a.min + b.min).next_down(), (a.max + b.max).next_up())
}
fn real_scale(x: Interval, n: i32) -> Option<Interval> {
    match n {
        0 => Some(point(0.0)),
        1 => Some(x),
        -1 => Some(negate(x)),
        _ if zero(x) => Some(x),
        _ => {
            let a = x.min * f64::from(n);
            let b = x.max * f64::from(n);
            Interval::new(a.min(b).next_down(), a.max(b).next_up())
        }
    }
}
impl Affine {
    fn atom(id: usize, bound: Interval) -> Self {
        let mut atoms = [None; MAX_ATOMS];
        let residual = if bound.min == bound.max {
            bound
        } else {
            atoms[0] = Some(Atom {
                id,
                coefficient: 1,
                bound,
            });
            point(0.0)
        };
        Self { atoms, residual }
    }
    fn scale(mut self, n: i32) -> Option<Self> {
        self.residual = real_scale(self.residual, n)?;
        for atom in &mut self.atoms {
            if let Some(a) = atom {
                a.coefficient = a.coefficient.checked_mul(n)?;
                if a.coefficient == 0 {
                    *atom = None;
                }
            }
        }
        Some(self)
    }
    fn combine(mut self, other: Self, sign: i32) -> Option<Self> {
        let other = other.scale(sign)?;
        self.residual = real_add(self.residual, other.residual)?;
        // Cancel all common atoms before checking capacity for new ones.
        // Match by identity, not by interval equality. Order follows the DAG
        // operands, independent of the numerical IDs assigned by lowering.
        let mut pending = other.atoms;
        for rhs in &mut pending {
            let Some(b) = *rhs else { continue };
            if let Some(existing) = self
                .atoms
                .iter_mut()
                .find(|a| a.is_some_and(|a| a.id == b.id))
            {
                let mut a = existing.unwrap();
                a.coefficient = a.coefficient.checked_add(b.coefficient)?;
                *existing = (a.coefficient != 0).then_some(a);
                *rhs = None;
            }
        }
        for b in pending.into_iter().flatten() {
            *self.atoms.iter_mut().find(|a| a.is_none())? = Some(b);
        }
        Some(self)
    }
    fn rounded(mut self, rounded: Interval) -> Option<Self> {
        // For a finite rounded result r, |real-r| is at most one full
        // adjacent spacing at |r| (including subnormals). The spacing is
        // exactly representable. At MAX, next_up is infinite: discard.
        let magnitude = rounded.min.abs().max(rounded.max.abs());
        let error = magnitude.next_up() - magnitude;
        self.residual = real_add(self.residual, Interval::new(-error, error)?)?;
        Some(self)
    }
    fn bound(self) -> Option<Interval> {
        let mut result = self.residual;
        for a in self.atoms.into_iter().flatten() {
            result = real_add(result, real_scale(a.bound, a.coefficient)?)?;
        }
        Some(result)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fact {
    id: usize,
    pub(crate) bound: Interval,
    affine: Affine,
}
impl Fact {
    pub(crate) fn atom(id: usize, bound: Interval) -> Self {
        Self {
            id,
            bound,
            affine: Affine::atom(id, bound),
        }
    }
    fn same_value(self, other: Self) -> bool {
        self.id == other.id
    }
    pub(crate) fn difference(self, other: Self) -> Option<Interval> {
        Self::compute(usize::MAX, Intrinsic::Sub, self, other)
            .ok()
            .map(|f| f.bound)
    }
    pub(crate) fn compute(
        id: usize,
        op: Intrinsic,
        a: Self,
        b: Self,
    ) -> Result<Self, UnknownReason> {
        if op == Intrinsic::Identity {
            return Ok(a);
        }
        if op == Intrinsic::Sub && a.same_value(b) {
            return Ok(Self::atom(id, point(0.0)));
        }
        let rectangular = transfer(op, a.bound, b.bound);
        if matches!(op, Intrinsic::Min | Intrinsic::Max) {
            let bound = rectangular?;
            let selected = super::lowering::selected_operand(op, a.bound, b.bound)
                .or_else(|| select_by_difference(op, a.difference(b)?));
            if let Some(selected) = selected {
                let mut chosen = [a, b][selected];
                let Some(intersection) = Interval::new(
                    chosen.bound.min.max(bound.min),
                    chosen.bound.max.min(bound.max),
                ) else {
                    return Ok(Self::atom(id, bound));
                };
                chosen.bound = intersection;
                return Ok(chosen);
            }
            return Ok(Self::atom(id, bound));
        }
        // Construct an enclosure of the exact REAL result first. A finite
        // enclosure with representable endpoints also encloses its rounded
        // result by monotonicity of rounding, even if corners overflow.
        let (affine, exact) = match op {
            Intrinsic::Neg => (a.affine.scale(-1), true),
            Intrinsic::Add | Intrinsic::Sub => {
                let sign = if op == Intrinsic::Add { 1 } else { -1 };
                (
                    a.affine.combine(b.affine, sign),
                    zero(b.bound) || zero(a.bound),
                )
            }
            Intrinsic::Mul => {
                let integer = |x: Interval| {
                    let n = x.min as i32;
                    (x.min == x.max && x.min == f64::from(n)).then_some(n)
                };
                match integer(a.bound)
                    .map(|n| (b, n))
                    .or_else(|| integer(b.bound).map(|n| (a, n)))
                {
                    Some((x, n)) => (x.affine.scale(n), (-1..=1).contains(&n)),
                    None => (None, false),
                }
            }
            _ => (None, false),
        };
        if let Some(affine) = affine
            && let Some(real) = affine.bound()
        {
            let bound = match rectangular {
                Ok(rect) => match Interval::new(rect.min.max(real.min), rect.max.min(real.max)) {
                    Some(intersection) => intersection,
                    None => return Ok(Self::atom(id, rect)),
                },
                Err(_) => real,
            };
            // A singleton numerical enclosure can be re-anchored exactly.
            if bound.min == bound.max {
                return Ok(Self::atom(id, bound));
            }
            if let Some(affine) = if exact {
                Some(affine)
            } else {
                affine.rounded(bound)
            } {
                return Ok(Self { id, bound, affine });
            }
            return Ok(Self::atom(id, bound));
        }
        let bound = rectangular?;
        Ok(Self::atom(id, bound))
    }
}

/// A rounded binary64 difference cannot be zero for two distinct finite
/// binary64 values (their separation is at least one subnormal). Still,
/// left selection requires a strict sign; the right operand wins ties.
pub(crate) fn select_by_difference(op: Intrinsic, d: Interval) -> Option<usize> {
    match op {
        Intrinsic::Min if d.max < 0.0 => Some(0),
        Intrinsic::Min if d.min >= 0.0 => Some(1),
        Intrinsic::Max if d.min > 0.0 => Some(0),
        Intrinsic::Max if d.max <= 0.0 => Some(1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interval(a: f64, b: f64) -> Interval {
        Interval::new(a, b).unwrap()
    }
    #[test]
    fn cancellation_and_independent_atoms() {
        let x = Fact::atom(0, interval(-100.0, 100.0));
        let y = Fact::atom(1, x.bound);
        let c = Fact::atom(2, point(0.25));
        let z = Fact::compute(3, Intrinsic::Add, x, c).unwrap();
        let d = z.difference(x).unwrap();
        assert!(
            interval(0.249999999999, 0.250000000001).encloses(d),
            "{d:?}"
        );
        assert_eq!(x.difference(x), Some(point(0.0)));
        assert_eq!(x.difference(y), Some(interval(-200.0, 200.0)));
        let wide = Fact::atom(4, interval(-f64::MAX, f64::MAX));
        assert_eq!(wide.difference(wide), Some(point(0.0)));
        let neg = Fact::compute(6, Intrinsic::Neg, wide, wide).unwrap();
        assert_eq!(
            Fact::compute(7, Intrinsic::Add, wide, neg).unwrap().bound,
            point(0.0)
        );
        assert!(wide.difference(Fact::atom(5, wide.bound)).is_none());
        assert_eq!(select_by_difference(Intrinsic::Min, d), Some(1));
    }
    #[test]
    fn rounding_is_not_real_algebra() {
        let x = Fact::atom(0, interval(2f64.powi(53), 2f64.powi(54)));
        let one = Fact::atom(1, point(1.0));
        let z = Fact::compute(2, Intrinsic::Add, x, one).unwrap();
        let d = z.difference(x).unwrap();
        assert!(d.contains(0.0));
        assert!(select_by_difference(Intrinsic::Max, d).is_none());
        let subnormal = f64::from_bits(1);
        let a = Fact::atom(3, interval(-subnormal, subnormal));
        let b = Fact::compute(4, Intrinsic::Add, a, a).unwrap();
        assert!(b.bound.contains(2.0 * subnormal));
        assert!(b.difference(a).unwrap().contains(subnormal));
    }
    #[test]
    fn unsupported_and_capacity_fallback_share_opaque_atom() {
        let x = Fact::atom(0, interval(1.0, 2.0));
        let y = Fact::atom(1, interval(1.0, 2.0));
        let product = Fact::compute(2, Intrinsic::Mul, x, y).unwrap();
        assert_eq!(product.affine.atoms[0].unwrap().id, 2);
        let mut sum = x;
        for i in 1..5 {
            sum = Fact::compute(10 + i, Intrinsic::Add, sum, Fact::atom(i, x.bound)).unwrap();
        }
        assert_eq!(sum.affine.atoms[0].unwrap().id, 14);
        assert!(sum.affine.atoms[1].is_none());
        assert_eq!(sum.difference(sum), Some(point(0.0)));
    }
    #[test]
    fn correlated_enclosures_match_finite_rounded_samples() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        for exp in [-1070, -1020, -50, 0, 50, 500, 1018] {
            let scale = 2f64.powi(exp);
            let x = Fact::atom(0, interval(-scale, scale));
            let y = Fact::atom(1, interval(-scale, scale));
            let three = Fact::atom(2, point(3.0));
            let a = Fact::compute(3, Intrinsic::Add, x, y).unwrap();
            let b = Fact::compute(4, Intrinsic::Mul, x, three).unwrap();
            let c = Fact::compute(5, Intrinsic::Sub, b, a).unwrap();
            let d = Fact::compute(6, Intrinsic::Add, c, y).unwrap();
            let difference = d.difference(b).unwrap();
            for _ in 0..2048 {
                let mut next = || {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 11) as f64 / (1u64 << 53) as f64
                };
                let p = (2.0 * next() - 1.0) * scale;
                let q = (2.0 * next() - 1.0) * scale;
                let ra = p + q;
                let rb = p * 3.0;
                let rc = rb - ra;
                let rd = rc + q;
                assert!(a.bound.contains(ra));
                assert!(b.bound.contains(rb));
                assert!(c.bound.contains(rc));
                assert!(d.bound.contains(rd));
                assert!(difference.contains(rd - rb));
            }
        }
    }
}
