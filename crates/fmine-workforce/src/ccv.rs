//! Determinism: BitwisePortable
//! Critical Control Verification (CCV) evidence state across `>= 3` Material Unwanted Events
//! (MUEs) (`BD-249`, `GATE-MUST-02`, `G-MUST-6`, `GB-43`, plan §19.5, §19.9).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::det::{exp, ln};
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{MassFraction, Neutral, Qty};

/// Zero-sized phantom dimension marker for Shannon entropy in bits (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bits;

/// Zero-sized phantom dimension marker for Type-I significance level `alpha in (0, 1)` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignificanceAlpha;

/// Minimum distinct MUEs required by `GATE-MUST-02` / `BD-249`.
pub const GATE_MUST_02_MIN_MUES: usize = 3;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

// Lanczos log-gamma + Lentz continued-fraction regularized incomplete beta (`BitwisePortable`).
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z1 = z - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z1 + i as f64);
    }
    let t = z1 + 7.5;
    0.5 * ln(2.0 * core::f64::consts::PI) + (z1 + 0.5) * ln(t) - t + ln(x)
}

fn reg_incomplete_beta(x: f64, a: f64, b: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let cf = |xx: f64, aa: f64, bb: f64| -> f64 {
        let mut c = 1.0_f64;
        let mut d = 1.0 - (aa + bb) * xx / (aa + 1.0);
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        d = 1.0 / d;
        let mut h = d;
        for m in 1..=200 {
            let mf = m as f64;
            let m2 = 2.0 * mf;
            let num_e = mf * (bb - mf) * xx / ((aa + m2 - 1.0) * (aa + m2));
            d = 1.0 + num_e * d;
            if d.abs() < 1e-30 {
                d = 1e-30;
            }
            c = 1.0 + num_e / c;
            if c.abs() < 1e-30 {
                c = 1e-30;
            }
            d = 1.0 / d;
            h *= d * c;
            let num_o = -(aa + mf) * (aa + bb + mf) * xx / ((aa + m2) * (aa + m2 + 1.0));
            d = 1.0 + num_o * d;
            if d.abs() < 1e-30 {
                d = 1e-30;
            }
            c = 1.0 + num_o / c;
            if c.abs() < 1e-30 {
                c = 1e-30;
            }
            d = 1.0 / d;
            let delta = d * c;
            h *= delta;
            if (delta - 1.0).abs() < 1e-13 {
                break;
            }
        }
        h
    };
    let bt = exp(ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * ln(x) + b * ln(1.0 - x));
    if x < (a + 1.0) / (a + b + 2.0) {
        (bt * cf(x, a, b) / a).clamp(0.0, 1.0)
    } else {
        (1.0 - bt * cf(1.0 - x, b, a) / b).clamp(0.0, 1.0)
    }
}

fn beta_quantile(p: f64, a: f64, b: f64) -> f64 {
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if reg_incomplete_beta(mid, a, b) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn shannon_entropy_bits(counts: &[u64]) -> f64 {
    let total: u64 = counts.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let inv_ln2 = 1.0 / core::f64::consts::LN_2;
    let tf = total as f64;
    let mut h = 0.0_f64;
    for &c in counts {
        if c > 0 {
            let p = (c as f64) / tf;
            h -= p * ln(p) * inv_ln2;
        }
    }
    h.max(0.0)
}

/// Specific anti-Goodhart suppression alarm (`G-MUST-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcvSuppressionAlarm {
    TickAndFlickSuppressionAlarm,
}

/// Evidence state for one MUE's Critical Control Verification stream (`BD-249`, `G-MUST-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcvControlState {
    VerifiedCurrent,
    Stale,
    Unverified,
    Conflicted(CcvSuppressionAlarm),
}

/// Site safety-function attested freshness policy for one MUE (`GATE-MUST-02`).
#[derive(Debug, Clone, PartialEq)]
pub struct MueFreshnessPolicy {
    pub max_verification_age_hours: u64,
    /// Non-empty attestation identifier from the site's safety function (`FMINE-REF-201` if empty).
    pub safety_function_attestation_ref: String,
    pub min_answer_entropy_bits: Qty<Bits>,
    pub audit_alpha: Qty<SignificanceAlpha>,
}

/// One MUE's routine CCV stream and optional blinded independent random audit (`BD-249`).
#[derive(Debug, Clone, PartialEq)]
pub struct MueCcvStream {
    pub mue_id: String,
    pub critical_control_id: String,
    pub policy: MueFreshnessPolicy,
    pub routine_checks_n: u64,
    pub routine_defects_x: u64,
    /// Hours elapsed since the most recent completed field verification (`None` -> `Unverified`).
    pub hours_since_last_verification: Option<u64>,
    /// Independent blinded random audit `(m, k)` (`None` if not yet audited).
    pub random_audit_m_k: Option<(u64, u64)>,
    pub answer_signature_counts: Vec<u64>,
    pub photo_timestamps_valid: bool,
}

/// Portfolio-level CCV evidence state evaluation request for one site (`BD-249`, `GATE-MUST-02`).
#[derive(Debug, Clone, PartialEq)]
pub struct MueCcvPortfolioInput {
    pub site_id: String,
    pub streams: Vec<MueCcvStream>,
}

/// Evaluated evidence state for one MUE critical-control stream.
#[derive(Debug, Clone, PartialEq)]
pub struct MueCcvEvaluation {
    pub mue_id: String,
    pub critical_control_id: String,
    pub state: CcvControlState,
    pub routine_checks_n: u64,
    pub qp_upper_95: Option<MassFraction>,
    pub e_value_conservative: Option<Qty<Neutral>>,
    pub answer_entropy_bits: Qty<Bits>,
    pub investigation_case_id: Option<String>,
    pub reasons: Vec<String>,
}

/// Site-level MUE CCV evidence portfolio report (`GATE-MUST-02`, `G-MUST-6`, `INV-002`).
#[derive(Debug, Clone, PartialEq)]
pub struct MueCcvPortfolioReport {
    pub site_id: String,
    pub distinct_mue_count: usize,
    pub meets_gate_must_02_min_mues: bool,
    pub verified_current_count: usize,
    pub stale_or_unverified_count: usize,
    pub conflicted_count: usize,
    pub evaluations: Vec<MueCcvEvaluation>,
    pub regulatory_compliance_claim: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Evaluate CCV evidence state across a site's MUEs with attested freshness policies and
/// anti-Goodhart `G-MUST-6` suppression monitoring (`BD-249`, `GATE-MUST-02`).
pub fn evaluate_mue_ccv_portfolio(
    input: &MueCcvPortfolioInput,
) -> Result<MueCcvPortfolioReport, Refusal> {
    if input.site_id.trim().is_empty() {
        return Err(domain_err("CCV portfolio: site_id must be non-empty"));
    }
    if input.streams.is_empty() {
        return Err(domain_err("CCV portfolio: streams must be non-empty"));
    }

    let mut distinct_mues = BTreeSet::new();
    let mut evaluations = Vec::with_capacity(input.streams.len());
    let mut verified_current_count = 0usize;
    let mut stale_or_unverified_count = 0usize;
    let mut conflicted_count = 0usize;

    for st in &input.streams {
        if st.mue_id.trim().is_empty() || st.critical_control_id.trim().is_empty() {
            return Err(domain_err(
                "CCV stream: mue_id and critical_control_id must be non-empty",
            ));
        }
        if st.policy.safety_function_attestation_ref.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::NoClaimInDomain201,
                format!(
                    "GATE-MUST-02: MUE '{}' control '{}' lacks a site safety-function freshness \
                     attestation reference",
                    st.mue_id, st.critical_control_id
                ),
            ));
        }
        if st.policy.max_verification_age_hours == 0 {
            return Err(domain_err("max_verification_age_hours must be > 0"));
        }
        let audit_alpha = st.policy.audit_alpha.value();
        let min_entropy = st.policy.min_answer_entropy_bits.value();
        if !(audit_alpha.is_finite() && audit_alpha > 0.0 && audit_alpha < 1.0) {
            return Err(domain_err("audit_alpha must lie in (0, 1)"));
        }
        if !min_entropy.is_finite() || min_entropy < 0.0 {
            return Err(domain_err("min_answer_entropy_bits must be >= 0"));
        }
        if st.routine_defects_x > st.routine_checks_n {
            return Err(domain_err(
                "routine_defects_x cannot exceed routine_checks_n",
            ));
        }
        distinct_mues.insert(st.mue_id.clone());

        let entropy = shannon_entropy_bits(&st.answer_signature_counts);
        let qp_upper_95 = if st.routine_checks_n == 0 {
            None
        } else if st.routine_defects_x == 0 {
            Some(1.0 - exp(ln(0.05) / (st.routine_checks_n as f64)))
        } else if st.routine_defects_x == st.routine_checks_n {
            Some(1.0)
        } else {
            Some(beta_quantile(
                0.95,
                (st.routine_defects_x as f64) + 1.0,
                (st.routine_checks_n - st.routine_defects_x) as f64,
            ))
        };

        let mut conflict_reasons = Vec::new();
        let mut e_val = None;

        if st.routine_checks_n > 0 {
            if let Some((m, k)) = st.random_audit_m_k {
                if m == 0 || k > m {
                    return Err(domain_err("random audit requires m > 0 and k <= m"));
                }
                let p_lo = beta_quantile(0.05, (k as f64) + 0.5, ((m - k) as f64) + 0.5);
                let n_f = st.routine_checks_n as f64;
                let p_zero_lo = exp(n_f * ln(1.0 - p_lo));
                let q1 = 0.10_f64;
                let e = if st.routine_defects_x == 0 {
                    exp(n_f * (ln(1.0 - q1 * p_lo) - ln(1.0 - p_lo)))
                } else {
                    let xf = st.routine_defects_x as f64;
                    exp(xf * ln(q1) + (n_f - xf) * (ln(1.0 - q1 * p_lo) - ln(1.0 - p_lo)))
                };
                e_val = Some(e);
                let ville = 1.0 / audit_alpha;
                if st.routine_defects_x == 0 && p_zero_lo < audit_alpha {
                    conflict_reasons.push(format!(
                        "G-MUST-6: zero-defect streak P(X=0|p_lo={p_lo:.4})={p_zero_lo:.3e} < alpha={audit_alpha:.3}"
                    ));
                }
                if e >= ville {
                    conflict_reasons.push(format!(
                        "G-MUST-6: anti-Goodhart e-value {e:.2e} >= Ville threshold {ville:.1}"
                    ));
                }
            }
            if entropy < min_entropy {
                conflict_reasons.push(format!(
                    "G-MUST-6: checklist answer entropy {entropy:.3} bits < {min_entropy:.3} bits"
                ));
            }
            if !st.photo_timestamps_valid {
                conflict_reasons
                    .push("G-MUST-6: photo/timestamp integrity check failed".to_string());
            }
        }

        let (state, investigation_case_id, reasons) = if !conflict_reasons.is_empty() {
            conflicted_count += 1;
            let mut ce = Encoder::new_frame(*b"CCVC", 1);
            ce.put_str(&input.site_id);
            ce.put_str(&st.mue_id);
            ce.put_str(&st.critical_control_id);
            ce.put_u64(st.routine_checks_n);
            let h = blake3_hash(&ce.finish()).to_hex();
            (
                CcvControlState::Conflicted(CcvSuppressionAlarm::TickAndFlickSuppressionAlarm),
                Some(format!("INV-CCV-{}", &h[..12])),
                conflict_reasons,
            )
        } else {
            match st.hours_since_last_verification {
                None => {
                    stale_or_unverified_count += 1;
                    (
                        CcvControlState::Unverified,
                        None,
                        vec!["no field verification recorded".to_string()],
                    )
                }
                Some(age) if age > st.policy.max_verification_age_hours => {
                    stale_or_unverified_count += 1;
                    (
                        CcvControlState::Stale,
                        None,
                        vec![format!(
                            "last verification age {age}h exceeds attested freshness limit {}h",
                            st.policy.max_verification_age_hours
                        )],
                    )
                }
                Some(_) if st.routine_checks_n == 0 => {
                    stale_or_unverified_count += 1;
                    (
                        CcvControlState::Unverified,
                        None,
                        vec!["zero verifications recorded in current window".to_string()],
                    )
                }
                Some(_) => {
                    verified_current_count += 1;
                    (CcvControlState::VerifiedCurrent, None, Vec::new())
                }
            }
        };

        let qp_upper_95_typed = qp_upper_95
            .map(|q| {
                MassFraction::new(q)
                    .map_err(|_| domain_err(format!("qp_upper_95 out of [0, 1]: {q}")))
            })
            .transpose()?;
        evaluations.push(MueCcvEvaluation {
            mue_id: st.mue_id.clone(),
            critical_control_id: st.critical_control_id.clone(),
            state,
            routine_checks_n: st.routine_checks_n,
            qp_upper_95: qp_upper_95_typed,
            e_value_conservative: e_val.map(Qty::new),
            answer_entropy_bits: Qty::new(entropy),
            investigation_case_id,
            reasons,
        });
    }

    let distinct_mue_count = distinct_mues.len();
    let mut enc = Encoder::new_frame(*b"MCCV", 1);
    enc.put_str(&input.site_id);
    enc.put_u64(distinct_mue_count as u64);
    enc.put_u64(verified_current_count as u64);
    enc.put_u64(conflicted_count as u64);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(MueCcvPortfolioReport {
        site_id: input.site_id.clone(),
        distinct_mue_count,
        meets_gate_must_02_min_mues: distinct_mue_count >= GATE_MUST_02_MIN_MUES,
        verified_current_count,
        stale_or_unverified_count,
        conflicted_count,
        evaluations,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}
