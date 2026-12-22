//! Musical time as an exact fraction of a whole note.

use std::cmp::Ordering;

/// A position or a length, in whole notes: a quarter is 1/4, a triplet eighth 1/12.
/// Always reduced, with a non-zero denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Time {
    num: u64,
    den: u64,
}

fn gcd(a: u64, b: u64) -> u64 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Time {
    pub const ZERO: Time = Time { num: 0, den: 1 };

    /// `num / den` of a whole note; `None` when `den` is zero.
    pub fn new(num: u64, den: u64) -> Option<Time> {
        if den == 0 {
            return None;
        }
        let g = gcd(num, den).max(1);
        Some(Time { num: num / g, den: den / g })
    }

    pub fn num(self) -> u64 {
        self.num
    }

    pub fn den(self) -> u64 {
        self.den
    }

    fn parts(self, other: Time) -> Option<(u64, u64, u64)> {
        let g = gcd(self.den, other.den).max(1);
        let den = self.den.checked_mul(other.den / g)?;
        let a = self.num.checked_mul(den / self.den)?;
        let b = other.num.checked_mul(den / other.den)?;
        Some((a, b, den))
    }

    /// The sum, or `None` when it does not fit.
    pub fn checked_add(self, other: Time) -> Option<Time> {
        let (a, b, den) = self.parts(other)?;
        Time::new(a.checked_add(b)?, den)
    }

    /// The difference, or `None` when `other` is later than `self`.
    pub fn checked_sub(self, other: Time) -> Option<Time> {
        let (a, b, den) = self.parts(other)?;
        Time::new(a.checked_sub(b)?, den)
    }
}

impl Ord for Time {
    fn cmp(&self, other: &Time) -> Ordering {
        (u128::from(self.num) * u128::from(other.den)).cmp(&(u128::from(other.num) * u128::from(self.den)))
    }
}

impl PartialOrd for Time {
    fn partial_cmp(&self, other: &Time) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
