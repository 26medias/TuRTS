//! The budgets of one call (design 8, 14.2).

/// The most events that one call can take (design 5, 14.2).
pub const MAX_EVENTS: usize = 1_024;
/// The most operations that one call can make. The next ones are refused with `over_cap`.
pub const MAX_OPERATIONS: usize = 256;
/// After this many faults the script is off for the match (design 8).
pub const MAX_FAULTS: u32 = 3;
/// The most queries that one call can make (design 6).
pub const MAX_QUERIES: u32 = 64;
/// The most candidates that the queries of one call can look at (design 6).
pub const MAX_EXAMINED: u32 = 4_096;
/// The most rows that the queries of one call can return (design 6).
pub const MAX_ROWS: u32 = 1_024;
/// The most rows in one page of `units` (design 6).
pub const PAGE_ROWS: usize = 64;
/// The state check (design 14.2): depth, nodes, bytes.
pub const STATE_MAX_DEPTH: usize = 64;
pub const STATE_MAX_NODES: usize = 100_000;
pub const STATE_MAX_BYTES: usize = 1 << 20;
/// The longest text that a host function copies out of the script (design 14.2: every host
/// function has its own bound, because the memory limit does not count host allocations).
pub const MAX_TEXT_BYTES: usize = 1_024;
/// The longest path text in the error of the state check. A state of 30 keys of 16 KiB made an error
/// text of 491,761 bytes, and the stats file was rewritten with it each second.
pub const MAX_ERROR_PATH_BYTES: usize = 1_024;
/// The longest error message that the host writes to its log and to the stats file.
pub const MAX_ERROR_MESSAGE_BYTES: usize = 2_048;
/// The longest file name that the host writes with an error.
pub const MAX_ERROR_FILE_BYTES: usize = 256;

/// `text` cut to at most `max` bytes (`max` is at least 128): the start and the end stay, and a
/// marker with the number of bytes that went is in the middle. A cut never splits a character.
pub fn cut_text(text: &str, max: usize) -> String {
    const MARKER_ROOM: usize = 64;
    if text.len() <= max {
        return text.to_owned();
    }
    let keep = max.saturating_sub(MARKER_ROOM);
    let mut head = keep / 2;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len() - (keep - keep / 2);
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!(
        "{} [... {} bytes cut ...] {}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}

/// The longest list (units, slots) that a host function copies out of the script.
pub const MAX_LIST: usize = 1_024;
/// The limits of the package (design 3): script files and bytes of source. The manifest check
/// reads the same numbers from `turts_mod_api`.
pub use turts_mod_api::{MAX_SCRIPT_BYTES, MAX_SCRIPT_FILES};

/// The budgets of one call. A package or `server.ron` can only lower them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Rune instructions: `base` for a call, and `per_event` more for each event.
    pub instructions_base: u64,
    pub instructions_per_event: u64,
    /// Heap growth that the call can make, in bytes.
    pub memory: usize,
}

impl Limits {
    pub const INSTRUCTIONS_BASE: u64 = 4_000;
    pub const INSTRUCTIONS_PER_EVENT: u64 = 40;
    pub const MEMORY: usize = 16 * 1024 * 1024;

    /// The instruction budget of a call with `events` events.
    pub fn instructions(&self, events: usize) -> u64 {
        self.instructions_base
            .saturating_add(self.instructions_per_event.saturating_mul(events as u64))
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            instructions_base: Self::INSTRUCTIONS_BASE,
            instructions_per_event: Self::INSTRUCTIONS_PER_EVENT,
            memory: Self::MEMORY,
        }
    }
}
