//! Determinism: BitwisePortable
//! Phantom-typed physical quantities, moisture/recovery bases, exact statutory conversions,
//! `Money`, chemical basis tags, and hazardous byproduct guards (`WP-01`).

use std::cmp::Ordering;
use std::fmt;
use std::marker::PhantomData;
use std::ops::{Add, Sub};

/// Errors raised by unit, basis, fraction, currency, or chemical-basis guards.
#[derive(Debug, Clone, PartialEq)]
pub enum UnitsError {
    /// `FMINE-REF-109` (outside its physical domain): Moisture fraction must lie in `[0.0, 1.0)`.
    MoistureOutOfBounds(f64),
    /// `FMINE-REF-109` (outside its physical domain): Mass fraction or recovery must lie in `[0.0, 1.0]`.
    FractionOutOfBounds(f64),
    /// Simplex composition does not sum to `1.0` within tolerance.
    SimplexSumInvalid(f64),
    /// `FMINE-REF-105` (basis mismatch): Chemical species basis mismatch without stoichiometric conversion.
    ChemicalBasisMismatch { left: ChemBasis, right: ChemBasis },
    /// `FMINE-REF-109` (outside its physical domain): a concentration must be finite and `>= 0` mg/L.
    ConcentrationOutOfDomain(f64),
    /// Currency mismatch in `Money` arithmetic.
    CurrencyMismatch { left: Currency, right: Currency },
    /// `FMINE-REF-109` (outside its physical domain): FX rate must be strictly positive (`rate_num > 0`, `rate_den > 0`).
    InvalidFxRate { rate_num: i128, rate_den: i128 },
    /// Cannot compute mass-weighted grade when total dry mass is `<= 0`.
    ZeroMassWeight,
    /// Arithmetic overflow in `ExactQty` or `Money`.
    Overflow,
    /// `FMINE-REF-107` (undeclared unit): the value is held as [`UNREGISTERED_UNIT`], which can be read and not combined.
    UnregisteredUnit { declared: String },
    /// `FMINE-REF-105` (basis mismatch): two registered units with no conversion stated.
    UnitMismatch { left: String, right: String },
}

impl UnitsError {
    /// Returns the canonical `FMINE-REF-*` refusal code if mapped. This crate sits below `fmine-evidence`, so
    /// the code is a string; `xtask check-refusals` requires every such token to be a registry code (BD-328).
    #[must_use]
    pub const fn refusal_code(&self) -> Option<&'static str> {
        match self {
            Self::MoistureOutOfBounds(_)
            | Self::FractionOutOfBounds(_)
            | Self::ConcentrationOutOfDomain(_)
            | Self::InvalidFxRate { .. } => Some("FMINE-REF-109"),
            Self::ChemicalBasisMismatch { .. }
            | Self::CurrencyMismatch { .. }
            | Self::UnitMismatch { .. } => Some("FMINE-REF-105"),
            Self::UnregisteredUnit { .. } => Some("FMINE-REF-107"),
            _ => None,
        }
    }
}

impl fmt::Display for UnitsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MoistureOutOfBounds(v) => {
                write!(f, "FMINE-REF-109: moisture fraction {v} outside [0.0, 1.0)")
            }
            Self::FractionOutOfBounds(v) => {
                write!(f, "FMINE-REF-109: fraction {v} outside [0.0, 1.0]")
            }
            Self::SimplexSumInvalid(s) => write!(f, "simplex sum {s} != 1.0"),
            Self::ChemicalBasisMismatch { left, right } => write!(
                f,
                "FMINE-REF-105: chemical basis mismatch ({left:?} vs {right:?})"
            ),
            Self::ConcentrationOutOfDomain(v) => write!(
                f,
                "FMINE-REF-109: concentration {v} mg/L is not finite and >= 0"
            ),
            Self::CurrencyMismatch { left, right } => {
                write!(
                    f,
                    "FMINE-REF-105: currency mismatch ({left:?} vs {right:?})"
                )
            }
            Self::InvalidFxRate { rate_num, rate_den } => {
                write!(
                    f,
                    "FMINE-REF-109: FX rate {rate_num}/{rate_den} must be strictly positive"
                )
            }
            Self::UnregisteredUnit { declared } => {
                write!(f, "FMINE-REF-107: unit '{declared}' is not registered")
            }
            Self::UnitMismatch { left, right } => {
                write!(f, "FMINE-REF-105: unit mismatch ({left} vs {right})")
            }
            Self::ZeroMassWeight => write!(f, "zero total dry mass in weighted mean"),
            Self::Overflow => write!(f, "exact arithmetic overflow"),
        }
    }
}

impl std::error::Error for UnitsError {}

// --- Phantom Dimension, MassBasis, and MetalStage markers (BD-023) ---

/// Marker for mass dimension (tonnes, grams, troy ounces).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mass;
/// Marker for length dimension (metres).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Length;
/// Marker for volume dimension (cubic metres).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume;
/// Marker for energy dimension (kilowatt-hours, gigajoules).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Energy;

/// Wet mass basis (includes pore moisture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wet;
/// Dry mass basis (moisture removed; canonical denominator for ore grades).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dry;
/// In-situ geological basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InSitu;
/// Dimensionless / basis-neutral marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Neutral;

/// Contained metal in ore before metallurgical recovery loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contained;
/// Recoverable metal after applying process recovery factor (`INV-014`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recoverable;
/// Produced metal at plant / doré / concentrate output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Produced;
/// Payable metal after smelter/refinery payability deductions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payable;
/// Sold metal recognized in financial period sales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sold;

/// Phantom-typed physical quantity `Qty<D, B, R>`.
///
/// A sum needs one basis and one metal stage, and the compiler enforces it:
///
/// ```
/// use fmine_units::{Dry, Mass, Qty};
/// let a: Qty<Mass, Dry> = Qty::new(1.0);
/// let b: Qty<Mass, Dry> = Qty::new(2.0);
/// assert_eq!((a + b).value(), 3.0);
/// ```
///
/// Wet and dry mass do not add (BD-023):
///
/// ```compile_fail,E0308
/// use fmine_units::{Dry, Mass, Qty, Wet};
/// let wet: Qty<Mass, Wet> = Qty::new(1.0);
/// let dry: Qty<Mass, Dry> = Qty::new(2.0);
/// let _ = wet + dry;
/// ```
///
/// Nor do two metal stages:
///
/// ```compile_fail,E0308
/// use fmine_units::{Contained, Dry, Mass, Qty, Recoverable};
/// let contained: Qty<Mass, Dry, Contained> = Qty::new(1.0);
/// let recoverable: Qty<Mass, Dry, Recoverable> = Qty::new(2.0);
/// let _ = contained + recoverable;
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Qty<D, B = Neutral, R = Neutral> {
    value: f64,
    _marker: PhantomData<(D, B, R)>,
}

impl<D, B, R> Qty<D, B, R> {
    /// Creates a new phantom-typed quantity.
    #[must_use]
    pub const fn new(value: f64) -> Self {
        Self {
            value,
            _marker: PhantomData,
        }
    }

    /// Returns the underlying scalar value in canonical SI/mining units.
    #[must_use]
    pub const fn value(self) -> f64 {
        self.value
    }
}

impl<D: Copy, B: Copy, R: Copy> Add for Qty<D, B, R> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self::Output {
        Self::new(self.value + rhs.value)
    }
}

impl<D: Copy, B: Copy, R: Copy> Sub for Qty<D, B, R> {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        Self::new(self.value - rhs.value)
    }
}

/// Validated moisture fraction in `[0.0, 1.0)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoistureFraction(f64);

impl MoistureFraction {
    /// Constructs a validated moisture fraction in `[0.0, 1.0)`.
    pub fn new(v: f64) -> Result<Self, UnitsError> {
        if !v.is_finite() || !(0.0..1.0).contains(&v) {
            return Err(UnitsError::MoistureOutOfBounds(v));
        }
        Ok(Self(v))
    }

    /// Returns the scalar moisture fraction.
    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// Validated mass fraction or metallurgical recovery in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassFraction(f64);

impl MassFraction {
    /// Constructs a validated mass fraction in `[0.0, 1.0]`.
    pub fn new(v: f64) -> Result<Self, UnitsError> {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(UnitsError::FractionOutOfBounds(v));
        }
        Ok(Self(v))
    }

    /// Returns the scalar mass fraction.
    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// Converts wet tonnes to dry tonnes: `dry = wet * (1 - moisture)`.
#[must_use]
pub fn wet_to_dry(
    wet_tonnes: Qty<Mass, Wet, Neutral>,
    moisture: MoistureFraction,
) -> Qty<Mass, Dry, Neutral> {
    Qty::new(wet_tonnes.value() * (1.0 - moisture.value()))
}

/// Ore grade (intensive quantity, e.g., g/t dry or mass fraction).
///
/// Intentionally does **not** implement `std::ops::Add` (`INV-014`): grades are non-additive
/// without dry-mass weighting (`BD-277`). The only average is [`mass_weighted_mean`]:
///
/// ```compile_fail,E0369
/// use fmine_units::{Contained, Grade};
/// let a: Grade<Contained> = Grade::from_g_per_t(1.0);
/// let b: Grade<Contained> = Grade::from_g_per_t(3.0);
/// let _ = a + b;
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grade<R = Contained> {
    grams_per_dry_tonne: f64,
    _stage: PhantomData<R>,
}

impl<R> Grade<R> {
    /// Creates a grade in grams per dry metric tonne (`g/t`).
    #[must_use]
    pub const fn from_g_per_t(grams_per_dry_tonne: f64) -> Self {
        Self {
            grams_per_dry_tonne,
            _stage: PhantomData,
        }
    }

    /// Returns the grade in grams per dry metric tonne (`g/t`).
    #[must_use]
    pub const fn g_per_t(self) -> f64 {
        self.grams_per_dry_tonne
    }
}

impl Grade<Contained> {
    /// Applies a validated metallurgical recovery factor to convert `Grade<Contained>`
    /// into `Grade<Recoverable>`.
    #[must_use]
    pub fn apply_recovery(self, recovery: MassFraction) -> Grade<Recoverable> {
        Grade::from_g_per_t(self.grams_per_dry_tonne * recovery.value())
    }
}

/// A dry mass with the grade it carries.
pub type DryMassGrade<R> = (Qty<Mass, Dry, Neutral>, Grade<R>);

/// Computes the mass-weighted mean grade across `(dry_tonnes, grade)` pairs (`INV-014`).
pub fn mass_weighted_mean<R: Copy>(
    samples: &[DryMassGrade<R>],
) -> Result<DryMassGrade<R>, UnitsError> {
    let mut total_mass = 0.0_f64;
    let mut total_metal_grams = 0.0_f64;
    for &(mass, grade) in samples {
        if mass.value() < 0.0 || !mass.value().is_finite() || !grade.g_per_t().is_finite() {
            return Err(UnitsError::ZeroMassWeight);
        }
        total_mass += mass.value();
        total_metal_grams += mass.value() * grade.g_per_t();
    }
    if total_mass <= 0.0 {
        return Err(UnitsError::ZeroMassWeight);
    }
    Ok((
        Qty::new(total_mass),
        Grade::from_g_per_t(total_metal_grams / total_mass),
    ))
}

/// Computes contained or recoverable metal (in grams) from dry ore tonnes and grade.
///
/// ```
/// use fmine_units::{Contained, Dry, Grade, Mass, Qty, metal_grams};
/// let dry: Qty<Mass, Dry> = Qty::new(10.0);
/// assert_eq!(metal_grams(dry, Grade::<Contained>::from_g_per_t(2.0)).value(), 20.0);
/// ```
///
/// Grade times wet tonnes does not compile (`BD-277`, plan §25.2):
///
/// ```compile_fail,E0308
/// use fmine_units::{Contained, Grade, Mass, Qty, Wet, metal_grams};
/// let wet: Qty<Mass, Wet> = Qty::new(10.0);
/// let _ = metal_grams(wet, Grade::<Contained>::from_g_per_t(2.0));
/// ```
#[must_use]
pub fn metal_grams<R>(dry_tonnes: Qty<Mass, Dry, Neutral>, grade: Grade<R>) -> Qty<Mass, Dry, R> {
    Qty::new(dry_tonnes.value() * grade.g_per_t())
}

// --- Exact Statutory Conversions (BD-024, INV-006) ---

/// Exact statutory numerator for troy ounce to grams: `31.1034768 g = 311_034_768 / 10_000_000 g`.
pub const TROY_OZ_TO_GRAMS_NUM: i128 = 311_034_768;
/// Exact statutory denominator for troy ounce to grams.
pub const TROY_OZ_TO_GRAMS_DEN: i128 = 10_000_000;

/// Exact statutory numerator for avoirdupois pound to grams: `453.59237 g = 45_359_237 / 100_000 g`.
pub const AVDP_LB_TO_GRAMS_NUM: i128 = 45_359_237;
/// Exact statutory denominator for avoirdupois pound to grams.
pub const AVDP_LB_TO_GRAMS_DEN: i128 = 100_000;

/// Exact statutory ratio for `oz t / short ton` to `g / metric tonne`: `240 / 7 = 34.285714...`.
pub const OZ_PER_ST_TO_G_PER_T_NUM: i128 = 240;
/// Exact statutory denominator for `oz t / short ton` to `g / metric tonne`.
pub const OZ_PER_ST_TO_G_PER_T_DEN: i128 = 7;

/// Exact statutory international foot to metres numerator: `0.3048 m = 3048 / 10_000 m`.
pub const FT_TO_M_NUM: i128 = 3048;
/// Exact statutory international foot to metres denominator.
pub const FT_TO_M_DEN: i128 = 10_000;

/// Exact rational quantity `num / den` (`den > 0`) for zero-loss statutory conversions (`BD-024`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactQty {
    num: i128,
    den: i128,
}

impl ExactQty {
    /// Creates a reduced exact rational `num / den`.
    pub fn new(num: i128, den: i128) -> Result<Self, UnitsError> {
        if den == 0 {
            return Err(UnitsError::Overflow);
        }
        let (n, d) = if den < 0 {
            (
                num.checked_neg().ok_or(UnitsError::Overflow)?,
                den.checked_neg().ok_or(UnitsError::Overflow)?,
            )
        } else {
            (num, den)
        };
        // gcd ≤ d ≤ i128::MAX, so the cast is exact.
        let g = gcd_i128(n.unsigned_abs(), d.unsigned_abs()) as i128;
        Ok(Self {
            num: div_by_gcd(n, g),
            den: div_by_gcd(d, g),
        })
    }

    /// Parses a decimal text exactly: an optional sign, digits with an optional fraction, and an optional
    /// exponent (`-37.899642999999998`, `1.5E-3`). Anything else, or a value that does not fit, is an error.
    pub fn from_decimal_str(s: &str) -> Result<Self, UnitsError> {
        let bad = || UnitsError::Overflow;
        let (mantissa, exponent) = match s.find(['e', 'E']) {
            Some(i) => (&s[..i], s[i + 1..].parse::<i32>().map_err(|_| bad())?),
            None => (s, 0),
        };
        let (negative, digits) = match mantissa.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, mantissa.strip_prefix('+').unwrap_or(mantissa)),
        };
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if (int.is_empty() && frac.is_empty())
            || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit())
        {
            return Err(bad());
        }
        let mut n: i128 = 0;
        for b in int.bytes().chain(frac.bytes()) {
            n = n
                .checked_mul(10)
                .and_then(|n| n.checked_add(i128::from(b - b'0')))
                .ok_or_else(bad)?;
        }
        let scale = exponent
            .checked_sub(i32::try_from(frac.len()).map_err(|_| bad())?)
            .ok_or_else(bad)?;
        let pow = 10_i128.checked_pow(scale.unsigned_abs()).ok_or_else(bad)?;
        let q = if scale >= 0 {
            Self::new(n.checked_mul(pow).ok_or_else(bad)?, 1)?
        } else {
            Self::new(n, pow)?
        };
        if negative { q.checked_neg() } else { Ok(q) }
    }

    /// `self + rhs`, exactly.
    pub fn checked_add(self, rhs: Self) -> Result<Self, UnitsError> {
        let g = gcd_i128(self.den.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let (bd, dd) = (div_by_gcd(self.den, g), div_by_gcd(rhs.den, g));
        let n = self
            .num
            .checked_mul(dd)
            .and_then(|a| rhs.num.checked_mul(bd).and_then(|b| a.checked_add(b)))
            .ok_or(UnitsError::Overflow)?;
        let d = bd.checked_mul(rhs.den).ok_or(UnitsError::Overflow)?;
        Self::new(n, d)
    }

    /// `-self`, exactly.
    pub fn checked_neg(self) -> Result<Self, UnitsError> {
        Ok(Self {
            num: self.num.checked_neg().ok_or(UnitsError::Overflow)?,
            den: self.den,
        })
    }

    /// `self - rhs`, exactly.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, UnitsError> {
        self.checked_add(rhs.checked_neg()?)
    }

    /// Compares exactly by cross-multiplication; an overflow is an error, never a guess.
    pub fn checked_cmp(self, rhs: Self) -> Result<Ordering, UnitsError> {
        let l = self.num.checked_mul(rhs.den).ok_or(UnitsError::Overflow)?;
        let r = rhs.num.checked_mul(self.den).ok_or(UnitsError::Overflow)?;
        Ok(l.cmp(&r))
    }

    /// The sign of the value: -1, 0 or 1.
    #[must_use]
    pub const fn signum(self) -> i128 {
        self.num.signum()
    }

    /// Creates an exact integer quantity `n / 1`.
    #[must_use]
    pub const fn from_integer(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    /// Numerator of the reduced rational.
    #[must_use]
    pub const fn num(self) -> i128 {
        self.num
    }

    /// Denominator of the reduced rational.
    #[must_use]
    pub const fn den(self) -> i128 {
        self.den
    }

    /// Multiplies two `ExactQty` values exactly.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, UnitsError> {
        let g1 = gcd_i128(self.num.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let g2 = gcd_i128(rhs.num.unsigned_abs(), self.den.unsigned_abs()) as i128;
        let n = div_by_gcd(self.num, g1)
            .checked_mul(div_by_gcd(rhs.num, g2))
            .ok_or(UnitsError::Overflow)?;
        let d = div_by_gcd(self.den, g2)
            .checked_mul(div_by_gcd(rhs.den, g1))
            .ok_or(UnitsError::Overflow)?;
        Self::new(n, d)
    }

    /// Divides `self` by `rhs` exactly.
    pub fn checked_div(self, rhs: Self) -> Result<Self, UnitsError> {
        if rhs.num == 0 {
            return Err(UnitsError::Overflow);
        }
        self.checked_mul(Self::new(rhs.den, rhs.num)?)
    }

    /// Converts troy ounces to grams using exact statutory `31.1034768 g/oz t`.
    pub fn troy_oz_to_grams(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self {
            num: TROY_OZ_TO_GRAMS_NUM,
            den: TROY_OZ_TO_GRAMS_DEN,
        })
    }

    /// Converts grams to troy ounces using exact statutory `31.1034768 g/oz t`.
    pub fn grams_to_troy_oz(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self {
            num: TROY_OZ_TO_GRAMS_DEN,
            den: TROY_OZ_TO_GRAMS_NUM,
        })
    }

    /// Converts avoirdupois pounds to grams using exact statutory `453.59237 g/lb`.
    pub fn avdp_lb_to_grams(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self {
            num: AVDP_LB_TO_GRAMS_NUM,
            den: AVDP_LB_TO_GRAMS_DEN,
        })
    }

    /// Converts grams to avoirdupois pounds using exact statutory `453.59237 g/lb`.
    pub fn grams_to_avdp_lb(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self {
            num: AVDP_LB_TO_GRAMS_DEN,
            den: AVDP_LB_TO_GRAMS_NUM,
        })
    }

    /// Converts `oz t / short ton` to `g / metric tonne` using exact `240 / 7`.
    pub fn oz_per_st_to_g_per_t(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self {
            num: OZ_PER_ST_TO_G_PER_T_NUM,
            den: OZ_PER_ST_TO_G_PER_T_DEN,
        })
    }

    /// Converts `g / metric tonne` to `oz t / short ton` using exact `7 / 240`.
    pub fn g_per_t_to_oz_per_st(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self {
            num: OZ_PER_ST_TO_G_PER_T_DEN,
            den: OZ_PER_ST_TO_G_PER_T_NUM,
        })
    }

    /// Converts international feet to metres using exact `3048 / 10_000` (`381 / 1250`).
    pub fn feet_to_metres(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self::new(FT_TO_M_NUM, FT_TO_M_DEN)?)
    }

    /// Converts metres to international feet using exact `10_000 / 3048` (`1250 / 381`).
    pub fn metres_to_feet(self) -> Result<Self, UnitsError> {
        self.checked_mul(Self::new(FT_TO_M_DEN, FT_TO_M_NUM)?)
    }

    /// Evaluates to `f64` only at presentation boundaries.
    #[must_use]
    pub fn to_f64(self) -> f64 {
        (self.num as f64) / (self.den as f64)
    }
}

/// The greatest common divisor, with `gcd(0, 0) = 1` so that dividing by it is always defined. Euclid's algorithm,
/// finished in 64-bit arithmetic once both operands fit: a `u128` remainder is a library call, a `u64` remainder
/// one hardware divide. The result is the same. (128-bit division was a fifth of a Barrick assurance run, mostly
/// from the exact simplex's pivots.)
#[allow(clippy::cast_possible_truncation)]
const fn gcd_i128(mut a: u128, mut b: u128) -> u128 {
    const U64_MAX: u128 = u64::MAX as u128;
    while b != 0 {
        if a <= U64_MAX && b <= U64_MAX {
            let (mut x, mut y) = (a as u64, b as u64);
            while y != 0 {
                let r = x % y;
                x = y;
                y = r;
            }
            // `b` was not zero, so neither is the gcd.
            return x as u128;
        }
        let r = a % b;
        a = b;
        b = r;
    }
    if a == 0 { 1 } else { a }
}

/// `n / g` for `g ≥ 1`, as `i128` division gives it: no divide when `g` is 1 (most operands are already reduced),
/// and one 64-bit hardware divide when both fit. `g` is never -1, so the 64-bit quotient cannot overflow.
#[inline]
fn div_by_gcd(n: i128, g: i128) -> i128 {
    if g == 1 {
        return n;
    }
    match (i64::try_from(n), i64::try_from(g)) {
        (Ok(n), Ok(g)) => i128::from(n / g),
        _ => n / g,
    }
}

// --- Money & Currency (BD-025) ---

/// ISO 4217 currency code subset used across mining disclosures and sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Currency {
    USD,
    CAD,
    AUD,
    ZAR,
    PKR,
    CLP,
    PEN,
    ARS,
    TZS,
    XAF,
    CDF,
    ZMW,
    PGK,
    DOP,
    SAR,
    EUR,
    JPY,
}

/// Exact monetary value in `10^-4` currency units (100 minor units per cent).
///
/// `Money` has no `+`, so no sum can skip the currency check (BD-026). Adding goes through
/// [`Money::checked_add`], which refuses a mismatch, and FX is only ever an explicit [`FxRate`]:
///
/// ```compile_fail,E0369
/// use fmine_units::{Currency, Money};
/// let usd = Money { ccy: Currency::USD, minor: 10_000 };
/// let cad = Money { ccy: Currency::CAD, minor: 10_000 };
/// let _ = usd + cad;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Money {
    pub ccy: Currency,
    /// Value in `10^-4` major currency units (e.g. `$1.00 = 10_000`).
    pub minor: i128,
}

impl Money {
    /// Scale factor: `10_000` minor units per `1.0000` major currency unit.
    pub const SCALE: i128 = 10_000;

    /// Constructs `Money` from exact minor units (`10^-4` major units).
    #[must_use]
    pub const fn from_minor(ccy: Currency, minor: i128) -> Self {
        Self { ccy, minor }
    }

    /// Constructs `Money` from whole major units (e.g., USD dollars).
    #[must_use]
    pub const fn from_major(ccy: Currency, major: i128) -> Self {
        Self {
            ccy,
            minor: major * Self::SCALE,
        }
    }

    /// Constructs `Money` from `USD` millions (`$M`), where `1.0 $M = 10_000_000_000` minor units.
    ///
    /// Prefer [`Money::try_from_millions_f64`] for untrusted inputs: this infallible helper casts
    /// via `as i128` (mapping `NaN` to `0` and saturating infinities).
    #[must_use]
    pub fn from_millions_f64(ccy: Currency, millions: f64) -> Self {
        let minor = (millions * 1.0e10_f64).round() as i128;
        Self { ccy, minor }
    }

    /// Checked construction of `Money` from millions (`$M`), refusing `NaN`, infinities, and
    /// values whose rounded minor-unit representation exceeds `i128` bounds (`UnitsError::Overflow`).
    pub fn try_from_millions_f64(ccy: Currency, millions: f64) -> Result<Self, UnitsError> {
        if !millions.is_finite() {
            return Err(UnitsError::Overflow);
        }
        let scaled = (millions * 1.0e10_f64).round();
        // 2^127 is exact in IEEE-754 f64; every f64 strictly below 2^127 fits in i128::MAX,
        // and -2^127 equals i128::MIN exactly.
        const TWO_POW_127: f64 = 170_141_183_460_469_231_731_687_303_715_884_105_728.0;
        if !scaled.is_finite() || !(-TWO_POW_127..TWO_POW_127).contains(&scaled) {
            return Err(UnitsError::Overflow);
        }
        Ok(Self {
            ccy,
            minor: scaled as i128,
        })
    }

    /// Checked addition requiring identical currencies.
    pub fn checked_add(self, rhs: Self) -> Result<Self, UnitsError> {
        if self.ccy != rhs.ccy {
            return Err(UnitsError::CurrencyMismatch {
                left: self.ccy,
                right: rhs.ccy,
            });
        }
        Ok(Self {
            ccy: self.ccy,
            minor: self
                .minor
                .checked_add(rhs.minor)
                .ok_or(UnitsError::Overflow)?,
        })
    }

    /// Checked subtraction requiring identical currencies.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, UnitsError> {
        if self.ccy != rhs.ccy {
            return Err(UnitsError::CurrencyMismatch {
                left: self.ccy,
                right: rhs.ccy,
            });
        }
        Ok(Self {
            ccy: self.ccy,
            minor: self
                .minor
                .checked_sub(rhs.minor)
                .ok_or(UnitsError::Overflow)?,
        })
    }

    /// Returns the major currency amount as `f64` for reporting.
    #[must_use]
    pub fn to_major_f64(self) -> f64 {
        (self.minor as f64) / (Self::SCALE as f64)
    }

    /// Allocates `self` across `weights` using deterministic largest-remainder rounding
    /// so that the sum of allocated slices equals `self.minor` with `0` residual (`BD-025`).
    pub fn allocate_pro_rata(self, weights: &[u64]) -> Result<Vec<Self>, UnitsError> {
        let total_weight: u128 = weights.iter().map(|&w| u128::from(w)).sum();
        if total_weight == 0 {
            return Err(UnitsError::ZeroMassWeight);
        }
        let sign = if self.minor < 0 { -1_i128 } else { 1_i128 };
        let abs_minor = self.minor.unsigned_abs();
        let mut floors = Vec::with_capacity(weights.len());
        let mut remainders = Vec::with_capacity(weights.len());
        let mut allocated: u128 = 0;

        for (idx, &w) in weights.iter().enumerate() {
            let num = abs_minor
                .checked_mul(u128::from(w))
                .ok_or(UnitsError::Overflow)?;
            let q = num / total_weight;
            let r = num % total_weight;
            floors.push(q);
            remainders.push((r, idx));
            allocated += q;
        }

        let shortfall = (abs_minor - allocated) as usize;
        // Sort by descending remainder, then ascending index for deterministic tie-breaking.
        remainders.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for &(_, idx) in remainders.iter().take(shortfall) {
            floors[idx] += 1;
        }

        Ok(floors
            .into_iter()
            .map(|q| Self {
                ccy: self.ccy,
                minor: sign * (q as i128),
            })
            .collect())
    }
}

/// Explicit foreign-exchange rate (`1 from = rate_num / rate_den to`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FxRate {
    pub from: Currency,
    pub to: Currency,
    pub rate_num: i128,
    pub rate_den: i128,
}

impl FxRate {
    /// Constructs a validated strictly-positive FX rate (`rate_num > 0`, `rate_den > 0`).
    pub fn try_new(
        from: Currency,
        to: Currency,
        rate_num: i128,
        rate_den: i128,
    ) -> Result<Self, UnitsError> {
        if rate_num <= 0 || rate_den <= 0 {
            return Err(UnitsError::InvalidFxRate { rate_num, rate_den });
        }
        Ok(Self {
            from,
            to,
            rate_num,
            rate_den,
        })
    }

    /// Converts `money` from `self.from` into `self.to`, refusing currency mismatch or non-positive
    /// FX rates (`FMINE-REF-105` / `FMINE-REF-109`).
    pub fn convert(self, money: Money) -> Result<Money, UnitsError> {
        if money.ccy != self.from {
            return Err(UnitsError::CurrencyMismatch {
                left: money.ccy,
                right: self.from,
            });
        }
        if self.rate_num <= 0 || self.rate_den <= 0 {
            return Err(UnitsError::InvalidFxRate {
                rate_num: self.rate_num,
                rate_den: self.rate_den,
            });
        }
        let minor = money
            .minor
            .checked_mul(self.rate_num)
            .ok_or(UnitsError::Overflow)?
            / self.rate_den;
        Ok(Money::from_minor(self.to, minor))
    }
}

// --- Undeclared Units (BD-027, plan §25, FMINE-REF-105, FMINE-REF-107) ---

/// The unit tag of an imported value whose declared unit `registries/units.toml` does not hold.
pub const UNREGISTERED_UNIT: &str = "UNREGISTERED_UNIT";

/// A value at the import boundary. An undeclared unit is stored as [`UNREGISTERED_UNIT`], stays viewable with the text
/// the source declared, and cannot be combined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedValue {
    value: ExactQty,
    unit: String,
    declared: String,
}

impl ImportedValue {
    /// `registered` is the unit list from the registry, which this crate sits below.
    #[must_use]
    pub fn import(value: ExactQty, declared: &str, registered: &[String]) -> Self {
        let unit = if registered.iter().any(|u| u == declared) {
            declared
        } else {
            UNREGISTERED_UNIT
        };
        Self {
            value,
            unit: unit.to_string(),
            declared: declared.to_string(),
        }
    }

    /// The value, which is viewable whatever its unit.
    #[must_use]
    pub const fn value(&self) -> ExactQty {
        self.value
    }

    /// The registered unit, or [`UNREGISTERED_UNIT`].
    #[must_use]
    pub fn unit(&self) -> &str {
        &self.unit
    }

    /// The unit text as the source declared it.
    #[must_use]
    pub fn declared(&self) -> &str {
        &self.declared
    }

    /// Adds two values in one registered unit, refusing anything else.
    pub fn checked_add(&self, rhs: &Self) -> Result<Self, UnitsError> {
        for side in [self, rhs] {
            if side.unit == UNREGISTERED_UNIT {
                return Err(UnitsError::UnregisteredUnit {
                    declared: side.declared.clone(),
                });
            }
        }
        if self.unit != rhs.unit {
            return Err(UnitsError::UnitMismatch {
                left: self.unit.clone(),
                right: rhs.unit.clone(),
            });
        }
        Ok(Self {
            value: self.value.checked_add(rhs.value)?,
            unit: self.unit.clone(),
            declared: self.declared.clone(),
        })
    }
}

// --- Chemical Species Basis Tags (BD-026, INV-014, FMINE-REF-105) ---

/// Explicit chemical reporting basis for environmental and metallurgical concentrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChemBasis {
    /// Nitrate reported as elemental Nitrogen (`mg/L as N`, `MW = 14.0067`).
    ElementalN,
    /// Nitrate reported as the nitrate ion (`mg/L as NO3`, `MW = 62.0049`).
    NitrateNO3,
    /// Weak-acid dissociable cyanide (`mg/L WAD CN`).
    CyanideWAD,
    /// Free cyanide (`mg/L Free CN`).
    CyanideFree,
    /// Total cyanide (`mg/L Total CN`).
    CyanideTotal,
    /// Acidity/alkalinity reported as `CaCO3` equivalent (`kg CaCO3 / t`).
    CaCO3Equivalent,
    /// Filtered (`0.45 um`) dissolved metal concentration.
    Dissolved,
    /// Unfiltered total recoverable metal concentration.
    TotalRecoverable,
}

/// Stoichiometric ratio `MW(NO3) / MW(N) = 62.0049 / 14.0067 = 4.426803...`.
pub const NO3_TO_N_STOICHIOMETRIC_RATIO: f64 = 62.0049 / 14.0067;

/// Concentration tagged with its chemical reporting basis (`mg/L`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChemConc {
    pub mg_per_l: f64,
    pub basis: ChemBasis,
}

impl ChemConc {
    /// Creates a basis-tagged concentration (`mg/L`).
    #[must_use]
    pub const fn new(mg_per_l: f64, basis: ChemBasis) -> Self {
        Self { mg_per_l, basis }
    }

    /// Converts between `ElementalN` and `NitrateNO3` using exact molecular weights.
    pub fn convert_basis(self, target: ChemBasis) -> Result<Self, UnitsError> {
        if self.basis == target {
            return Ok(self);
        }
        match (self.basis, target) {
            (ChemBasis::ElementalN, ChemBasis::NitrateNO3) => Ok(Self {
                mg_per_l: self.mg_per_l * NO3_TO_N_STOICHIOMETRIC_RATIO,
                basis: ChemBasis::NitrateNO3,
            }),
            (ChemBasis::NitrateNO3, ChemBasis::ElementalN) => Ok(Self {
                mg_per_l: self.mg_per_l / NO3_TO_N_STOICHIOMETRIC_RATIO,
                basis: ChemBasis::ElementalN,
            }),
            (left, right) => Err(UnitsError::ChemicalBasisMismatch { left, right }),
        }
    }

    /// Returns `Ok(true)` if `self > threshold` after enforcing identical `ChemBasis`,
    /// or `Err(UnitsError::ChemicalBasisMismatch)` (`FMINE-REF-105`) if bases differ.
    pub fn exceeds_strict(self, threshold: Self) -> Result<bool, UnitsError> {
        if self.basis != threshold.basis {
            return Err(UnitsError::ChemicalBasisMismatch {
                left: self.basis,
                right: threshold.basis,
            });
        }
        Ok(self.mg_per_l > threshold.mg_per_l)
    }

    /// The typed form of this value, for code past the import boundary. Refuses another basis (`FMINE-REF-105`)
    /// and a value that is not finite and `>= 0` (`FMINE-REF-109`); nothing is converted on the way.
    pub fn typed<B: ChemBasisTag>(self) -> Result<Conc<B>, UnitsError> {
        if self.basis != B::BASIS {
            return Err(UnitsError::ChemicalBasisMismatch {
                left: self.basis,
                right: B::BASIS,
            });
        }
        Conc::new(self.mg_per_l)
    }
}

/// A chemical reporting basis as a type, for [`Conc`] (`BD-277`, plan §25.2).
pub trait ChemBasisTag: Copy {
    /// The runtime tag that [`ChemConc`] carries for this basis.
    const BASIS: ChemBasis;
}

macro_rules! chem_basis_tags {
    ($($(#[$doc:meta])* $name:ident => $basis:ident;)*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $name;

            impl ChemBasisTag for $name {
                const BASIS: ChemBasis = ChemBasis::$basis;
            }
        )*
    };
}

chem_basis_tags! {
    /// `mg/L as N`.
    AsN => ElementalN;
    /// `mg/L as NO3`.
    AsNO3 => NitrateNO3;
    /// `mg/L WAD CN`.
    CnWad => CyanideWAD;
    /// `mg/L Free CN`.
    CnFree => CyanideFree;
    /// `mg/L Total CN`.
    CnTotal => CyanideTotal;
    /// `CaCO3` equivalent.
    AsCaCO3 => CaCO3Equivalent;
    /// Filtered (`0.45 um`) dissolved metal.
    Dissolved => Dissolved;
    /// Unfiltered total recoverable metal.
    TotalRecoverable => TotalRecoverable;
}

/// A registered stoichiometric law from basis `Self` to basis `T` (plan §25.2). Only `N` and `NO3` have one; WAD,
/// free and total cyanide, and dissolved and total metal, are different measurements, not conversions.
pub trait StoichLaw<T> {
    /// The value in basis `T` of `mg_per_l` in basis `Self`.
    fn apply(mg_per_l: f64) -> f64;
}

impl StoichLaw<AsNO3> for AsN {
    fn apply(mg_per_l: f64) -> f64 {
        mg_per_l * NO3_TO_N_STOICHIOMETRIC_RATIO
    }
}

impl StoichLaw<AsN> for AsNO3 {
    fn apply(mg_per_l: f64) -> f64 {
        mg_per_l / NO3_TO_N_STOICHIOMETRIC_RATIO
    }
}

/// Concentration in `mg/L` whose chemical basis is a type (`BD-277`, plan §25.2). A sample meets a limit only in
/// the limit's basis, and changes basis only through a registered [`StoichLaw`]. Nitrate reported as N against a
/// limit stated as NO3 (E322–E324):
///
/// ```
/// use fmine_units::{AsN, AsNO3, Conc};
/// let sample = Conc::<AsN>::new(79.0).unwrap();
/// let limit = Conc::<AsNO3>::new(50.0).unwrap();
/// let as_no3 = sample.convert::<AsNO3>().unwrap();
/// assert!((as_no3.mg_per_l() - 349.717_4).abs() < 1e-4);
/// assert!(as_no3.exceeds(limit));
/// ```
///
/// Without the conversion the comparison does not compile:
///
/// ```compile_fail,E0308
/// use fmine_units::{AsN, AsNO3, Conc};
/// let sample = Conc::<AsN>::new(79.0).unwrap();
/// let limit = Conc::<AsNO3>::new(50.0).unwrap();
/// let _ = sample.exceeds(limit);
/// ```
///
/// Nor does a conversion with no registered law:
///
/// ```compile_fail,E0277
/// use fmine_units::{CnTotal, CnWad, Conc};
/// let wad = Conc::<CnWad>::new(0.2).unwrap();
/// let _ = wad.convert::<CnTotal>();
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conc<B> {
    mg_per_l: f64,
    _basis: PhantomData<B>,
}

impl<B: ChemBasisTag> Conc<B> {
    /// A concentration of `mg_per_l` in basis `B`. Refuses a value that is not finite and `>= 0` (`FMINE-REF-109`).
    pub fn new(mg_per_l: f64) -> Result<Self, UnitsError> {
        if !mg_per_l.is_finite() || mg_per_l < 0.0 {
            return Err(UnitsError::ConcentrationOutOfDomain(mg_per_l));
        }
        Ok(Self {
            mg_per_l,
            _basis: PhantomData,
        })
    }

    /// The value in `mg/L`.
    #[must_use]
    pub const fn mg_per_l(self) -> f64 {
        self.mg_per_l
    }

    /// Whether this sample is above `limit`, which has the same basis.
    #[must_use]
    pub fn exceeds(self, limit: Self) -> bool {
        self.mg_per_l > limit.mg_per_l
    }

    /// The same concentration in basis `T`, through the registered law from `B` to `T`. Refuses a result that is
    /// not finite (`FMINE-REF-109`), so a huge value is never carried as infinity.
    pub fn convert<T: ChemBasisTag>(self) -> Result<Conc<T>, UnitsError>
    where
        B: StoichLaw<T>,
    {
        Conc::new(B::apply(self.mg_per_l))
    }

    /// The untyped form, as the import boundary holds it.
    #[must_use]
    pub const fn untyped(self) -> ChemConc {
        ChemConc::new(self.mg_per_l, B::BASIS)
    }
}

/// Simplex vector whose `N` components lie in `[0, 1]` and sum to `1.0` (`BD-027`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimplexVector<const N: usize>([f64; N]);

impl<const N: usize> SimplexVector<N> {
    /// Validates that all components are in `[0, 1]` and sum to `1.0 ± 1e-9`.
    pub fn new(values: [f64; N]) -> Result<Self, UnitsError> {
        let mut sum = 0.0_f64;
        for &v in &values {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(UnitsError::FractionOutOfBounds(v));
            }
            sum += v;
        }
        if (sum - 1.0).abs() > 1e-9 {
            return Err(UnitsError::SimplexSumInvalid(sum));
        }
        Ok(Self(values))
    }

    /// Returns the validated components.
    #[must_use]
    pub const fn components(&self) -> &[f64; N] {
        &self.0
    }
}

// --- Hazardous Byproduct Non-Monetization Guard (BD-277, G-BYPROD-1) ---

/// Hazardous process byproduct (`Hg`, `As2O3`) that cannot be monetized or credited to AISC.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HazardousByproduct {
    /// Captured elemental mercury (`tonnes Hg`), e.g. Veladero (`61 t` stored in 2024).
    ElementalMercury { tonnes: f64 },
    /// Captured arsenic trioxide / scorodite residue (`tonnes`).
    ArsenicResidue { tonnes: f64 },
}

/// Long-term storage and stewardship liability schedule for a hazardous byproduct (`G-BYPROD-1`).
#[derive(Debug, Clone, PartialEq)]
pub struct StorageLiabilitySchedule {
    pub cumulative_tonnes: f64,
    pub annual_stewardship_cost: Money,
    pub horizon_years: u32,
}

impl HazardousByproduct {
    /// Maps a hazardous byproduct strictly to a storage liability schedule (`G-BYPROD-1`).
    /// No method exists to convert `HazardousByproduct` into positive revenue or AISC credit.
    #[must_use]
    pub fn into_storage_liability(
        self,
        cost_per_tonne_year: Money,
        horizon_years: u32,
    ) -> StorageLiabilitySchedule {
        let tonnes = match self {
            Self::ElementalMercury { tonnes } | Self::ArsenicResidue { tonnes } => tonnes.max(0.0),
        };
        let annual_minor = ((cost_per_tonne_year.minor as f64) * tonnes).round() as i128;
        StorageLiabilitySchedule {
            cumulative_tonnes: tonnes,
            annual_stewardship_cost: Money::from_minor(cost_per_tonne_year.ccy, annual_minor),
            horizon_years,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Euclid in `u128` throughout, as `gcd_i128` was before its 64-bit finish.
    fn gcd_reference(mut a: u128, mut b: u128) -> u128 {
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        if a == 0 { 1 } else { a }
    }

    #[test]
    fn test_gcd_and_division_fast_paths_equal_128_bit_arithmetic() {
        let mut state = 0x5EED_0000_0000_0024_u64;
        let mut next = || {
            // SplitMix64.
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let edges = [
            0,
            1,
            2,
            u128::from(u64::MAX),
            u128::from(u64::MAX) + 1,
            1 << 127,
            u128::MAX,
        ];
        for &a in &edges {
            for &b in &edges {
                assert_eq!(gcd_i128(a, b), gcd_reference(a, b), "gcd({a}, {b})");
            }
        }
        for i in 0..40_000_u32 {
            let wide = |hi: u64, lo: u64| (u128::from(hi) << 64) | u128::from(lo);
            let (x, y) = match i % 4 {
                0 => (u128::from(next() >> 40), u128::from(next() >> 40)),
                1 => (u128::from(next()), u128::from(next())),
                2 => (wide(next() >> 1, next()), u128::from(next())),
                _ => (wide(next() >> 1, next()), wide(next() >> 1, next())),
            };
            // A shared factor of at most 2^20 on operands below 2^99, so the gcd is often more than 1 and the 64-bit
            // finish starts mid-way.
            let k = u128::from(next() >> 44) + 1;
            for (a, b) in [
                (x, y),
                (y, x),
                ((x >> 28) * k, (y >> 28) * k),
                (x, 0),
                (0, y),
            ] {
                let g = gcd_i128(a, b);
                assert_eq!(g, gcd_reference(a, b), "gcd({a}, {b})");
                // As ExactQty uses it: a signed value divided by the gcd of its magnitude and another.
                let Ok(n) = i128::try_from(a) else { continue };
                let Ok(g) = i128::try_from(g) else { continue };
                for n in [n, -n] {
                    assert_eq!(div_by_gcd(n, g), n / g, "{n} / {g}");
                }
            }
        }
        for n in [
            i128::from(i64::MIN),
            i128::from(i64::MIN) - 1,
            i128::from(i64::MAX) + 1,
            i128::MIN + 1,
        ] {
            for g in [1, 2, 3, i128::from(i64::MAX), i128::from(i64::MAX) + 1] {
                assert_eq!(div_by_gcd(n, g), n / g, "{n} / {g}");
            }
        }
    }

    /// PO-UNIT-3 (BD-024): splitting or merging lots leaves the blended grade and the contained metal unchanged.
    /// Seeded, on float masses, so the tolerance is relative.
    #[test]
    fn test_po_unit_3_split_and_merge_preserve_grade_and_metal() {
        use fmine_core::rand::{PhiloxStream, RngKey};
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 24,
            partition: 0,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
        let metal = |lots: &[DryMassGrade<Contained>]| -> f64 {
            lots.iter().map(|&(m, g)| metal_grams(m, g).value()).sum()
        };
        for _ in 0..2_000 {
            let n = 1 + (rng.next_u64() % 8) as usize;
            let lots: Vec<DryMassGrade<Contained>> = (0..n)
                .map(|_| {
                    (
                        Qty::new(1.0 + rng.next_f64_open01() * 5_000.0),
                        Grade::from_g_per_t(rng.next_f64_open01() * 30.0),
                    )
                })
                .collect();
            let (mass, grade) = mass_weighted_mean(&lots).expect("positive mass");

            let mut split = Vec::with_capacity(2 * n);
            for &(m, g) in &lots {
                let part = rng.next_f64_open01();
                split.push((Qty::new(m.value() * part), g));
                split.push((Qty::new(m.value() * (1.0 - part)), g));
            }
            let (split_mass, split_grade) = mass_weighted_mean(&split).expect("positive mass");
            assert!(close(mass.value(), split_mass.value()));
            assert!(close(grade.g_per_t(), split_grade.g_per_t()));
            assert!(close(metal(&lots), metal(&split)));

            let merged: Vec<DryMassGrade<Contained>> = lots
                .chunks(2)
                .map(|pair| mass_weighted_mean(pair).expect("positive mass"))
                .collect();
            let (merged_mass, merged_grade) = mass_weighted_mean(&merged).expect("positive mass");
            assert!(close(mass.value(), merged_mass.value()));
            assert!(close(grade.g_per_t(), merged_grade.g_per_t()));
            assert!(close(metal(&lots), metal(&merged)));
        }
    }

    /// BD-026: the run-time half of the rule, next to the compile-fail doctest on `Money`.
    #[test]
    fn test_money_checked_add_refuses_a_currency_mismatch() {
        let usd = Money {
            ccy: Currency::USD,
            minor: 10_000,
        };
        let cad = Money {
            ccy: Currency::CAD,
            minor: 10_000,
        };
        let err = usd.checked_add(cad).expect_err("two currencies");
        assert_eq!(
            err,
            UnitsError::CurrencyMismatch {
                left: Currency::USD,
                right: Currency::CAD,
            }
        );
        assert_eq!(err.refusal_code(), Some("FMINE-REF-105"));
        assert_eq!(usd.checked_add(usd).expect("one currency").minor, 20_000);
    }

    fn registered() -> Vec<String> {
        vec!["t".to_string(), "kt".to_string()]
    }

    fn imported(amount: i128, unit: &str) -> ImportedValue {
        ImportedValue::import(ExactQty::from_integer(amount), unit, &registered())
    }

    /// BD-027, plan §25: an undeclared unit is stored as `UNREGISTERED_UNIT`, is viewable, and cannot be combined.
    #[test]
    fn test_unregistered_unit_is_viewable_and_refused_in_a_sum() {
        let odd = imported(7, "bushel");
        assert_eq!(odd.unit(), UNREGISTERED_UNIT);
        assert_eq!(odd.declared(), "bushel");
        assert_eq!(odd.value(), ExactQty::from_integer(7));
        for pair in [
            (&odd, &imported(1, "t")),
            (&imported(1, "t"), &odd),
            (&odd, &odd),
        ] {
            let err = pair.0.checked_add(pair.1).expect_err("unregistered");
            assert_eq!(err.refusal_code(), Some("FMINE-REF-107"));
            assert!(err.to_string().contains("bushel"));
        }
    }

    #[test]
    fn test_two_registered_units_refuse_and_one_unit_adds() {
        let err = imported(1, "t")
            .checked_add(&imported(1, "kt"))
            .expect_err("two units");
        assert_eq!(err.refusal_code(), Some("FMINE-REF-105"));
        let sum = imported(1, "t")
            .checked_add(&imported(2, "t"))
            .expect("one unit");
        assert_eq!((sum.value(), sum.unit()), (ExactQty::from_integer(3), "t"));
    }

    /// The codes these errors carry mean what `registries/refusals.toml` says they mean.
    #[test]
    fn test_refusal_codes_match_the_registry_rows() {
        let registry = include_str!("../../../registries/refusals.toml");
        for (code, key) in [
            ("FMINE-REF-105", "basis_mismatch"),
            ("FMINE-REF-107", "undeclared_unit_basis_or_tz"),
        ] {
            let row = format!("code = \"{code}\"\nfamily = \"1xx\"\nkey = \"{key}\"");
            assert!(registry.contains(&row), "{code} is not {key}");
        }
    }

    /// BD-328.S3: a fraction or moisture outside its interval refuses with 109 (outside its physical domain),
    /// carrying the value as given; nothing is moved to the nearest bound.
    #[test]
    fn test_fraction_outside_unit_interval_refuses_109_never_clamps() {
        for v in [1.000_001, -0.0001, f64::NAN, f64::INFINITY] {
            let err = MassFraction::new(v).expect_err("outside [0, 1]");
            assert_eq!(err.refusal_code(), Some("FMINE-REF-109"));
            assert!(
                matches!(err, UnitsError::FractionOutOfBounds(x) if x.to_bits() == v.to_bits())
            );
        }
        let err = MoistureFraction::new(1.0).expect_err("moisture is below 1");
        assert_eq!(err.refusal_code(), Some("FMINE-REF-109"));
        assert_eq!(
            err.to_string(),
            "FMINE-REF-109: moisture fraction 1 outside [0.0, 1.0)"
        );
        assert_eq!(MassFraction::new(1.0).map(MassFraction::value), Ok(1.0));
    }

    #[test]
    fn test_wet_to_dry_and_contained_metal() {
        let wet = Qty::<Mass, Wet>::new(1_000.0);
        let moisture = MoistureFraction::new(0.08).expect("valid moisture");
        let dry = wet_to_dry(wet, moisture);
        assert!((dry.value() - 920.0).abs() < 1e-12);

        let g1 = Grade::<Contained>::from_g_per_t(2.5);
        let g2 = Grade::<Contained>::from_g_per_t(1.5);
        let (tot_dry, blended) =
            mass_weighted_mean(&[(dry, g1), (Qty::new(920.0), g2)]).expect("valid weighted mean");
        assert!((tot_dry.value() - 1_840.0).abs() < 1e-12);
        assert!((blended.g_per_t() - 2.0).abs() < 1e-12);

        let rec = MassFraction::new(0.89).expect("valid recovery");
        let rec_grade = blended.apply_recovery(rec);
        let rec_grams = metal_grams(tot_dry, rec_grade);
        assert!((rec_grams.value() - 1_840.0 * 2.0 * 0.89).abs() < 1e-9);
    }

    #[test]
    fn test_exactqty_add_sub_neg_cmp_known_answers() {
        let q = |n, d| ExactQty::new(n, d).expect("valid");
        assert_eq!(q(1, 3).checked_add(q(1, 6)), Ok(q(1, 2)));
        assert_eq!(q(1, 3).checked_sub(q(1, 2)), Ok(q(-1, 6)));
        assert_eq!(q(3, 4).checked_neg(), Ok(q(-3, 4)));
        assert_eq!(q(-1, 2).checked_cmp(q(1, 3)), Ok(Ordering::Less));
        assert_eq!(q(2, 4).checked_cmp(q(1, 2)), Ok(Ordering::Equal));
        assert_eq!(q(7, 3).checked_cmp(q(-7, 3)), Ok(Ordering::Greater));
        // A negative denominator is moved to the numerator; i128::MIN cannot be negated.
        assert_eq!(q(1, -2), q(-1, 2));
        assert_eq!(ExactQty::new(i128::MIN, -1), Err(UnitsError::Overflow));
        assert_eq!(q(-5, 3).signum(), -1);
    }

    #[test]
    fn test_exactqty_add_overflow_is_error() {
        let big = ExactQty::from_integer(i128::MAX);
        assert_eq!(
            big.checked_add(ExactQty::from_integer(1)),
            Err(UnitsError::Overflow)
        );
        assert_eq!(
            ExactQty::from_integer(i128::MIN).checked_neg(),
            Err(UnitsError::Overflow)
        );
        // Coprime denominators near the limit overflow in the common denominator.
        let a = ExactQty::new(1, i128::MAX).expect("valid");
        let b = ExactQty::new(1, i128::MAX - 1).expect("valid");
        assert_eq!(a.checked_add(b), Err(UnitsError::Overflow));
        assert_eq!(
            big.checked_cmp(ExactQty::new(1, 3).expect("valid")),
            Err(UnitsError::Overflow)
        );
    }

    #[test]
    fn test_exactqty_from_decimal_str_exact() {
        let q = |n, d| ExactQty::new(n, d).expect("valid");
        // -37.899642999999998 = -37899642999999998 / 10^15, already in lowest terms (the numerator is even and
        // not a multiple of 5; 10^15 = 2^15 · 5^15, gcd 2).
        assert_eq!(
            ExactQty::from_decimal_str("-37.899642999999998"),
            Ok(q(-18_949_821_499_999_999, 500_000_000_000_000))
        );
        for (text, n, d) in [
            ("0", 0, 1),
            ("1691", 1691, 1),
            ("+2.50", 5, 2),
            (".5", 1, 2),
            ("1.", 1, 1),
            ("1.5E-3", 3, 2000),
            ("2.5e2", 250, 1),
            ("-0.125", -1, 8),
        ] {
            assert_eq!(ExactQty::from_decimal_str(text), Ok(q(n, d)), "{text}");
        }
        for text in [
            "", "-", ".", "1,000", "1.2.3", "0x10", "1e", "e5", "--1", "1e40", "1 ",
        ] {
            assert_eq!(
                ExactQty::from_decimal_str(text),
                Err(UnitsError::Overflow),
                "{text:?}"
            );
        }
    }

    #[test]
    fn decimal_exponent_capacity_refuses_without_wrapping_or_panicking() {
        for text in [
            "1.0e-2147483648",
            "0.25e-2147483647",
            "1e2147483647",
            "1e-2147483648",
        ] {
            assert_eq!(ExactQty::from_decimal_str(text), Err(UnitsError::Overflow));
        }
    }

    #[test]
    fn test_exact_statutory_conversions_10k_roundtrip() {
        for i in 1..=10_000_i128 {
            let oz = ExactQty::new(i, 100).expect("valid exact qty");
            let g = oz.troy_oz_to_grams().expect("oz -> g");
            let back = g.grams_to_troy_oz().expect("g -> oz");
            assert_eq!(oz, back, "troy oz roundtrip failed at {i}");

            let lb = ExactQty::new(i, 50).expect("valid lb");
            let g_lb = lb.avdp_lb_to_grams().expect("lb -> g");
            let back_lb = g_lb.grams_to_avdp_lb().expect("g -> lb");
            assert_eq!(lb, back_lb, "avoirdupois lb roundtrip failed at {i}");

            let oz_st = ExactQty::new(i, 10).expect("valid oz/st");
            let gpt = oz_st.oz_per_st_to_g_per_t().expect("oz/st -> g/t");
            let back_oz_st = gpt.g_per_t_to_oz_per_st().expect("g/t -> oz/st");
            assert_eq!(oz_st, back_oz_st, "oz/st roundtrip failed at {i}");
        }
    }

    #[test]
    fn test_money_pro_rata_conservation() {
        let total = Money::from_minor(Currency::USD, 1_000_003);
        let weights = [33_u64, 33, 34];
        let parts = total.allocate_pro_rata(&weights).expect("pro-rata");
        let sum: i128 = parts.iter().map(|m| m.minor).sum();
        assert_eq!(sum, total.minor);
    }

    #[test]
    fn test_nitrate_basis_conversion() {
        // A groundwater sample at 79 mg/L as N is 349.717 mg/L as NO3, above the 50 mg/L WHO limit.
        let sample_as_n = ChemConc::new(79.0, ChemBasis::ElementalN);
        let who_limit_no3 = ChemConc::new(50.0, ChemBasis::NitrateNO3);

        // test_chemical_basis_refuses_105: comparing without conversion is a basis mismatch (§8.4's 105; plan
        // §25), not 107 (undeclared unit on import).
        let err = sample_as_n
            .exceeds_strict(who_limit_no3)
            .expect_err("must refuse mixed basis");
        assert_eq!(err.refusal_code(), Some("FMINE-REF-105"));

        // Converting to NitrateNO3 reveals the 7x exceedance.
        let sample_as_no3 = sample_as_n
            .convert_basis(ChemBasis::NitrateNO3)
            .expect("stoichiometric N -> NO3 conversion");
        assert!((sample_as_no3.mg_per_l - 349.7174).abs() < 0.01);
        assert!(
            sample_as_no3
                .exceeds_strict(who_limit_no3)
                .expect("same basis comparison")
        );
    }

    /// BD-277: the typed form gives the same known answer as the import-boundary form, bit for bit, and the import
    /// boundary hands over only a value of the expected basis.
    #[test]
    fn test_typed_nitrate_matches_the_untyped_law_and_refuses_another_basis() {
        let sample = ChemConc::new(79.0, ChemBasis::ElementalN);
        let typed: Conc<AsN> = sample.typed().expect("as N");
        let as_no3 = typed.convert::<AsNO3>().expect("finite");
        let untyped = sample.convert_basis(ChemBasis::NitrateNO3).expect("law");
        assert_eq!(as_no3.mg_per_l().to_bits(), untyped.mg_per_l.to_bits());
        assert_eq!(as_no3.untyped(), untyped);
        assert!((as_no3.mg_per_l() - 349.7174).abs() < 1e-4);
        assert!(as_no3.exceeds(Conc::new(50.0).expect("limit")));
        assert!(!as_no3.exceeds(Conc::new(400.0).expect("limit")));
        assert!(
            !as_no3.exceeds(as_no3),
            "a sample at the limit does not exceed it"
        );
        let back = as_no3.convert::<AsN>().expect("finite");
        assert_eq!(
            back.mg_per_l().to_bits(),
            untyped
                .convert_basis(ChemBasis::ElementalN)
                .unwrap()
                .mg_per_l
                .to_bits()
        );
        assert!((back.mg_per_l() - 79.0).abs() < 1e-12);
        let mut rng = fmine_core::rand::PhiloxStream::new(fmine_core::rand::RngKey {
            seed_root: 277,
            partition: 0,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        for _ in 0..10_000 {
            let v = rng.next_f64_open01() * 10_f64.powi((rng.next_u64() % 12) as i32 - 4);
            let (n, no3) = (
                ChemConc::new(v, ChemBasis::ElementalN),
                ChemConc::new(v, ChemBasis::NitrateNO3),
            );
            let typed_up = n.typed::<AsN>().unwrap().convert::<AsNO3>().unwrap();
            let typed_down = no3.typed::<AsNO3>().unwrap().convert::<AsN>().unwrap();
            assert_eq!(
                typed_up.untyped(),
                n.convert_basis(ChemBasis::NitrateNO3).unwrap()
            );
            assert_eq!(
                typed_down.untyped(),
                no3.convert_basis(ChemBasis::ElementalN).unwrap()
            );
        }

        let err = sample.typed::<AsNO3>().expect_err("as N is not as NO3");
        assert_eq!(
            err,
            UnitsError::ChemicalBasisMismatch {
                left: ChemBasis::ElementalN,
                right: ChemBasis::NitrateNO3,
            }
        );
        assert_eq!(err.refusal_code(), Some("FMINE-REF-105"));
        let wad = ChemConc::new(0.2, ChemBasis::CyanideWAD);
        assert!(wad.typed::<CnTotal>().is_err());
        assert_eq!(wad.typed::<CnWad>().map(Conc::mg_per_l), Ok(0.2));
    }

    /// BD-277: a concentration that is negative or not finite is refused with 109, never held, and a conversion that
    /// would overflow is refused too.
    #[test]
    fn test_concentration_outside_its_domain_refuses_109() {
        for v in [-0.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = Conc::<AsN>::new(v).expect_err("outside its domain");
            assert_eq!(err.refusal_code(), Some("FMINE-REF-109"));
            assert!(
                matches!(err, UnitsError::ConcentrationOutOfDomain(x) if x.to_bits() == v.to_bits())
            );
            let err = ChemConc::new(v, ChemBasis::ElementalN)
                .typed::<AsN>()
                .expect_err("outside its domain");
            assert_eq!(err.refusal_code(), Some("FMINE-REF-109"));
        }
        assert_eq!(Conc::<AsN>::new(0.0).map(Conc::mg_per_l), Ok(0.0));
        let huge = Conc::<AsN>::new(f64::MAX).expect("finite");
        let err = huge.convert::<AsNO3>().expect_err("overflows");
        assert!(matches!(err, UnitsError::ConcentrationOutOfDomain(x) if x.is_infinite()));
        assert!(
            UnitsError::ConcentrationOutOfDomain(-1.0)
                .to_string()
                .starts_with("FMINE-REF-109")
        );
    }

    #[test]
    fn test_hazardous_byproduct_cannot_monetize() {
        // Veladero 2024 stored mercury: 61 tonnes + 48 tonnes produced.
        let hg = HazardousByproduct::ElementalMercury { tonnes: 109.0 };
        let schedule = hg.into_storage_liability(Money::from_major(Currency::USD, 1_200), 30);
        assert_eq!(schedule.cumulative_tonnes, 109.0);
        assert_eq!(schedule.horizon_years, 30);
        assert!(schedule.annual_stewardship_cost.minor > 0);
    }

    #[test]
    fn test_money_try_from_millions_f64_and_fx_rate_positive_guards() {
        let m = Money::try_from_millions_f64(Currency::USD, 12.345).unwrap();
        assert_eq!(m.minor, 123_450_000_000);
        assert_eq!(
            Money::try_from_millions_f64(Currency::USD, -0.5)
                .unwrap()
                .minor,
            -5_000_000_000
        );
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0e29, -1.0e29] {
            assert_eq!(
                Money::try_from_millions_f64(Currency::USD, bad),
                Err(UnitsError::Overflow),
                "expected Overflow refusal for {bad:?}"
            );
        }

        let fx = FxRate::try_new(Currency::USD, Currency::CAD, 135, 100).unwrap();
        let cad = fx.convert(Money::from_major(Currency::USD, 200)).unwrap();
        assert_eq!(cad, Money::from_major(Currency::CAD, 270));

        for (num, den) in [(0, 100), (-135, 100), (135, 0), (135, -100), (-1, -1)] {
            let err = FxRate::try_new(Currency::USD, Currency::CAD, num, den).unwrap_err();
            assert_eq!(err.refusal_code(), Some("FMINE-REF-109"));
            let raw = FxRate {
                from: Currency::USD,
                to: Currency::CAD,
                rate_num: num,
                rate_den: den,
            };
            assert_eq!(
                raw.convert(Money::from_major(Currency::USD, 100)),
                Err(UnitsError::InvalidFxRate {
                    rate_num: num,
                    rate_den: den,
                })
            );
        }
    }
}
