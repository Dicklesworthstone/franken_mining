//! FrankenMining Adit inline-mode operations console (`fmine-tui`) and `INT-FTUI-001` gate
//! (`BD-245`, plan §30.3, §34).
//! Determinism: BitwisePortable

pub mod app;
pub mod daemon;
pub mod gate;
pub mod render;
pub mod snapshot;

pub use app::{
    OpsApp, PaletteMode, RenderMode, TuiAction, TuiPanel, UpdateOutcome, parse_key_bytes,
};
#[cfg(unix)]
pub use daemon::poll_fmined_socket;
pub use daemon::{
    demo_synthetic_snapshot, parse_fmined_live_ipc_json, parse_fmined_status_json,
    snapshot_from_fmined_node,
};
pub use gate::{
    FRANKENTUI_LINKED, GATE_ID_STD_FALLBACK, GateViolation, RENDER_BACKEND_MODE, TuiGateReport,
    verify_int_ftui_001, verify_workspace_int_ftui_001,
};
pub use render::{
    FrameBuffer, MAX_COLS, MAX_ROWS, MIN_COLS, MIN_ROWS, render_frame, render_inline_update,
    sanitize_terminal_text,
};
pub use snapshot::{
    IngestSiteRow, ObligationItem, ObligationQueueSummary, OpsSnapshot, PostingSlotRow,
    PostingSlotState, RefusalRow, Severity, SyncCellRow, TUI_NO_CLAIM,
};
