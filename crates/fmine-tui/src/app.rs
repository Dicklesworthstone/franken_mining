//! Determinism: BitwisePortable
//!
//! Elm-architecture (`Model` / `Msg` / `update`) state machine for `fmine-tui` (`BD-245`,
//! `INT-FTUI-001`, plan §30.3). Every [`TuiAction`] is strictly read-only: there is NO authority
//! mutation command, NO write dispatch, and NO shell-out path.

use fmine_claim::Confidentiality;
use fmine_evidence::{Refusal, RefusalCode};

use crate::render::{MAX_COLS, MAX_ROWS, MIN_COLS, MIN_ROWS};
use crate::snapshot::{OpsSnapshot, RefusalRow};

/// Active ops-console panel (plan §30.3: sync lag per cell, ingest ρ, obligation queues,
/// posting slots, refusals, plus compact Overview).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TuiPanel {
    Overview,
    SyncLag,
    IngestRho,
    Obligations,
    PostingSlots,
    Refusals,
}

impl TuiPanel {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::SyncLag,
        Self::IngestRho,
        Self::Obligations,
        Self::PostingSlots,
        Self::Refusals,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::SyncLag => "Sync Lag",
            Self::IngestRho => "Ingest ρ",
            Self::Obligations => "Obligations",
            Self::PostingSlots => "Posting Slots",
            Self::Refusals => "Refusals",
        }
    }

    #[must_use]
    pub const fn key_digit(self) -> char {
        match self {
            Self::Overview => '1',
            Self::SyncLag => '2',
            Self::IngestRho => '3',
            Self::Obligations => '4',
            Self::PostingSlots => '5',
            Self::Refusals => '6',
        }
    }

    #[must_use]
    pub fn from_cli_name(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "overview" | "1" => Some(Self::Overview),
            "sync" | "sync-lag" | "synclag" | "2" => Some(Self::SyncLag),
            "ingest" | "rho" | "ingest-rho" | "3" => Some(Self::IngestRho),
            "obligations" | "ob" | "4" => Some(Self::Obligations),
            "posting" | "slots" | "posting-slots" | "5" => Some(Self::PostingSlots),
            "refusals" | "refusal" | "6" => Some(Self::Refusals),
            _ => None,
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Overview => Self::SyncLag,
            Self::SyncLag => Self::IngestRho,
            Self::IngestRho => Self::Obligations,
            Self::Obligations => Self::PostingSlots,
            Self::PostingSlots => Self::Refusals,
            Self::Refusals => Self::Overview,
        }
    }

    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Overview => Self::Refusals,
            Self::SyncLag => Self::Overview,
            Self::IngestRho => Self::SyncLag,
            Self::Obligations => Self::IngestRho,
            Self::PostingSlots => Self::Obligations,
            Self::Refusals => Self::PostingSlots,
        }
    }
}

/// Output rendering mode. `InlineAnsi` preserves terminal scrollback and NEVER enters alt-screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    InlineAnsi,
    PlainText,
}

/// Palette mode (plan §30.5: colour-blind-safe palettes; status always paired with text badges).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteMode {
    ColorBlindSafe,
    Monochrome,
}

/// Strictly read-only navigation & inspection messages accepted by [`OpsApp::update`].
///
/// By construction (`INT-FTUI-001`), there are zero authority-mutating variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiAction {
    SelectPanel(TuiPanel),
    NextPanel,
    PrevPanel,
    SelectNextRow,
    SelectPrevRow,
    ToggleDetail,
    TogglePalette,
    SetFilter(String),
    ClearFilter,
    Resize {
        cols: u16,
        rows: u16,
    },
    RefreshSnapshot(Box<OpsSnapshot>),
    /// Record a read-only refresh refusal into Panel 5 (`Refusals`) without crashing the console.
    RecordRefreshRefusal(RefusalRow),
    Quit,
}

/// Result of one [`OpsApp::update`] step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOutcome {
    Redraw,
    Quit,
}

/// Pure Elm-architecture ops console state (`Model`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsApp {
    snapshot: OpsSnapshot,
    session_clearance: Confidentiality,
    active_panel: TuiPanel,
    selected_row: usize,
    show_detail: bool,
    filter: String,
    cols: u16,
    rows: u16,
    render_mode: RenderMode,
    palette: PaletteMode,
    frames_rendered: u64,
    quit_requested: bool,
}

impl OpsApp {
    /// Construct a validated [`OpsApp`], enforcing `INV-002`, `INV-007` clearance, and viewport bounds.
    pub fn new(
        snapshot: OpsSnapshot,
        session_clearance: Confidentiality,
        cols: u16,
        rows: u16,
        render_mode: RenderMode,
    ) -> Result<Self, Refusal> {
        validate_viewport(cols, rows)?;
        snapshot.verify_invariants()?;
        snapshot.check_clearance(&session_clearance)?;
        Ok(Self {
            snapshot,
            session_clearance,
            active_panel: TuiPanel::Overview,
            selected_row: 0,
            show_detail: true,
            filter: String::new(),
            cols,
            rows,
            render_mode,
            palette: PaletteMode::ColorBlindSafe,
            frames_rendered: 0,
            quit_requested: false,
        })
    }

    #[must_use]
    pub const fn snapshot(&self) -> &OpsSnapshot {
        &self.snapshot
    }

    #[must_use]
    pub const fn session_clearance(&self) -> &Confidentiality {
        &self.session_clearance
    }

    #[must_use]
    pub const fn active_panel(&self) -> TuiPanel {
        self.active_panel
    }

    #[must_use]
    pub const fn selected_row(&self) -> usize {
        self.selected_row
    }

    #[must_use]
    pub const fn show_detail(&self) -> bool {
        self.show_detail
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    #[must_use]
    pub const fn cols(&self) -> u16 {
        self.cols
    }

    #[must_use]
    pub const fn rows(&self) -> u16 {
        self.rows
    }

    #[must_use]
    pub const fn render_mode(&self) -> RenderMode {
        self.render_mode
    }

    #[must_use]
    pub const fn palette(&self) -> PaletteMode {
        self.palette
    }

    #[must_use]
    pub const fn frames_rendered(&self) -> u64 {
        self.frames_rendered
    }

    #[must_use]
    pub const fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    pub fn record_frame_emitted(&mut self) {
        self.frames_rendered = self.frames_rendered.saturating_add(1);
    }

    /// Number of visible rows in the currently active panel (respecting `filter`).
    #[must_use]
    pub fn visible_row_count(&self) -> usize {
        let needle = self.filter.to_ascii_lowercase();
        let matches =
            |haystack: &str| needle.is_empty() || haystack.to_ascii_lowercase().contains(&needle);
        match self.active_panel {
            TuiPanel::Overview => 5,
            TuiPanel::SyncLag => self
                .snapshot
                .sync_cells
                .iter()
                .filter(|r| matches(&r.cell_id) || matches(&r.status_label))
                .count(),
            TuiPanel::IngestRho => self
                .snapshot
                .ingest_sites
                .iter()
                .filter(|r| matches(&r.site_id))
                .count(),
            TuiPanel::Obligations => self
                .snapshot
                .obligations
                .open_items
                .iter()
                .filter(|r| {
                    matches(&r.obligation_id) || matches(&r.kind_code) || matches(&r.owner_region)
                })
                .count(),
            TuiPanel::PostingSlots => self
                .snapshot
                .posting_slots
                .iter()
                .filter(|r| {
                    matches(&r.slot_id)
                        || matches(&r.site_id)
                        || matches(&r.period)
                        || matches(r.state.as_str())
                })
                .count(),
            TuiPanel::Refusals => self
                .snapshot
                .refusals
                .iter()
                .filter(|r| matches(&r.code) || matches(&r.subsystem) || matches(&r.what))
                .count(),
        }
    }

    /// Pure state transition (`update`). Refuses invalid viewport sizes, `INV-002` violations,
    /// or `INV-007` clearance violations on refreshed snapshots without mutating existing state.
    pub fn update(&mut self, action: TuiAction) -> Result<UpdateOutcome, Refusal> {
        match action {
            TuiAction::SelectPanel(panel) => {
                self.active_panel = panel;
                self.selected_row = 0;
            }
            TuiAction::NextPanel => {
                self.active_panel = self.active_panel.next();
                self.selected_row = 0;
            }
            TuiAction::PrevPanel => {
                self.active_panel = self.active_panel.prev();
                self.selected_row = 0;
            }
            TuiAction::SelectNextRow => {
                let count = self.visible_row_count();
                if count > 0 {
                    self.selected_row = (self.selected_row + 1).min(count - 1);
                } else {
                    self.selected_row = 0;
                }
            }
            TuiAction::SelectPrevRow => {
                self.selected_row = self.selected_row.saturating_sub(1);
            }
            TuiAction::ToggleDetail => {
                self.show_detail = !self.show_detail;
            }
            TuiAction::TogglePalette => {
                self.palette = match self.palette {
                    PaletteMode::ColorBlindSafe => PaletteMode::Monochrome,
                    PaletteMode::Monochrome => PaletteMode::ColorBlindSafe,
                };
            }
            TuiAction::SetFilter(q) => {
                if q.len() > 128 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "TUI filter query exceeds 128 bytes",
                    ));
                }
                self.filter = q;
                self.selected_row = 0;
            }
            TuiAction::ClearFilter => {
                self.filter.clear();
                self.selected_row = 0;
            }
            TuiAction::Resize { cols, rows } => {
                validate_viewport(cols, rows)?;
                self.cols = cols;
                self.rows = rows;
            }
            TuiAction::RefreshSnapshot(next) => {
                next.verify_invariants()?;
                next.check_clearance(&self.session_clearance)?;
                self.snapshot = *next;
                let count = self.visible_row_count();
                if count == 0 {
                    self.selected_row = 0;
                } else if self.selected_row >= count {
                    self.selected_row = count - 1;
                }
            }
            TuiAction::RecordRefreshRefusal(row) => {
                row.validate()?;
                let mut refusals = self.snapshot.refusals.clone();
                refusals.push(row);
                refusals.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| a.code.cmp(&b.code)));
                refusals.truncate(64);
                let rebuilt = OpsSnapshot::build(
                    self.snapshot.node_id.clone(),
                    self.snapshot.role.clone(),
                    self.snapshot.mode.clone(),
                    self.snapshot.read_only_degraded_cell.clone(),
                    self.snapshot.restarts_total,
                    self.snapshot.running_regions.clone(),
                    self.snapshot.stale_peers.clone(),
                    self.snapshot.captured_at_ns,
                    self.snapshot.synthetic,
                    self.snapshot.confidentiality.clone(),
                    self.snapshot.sync_cells.clone(),
                    self.snapshot.ingest_sites.clone(),
                    self.snapshot.obligations.clone(),
                    self.snapshot.posting_slots.clone(),
                    refusals,
                )?;
                self.snapshot = rebuilt;
                self.filter.clear();
                self.active_panel = TuiPanel::Refusals;
                self.selected_row = 0;
            }
            TuiAction::Quit => {
                self.quit_requested = true;
                return Ok(UpdateOutcome::Quit);
            }
        }
        Ok(UpdateOutcome::Redraw)
    }
}

/// Parse single-keystroke or ANSI arrow/tab sequences into a read-only [`TuiAction`].
#[must_use]
pub fn parse_key_bytes(bytes: &[u8]) -> Option<TuiAction> {
    match bytes {
        b"1" => Some(TuiAction::SelectPanel(TuiPanel::Overview)),
        b"2" => Some(TuiAction::SelectPanel(TuiPanel::SyncLag)),
        b"3" => Some(TuiAction::SelectPanel(TuiPanel::IngestRho)),
        b"4" => Some(TuiAction::SelectPanel(TuiPanel::Obligations)),
        b"5" => Some(TuiAction::SelectPanel(TuiPanel::PostingSlots)),
        b"6" => Some(TuiAction::SelectPanel(TuiPanel::Refusals)),
        b"\t" | b"l" | b"\x1b[C" => Some(TuiAction::NextPanel),
        b"\x1b[Z" | b"h" | b"\x1b[D" => Some(TuiAction::PrevPanel),
        b"j" | b"\x1b[B" => Some(TuiAction::SelectNextRow),
        b"k" | b"\x1b[A" => Some(TuiAction::SelectPrevRow),
        b"d" | b" " => Some(TuiAction::ToggleDetail),
        b"c" => Some(TuiAction::TogglePalette),
        b"x" | b"\x1b" => Some(TuiAction::ClearFilter),
        b"q" | b"Q" | b"\x03" => Some(TuiAction::Quit),
        _ => None,
    }
}

pub(crate) fn validate_viewport(cols: u16, rows: u16) -> Result<(), Refusal> {
    if !(MIN_COLS..=MAX_COLS).contains(&cols) || !(MIN_ROWS..=MAX_ROWS).contains(&rows) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "viewport {cols}x{rows} outside supported bounds ({MIN_COLS}..={MAX_COLS} x {MIN_ROWS}..={MAX_ROWS})"
            ),
        ));
    }
    Ok(())
}
