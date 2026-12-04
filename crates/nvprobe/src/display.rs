//! The firmware console handed over by `PE_Video`, as read by
//! `getPlatform()->getConsoleInfo(&info)`.
//!
//! The probe only formats these five fields; no geometry is computed here.

/// `PE_Video` fields the probe prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsoleInfo {
    pub base: u64,
    pub width: u64,
    pub height: u64,
    pub depth: u64,
    pub row_bytes: u64,
}
