//! The eight drillhole record types of plan §12.1, their checks and their canonical bytes (`BD-163`).
//! Determinism: BitwisePortable (integer, byte and comparison operations only).
//!
//! - **Records.** [`Collar`], [`Survey`], [`Interval`], [`Sample`], [`Dispatch`], [`AssayResult`],
//!   [`QcInsertion`] and [`LabCertificate`], each named by its own id. [`DrillRecord`] holds any one of them.
//! - **Checks.** [`DrillRecord::validate`] refuses a record that is not physically or formally possible on its own:
//!   an interval whose `to` is not past its `from`, a dip outside ±90°, an assay mass fraction outside [0, 1]
//!   (Porgera's database held S > 100%, plan §12.1), a "no survey" station that carries an orientation. Checks
//!   between records (a survey of a hole with no collar) are the commit-time law's, in [`crate::store`].
//! - **Bytes.** [`encode_version`] writes one ledger version: an `FMNE` frame tagged `DRLR`, version 1, holding the
//!   record and, for a correction, its reason. [`decode_version`] reads it back and refuses a frame whose bytes are
//!   not the ones [`encode_version`] would write for what it holds, so every version has exactly one encoding.
//!   Floats are stored as IEEE-754 bits; `-0.0` is written as `0.0`; a non-finite float is refused.

use std::collections::BTreeSet;
use std::fmt;

use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Length, Qty};

use crate::{
    BulkDensity, Degrees, DryBulkDensity, Grams, ImpactParameter, MassFraction, Percent,
    RecoveryPercent, RockMassIndex, RqdPercent, WorkIndex,
};

/// Frame tag of one record version.
pub const RECORD_TAG: [u8; 4] = *b"DRLR";
/// Frame version written and read.
pub const RECORD_VERSION: u16 = 1;
/// Longest record id, in bytes.
pub const MAX_ID_BYTES: usize = 128;
/// Longest free-text field (lithology, lab name, correction reason), in bytes.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Most ids one record may list (a sample's intervals, a dispatch's samples) or custody events it may hold.
pub const MAX_LIST_ITEMS: usize = 4096;

/// A record that cannot be written or read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrillError {
    /// A field outside what the record allows (`FMINE-REF-109`).
    Invalid {
        /// The record kind and field, for example `interval.to_mm`.
        field: String,
        /// What is wrong with it.
        detail: String,
    },
    /// Planned and actual collar positions in different CRSs (`FMINE-REF-106`).
    CrsMismatch {
        /// The hole.
        hole_id: String,
        /// The planned position's CRS.
        planned: String,
        /// The actual position's CRS.
        actual: String,
    },
    /// Bytes that are not one canonical record version (`FMINE-REF-505`).
    Corrupt {
        /// What the decoder found.
        detail: String,
    },
    /// Inputs whose support compositing cannot take (`FMINE-REF-102`).
    SupportMismatch {
        /// What is wrong.
        detail: String,
    },
    /// A non-additive quantity offered for compositing (`FMINE-REF-103`).
    NonAdditive {
        /// What is wrong.
        detail: String,
    },
    /// A composite set that does not conserve its inputs (`FMINE-REF-101`).
    Conservation {
        /// The totals that disagree.
        detail: String,
    },
    /// A twin-derived correction offered to a public or disclosure-basis estimate without a recorded QP
    /// acceptance of every pair it uses (`G-TWIN`, `FMINE-REF-304`).
    MissingAcceptance {
        /// The pairs not accepted.
        detail: String,
    },
    /// An assay result is embargoed behind an MNPI wall or unlabelled for public release (`BD-170`,
    /// `PO-CORE-5`, `FMINE-REF-301`).
    MnpiEmbargoed {
        /// Non-leaking explanation of the refusal.
        detail: String,
    },
    /// Mixing incompatible physical bases, such as `Wet` and `Dry` bulk density (`INV-014`,
    /// `FMINE-REF-105`).
    BasisMismatch {
        /// What bases conflicted.
        detail: String,
    },
}

impl DrillError {
    pub(crate) fn invalid(field: &str, detail: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.to_string(),
            detail: detail.into(),
        }
    }

    fn corrupt(detail: impl Into<String>) -> Self {
        Self::Corrupt {
            detail: detail.into(),
        }
    }

    /// The refusal this error stands for.
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        let code = match self {
            Self::Invalid { .. } => RefusalCode::OutsidePhysicalDomain109,
            Self::CrsMismatch { .. } => RefusalCode::CrsUnregisteredOrIncompatible106,
            Self::Corrupt { .. } => RefusalCode::DigestMismatch505,
            Self::SupportMismatch { .. } => RefusalCode::SupportMismatch102,
            Self::NonAdditive { .. } => RefusalCode::NonAdditiveAverage103,
            Self::Conservation { .. } => RefusalCode::Conservation101,
            Self::MissingAcceptance { .. } => RefusalCode::MissingHumanToken304,
            Self::MnpiEmbargoed { .. } => RefusalCode::MnpiWall301,
            Self::BasisMismatch { .. } => RefusalCode::BasisMismatch105,
        };
        Refusal::new(code, self.to_string())
    }
}

impl fmt::Display for DrillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid { field, detail } => write!(f, "{field}: {detail}"),
            Self::CrsMismatch {
                hole_id,
                planned,
                actual,
            } => write!(
                f,
                "collar '{hole_id}': planned position in {planned}, actual in {actual}; one CRS is required"
            ),
            Self::Corrupt { detail } => write!(f, "not a canonical drill record version: {detail}"),
            Self::SupportMismatch { detail } => write!(f, "support: {detail}"),
            Self::NonAdditive { detail } => write!(f, "additivity: {detail}"),
            Self::Conservation { detail } => write!(f, "conservation: {detail}"),
            Self::MissingAcceptance { detail } => write!(f, "G-TWIN: {detail}"),
            Self::MnpiEmbargoed { detail } => write!(f, "MNPI embargo: {detail}"),
            Self::BasisMismatch { detail } => write!(f, "basis mismatch: {detail}"),
        }
    }
}

impl std::error::Error for DrillError {}

/// Declares a field-less enum with a one-byte tag and a stable lower-case code.
macro_rules! tagged_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $tag:literal, $code:literal;)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            /// Every variant, in tag order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The stable code, as it appears in keys and reports.
            #[must_use]
            pub const fn code(self) -> &'static str {
                match self {
                    $(Self::$variant => $code,)+
                }
            }

            const fn tag(self) -> u8 {
                match self {
                    $(Self::$variant => $tag,)+
                }
            }

            fn from_tag(tag: u8) -> Result<Self, DrillError> {
                match tag {
                    $($tag => Ok(Self::$variant),)+
                    other => Err(DrillError::corrupt(format!(
                        "{} tag {other} is not defined",
                        stringify!($name)
                    ))),
                }
            }
        }
    };
}

tagged_enum! {
    /// The record families of plan §12.1 that this crate writes.
    RecordKind {
        /// [`Collar`].
        Collar = 1, "collar";
        /// [`Survey`].
        Survey = 2, "survey";
        /// [`Interval`].
        Interval = 3, "interval";
        /// [`Sample`].
        Sample = 4, "sample";
        /// [`Dispatch`].
        Dispatch = 5, "dispatch";
        /// [`AssayResult`].
        AssayResult = 6, "result";
        /// [`QcInsertion`].
        QcInsertion = 7, "qc";
        /// [`LabCertificate`].
        LabCertificate = 8, "certificate";
        /// [`SampleLoss`].
        SampleLoss = 9, "loss";
        /// [`TwinPair`].
        TwinPair = 10, "twin";
        /// [`TwinAcceptance`].
        TwinAcceptance = 11, "acceptance";
        /// [`SampleDiscard`].
        SampleDiscard = 12, "discard";
        /// [`BatchFlag`].
        BatchFlag = 13, "flag";
        /// [`ResultEmbargo`].
        ResultEmbargo = 14, "embargo";
        /// [`StructureMeasurement`] (plan §12.1, `NB-23.6`).
        Structure = 15, "structure";
        /// [`DensityMeasurement`] (plan §12.1, `NB-23.6`).
        Density = 16, "density";
        /// [`GeometTest`] (plan §12.1, `NB-23.6`).
        GeometTest = 17, "geomet";
        /// [`GeotechLog`] (plan §12.1, `NB-23.6`).
        GeotechLog = 18, "geotech";
    }
}

impl RecordKind {
    /// The kind whose [`RecordKind::code`] is `code`.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.code() == code)
    }
}

tagged_enum! {
    /// Drilling technique (plan §12.1 `Collar`).
    HoleType {
        /// Diamond core (DD).
        Diamond = 1, "diamond";
        /// Reverse circulation (RC).
        ReverseCirculation = 2, "rc";
        /// Aircore.
        Aircore = 3, "aircore";
        /// Rotary air blast (RAB).
        Rab = 4, "rab";
        /// Sonic.
        Sonic = 5, "sonic";
        /// Production blasthole.
        Blasthole = 6, "blasthole";
    }
}

tagged_enum! {
    /// How a collar position was obtained.
    PositionMethod {
        /// The design (planned) position.
        Design = 1, "design";
        /// Differential or RTK GNSS.
        DifferentialGnss = 2, "dgnss";
        /// Total station.
        TotalStation = 3, "total_station";
        /// Hand-held GNSS.
        HandheldGnss = 4, "handheld_gnss";
        /// Not recorded; the position's sigma still states its accuracy.
        Unknown = 5, "unknown";
    }
}

tagged_enum! {
    /// Downhole survey instrument (plan §12.1 `Survey`). `None` is the state "this hole has no survey".
    SurveyInstrument {
        /// Gyroscope.
        Gyro = 1, "gyro";
        /// Magnetic multishot.
        MagneticMultishot = 2, "magnetic_multishot";
        /// Magnetic single shot.
        MagneticSingleShot = 3, "magnetic_single_shot";
        /// No survey. Never an assumed straight hole.
        None = 4, "none";
    }
}

tagged_enum! {
    /// Direction of the survey run.
    RunDirection {
        /// Surveyed going in.
        In = 1, "in";
        /// Surveyed coming out.
        Out = 2, "out";
    }
}

tagged_enum! {
    /// How core recovery was measured (plan §12.1 `Interval`).
    RecoveryMethod {
        /// Recovered length over drilled length.
        Length = 1, "length";
        /// Mass.
        Mass = 2, "mass";
        /// Volume.
        Volume = 3, "volume";
        /// Not recorded.
        Unknown = 4, "unknown";
    }
}

tagged_enum! {
    /// Sample type (plan §12.1 `Sample`).
    SampleType {
        /// Whole core.
        WholeCore = 1, "whole_core";
        /// Half core.
        HalfCore = 2, "half_core";
        /// Quarter core.
        QuarterCore = 3, "quarter_core";
        /// Reverse-circulation split.
        RcSplit = 4, "rc_split";
        /// Blasthole cone sample.
        BlastholeCone = 5, "blasthole_cone";
        /// Full blasthole sample.
        BlastholeFull = 6, "blasthole_full";
        /// Inserted QC material (a CRM or a blank), taken from no interval.
        QcMaterial = 7, "qc_material";
    }
}

tagged_enum! {
    /// Assay method. Each one measures its own measurand, so results of different methods are never merged
    /// (plan §12.1 `AssayResult`).
    AssayMethod {
        /// Fire assay, AAS finish.
        FireAssayAas = 1, "fa_aas";
        /// Fire assay, gravimetric finish.
        FireAssayGravimetric = 2, "fa_grav";
        /// Screen fire assay.
        ScreenFireAssay = 3, "screen_fa";
        /// PhotonAssay.
        PhotonAssay = 4, "photon";
        /// LeachWELL.
        LeachWell = 5, "leachwell";
        /// Bulk leach extractable gold.
        Bleg = 6, "bleg";
        /// Four-acid digest, ICP-MS.
        FourAcidIcpMs = 7, "4a_icpms";
        /// Four-acid digest, ICP-OES.
        FourAcidIcpOes = 8, "4a_icpoes";
        /// Aqua regia digest.
        AquaRegia = 9, "aqua_regia";
        /// Fusion XRF.
        FusionXrf = 10, "fusion_xrf";
        /// LECO sulphur and carbon.
        LecoSc = 11, "leco_sc";
        /// Sequential copper leach, total copper.
        SequentialCuTotal = 12, "seq_cu_t";
        /// Sequential copper leach, acid-soluble copper.
        SequentialCuAcidSoluble = 13, "seq_cu_as";
        /// Sequential copper leach, cyanide-soluble copper.
        SequentialCuCyanideSoluble = 14, "seq_cu_cn";
    }
}

tagged_enum! {
    /// QA/QC regime of the campaign a result belongs to (plan §12.1 `AssayResult`).
    QaqcRegime {
        /// No QA/QC.
        None = 1, "none";
        /// Partial QA/QC.
        Partial = 2, "partial";
        /// Current QA/QC.
        Current = 3, "current";
    }
}

tagged_enum! {
    /// Preparation stage a blank is inserted at.
    BlankStage {
        /// Coarse blank.
        Coarse = 1, "coarse";
        /// Pulp blank.
        Pulp = 2, "pulp";
    }
}

tagged_enum! {
    /// Stage a duplicate is split at.
    DuplicateStage {
        /// Field duplicate.
        Field = 1, "field";
        /// Coarse-reject duplicate.
        CoarseReject = 2, "coarse_reject";
        /// Pulp duplicate.
        Pulp = 3, "pulp";
    }
}

/// A CRS-registered position with its accuracy (plan §12.1: "position accuracy is an error model, not a comment").
#[derive(Clone, Debug, PartialEq)]
pub struct Position {
    /// Registered CRS code, for example `EPSG:32735`.
    pub crs: String,
    /// Easting, m.
    pub easting_m: Qty<Length>,
    /// Northing, m.
    pub northing_m: Qty<Length>,
    /// Elevation, m.
    pub elevation_m: Qty<Length>,
    /// How the position was obtained.
    pub method: PositionMethod,
    /// One-sigma horizontal accuracy, m.
    pub sigma_horizontal_m: Qty<Length>,
    /// One-sigma vertical accuracy, m.
    pub sigma_vertical_m: Qty<Length>,
}

/// `Collar` (plan §12.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Collar {
    /// Hole id; the record's id.
    pub hole_id: String,
    /// Drilling technique.
    pub hole_type: HoleType,
    /// Drilling program.
    pub program: String,
    /// Planned position, if recorded.
    pub planned: Option<Position>,
    /// Surveyed actual position, if recorded.
    pub actual: Option<Position>,
}

/// A measured survey orientation. Dip is from horizontal, negative downward (−90° is vertically down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orientation {
    /// Azimuth, degrees in [0, 360).
    pub azimuth_deg: Qty<Degrees>,
    /// Dip, degrees in [−90, 90].
    pub dip_deg: Qty<Degrees>,
    /// One-sigma azimuth accuracy, degrees.
    pub sigma_azimuth_deg: Qty<Degrees>,
    /// One-sigma dip accuracy, degrees.
    pub sigma_dip_deg: Qty<Degrees>,
}

/// `Survey` station (plan §12.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Survey {
    /// Survey station id; the record's id.
    pub survey_id: String,
    /// The surveyed hole.
    pub hole_id: String,
    /// Depth along the hole, mm.
    pub depth_mm: u64,
    /// Instrument; [`SurveyInstrument::None`] declares that the hole has no survey.
    pub instrument: SurveyInstrument,
    /// The measured orientation. Present exactly when an instrument was used.
    pub orientation: Option<Orientation>,
    /// Magnetic interference flagged at this station.
    pub magnetic_interference: bool,
    /// Run direction.
    pub run: RunDirection,
}

impl Survey {
    /// A magnetic reading with interference flagged: `Suspect` until a gyro check exists (plan §12.1, E380, E381).
    #[must_use]
    pub fn needs_gyro_check(&self) -> bool {
        self.magnetic_interference
            && matches!(
                self.instrument,
                SurveyInstrument::MagneticMultishot | SurveyInstrument::MagneticSingleShot
            )
    }
}

/// Core recovery with the method that measured it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recovery {
    /// Recovery, percent (finite and at least 0; above 100 is possible and kept).
    pub percent: Qty<RecoveryPercent>,
    /// How it was measured.
    pub method: RecoveryMethod,
}

/// Alteration type and intensity as logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alteration {
    /// Alteration type.
    pub kind: String,
    /// Intensity, as the logging scheme names it.
    pub intensity: String,
}

/// Who or what logged an interval. Each logger is its own evidence source (plan §12.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Logger {
    /// A geologist.
    Human {
        /// Logger id.
        logger_id: String,
    },
    /// A core scanner.
    Scanner {
        /// Instrument id.
        instrument_id: String,
    },
    /// A model; its logs are `ModelledUncalibrated` until scored against human relogs.
    Model {
        /// Model name.
        name: String,
        /// Model version.
        version: String,
    },
}

/// Logged `Interval` (plan §12.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Interval {
    /// Interval id; the record's id.
    pub interval_id: String,
    /// The hole.
    pub hole_id: String,
    /// From depth, mm.
    pub from_mm: u64,
    /// To depth, mm; greater than `from_mm`.
    pub to_mm: u64,
    /// Core recovery, if measured.
    pub recovery: Option<Recovery>,
    /// Lithology code.
    pub lithology: String,
    /// Alteration, if logged.
    pub alteration: Option<Alteration>,
    /// Mineralization, as logged.
    pub mineralization: String,
    /// Weathering, as logged.
    pub weathering: String,
    /// Who or what logged it.
    pub logger: Logger,
}

/// One custody hand-over.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CustodyEvent {
    /// When, ns since the Unix epoch, UTC.
    pub at_ns: i64,
    /// Who took custody.
    pub holder: String,
}

/// `Sample` (plan §12.1). Its support is first-class: the intervals it came from and its mass.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// Sample id; the record's id.
    pub sample_id: String,
    /// The intervals it was taken from, ascending and without repeats; none for [`SampleType::QcMaterial`].
    pub interval_ids: Vec<String>,
    /// Mass, g, if weighed.
    pub mass_g: Option<Qty<Grams>>,
    /// Sample type.
    pub sample_type: SampleType,
    /// Splitter used, as recorded.
    pub splitter: String,
    /// Chain of custody, in strictly increasing time.
    pub custody: Vec<CustodyEvent>,
}

/// `Dispatch` batch of samples to a lab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dispatch {
    /// Dispatch id; the record's id.
    pub dispatch_id: String,
    /// The receiving lab.
    pub lab: String,
    /// The samples sent, ascending and without repeats.
    pub sample_ids: Vec<String>,
    /// When it left, ns since the Unix epoch, UTC.
    pub dispatched_at_ns: i64,
}

/// An assay value as a mass fraction in [0, 1], or a censored bound. A censored value is never replaced by a
/// number such as DL/2 (guard G-CENS, plan §12.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AssayValue {
    /// A measured mass fraction.
    Measured {
        /// Mass fraction in [0, 1].
        mass_fraction: Qty<MassFraction>,
    },
    /// Below the detection limit.
    BelowDetection {
        /// Detection limit as a mass fraction in (0, 1].
        limit: Qty<MassFraction>,
    },
    /// Above the upper limit.
    AboveUpper {
        /// Upper limit as a mass fraction in (0, 1].
        limit: Qty<MassFraction>,
    },
}

/// Where a result's certificate is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CertificateRef {
    /// A [`LabCertificate`] record.
    Certificate {
        /// Its id.
        certificate_id: String,
    },
    /// Delivered straight from the lab's LIMS with no certificate (plan §12.1 `LabCertificate`).
    LimsDirectNoCertificate,
}

/// `AssayResult` (plan §12.1).
#[derive(Clone, Debug, PartialEq)]
pub struct AssayResult {
    /// Result id; the record's id.
    pub result_id: String,
    /// The assayed sample.
    pub sample_id: String,
    /// The dispatch that sent it; it lists the sample and names the same lab.
    pub dispatch_id: String,
    /// Analyte, for example `Au`.
    pub analyte: String,
    /// Method; it defines the measurand.
    pub method: AssayMethod,
    /// The value.
    pub value: AssayValue,
    /// The lab that reported it.
    pub lab: String,
    /// The lab's batch id.
    pub lab_batch: String,
    /// Its certificate.
    pub certificate: CertificateRef,
    /// QA/QC regime of the campaign.
    pub qaqc_regime: QaqcRegime,
    /// When the result was received from the lab, ns since the Unix epoch, UTC; not before its dispatch.
    pub received_at_ns: i64,
}

/// A dispatched sample declared lost with the QA/QC finding that says so (`OB-LAB`, plan §12.4): it closes the
/// sample's lab obligation without a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleLoss {
    /// Declaration id; the record's id.
    pub loss_id: String,
    /// The dispatch that sent the sample; it lists the sample.
    pub dispatch_id: String,
    /// The lost sample.
    pub sample_id: String,
    /// When the loss was declared, ns since the Unix epoch, UTC; not before the dispatch.
    pub declared_at_ns: i64,
    /// The QA/QC finding.
    pub finding: String,
}

/// One matched interval pair of a twin study: an interval of the original hole and the twin's interval
/// compared with it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TwinMatch {
    /// The original hole's interval.
    pub original_interval_id: String,
    /// The twin hole's interval.
    pub twin_interval_id: String,
}

/// `TwinPair` (plan §12.1, §12.4): a hole drilled to check another, with the intervals compared. Separation,
/// precision, slope and the paired test come from the desurveyed traces and the results
/// ([`crate::twin::assess_twin`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwinPair {
    /// Pair id; the record's id.
    pub twin_id: String,
    /// The hole being checked.
    pub original_hole_id: String,
    /// The twin; another hole.
    pub twin_hole_id: String,
    /// The matched intervals, ascending, with no interval of either hole used twice.
    pub matches: Vec<TwinMatch>,
}

/// A qualified person's recorded acceptance of the twin pairs a correction uses, for public or disclosure-basis
/// estimates (`G-TWIN`, plan §12.4, E377). It names a role, never a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwinAcceptance {
    /// Acceptance id; the record's id.
    pub acceptance_id: String,
    /// The pairs accepted, ascending.
    pub twin_ids: Vec<String>,
    /// The accepting role, for example `QP (resource estimate)`.
    pub accepted_by_role: String,
    /// When it was accepted, ns since the Unix epoch, UTC.
    pub accepted_at_ns: i64,
    /// What was accepted, for example the correction and the estimate it enters.
    pub statement: String,
}

/// A sample's original material discarded after QC (plan §12.4, E224): it cannot be sent for re-assay. The
/// record's id is the sample's, so the law finds it from the sample alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleDiscard {
    /// The sample; the record's id.
    pub sample_id: String,
    /// When the material was discarded, ns since the Unix epoch, UTC.
    pub discarded_at_ns: i64,
    /// Why, for example the lab's or the program's retention rule.
    pub reason: String,
}

/// A lab batch committed with a QC failure left unresolved (`CommittedFlagged`, plan §12.4, E223). Every result
/// of the batch is flagged, and each estimate decides explicitly whether flagged results enter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchFlag {
    /// Flag id; the record's id.
    pub flag_id: String,
    /// The lab.
    pub lab: String,
    /// The lab's batch, as its results name it.
    pub lab_batch: String,
    /// The unresolved failure, for example the CRM that failed and the rule it failed.
    pub finding: String,
    /// When the flag was raised, ns since the Unix epoch, UTC.
    pub flagged_at_ns: i64,
}

/// MNPI embargo lifecycle state on an [`AssayResult`] (`BD-170`, plan §12.1, §31.1, `PO-CORE-5`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmbargoStatus {
    /// Result is embargoed behind MNPI wall `wall_id` since `since_ns` (ns since Unix epoch, UTC).
    Embargoed {
        /// Registered MNPI wall id (`W-...`).
        wall_id: String,
        /// When the embargo took effect, ns since Unix epoch, UTC.
        since_ns: i64,
    },
    /// Result was publicly released from `wall_id` citing `public_ref` at `released_at_ns`.
    Released {
        /// The MNPI wall id under which the result was held prior to release.
        wall_id: String,
        /// Original embargo start time, ns since Unix epoch, UTC.
        since_ns: i64,
        /// Public disclosure reference (news release, filing, or technical report citation).
        public_ref: String,
        /// Valid time of public disclosure, ns since Unix epoch, UTC.
        released_at_ns: i64,
        /// Human principal id authorized to release the embargo (`PrincipalKind::Human` + `mnpi_release`).
        released_by_human_id: String,
    },
}

/// MNPI embargo state attached to one [`AssayResult`] (`BD-170`, `PO-CORE-5`).
/// Stored at `drill/embargo/<result_id>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultEmbargo {
    /// The assay result this embargo governs; also this record's id.
    pub result_id: String,
    /// Current embargo or disclosure state.
    pub state: EmbargoStatus,
}

/// What a QC insertion is.
#[derive(Clone, Debug, PartialEq)]
pub enum QcKind {
    /// Certified reference material.
    Crm {
        /// CRM id.
        crm_id: String,
        /// Certified mean, mass fraction in [0, 1].
        certified_mass_fraction: Qty<MassFraction>,
        /// Certified within-lab sigma, mass fraction (σ_C; plan §12.4, E364–E366).
        sigma_c: Qty<MassFraction>,
        /// Certified between-lab sigma, mass fraction (σ_L; plan §12.4, E364–E366).
        sigma_l: Qty<MassFraction>,
        /// Source of the certificate.
        certificate_source: String,
    },
    /// Blank.
    Blank {
        /// Stage it is inserted at.
        stage: BlankStage,
    },
    /// Duplicate of another sample.
    Duplicate {
        /// Split stage.
        stage: DuplicateStage,
        /// The sample it duplicates.
        original_sample_id: String,
    },
    /// Umpire assay of another sample at a second lab.
    Umpire {
        /// The sample it checks.
        original_sample_id: String,
        /// The umpire lab.
        umpire_lab: String,
    },
}

/// `QaqcInsertion` (plan §12.1): the QC role of one sample.
#[derive(Clone, Debug, PartialEq)]
pub struct QcInsertion {
    /// Insertion id; the record's id.
    pub insertion_id: String,
    /// The sample slot that carries it.
    pub sample_id: String,
    /// What it is.
    pub kind: QcKind,
}

/// `LabCertificate` (plan §12.1): the signed original's digest and the `FMT-CAS-1` root of its copy in CAS
/// (`BD-171`). Reading the root back must give bytes with that digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabCertificate {
    /// Certificate id; the record's id.
    pub certificate_id: String,
    /// Issuing lab.
    pub lab: String,
    /// SHA-256 of the original bytes.
    pub original_sha256: Digest32,
    /// Fanout-16 root of the original's copy in CAS.
    pub cas_root: Digest32,
    /// Media type of the original, for example `application/pdf`.
    pub media_type: String,
    /// When it was issued, ns since the Unix epoch, UTC.
    pub issued_at_ns: i64,
}

/// Quad-temporal stamp (`plan §6.3`, `INV-016`, `G-TIME-2`) carried on Corebox authority records.
///
/// Ordering invariants enforced at validation:
/// - `physical_valid_end_ns >= physical_valid_start_ns`
/// - `collection_time_ns >= physical_valid_start_ns`
/// - `availability_time_ns >= collection_time_ns`
/// - `record_time_ns >= collection_time_ns`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordQuadTimestamp {
    /// Start of physical validity interval (ns since Unix epoch, UTC).
    pub physical_valid_start_ns: i64,
    /// End of physical validity interval (ns since Unix epoch, UTC; equal to start for an instant).
    pub physical_valid_end_ns: i64,
    /// When the physical sample or measurement was collected (ns since Unix epoch, UTC).
    pub collection_time_ns: i64,
    /// When the record became available to decision-makers (`INV-016` / `G-TIME-2`).
    pub availability_time_ns: i64,
    /// When the record was recorded into the system (ns since Unix epoch, UTC).
    pub record_time_ns: i64,
}

impl RecordQuadTimestamp {
    /// Returns `true` when this measurement was available at or before `as_of_decision_ns`
    /// (`INV-016` / `G-TIME-2`: never leak future measurements into historical decisions).
    #[must_use]
    pub const fn is_observable_as_of(&self, as_of_decision_ns: i64) -> bool {
        self.availability_time_ns <= as_of_decision_ns
    }
}

tagged_enum! {
    /// Physical moisture basis for bulk density (`INV-014`, `FMINE-REF-105`).
    DensityBasis {
        /// Wet bulk density (includes pore moisture; cannot mix with `Dry` without moisture conversion).
        Wet = 1, "wet";
        /// Dry bulk density (moisture removed; canonical tonnage-conversion basis).
        Dry = 2, "dry";
    }
}

tagged_enum! {
    /// Physical measurement method for core bulk density (plan §12.1).
    DensityMethod {
        /// Archimedes water immersion with wax sealing (for porous/vuggy core).
        ArchimedesWax = 1, "archimedes_wax";
        /// Archimedes water immersion without wax sealing (competent non-porous core).
        ArchimedesUnwaxed = 2, "archimedes_unwaxed";
        /// Helium or gas pycnometer (grain/skeletal density).
        GasPycnometer = 3, "gas_pycnometer";
        /// Direct caliper geometry and mass.
        Caliper = 4, "caliper";
        /// Multi-sensor core scanner gamma-ray attenuation.
        CoreScanner = 5, "core_scanner";
    }
}

/// `Structure` (plan §12.1, `NB-23.6`): oriented structural geology measurement on drill core.
#[derive(Clone, Debug, PartialEq)]
pub struct StructureMeasurement {
    /// Structure measurement id; the record's id.
    pub structure_id: String,
    /// The hole it sits on (`RecordKind::Collar`).
    pub hole_id: String,
    /// Depth along the hole, mm.
    pub depth_mm: u64,
    /// Core-axis alpha angle in `[0, 90]` degrees, if measured on oriented core.
    pub alpha_deg: Option<Qty<Degrees>>,
    /// Orientation-line beta angle in `[0, 360)` degrees, if measured on oriented core.
    pub beta_deg: Option<Qty<Degrees>>,
    /// True plane dip in `[0, 90]` degrees.
    pub dip_deg: Qty<Degrees>,
    /// True plane dip direction in `[0, 360)` degrees (grid north).
    pub dip_direction_deg: Qty<Degrees>,
    /// Structural feature kind (for example `"vein"`, `"fault"`, `"joint"`, `"foliation"`).
    pub structure_kind: String,
    /// Geological or structural domain code (may be empty if uncoded).
    pub domain: String,
    /// Quad-temporal stamp (`INV-016`).
    pub stamp: RecordQuadTimestamp,
}

impl StructureMeasurement {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// `Density` (plan §12.1, `NB-23.6`): bulk density measurement with explicit `Wet`/`Dry` basis.
#[derive(Clone, Debug, PartialEq)]
pub struct DensityMeasurement {
    /// Density measurement id; the record's id.
    pub density_id: String,
    /// The hole it sits on (`RecordKind::Collar`).
    pub hole_id: String,
    /// Top depth along the hole, mm.
    pub from_mm: u64,
    /// Bottom depth along the hole, mm; strictly greater than `from_mm`.
    pub to_mm: u64,
    /// Explicit physical moisture basis (`Wet` or `Dry`; `INV-014`, `FMINE-REF-105`).
    pub basis: DensityBasis,
    /// Measurement method.
    pub method: DensityMethod,
    /// Bulk density in tonnes per cubic metre (`t/m³`), strictly positive and `<= 25.0`.
    pub bulk_density_t_m3: Qty<BulkDensity>,
    /// Optional measured moisture percentage in `[0, 100)`, required to convert `Wet` to `Dry`.
    pub moisture_pct: Option<Qty<Percent>>,
    /// Geological/lithological domain code (may be empty if uncoded).
    pub domain: String,
    /// Quad-temporal stamp (`INV-016`).
    pub stamp: RecordQuadTimestamp,
}

impl DensityMeasurement {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// `GeometTest` (plan §12.1, `NB-23.6`): comminution and metallurgical test linked to interval support.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometTest {
    /// Geometallurgical test id; the record's id.
    pub geomet_id: String,
    /// The hole it sits on (`RecordKind::Collar`).
    pub hole_id: String,
    /// Intervals composited into this test sample, sorted ascending without repeats (`RecordKind::Interval`).
    pub interval_ids: Vec<String>,
    /// Test method or protocol name (for example `"Bond_Ball_Mill"`, `"SMC"`, `"Bottle_Roll"`).
    pub test_method: String,
    /// Testing laboratory.
    pub lab: String,
    /// Bond Ball Mill Work Index `BWi` (`kWh/t`), strictly positive if measured.
    pub bond_work_index_kwh_t: Option<Qty<WorkIndex>>,
    /// Bond Rod Mill Work Index `RWi` (`kWh/t`), strictly positive if measured.
    pub rod_work_index_kwh_t: Option<Qty<WorkIndex>>,
    /// JK drop-weight breakage impact parameter `A × b`, strictly positive if measured.
    pub a_times_b: Option<Qty<ImpactParameter>>,
    /// Metallurgical recovery percentage in `[0, 100]`, if measured.
    pub recovery_pct: Option<Qty<Percent>>,
    /// Quad-temporal stamp (`INV-016`).
    pub stamp: RecordQuadTimestamp,
}

impl GeometTest {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// `GeotechLog` (plan §12.1, `NB-23.6`): geotechnical core-logging interval (`RQD`, `Q`, `RMR`).
///
/// Unweighted averaging of `RQD`, `Q`, or `RMR`, and any arithmetic averaging of `Q` or `RMR`,
/// are non-additive and refused with `FMINE-REF-103` (`INV-014`). Never confers geotechnical
/// sign-off (`INV-002`).
#[derive(Clone, Debug, PartialEq)]
pub struct GeotechLog {
    /// Geotechnical log id; the record's id.
    pub geotech_id: String,
    /// The hole it sits on (`RecordKind::Collar`).
    pub hole_id: String,
    /// Top depth along the hole, mm.
    pub from_mm: u64,
    /// Bottom depth along the hole, mm; strictly greater than `from_mm`.
    pub to_mm: u64,
    /// Rock Quality Designation percentage in `[0, 100]`, if logged.
    pub rqd_pct: Option<Qty<RqdPercent>>,
    /// Barton Q-system rock-mass quality (`> 0`), if logged.
    pub q_value: Option<Qty<RockMassIndex>>,
    /// Bieniawski Rock Mass Rating (`RMR` in `[0, 100]`), if logged.
    pub rmr: Option<Qty<RockMassIndex>>,
    /// Geotechnical domain code (may be empty if uncoded).
    pub domain: String,
    /// Quad-temporal stamp (`INV-016`).
    pub stamp: RecordQuadTimestamp,
}

impl GeotechLog {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }
    /// `INV-002`: always `false` — geotechnical logging never implies geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Verifies that every density measurement shares a single moisture basis (`Wet` or `Dry`).
/// Refuses mixed `Wet` and `Dry` inputs with [`DrillError::BasisMismatch`] (`FMINE-REF-105`, `INV-014`).
pub fn check_density_basis_compatible(
    measurements: &[DensityMeasurement],
) -> Result<DensityBasis, DrillError> {
    let Some(first) = measurements.first() else {
        return Err(DrillError::invalid(
            "density.measurements",
            "at least one density measurement is required",
        ));
    };
    let basis = first.basis;
    for m in measurements.iter().skip(1) {
        if m.basis != basis {
            return Err(DrillError::BasisMismatch {
                detail: format!(
                    "cannot mix {} density '{}' with {} density '{}' without explicit moisture conversion",
                    basis.code(),
                    first.density_id,
                    m.basis.code(),
                    m.density_id
                ),
            });
        }
    }
    Ok(basis)
}

/// Converts a validated [`DensityMeasurement`] to [`DryBulkDensity`].
/// A `Dry` record passes through directly; a `Wet` record requires an explicit `moisture_pct`
/// (`dry = wet * (1 - moisture_pct / 100)`), refusing missing moisture with `FMINE-REF-105`.
pub fn convert_wet_density_to_dry(
    measurement: &DensityMeasurement,
) -> Result<Qty<DryBulkDensity>, DrillError> {
    validate_density(measurement)?;
    match measurement.basis {
        DensityBasis::Dry => Ok(Qty::new(measurement.bulk_density_t_m3.value())),
        DensityBasis::Wet => {
            let Some(moisture_pct) = measurement.moisture_pct else {
                return Err(DrillError::BasisMismatch {
                    detail: format!(
                        "wet density '{}' cannot convert to dry basis without declared moisture_pct",
                        measurement.density_id
                    ),
                });
            };
            let dry = measurement.bulk_density_t_m3.value() * (1.0 - moisture_pct.value() / 100.0);
            if !dry.is_finite() || dry <= 0.0 {
                return Err(DrillError::invalid(
                    "density.bulk_density_t_m3",
                    format!("derived dry bulk density {dry} t/m³ is not positive and finite"),
                ));
            }
            Ok(Qty::new(dry))
        }
    }
}

/// Unconditionally refuses an unweighted arithmetic average of a non-additive geotechnical index
/// (`RQD`, `Q`, or `RMR`) with [`DrillError::NonAdditive`] (`FMINE-REF-103`, `INV-014`).
pub fn refuse_unweighted_geotech_average(metric: &str) -> Result<Qty<RockMassIndex>, DrillError> {
    Err(DrillError::NonAdditive {
        detail: format!(
            "unweighted averaging of geotechnical metric '{metric}' is refused (FMINE-REF-103)"
        ),
    })
}

/// Checks whether a requested aggregation over [`GeotechLog`] records is physically admissible.
/// Unweighted averaging is always refused (`FMINE-REF-103`); arithmetic averaging of `Q` or `RMR`
/// is refused even when length-weighted because `Q` (log-scale quotient) and `RMR` (rating sum)
/// are non-additive across unequal supports (`INV-014`).
pub fn validate_geotech_aggregation(
    logs: &[GeotechLog],
    metric: &str,
    weighted_by_length: bool,
) -> Result<(), DrillError> {
    if logs.is_empty() {
        return Err(DrillError::invalid(
            "geotech.logs",
            "at least one geotechnical log is required",
        ));
    }
    if !weighted_by_length {
        return Err(DrillError::NonAdditive {
            detail: format!(
                "unweighted average of geotechnical metric '{metric}' is refused across support intervals"
            ),
        });
    }
    let normalized = metric.trim().to_ascii_lowercase();
    if normalized != "rqd" && normalized != "rqd_pct" {
        return Err(DrillError::NonAdditive {
            detail: format!(
                "geotechnical metric '{metric}' is non-additive even under length weighting (FMINE-REF-103)"
            ),
        });
    }
    Ok(())
}

/// Computes the exact length-weighted `RQD` percentage over same-hole [`GeotechLog`] spans.
/// Refuses empty input, mixed holes, or missing `rqd_pct` values cleanly (never substitutes 0).
pub fn length_weighted_rqd(logs: &[GeotechLog]) -> Result<Qty<RqdPercent>, DrillError> {
    validate_geotech_aggregation(logs, "rqd", true)?;
    let hole = logs[0].hole_id.as_str();
    let mut total_len_mm = 0_u128;
    let mut weighted_sum = 0.0_f64;
    for log in logs {
        validate_geotech(log)?;
        if log.hole_id != hole {
            return Err(DrillError::SupportMismatch {
                detail: format!(
                    "cannot length-weight RQD across holes '{}' and '{}'",
                    hole, log.hole_id
                ),
            });
        }
        let Some(rqd) = log.rqd_pct else {
            return Err(DrillError::invalid(
                "geotech.rqd_pct",
                format!("geotech log '{}' has no rqd_pct", log.geotech_id),
            ));
        };
        let len_mm = u128::from(log.to_mm - log.from_mm);
        total_len_mm = total_len_mm
            .checked_add(len_mm)
            .ok_or_else(|| DrillError::invalid("geotech.length_mm", "total length overflow"))?;
        weighted_sum += (len_mm as f64) * rqd.value();
    }
    if total_len_mm == 0 {
        return Err(DrillError::invalid(
            "geotech.length_mm",
            "zero total logged length",
        ));
    }
    let mean = weighted_sum / (total_len_mm as f64);
    check_finite("geotech.rqd_pct", mean)?;
    Ok(Qty::new(mean))
}

/// Any one drillhole record.
#[derive(Clone, Debug, PartialEq)]
pub enum DrillRecord {
    /// [`Collar`].
    Collar(Collar),
    /// [`Survey`].
    Survey(Survey),
    /// [`Interval`].
    Interval(Interval),
    /// [`Sample`].
    Sample(Sample),
    /// [`Dispatch`].
    Dispatch(Dispatch),
    /// [`AssayResult`].
    AssayResult(AssayResult),
    /// [`QcInsertion`].
    QcInsertion(QcInsertion),
    /// [`LabCertificate`].
    LabCertificate(LabCertificate),
    /// [`SampleLoss`].
    SampleLoss(SampleLoss),
    /// [`TwinPair`].
    TwinPair(TwinPair),
    /// [`TwinAcceptance`].
    TwinAcceptance(TwinAcceptance),
    /// [`SampleDiscard`].
    SampleDiscard(SampleDiscard),
    /// [`BatchFlag`].
    BatchFlag(BatchFlag),
    /// [`ResultEmbargo`].
    ResultEmbargo(ResultEmbargo),
    /// [`StructureMeasurement`].
    Structure(StructureMeasurement),
    /// [`DensityMeasurement`].
    Density(DensityMeasurement),
    /// [`GeometTest`].
    GeometTest(GeometTest),
    /// [`GeotechLog`].
    GeotechLog(GeotechLog),
}

impl DrillRecord {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }

    /// The record's kind.
    #[must_use]
    pub const fn kind(&self) -> RecordKind {
        match self {
            Self::Collar(_) => RecordKind::Collar,
            Self::Survey(_) => RecordKind::Survey,
            Self::Interval(_) => RecordKind::Interval,
            Self::Sample(_) => RecordKind::Sample,
            Self::Dispatch(_) => RecordKind::Dispatch,
            Self::AssayResult(_) => RecordKind::AssayResult,
            Self::QcInsertion(_) => RecordKind::QcInsertion,
            Self::LabCertificate(_) => RecordKind::LabCertificate,
            Self::SampleLoss(_) => RecordKind::SampleLoss,
            Self::TwinPair(_) => RecordKind::TwinPair,
            Self::TwinAcceptance(_) => RecordKind::TwinAcceptance,
            Self::SampleDiscard(_) => RecordKind::SampleDiscard,
            Self::BatchFlag(_) => RecordKind::BatchFlag,
            Self::ResultEmbargo(_) => RecordKind::ResultEmbargo,
            Self::Structure(_) => RecordKind::Structure,
            Self::Density(_) => RecordKind::Density,
            Self::GeometTest(_) => RecordKind::GeometTest,
            Self::GeotechLog(_) => RecordKind::GeotechLog,
        }
    }

    /// The record's own id.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Collar(r) => &r.hole_id,
            Self::Survey(r) => &r.survey_id,
            Self::Interval(r) => &r.interval_id,
            Self::Sample(r) => &r.sample_id,
            Self::Dispatch(r) => &r.dispatch_id,
            Self::AssayResult(r) => &r.result_id,
            Self::QcInsertion(r) => &r.insertion_id,
            Self::LabCertificate(r) => &r.certificate_id,
            Self::SampleLoss(r) => &r.loss_id,
            Self::TwinPair(r) => &r.twin_id,
            Self::TwinAcceptance(r) => &r.acceptance_id,
            Self::SampleDiscard(r) => &r.sample_id,
            Self::BatchFlag(r) => &r.flag_id,
            Self::ResultEmbargo(r) => &r.result_id,
            Self::Structure(r) => &r.structure_id,
            Self::Density(r) => &r.density_id,
            Self::GeometTest(r) => &r.geomet_id,
            Self::GeotechLog(r) => &r.geotech_id,
        }
    }

    /// Records this one names, which must exist when it is written.
    #[must_use]
    pub fn references(&self) -> Vec<(RecordKind, &str)> {
        match self {
            Self::Collar(_) | Self::LabCertificate(_) | Self::BatchFlag(_) => Vec::new(),
            Self::ResultEmbargo(r) => vec![(RecordKind::AssayResult, r.result_id.as_str())],
            Self::SampleDiscard(r) => vec![(RecordKind::Sample, r.sample_id.as_str())],
            Self::Survey(r) => vec![(RecordKind::Collar, r.hole_id.as_str())],
            Self::Interval(r) => vec![(RecordKind::Collar, r.hole_id.as_str())],
            Self::Structure(r) => vec![(RecordKind::Collar, r.hole_id.as_str())],
            Self::Density(r) => vec![(RecordKind::Collar, r.hole_id.as_str())],
            Self::GeotechLog(r) => vec![(RecordKind::Collar, r.hole_id.as_str())],
            Self::GeometTest(r) => {
                let mut refs = Vec::with_capacity(1 + r.interval_ids.len());
                refs.push((RecordKind::Collar, r.hole_id.as_str()));
                for id in &r.interval_ids {
                    refs.push((RecordKind::Interval, id.as_str()));
                }
                refs
            }
            Self::Sample(r) => r
                .interval_ids
                .iter()
                .map(|id| (RecordKind::Interval, id.as_str()))
                .collect(),
            Self::Dispatch(r) => r
                .sample_ids
                .iter()
                .map(|id| (RecordKind::Sample, id.as_str()))
                .collect(),
            Self::AssayResult(r) => {
                let mut refs = vec![
                    (RecordKind::Sample, r.sample_id.as_str()),
                    (RecordKind::Dispatch, r.dispatch_id.as_str()),
                ];
                if let CertificateRef::Certificate { certificate_id } = &r.certificate {
                    refs.push((RecordKind::LabCertificate, certificate_id.as_str()));
                }
                refs
            }
            Self::SampleLoss(r) => vec![
                (RecordKind::Sample, r.sample_id.as_str()),
                (RecordKind::Dispatch, r.dispatch_id.as_str()),
            ],
            Self::TwinPair(r) => {
                let mut refs = vec![
                    (RecordKind::Collar, r.original_hole_id.as_str()),
                    (RecordKind::Collar, r.twin_hole_id.as_str()),
                ];
                for m in &r.matches {
                    refs.push((RecordKind::Interval, m.original_interval_id.as_str()));
                    refs.push((RecordKind::Interval, m.twin_interval_id.as_str()));
                }
                refs
            }
            Self::TwinAcceptance(r) => r
                .twin_ids
                .iter()
                .map(|id| (RecordKind::TwinPair, id.as_str()))
                .collect(),
            Self::QcInsertion(r) => {
                let mut refs = vec![(RecordKind::Sample, r.sample_id.as_str())];
                if let QcKind::Duplicate {
                    original_sample_id, ..
                }
                | QcKind::Umpire {
                    original_sample_id, ..
                } = &r.kind
                {
                    refs.push((RecordKind::Sample, original_sample_id.as_str()));
                }
                refs
            }
        }
    }

    /// Refuse a record that cannot be true on its own.
    ///
    /// # Errors
    /// [`DrillError::Invalid`] naming the field, or [`DrillError::CrsMismatch`] for a collar.
    pub fn validate(&self) -> Result<(), DrillError> {
        match self {
            Self::Collar(r) => validate_collar(r),
            Self::Survey(r) => validate_survey(r),
            Self::Interval(r) => validate_interval(r),
            Self::Sample(r) => validate_sample(r),
            Self::Dispatch(r) => validate_dispatch(r),
            Self::AssayResult(r) => validate_result(r),
            Self::QcInsertion(r) => validate_qc(r),
            Self::LabCertificate(r) => {
                check_id("certificate.certificate_id", &r.certificate_id)?;
                check_name("certificate.lab", &r.lab)?;
                check_name("certificate.media_type", &r.media_type)
            }
            Self::SampleLoss(r) => {
                check_id("loss.loss_id", &r.loss_id)?;
                check_id("loss.dispatch_id", &r.dispatch_id)?;
                check_id("loss.sample_id", &r.sample_id)?;
                check_name("loss.finding", &r.finding)
            }
            Self::TwinPair(r) => validate_twin(r),
            Self::TwinAcceptance(r) => {
                check_id("acceptance.acceptance_id", &r.acceptance_id)?;
                check_ids("acceptance.twin_ids", &r.twin_ids)?;
                check_name("acceptance.accepted_by_role", &r.accepted_by_role)?;
                check_name("acceptance.statement", &r.statement)
            }
            Self::SampleDiscard(r) => {
                check_id("discard.sample_id", &r.sample_id)?;
                check_name("discard.reason", &r.reason)
            }
            Self::BatchFlag(r) => {
                check_id("flag.flag_id", &r.flag_id)?;
                check_name("flag.lab", &r.lab)?;
                check_text("flag.lab_batch", &r.lab_batch)?;
                check_name("flag.finding", &r.finding)
            }
            Self::ResultEmbargo(r) => validate_result_embargo(r),
            Self::Structure(r) => validate_structure(r),
            Self::Density(r) => validate_density(r),
            Self::GeometTest(r) => validate_geomet(r),
            Self::GeotechLog(r) => validate_geotech(r),
        }
    }
}

fn validate_quad_timestamp(field: &str, s: &RecordQuadTimestamp) -> Result<(), DrillError> {
    if s.physical_valid_end_ns < s.physical_valid_start_ns {
        return Err(DrillError::invalid(
            &format!("{field}.physical_valid_end_ns"),
            format!(
                "valid end {} precedes valid start {}",
                s.physical_valid_end_ns, s.physical_valid_start_ns
            ),
        ));
    }
    if s.collection_time_ns < s.physical_valid_start_ns {
        return Err(DrillError::invalid(
            &format!("{field}.collection_time_ns"),
            format!(
                "collection_time {} precedes physical_valid_start {}",
                s.collection_time_ns, s.physical_valid_start_ns
            ),
        ));
    }
    if s.availability_time_ns < s.collection_time_ns {
        return Err(DrillError::invalid(
            &format!("{field}.availability_time_ns"),
            format!(
                "availability_time {} precedes collection_time {}",
                s.availability_time_ns, s.collection_time_ns
            ),
        ));
    }
    if s.record_time_ns < s.collection_time_ns {
        return Err(DrillError::invalid(
            &format!("{field}.record_time_ns"),
            format!(
                "record_time {} precedes collection_time {}",
                s.record_time_ns, s.collection_time_ns
            ),
        ));
    }
    Ok(())
}

fn validate_structure(r: &StructureMeasurement) -> Result<(), DrillError> {
    check_id("structure.structure_id", &r.structure_id)?;
    check_id("structure.hole_id", &r.hole_id)?;
    if let Some(alpha) = r.alpha_deg.map(Qty::value) {
        check_finite("structure.alpha_deg", alpha)?;
        if !(0.0..=90.0).contains(&alpha) {
            return Err(DrillError::invalid(
                "structure.alpha_deg",
                format!("{alpha} is outside [0, 90]"),
            ));
        }
    }
    if let Some(beta) = r.beta_deg.map(Qty::value) {
        check_finite("structure.beta_deg", beta)?;
        if !(0.0..360.0).contains(&beta) {
            return Err(DrillError::invalid(
                "structure.beta_deg",
                format!("{beta} is outside [0, 360)"),
            ));
        }
    }
    let dip = r.dip_deg.value();
    check_finite("structure.dip_deg", dip)?;
    if !(0.0..=90.0).contains(&dip) {
        return Err(DrillError::invalid(
            "structure.dip_deg",
            format!("{dip} is outside [0, 90]"),
        ));
    }
    let dip_dir = r.dip_direction_deg.value();
    check_finite("structure.dip_direction_deg", dip_dir)?;
    if !(0.0..360.0).contains(&dip_dir) {
        return Err(DrillError::invalid(
            "structure.dip_direction_deg",
            format!("{dip_dir} is outside [0, 360)"),
        ));
    }
    check_name("structure.structure_kind", &r.structure_kind)?;
    check_text("structure.domain", &r.domain)?;
    validate_quad_timestamp("structure.stamp", &r.stamp)
}

fn validate_density(r: &DensityMeasurement) -> Result<(), DrillError> {
    check_id("density.density_id", &r.density_id)?;
    check_id("density.hole_id", &r.hole_id)?;
    if r.to_mm <= r.from_mm {
        return Err(DrillError::invalid(
            "density.to_mm",
            format!("to {} mm is not past from {} mm", r.to_mm, r.from_mm),
        ));
    }
    let rho = r.bulk_density_t_m3.value();
    check_finite("density.bulk_density_t_m3", rho)?;
    if rho <= 0.0 || rho > 25.0 {
        return Err(DrillError::invalid(
            "density.bulk_density_t_m3",
            format!("{rho} t/m³ is outside (0, 25]"),
        ));
    }
    if let Some(m) = r.moisture_pct.map(Qty::value) {
        check_finite("density.moisture_pct", m)?;
        if !(0.0..100.0).contains(&m) {
            return Err(DrillError::invalid(
                "density.moisture_pct",
                format!("{m}% is outside [0, 100)"),
            ));
        }
    }
    check_text("density.domain", &r.domain)?;
    validate_quad_timestamp("density.stamp", &r.stamp)
}

fn validate_geomet(r: &GeometTest) -> Result<(), DrillError> {
    check_id("geomet.geomet_id", &r.geomet_id)?;
    check_id("geomet.hole_id", &r.hole_id)?;
    check_ids("geomet.interval_ids", &r.interval_ids)?;
    check_name("geomet.test_method", &r.test_method)?;
    check_name("geomet.lab", &r.lab)?;
    if r.bond_work_index_kwh_t.is_none()
        && r.rod_work_index_kwh_t.is_none()
        && r.a_times_b.is_none()
        && r.recovery_pct.is_none()
    {
        return Err(DrillError::invalid(
            "geomet",
            "at least one geometallurgical parameter (BWi, RWi, A×b, or recovery) is required",
        ));
    }
    if let Some(bwi) = r.bond_work_index_kwh_t.map(Qty::value) {
        check_finite("geomet.bond_work_index_kwh_t", bwi)?;
        if bwi <= 0.0 {
            return Err(DrillError::invalid(
                "geomet.bond_work_index_kwh_t",
                format!("{bwi} kWh/t must be positive"),
            ));
        }
    }
    if let Some(rwi) = r.rod_work_index_kwh_t.map(Qty::value) {
        check_finite("geomet.rod_work_index_kwh_t", rwi)?;
        if rwi <= 0.0 {
            return Err(DrillError::invalid(
                "geomet.rod_work_index_kwh_t",
                format!("{rwi} kWh/t must be positive"),
            ));
        }
    }
    if let Some(ab) = r.a_times_b.map(Qty::value) {
        check_finite("geomet.a_times_b", ab)?;
        if ab <= 0.0 {
            return Err(DrillError::invalid(
                "geomet.a_times_b",
                format!("{ab} must be positive"),
            ));
        }
    }
    if let Some(rec) = r.recovery_pct.map(Qty::value) {
        check_finite("geomet.recovery_pct", rec)?;
        if !(0.0..=100.0).contains(&rec) {
            return Err(DrillError::invalid(
                "geomet.recovery_pct",
                format!("{rec}% is outside [0, 100]"),
            ));
        }
    }
    validate_quad_timestamp("geomet.stamp", &r.stamp)
}

fn validate_geotech(r: &GeotechLog) -> Result<(), DrillError> {
    check_id("geotech.geotech_id", &r.geotech_id)?;
    check_id("geotech.hole_id", &r.hole_id)?;
    if r.to_mm <= r.from_mm {
        return Err(DrillError::invalid(
            "geotech.to_mm",
            format!("to {} mm is not past from {} mm", r.to_mm, r.from_mm),
        ));
    }
    if r.rqd_pct.is_none() && r.q_value.is_none() && r.rmr.is_none() {
        return Err(DrillError::invalid(
            "geotech",
            "at least one geotechnical index (RQD, Q, or RMR) is required",
        ));
    }
    if let Some(rqd) = r.rqd_pct.map(Qty::value) {
        check_finite("geotech.rqd_pct", rqd)?;
        if !(0.0..=100.0).contains(&rqd) {
            return Err(DrillError::invalid(
                "geotech.rqd_pct",
                format!("{rqd}% is outside [0, 100]"),
            ));
        }
    }
    if let Some(q) = r.q_value.map(Qty::value) {
        check_finite("geotech.q_value", q)?;
        if q <= 0.0 {
            return Err(DrillError::invalid(
                "geotech.q_value",
                format!("Q={q} must be strictly positive"),
            ));
        }
    }
    if let Some(rmr) = r.rmr.map(Qty::value) {
        check_finite("geotech.rmr", rmr)?;
        if !(0.0..=100.0).contains(&rmr) {
            return Err(DrillError::invalid(
                "geotech.rmr",
                format!("RMR={rmr} is outside [0, 100]"),
            ));
        }
    }
    check_text("geotech.domain", &r.domain)?;
    validate_quad_timestamp("geotech.stamp", &r.stamp)
}

fn check_wall_id(field: &str, wall_id: &str) -> Result<(), DrillError> {
    check_id(field, wall_id)?;
    if !wall_id.starts_with("W-")
        || wall_id.len() <= 2
        || !wall_id
            .as_bytes()
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(DrillError::invalid(
            field,
            format!("MNPI wall id '{wall_id}' must start with 'W-' and use ASCII [A-Za-z0-9._-]"),
        ));
    }
    Ok(())
}

fn validate_result_embargo(r: &ResultEmbargo) -> Result<(), DrillError> {
    check_id("embargo.result_id", &r.result_id)?;
    match &r.state {
        EmbargoStatus::Embargoed { wall_id, .. } => check_wall_id("embargo.wall_id", wall_id),
        EmbargoStatus::Released {
            wall_id,
            since_ns,
            public_ref,
            released_at_ns,
            released_by_human_id,
        } => {
            check_wall_id("embargo.wall_id", wall_id)?;
            check_name("embargo.public_ref", public_ref)?;
            if public_ref.trim() != public_ref || public_ref.chars().any(char::is_control) {
                return Err(DrillError::invalid(
                    "embargo.public_ref",
                    "public disclosure reference must have no surrounding whitespace or control characters",
                ));
            }
            check_id("embargo.released_by_human_id", released_by_human_id)?;
            if *released_at_ns < *since_ns {
                return Err(DrillError::invalid(
                    "embargo.released_at_ns",
                    format!(
                        "release time {released_at_ns} ns precedes embargo since_ns {since_ns} ns"
                    ),
                ));
            }
            Ok(())
        }
    }
}

pub(crate) fn validate_twin(r: &TwinPair) -> Result<(), DrillError> {
    check_id("twin.twin_id", &r.twin_id)?;
    check_id("twin.original_hole_id", &r.original_hole_id)?;
    check_id("twin.twin_hole_id", &r.twin_hole_id)?;
    if r.original_hole_id == r.twin_hole_id {
        return Err(DrillError::invalid(
            "twin.twin_hole_id",
            format!("a hole cannot twin itself ('{}')", r.twin_hole_id),
        ));
    }
    if r.matches.is_empty() || r.matches.len() > MAX_LIST_ITEMS {
        return Err(DrillError::invalid(
            "twin.matches",
            format!(
                "1 to {MAX_LIST_ITEMS} matched intervals, got {}",
                r.matches.len()
            ),
        ));
    }
    if r.matches.windows(2).any(|w| w[0] >= w[1]) {
        return Err(DrillError::invalid(
            "twin.matches",
            "matched intervals must be ascending without repeats",
        ));
    }
    let mut originals = BTreeSet::new();
    let mut twins = BTreeSet::new();
    for m in &r.matches {
        check_id("twin.original_interval_id", &m.original_interval_id)?;
        check_id("twin.twin_interval_id", &m.twin_interval_id)?;
        if !originals.insert(m.original_interval_id.as_str())
            || !twins.insert(m.twin_interval_id.as_str())
        {
            return Err(DrillError::invalid(
                "twin.matches",
                format!(
                    "interval '{}' or '{}' is matched twice",
                    m.original_interval_id, m.twin_interval_id
                ),
            ));
        }
    }
    Ok(())
}

/// An id: 1 to [`MAX_ID_BYTES`] bytes of printable ASCII other than `/`, so that it can end a ledger key.
fn check_id(field: &str, id: &str) -> Result<(), DrillError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err(DrillError::invalid(
            field,
            format!("an id is 1 to {MAX_ID_BYTES} bytes, got {}", id.len()),
        ));
    }
    if let Some(c) = id.chars().find(|&c| !c.is_ascii_graphic() || c == '/') {
        return Err(DrillError::invalid(
            field,
            format!("an id is printable ASCII without '/', found {c:?}"),
        ));
    }
    Ok(())
}

/// Free text of at most [`MAX_TEXT_BYTES`] bytes; may be empty.
fn check_text(field: &str, text: &str) -> Result<(), DrillError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(DrillError::invalid(
            field,
            format!("at most {MAX_TEXT_BYTES} bytes, got {}", text.len()),
        ));
    }
    Ok(())
}

/// Free text that must say something.
fn check_name(field: &str, text: &str) -> Result<(), DrillError> {
    if text.trim().is_empty() {
        return Err(DrillError::invalid(field, "must not be empty"));
    }
    check_text(field, text)
}

fn check_finite(field: &str, v: f64) -> Result<(), DrillError> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(DrillError::invalid(field, format!("{v} is not finite")))
    }
}

fn check_non_negative(field: &str, v: f64) -> Result<(), DrillError> {
    check_finite(field, v)?;
    if v < 0.0 {
        return Err(DrillError::invalid(field, format!("{v} is negative")));
    }
    Ok(())
}

fn check_fraction(field: &str, v: f64, zero_allowed: bool) -> Result<(), DrillError> {
    check_finite(field, v)?;
    let low_ok = if zero_allowed { v >= 0.0 } else { v > 0.0 };
    if !low_ok || v > 1.0 {
        let range = if zero_allowed { "[0, 1]" } else { "(0, 1]" };
        return Err(DrillError::invalid(
            field,
            format!("mass fraction {v} is outside {range}"),
        ));
    }
    Ok(())
}

pub(crate) fn check_ids(field: &str, ids: &[String]) -> Result<(), DrillError> {
    if ids.is_empty() || ids.len() > MAX_LIST_ITEMS {
        return Err(DrillError::invalid(
            field,
            format!("1 to {MAX_LIST_ITEMS} ids, got {}", ids.len()),
        ));
    }
    for id in ids {
        check_id(field, id)?;
    }
    if ids.windows(2).any(|w| w[0] >= w[1]) {
        return Err(DrillError::invalid(
            field,
            "ids must be ascending without repeats",
        ));
    }
    Ok(())
}

fn validate_position(field: &str, p: &Position) -> Result<(), DrillError> {
    check_name(&format!("{field}.crs"), &p.crs)?;
    check_finite(&format!("{field}.easting_m"), p.easting_m.value())?;
    check_finite(&format!("{field}.northing_m"), p.northing_m.value())?;
    check_finite(&format!("{field}.elevation_m"), p.elevation_m.value())?;
    check_non_negative(
        &format!("{field}.sigma_horizontal_m"),
        p.sigma_horizontal_m.value(),
    )?;
    check_non_negative(
        &format!("{field}.sigma_vertical_m"),
        p.sigma_vertical_m.value(),
    )
}

pub(crate) fn validate_collar(r: &Collar) -> Result<(), DrillError> {
    check_id("collar.hole_id", &r.hole_id)?;
    check_text("collar.program", &r.program)?;
    if let Some(p) = &r.planned {
        validate_position("collar.planned", p)?;
    }
    if let Some(p) = &r.actual {
        validate_position("collar.actual", p)?;
    }
    match (&r.planned, &r.actual) {
        (None, None) => Err(DrillError::invalid(
            "collar.planned",
            "a collar needs a planned or an actual position",
        )),
        (Some(p), Some(a)) if p.crs != a.crs => Err(DrillError::CrsMismatch {
            hole_id: r.hole_id.clone(),
            planned: p.crs.clone(),
            actual: a.crs.clone(),
        }),
        _ => Ok(()),
    }
}

pub(crate) fn validate_survey(r: &Survey) -> Result<(), DrillError> {
    check_id("survey.survey_id", &r.survey_id)?;
    check_id("survey.hole_id", &r.hole_id)?;
    match (r.instrument, &r.orientation) {
        (SurveyInstrument::None, Some(_)) => Err(DrillError::invalid(
            "survey.orientation",
            "a station with no instrument has no orientation",
        )),
        (SurveyInstrument::None, None) => Ok(()),
        (_, None) => Err(DrillError::invalid(
            "survey.orientation",
            "a surveyed station needs its orientation; record instrument none for an unsurveyed hole",
        )),
        (_, Some(o)) => {
            let az = o.azimuth_deg.value();
            let dip = o.dip_deg.value();
            check_finite("survey.azimuth_deg", az)?;
            if !(0.0..360.0).contains(&az) {
                return Err(DrillError::invalid(
                    "survey.azimuth_deg",
                    format!("{az} is outside [0, 360)"),
                ));
            }
            check_finite("survey.dip_deg", dip)?;
            if !(-90.0..=90.0).contains(&dip) {
                return Err(DrillError::invalid(
                    "survey.dip_deg",
                    format!("{dip} is outside [-90, 90]"),
                ));
            }
            check_non_negative("survey.sigma_azimuth_deg", o.sigma_azimuth_deg.value())?;
            check_non_negative("survey.sigma_dip_deg", o.sigma_dip_deg.value())
        }
    }
}

fn validate_logger(l: &Logger) -> Result<(), DrillError> {
    match l {
        Logger::Human { logger_id } => check_name("interval.logger.logger_id", logger_id),
        Logger::Scanner { instrument_id } => {
            check_name("interval.logger.instrument_id", instrument_id)
        }
        Logger::Model { name, version } => {
            check_name("interval.logger.name", name)?;
            check_name("interval.logger.version", version)
        }
    }
}

fn validate_interval(r: &Interval) -> Result<(), DrillError> {
    check_id("interval.interval_id", &r.interval_id)?;
    check_id("interval.hole_id", &r.hole_id)?;
    if r.to_mm <= r.from_mm {
        return Err(DrillError::invalid(
            "interval.to_mm",
            format!("to {} mm is not past from {} mm", r.to_mm, r.from_mm),
        ));
    }
    if let Some(rec) = &r.recovery {
        check_non_negative("interval.recovery.percent", rec.percent.value())?;
    }
    check_text("interval.lithology", &r.lithology)?;
    if let Some(a) = &r.alteration {
        check_name("interval.alteration.kind", &a.kind)?;
        check_text("interval.alteration.intensity", &a.intensity)?;
    }
    check_text("interval.mineralization", &r.mineralization)?;
    check_text("interval.weathering", &r.weathering)?;
    validate_logger(&r.logger)
}

fn validate_sample(r: &Sample) -> Result<(), DrillError> {
    check_id("sample.sample_id", &r.sample_id)?;
    if r.sample_type == SampleType::QcMaterial {
        if !r.interval_ids.is_empty() {
            return Err(DrillError::invalid(
                "sample.interval_ids",
                "inserted QC material is taken from no interval",
            ));
        }
    } else {
        check_ids("sample.interval_ids", &r.interval_ids)?;
    }
    if let Some(m) = r.mass_g.map(Qty::value) {
        check_finite("sample.mass_g", m)?;
        if m <= 0.0 {
            return Err(DrillError::invalid(
                "sample.mass_g",
                format!("{m} g is not a mass"),
            ));
        }
    }
    check_text("sample.splitter", &r.splitter)?;
    if r.custody.len() > MAX_LIST_ITEMS {
        return Err(DrillError::invalid(
            "sample.custody",
            format!("at most {MAX_LIST_ITEMS} events"),
        ));
    }
    for e in &r.custody {
        check_name("sample.custody.holder", &e.holder)?;
    }
    if r.custody.windows(2).any(|w| w[0].at_ns >= w[1].at_ns) {
        return Err(DrillError::invalid(
            "sample.custody",
            "custody events must be in strictly increasing time",
        ));
    }
    Ok(())
}

fn validate_dispatch(r: &Dispatch) -> Result<(), DrillError> {
    check_id("dispatch.dispatch_id", &r.dispatch_id)?;
    check_name("dispatch.lab", &r.lab)?;
    check_ids("dispatch.sample_ids", &r.sample_ids)
}

fn validate_result(r: &AssayResult) -> Result<(), DrillError> {
    check_id("result.result_id", &r.result_id)?;
    check_id("result.sample_id", &r.sample_id)?;
    check_id("result.dispatch_id", &r.dispatch_id)?;
    check_name("result.analyte", &r.analyte)?;
    match r.value {
        AssayValue::Measured { mass_fraction } => {
            check_fraction("result.value", mass_fraction.value(), true)?;
        }
        AssayValue::BelowDetection { limit } | AssayValue::AboveUpper { limit } => {
            check_fraction("result.value.limit", limit.value(), false)?;
        }
    }
    check_name("result.lab", &r.lab)?;
    check_text("result.lab_batch", &r.lab_batch)?;
    if let CertificateRef::Certificate { certificate_id } = &r.certificate {
        check_id("result.certificate", certificate_id)?;
    }
    Ok(())
}

fn validate_qc(r: &QcInsertion) -> Result<(), DrillError> {
    check_id("qc.insertion_id", &r.insertion_id)?;
    check_id("qc.sample_id", &r.sample_id)?;
    match &r.kind {
        QcKind::Crm {
            crm_id,
            certified_mass_fraction,
            sigma_c,
            sigma_l,
            certificate_source,
        } => {
            check_name("qc.crm_id", crm_id)?;
            check_fraction(
                "qc.certified_mass_fraction",
                certified_mass_fraction.value(),
                true,
            )?;
            check_non_negative("qc.sigma_c", sigma_c.value())?;
            check_non_negative("qc.sigma_l", sigma_l.value())?;
            check_name("qc.certificate_source", certificate_source)
        }
        QcKind::Blank { .. } => Ok(()),
        QcKind::Duplicate {
            original_sample_id, ..
        }
        | QcKind::Umpire {
            original_sample_id, ..
        } => {
            check_id("qc.original_sample_id", original_sample_id)?;
            if *original_sample_id == r.sample_id {
                return Err(DrillError::invalid(
                    "qc.original_sample_id",
                    "a duplicate or umpire sample cannot check itself",
                ));
            }
            if let QcKind::Umpire { umpire_lab, .. } = &r.kind {
                check_name("qc.umpire_lab", umpire_lab)?;
            }
            Ok(())
        }
    }
}

/// One ledger version of a record, as read back.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordVersion {
    /// The record.
    pub record: DrillRecord,
    /// Why it supersedes the version before it; `None` for the first version.
    pub correction: Option<String>,
}

fn put_f64(enc: &mut Encoder, v: f64) {
    // Validation has refused non-finite values; -0.0 and 0.0 get one encoding.
    let v = if v == 0.0 { 0.0 } else { v };
    enc.put_u64(v.to_bits());
}

fn put_opt<T: ?Sized>(enc: &mut Encoder, v: Option<&T>, write: impl FnOnce(&mut Encoder, &T)) {
    match v {
        None => enc.put_u8(0),
        Some(x) => {
            enc.put_u8(1);
            write(enc, x);
        }
    }
}

fn put_position(enc: &mut Encoder, p: &Position) {
    enc.put_str(&p.crs);
    put_f64(enc, p.easting_m.value());
    put_f64(enc, p.northing_m.value());
    put_f64(enc, p.elevation_m.value());
    enc.put_u8(p.method.tag());
    put_f64(enc, p.sigma_horizontal_m.value());
    put_f64(enc, p.sigma_vertical_m.value());
}

fn put_ids(enc: &mut Encoder, ids: &[String]) -> Result<(), DrillError> {
    enc.put_canonical_seq(ids, |e, id| e.put_str(id))
        .map_err(|e| DrillError::invalid("ids", e.to_string()))
}

fn put_quad_timestamp(enc: &mut Encoder, s: &RecordQuadTimestamp) {
    enc.put_i64(s.physical_valid_start_ns);
    enc.put_i64(s.physical_valid_end_ns);
    enc.put_i64(s.collection_time_ns);
    enc.put_i64(s.availability_time_ns);
    enc.put_i64(s.record_time_ns);
}

fn put_record(enc: &mut Encoder, record: &DrillRecord) -> Result<(), DrillError> {
    enc.put_u8(record.kind().tag());
    match record {
        DrillRecord::Collar(r) => {
            enc.put_str(&r.hole_id);
            enc.put_u8(r.hole_type.tag());
            enc.put_str(&r.program);
            put_opt(enc, r.planned.as_ref(), put_position);
            put_opt(enc, r.actual.as_ref(), put_position);
        }
        DrillRecord::Survey(r) => {
            enc.put_str(&r.survey_id);
            enc.put_str(&r.hole_id);
            enc.put_u64(r.depth_mm);
            enc.put_u8(r.instrument.tag());
            put_opt(enc, r.orientation.as_ref(), |e, o| {
                put_f64(e, o.azimuth_deg.value());
                put_f64(e, o.dip_deg.value());
                put_f64(e, o.sigma_azimuth_deg.value());
                put_f64(e, o.sigma_dip_deg.value());
            });
            enc.put_u8(u8::from(r.magnetic_interference));
            enc.put_u8(r.run.tag());
        }
        DrillRecord::Interval(r) => {
            enc.put_str(&r.interval_id);
            enc.put_str(&r.hole_id);
            enc.put_u64(r.from_mm);
            enc.put_u64(r.to_mm);
            put_opt(enc, r.recovery.as_ref(), |e, rec| {
                put_f64(e, rec.percent.value());
                e.put_u8(rec.method.tag());
            });
            enc.put_str(&r.lithology);
            put_opt(enc, r.alteration.as_ref(), |e, a| {
                e.put_str(&a.kind);
                e.put_str(&a.intensity);
            });
            enc.put_str(&r.mineralization);
            enc.put_str(&r.weathering);
            match &r.logger {
                Logger::Human { logger_id } => {
                    enc.put_u8(1);
                    enc.put_str(logger_id);
                }
                Logger::Scanner { instrument_id } => {
                    enc.put_u8(2);
                    enc.put_str(instrument_id);
                }
                Logger::Model { name, version } => {
                    enc.put_u8(3);
                    enc.put_str(name);
                    enc.put_str(version);
                }
            }
        }
        DrillRecord::Sample(r) => {
            enc.put_str(&r.sample_id);
            put_ids(enc, &r.interval_ids)?;
            put_opt(enc, r.mass_g.as_ref(), |e, m| put_f64(e, m.value()));
            enc.put_u8(r.sample_type.tag());
            enc.put_str(&r.splitter);
            enc.put_canonical_seq(&r.custody, |e, c| {
                e.put_i64(c.at_ns);
                e.put_str(&c.holder);
            })
            .map_err(|e| DrillError::invalid("sample.custody", e.to_string()))?;
        }
        DrillRecord::Dispatch(r) => {
            enc.put_str(&r.dispatch_id);
            enc.put_str(&r.lab);
            put_ids(enc, &r.sample_ids)?;
            enc.put_i64(r.dispatched_at_ns);
        }
        DrillRecord::AssayResult(r) => {
            enc.put_str(&r.result_id);
            enc.put_str(&r.sample_id);
            enc.put_str(&r.dispatch_id);
            enc.put_str(&r.analyte);
            enc.put_u8(r.method.tag());
            let (tag, v) = match r.value {
                AssayValue::Measured { mass_fraction } => (1, mass_fraction.value()),
                AssayValue::BelowDetection { limit } => (2, limit.value()),
                AssayValue::AboveUpper { limit } => (3, limit.value()),
            };
            enc.put_u8(tag);
            put_f64(enc, v);
            enc.put_str(&r.lab);
            enc.put_str(&r.lab_batch);
            match &r.certificate {
                CertificateRef::Certificate { certificate_id } => {
                    enc.put_u8(1);
                    enc.put_str(certificate_id);
                }
                CertificateRef::LimsDirectNoCertificate => enc.put_u8(2),
            }
            enc.put_u8(r.qaqc_regime.tag());
            enc.put_i64(r.received_at_ns);
        }
        DrillRecord::QcInsertion(r) => {
            enc.put_str(&r.insertion_id);
            enc.put_str(&r.sample_id);
            match &r.kind {
                QcKind::Crm {
                    crm_id,
                    certified_mass_fraction,
                    sigma_c,
                    sigma_l,
                    certificate_source,
                } => {
                    enc.put_u8(1);
                    enc.put_str(crm_id);
                    put_f64(enc, certified_mass_fraction.value());
                    put_f64(enc, sigma_c.value());
                    put_f64(enc, sigma_l.value());
                    enc.put_str(certificate_source);
                }
                QcKind::Blank { stage } => {
                    enc.put_u8(2);
                    enc.put_u8(stage.tag());
                }
                QcKind::Duplicate {
                    stage,
                    original_sample_id,
                } => {
                    enc.put_u8(3);
                    enc.put_u8(stage.tag());
                    enc.put_str(original_sample_id);
                }
                QcKind::Umpire {
                    original_sample_id,
                    umpire_lab,
                } => {
                    enc.put_u8(4);
                    enc.put_str(original_sample_id);
                    enc.put_str(umpire_lab);
                }
            }
        }
        DrillRecord::LabCertificate(r) => {
            enc.put_str(&r.certificate_id);
            enc.put_str(&r.lab);
            enc.put_fixed(&r.original_sha256.0);
            enc.put_fixed(&r.cas_root.0);
            enc.put_str(&r.media_type);
            enc.put_i64(r.issued_at_ns);
        }
        DrillRecord::SampleLoss(r) => {
            enc.put_str(&r.loss_id);
            enc.put_str(&r.dispatch_id);
            enc.put_str(&r.sample_id);
            enc.put_i64(r.declared_at_ns);
            enc.put_str(&r.finding);
        }
        DrillRecord::TwinPair(r) => {
            enc.put_str(&r.twin_id);
            enc.put_str(&r.original_hole_id);
            enc.put_str(&r.twin_hole_id);
            enc.put_canonical_seq(&r.matches, |e, m| {
                e.put_str(&m.original_interval_id);
                e.put_str(&m.twin_interval_id);
            })
            .map_err(|e| DrillError::invalid("twin.matches", e.to_string()))?;
        }
        DrillRecord::TwinAcceptance(r) => {
            enc.put_str(&r.acceptance_id);
            put_ids(enc, &r.twin_ids)?;
            enc.put_str(&r.accepted_by_role);
            enc.put_i64(r.accepted_at_ns);
            enc.put_str(&r.statement);
        }
        DrillRecord::SampleDiscard(r) => {
            enc.put_str(&r.sample_id);
            enc.put_i64(r.discarded_at_ns);
            enc.put_str(&r.reason);
        }
        DrillRecord::BatchFlag(r) => {
            enc.put_str(&r.flag_id);
            enc.put_str(&r.lab);
            enc.put_str(&r.lab_batch);
            enc.put_str(&r.finding);
            enc.put_i64(r.flagged_at_ns);
        }
        DrillRecord::ResultEmbargo(r) => {
            enc.put_str(&r.result_id);
            match &r.state {
                EmbargoStatus::Embargoed { wall_id, since_ns } => {
                    enc.put_u8(1);
                    enc.put_str(wall_id);
                    enc.put_i64(*since_ns);
                }
                EmbargoStatus::Released {
                    wall_id,
                    since_ns,
                    public_ref,
                    released_at_ns,
                    released_by_human_id,
                } => {
                    enc.put_u8(2);
                    enc.put_str(wall_id);
                    enc.put_i64(*since_ns);
                    enc.put_str(public_ref);
                    enc.put_i64(*released_at_ns);
                    enc.put_str(released_by_human_id);
                }
            }
        }
        DrillRecord::Structure(r) => {
            enc.put_str(&r.structure_id);
            enc.put_str(&r.hole_id);
            enc.put_u64(r.depth_mm);
            put_opt(enc, r.alpha_deg.as_ref(), |e, v| put_f64(e, v.value()));
            put_opt(enc, r.beta_deg.as_ref(), |e, v| put_f64(e, v.value()));
            put_f64(enc, r.dip_deg.value());
            put_f64(enc, r.dip_direction_deg.value());
            enc.put_str(&r.structure_kind);
            enc.put_str(&r.domain);
            put_quad_timestamp(enc, &r.stamp);
        }
        DrillRecord::Density(r) => {
            enc.put_str(&r.density_id);
            enc.put_str(&r.hole_id);
            enc.put_u64(r.from_mm);
            enc.put_u64(r.to_mm);
            enc.put_u8(r.basis.tag());
            enc.put_u8(r.method.tag());
            put_f64(enc, r.bulk_density_t_m3.value());
            put_opt(enc, r.moisture_pct.as_ref(), |e, v| put_f64(e, v.value()));
            enc.put_str(&r.domain);
            put_quad_timestamp(enc, &r.stamp);
        }
        DrillRecord::GeometTest(r) => {
            enc.put_str(&r.geomet_id);
            enc.put_str(&r.hole_id);
            put_ids(enc, &r.interval_ids)?;
            enc.put_str(&r.test_method);
            enc.put_str(&r.lab);
            put_opt(enc, r.bond_work_index_kwh_t.as_ref(), |e, v| {
                put_f64(e, v.value());
            });
            put_opt(enc, r.rod_work_index_kwh_t.as_ref(), |e, v| {
                put_f64(e, v.value());
            });
            put_opt(enc, r.a_times_b.as_ref(), |e, v| put_f64(e, v.value()));
            put_opt(enc, r.recovery_pct.as_ref(), |e, v| put_f64(e, v.value()));
            put_quad_timestamp(enc, &r.stamp);
        }
        DrillRecord::GeotechLog(r) => {
            enc.put_str(&r.geotech_id);
            enc.put_str(&r.hole_id);
            enc.put_u64(r.from_mm);
            enc.put_u64(r.to_mm);
            put_opt(enc, r.rqd_pct.as_ref(), |e, v| put_f64(e, v.value()));
            put_opt(enc, r.q_value.as_ref(), |e, v| put_f64(e, v.value()));
            put_opt(enc, r.rmr.as_ref(), |e, v| put_f64(e, v.value()));
            enc.put_str(&r.domain);
            put_quad_timestamp(enc, &r.stamp);
        }
    }
    Ok(())
}

/// Write one ledger version of `record`: the first version when `correction` is `None`, otherwise a correction
/// with its reason.
///
/// # Errors
/// [`DrillError::Invalid`] or [`DrillError::CrsMismatch`] from [`DrillRecord::validate`], and
/// [`DrillError::Invalid`] for a correction whose reason is empty or longer than [`MAX_TEXT_BYTES`].
pub fn encode_version(
    record: &DrillRecord,
    correction: Option<&str>,
) -> Result<Vec<u8>, DrillError> {
    record.validate()?;
    if let Some(reason) = correction {
        check_name("correction", reason)?;
    }
    let mut enc = Encoder::new_frame(RECORD_TAG, RECORD_VERSION);
    put_record(&mut enc, record)?;
    put_opt(&mut enc, correction, |e, reason| e.put_str(reason));
    Ok(enc.finish())
}

struct Reader<'a, 'b> {
    dec: &'b mut Decoder<'a>,
}

impl Reader<'_, '_> {
    fn u8(&mut self) -> Result<u8, DrillError> {
        self.dec
            .get_u8()
            .map_err(|e| DrillError::corrupt(e.to_string()))
    }

    fn u64(&mut self) -> Result<u64, DrillError> {
        self.dec
            .get_u64()
            .map_err(|e| DrillError::corrupt(e.to_string()))
    }

    fn i64(&mut self) -> Result<i64, DrillError> {
        self.dec
            .get_i64()
            .map_err(|e| DrillError::corrupt(e.to_string()))
    }

    fn f64(&mut self) -> Result<f64, DrillError> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn bool(&mut self) -> Result<bool, DrillError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(DrillError::corrupt(format!("flag byte {other}"))),
        }
    }

    fn text(&mut self) -> Result<String, DrillError> {
        self.dec
            .get_str(MAX_TEXT_BYTES)
            .map(str::to_string)
            .map_err(|e| DrillError::corrupt(e.to_string()))
    }

    fn opt<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, DrillError>,
    ) -> Result<Option<T>, DrillError> {
        if self.bool()? {
            read(self).map(Some)
        } else {
            Ok(None)
        }
    }

    fn ids(&mut self) -> Result<Vec<String>, DrillError> {
        self.dec
            .get_canonical_seq(MAX_LIST_ITEMS, |d| {
                d.get_str(MAX_ID_BYTES).map(str::to_string)
            })
            .map_err(|e| DrillError::corrupt(e.to_string()))
    }

    fn quad_timestamp(&mut self) -> Result<RecordQuadTimestamp, DrillError> {
        Ok(RecordQuadTimestamp {
            physical_valid_start_ns: self.i64()?,
            physical_valid_end_ns: self.i64()?,
            collection_time_ns: self.i64()?,
            availability_time_ns: self.i64()?,
            record_time_ns: self.i64()?,
        })
    }

    fn position(&mut self) -> Result<Position, DrillError> {
        Ok(Position {
            crs: self.text()?,
            easting_m: Qty::new(self.f64()?),
            northing_m: Qty::new(self.f64()?),
            elevation_m: Qty::new(self.f64()?),
            method: PositionMethod::from_tag(self.u8()?)?,
            sigma_horizontal_m: Qty::new(self.f64()?),
            sigma_vertical_m: Qty::new(self.f64()?),
        })
    }

    fn record(&mut self) -> Result<DrillRecord, DrillError> {
        let kind = RecordKind::from_tag(self.u8()?)?;
        Ok(match kind {
            RecordKind::Collar => DrillRecord::Collar(Collar {
                hole_id: self.text()?,
                hole_type: HoleType::from_tag(self.u8()?)?,
                program: self.text()?,
                planned: self.opt(Self::position)?,
                actual: self.opt(Self::position)?,
            }),
            RecordKind::Survey => DrillRecord::Survey(Survey {
                survey_id: self.text()?,
                hole_id: self.text()?,
                depth_mm: self.u64()?,
                instrument: SurveyInstrument::from_tag(self.u8()?)?,
                orientation: self.opt(|r| {
                    Ok(Orientation {
                        azimuth_deg: Qty::new(r.f64()?),
                        dip_deg: Qty::new(r.f64()?),
                        sigma_azimuth_deg: Qty::new(r.f64()?),
                        sigma_dip_deg: Qty::new(r.f64()?),
                    })
                })?,
                magnetic_interference: self.bool()?,
                run: RunDirection::from_tag(self.u8()?)?,
            }),
            RecordKind::Interval => DrillRecord::Interval(Interval {
                interval_id: self.text()?,
                hole_id: self.text()?,
                from_mm: self.u64()?,
                to_mm: self.u64()?,
                recovery: self.opt(|r| {
                    Ok(Recovery {
                        percent: Qty::new(r.f64()?),
                        method: RecoveryMethod::from_tag(r.u8()?)?,
                    })
                })?,
                lithology: self.text()?,
                alteration: self.opt(|r| {
                    Ok(Alteration {
                        kind: r.text()?,
                        intensity: r.text()?,
                    })
                })?,
                mineralization: self.text()?,
                weathering: self.text()?,
                logger: match self.u8()? {
                    1 => Logger::Human {
                        logger_id: self.text()?,
                    },
                    2 => Logger::Scanner {
                        instrument_id: self.text()?,
                    },
                    3 => Logger::Model {
                        name: self.text()?,
                        version: self.text()?,
                    },
                    other => return Err(DrillError::corrupt(format!("logger tag {other}"))),
                },
            }),
            RecordKind::Sample => DrillRecord::Sample(Sample {
                sample_id: self.text()?,
                interval_ids: self.ids()?,
                mass_g: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                sample_type: SampleType::from_tag(self.u8()?)?,
                splitter: self.text()?,
                custody: self
                    .dec
                    .get_canonical_seq(MAX_LIST_ITEMS, |d| {
                        Ok(CustodyEvent {
                            at_ns: d.get_i64()?,
                            holder: d.get_str(MAX_TEXT_BYTES)?.to_string(),
                        })
                    })
                    .map_err(|e| DrillError::corrupt(e.to_string()))?,
            }),
            RecordKind::Dispatch => DrillRecord::Dispatch(Dispatch {
                dispatch_id: self.text()?,
                lab: self.text()?,
                sample_ids: self.ids()?,
                dispatched_at_ns: self.i64()?,
            }),
            RecordKind::AssayResult => DrillRecord::AssayResult(AssayResult {
                result_id: self.text()?,
                sample_id: self.text()?,
                dispatch_id: self.text()?,
                analyte: self.text()?,
                method: AssayMethod::from_tag(self.u8()?)?,
                value: {
                    let tag = self.u8()?;
                    let v = Qty::new(self.f64()?);
                    match tag {
                        1 => AssayValue::Measured { mass_fraction: v },
                        2 => AssayValue::BelowDetection { limit: v },
                        3 => AssayValue::AboveUpper { limit: v },
                        other => {
                            return Err(DrillError::corrupt(format!("assay value tag {other}")));
                        }
                    }
                },
                lab: self.text()?,
                lab_batch: self.text()?,
                certificate: match self.u8()? {
                    1 => CertificateRef::Certificate {
                        certificate_id: self.text()?,
                    },
                    2 => CertificateRef::LimsDirectNoCertificate,
                    other => return Err(DrillError::corrupt(format!("certificate tag {other}"))),
                },
                qaqc_regime: QaqcRegime::from_tag(self.u8()?)?,
                received_at_ns: self.i64()?,
            }),
            RecordKind::QcInsertion => DrillRecord::QcInsertion(QcInsertion {
                insertion_id: self.text()?,
                sample_id: self.text()?,
                kind: match self.u8()? {
                    1 => QcKind::Crm {
                        crm_id: self.text()?,
                        certified_mass_fraction: Qty::new(self.f64()?),
                        sigma_c: Qty::new(self.f64()?),
                        sigma_l: Qty::new(self.f64()?),
                        certificate_source: self.text()?,
                    },
                    2 => QcKind::Blank {
                        stage: BlankStage::from_tag(self.u8()?)?,
                    },
                    3 => QcKind::Duplicate {
                        stage: DuplicateStage::from_tag(self.u8()?)?,
                        original_sample_id: self.text()?,
                    },
                    4 => QcKind::Umpire {
                        original_sample_id: self.text()?,
                        umpire_lab: self.text()?,
                    },
                    other => return Err(DrillError::corrupt(format!("qc kind tag {other}"))),
                },
            }),
            RecordKind::LabCertificate => DrillRecord::LabCertificate(LabCertificate {
                certificate_id: self.text()?,
                lab: self.text()?,
                original_sha256: Digest32(
                    self.dec
                        .get_fixed::<32>()
                        .map_err(|e| DrillError::corrupt(e.to_string()))?,
                ),
                cas_root: Digest32(
                    self.dec
                        .get_fixed::<32>()
                        .map_err(|e| DrillError::corrupt(e.to_string()))?,
                ),
                media_type: self.text()?,
                issued_at_ns: self.i64()?,
            }),
            RecordKind::SampleLoss => DrillRecord::SampleLoss(SampleLoss {
                loss_id: self.text()?,
                dispatch_id: self.text()?,
                sample_id: self.text()?,
                declared_at_ns: self.i64()?,
                finding: self.text()?,
            }),
            RecordKind::TwinPair => DrillRecord::TwinPair(TwinPair {
                twin_id: self.text()?,
                original_hole_id: self.text()?,
                twin_hole_id: self.text()?,
                matches: self
                    .dec
                    .get_canonical_seq(MAX_LIST_ITEMS, |d| {
                        Ok(TwinMatch {
                            original_interval_id: d.get_str(MAX_ID_BYTES)?.to_string(),
                            twin_interval_id: d.get_str(MAX_ID_BYTES)?.to_string(),
                        })
                    })
                    .map_err(|e| DrillError::corrupt(e.to_string()))?,
            }),
            RecordKind::TwinAcceptance => DrillRecord::TwinAcceptance(TwinAcceptance {
                acceptance_id: self.text()?,
                twin_ids: self.ids()?,
                accepted_by_role: self.text()?,
                accepted_at_ns: self.i64()?,
                statement: self.text()?,
            }),
            RecordKind::SampleDiscard => DrillRecord::SampleDiscard(SampleDiscard {
                sample_id: self.text()?,
                discarded_at_ns: self.i64()?,
                reason: self.text()?,
            }),
            RecordKind::BatchFlag => DrillRecord::BatchFlag(BatchFlag {
                flag_id: self.text()?,
                lab: self.text()?,
                lab_batch: self.text()?,
                finding: self.text()?,
                flagged_at_ns: self.i64()?,
            }),
            RecordKind::ResultEmbargo => DrillRecord::ResultEmbargo(ResultEmbargo {
                result_id: self.text()?,
                state: match self.u8()? {
                    1 => EmbargoStatus::Embargoed {
                        wall_id: self.text()?,
                        since_ns: self.i64()?,
                    },
                    2 => EmbargoStatus::Released {
                        wall_id: self.text()?,
                        since_ns: self.i64()?,
                        public_ref: self.text()?,
                        released_at_ns: self.i64()?,
                        released_by_human_id: self.text()?,
                    },
                    other => return Err(DrillError::corrupt(format!("embargo state tag {other}"))),
                },
            }),
            RecordKind::Structure => DrillRecord::Structure(StructureMeasurement {
                structure_id: self.text()?,
                hole_id: self.text()?,
                depth_mm: self.u64()?,
                alpha_deg: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                beta_deg: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                dip_deg: Qty::new(self.f64()?),
                dip_direction_deg: Qty::new(self.f64()?),
                structure_kind: self.text()?,
                domain: self.text()?,
                stamp: self.quad_timestamp()?,
            }),
            RecordKind::Density => DrillRecord::Density(DensityMeasurement {
                density_id: self.text()?,
                hole_id: self.text()?,
                from_mm: self.u64()?,
                to_mm: self.u64()?,
                basis: DensityBasis::from_tag(self.u8()?)?,
                method: DensityMethod::from_tag(self.u8()?)?,
                bulk_density_t_m3: Qty::new(self.f64()?),
                moisture_pct: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                domain: self.text()?,
                stamp: self.quad_timestamp()?,
            }),
            RecordKind::GeometTest => DrillRecord::GeometTest(GeometTest {
                geomet_id: self.text()?,
                hole_id: self.text()?,
                interval_ids: self.ids()?,
                test_method: self.text()?,
                lab: self.text()?,
                bond_work_index_kwh_t: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                rod_work_index_kwh_t: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                a_times_b: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                recovery_pct: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                stamp: self.quad_timestamp()?,
            }),
            RecordKind::GeotechLog => DrillRecord::GeotechLog(GeotechLog {
                geotech_id: self.text()?,
                hole_id: self.text()?,
                from_mm: self.u64()?,
                to_mm: self.u64()?,
                rqd_pct: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                q_value: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                rmr: self.opt(|r| Ok(Qty::new(r.f64()?)))?,
                domain: self.text()?,
                stamp: self.quad_timestamp()?,
            }),
        })
    }
}

/// Read one ledger version written by [`encode_version`].
///
/// # Errors
/// [`DrillError::Corrupt`] for bytes that are not a whole `DRLR` frame, or whose fields
/// [`encode_version`] would refuse or write differently (for example `-0.0`, or trailing bytes).
pub fn decode_version(bytes: &[u8]) -> Result<RecordVersion, DrillError> {
    let mut dec = Decoder::open_frame(bytes, RECORD_TAG, RECORD_VERSION, RECORD_VERSION)
        .map_err(|e| DrillError::corrupt(e.to_string()))?;
    let mut reader = Reader { dec: &mut dec };
    let record = reader.record()?;
    let correction = reader.opt(Reader::text)?;
    dec.finish()
        .map_err(|e| DrillError::corrupt(e.to_string()))?;
    let again = encode_version(&record, correction.as_deref())
        .map_err(|e| DrillError::corrupt(format!("decoded record is refused: {e}")))?;
    if again != bytes {
        return Err(DrillError::corrupt(
            "the bytes are not the canonical encoding of the record they hold",
        ));
    }
    Ok(RecordVersion { record, correction })
}

#[cfg(test)]
pub(crate) mod tests;
