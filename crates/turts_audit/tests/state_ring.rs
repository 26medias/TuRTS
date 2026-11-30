//! The sink of the host writes a state once (`turts_audit::LogElider`, `StateRing`) and the reader puts it back
//! (`restore_catalogs`, `StreamValidator::push_owned`). Each test names the defect that makes it red.

use turts_audit::{EconomyLogRecord, LogElider, StateRing, restore_catalogs};
use turts_sim::{AuditState, audit_state, headless_app};

/// `count` different states of one world (the tick moves on between them).
fn states(count: usize) -> Vec<AuditState> {
    let mut app = headless_app(20);
    (0..count)
        .map(|_| {
            app.update();
            audit_state(app.world_mut())
        })
        .collect()
}

fn tick(tick: u32, before: &AuditState, state: &AuditState) -> EconomyLogRecord {
    EconomyLogRecord::Tick {
        tick,
        before: before.clone(),
        state: state.clone(),
        events: Vec::new(),
    }
}

fn text(records: &[EconomyLogRecord]) -> String {
    records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap() + "\n")
        .collect()
}

/// The records of a chain: each `before` is the very state that the record before ended in (the engine hands
/// out one state), and the first is the first state of the log.
fn chain(states: &[AuditState]) -> Vec<EconomyLogRecord> {
    let mut records = vec![EconomyLogRecord::Initial(states[0].clone())];
    for (index, pair) in states.windows(2).enumerate() {
        records.push(tick(index as u32 + 1, &pair[0], &pair[1]));
    }
    records
}

/// The writer leaves out a state that the log had and the reader gives it back, whole records equal. Red when a
/// state is written twice (the text is as long as the whole log), when the reader keeps the marker (an empty
/// state), or when the writer and the reader move their lists of states by different rules (the second
/// reference names the wrong state: the records then differ).
#[test]
fn a_state_that_the_log_had_is_written_once_and_comes_back() {
    let states = states(6);
    let whole = chain(&states);
    let mut elider = LogElider::new(&states[0]);
    let mut written = whole.clone();
    for record in written.iter_mut().skip(1) {
        let _ = elider.elide(record);
    }
    let whole_text = text(&whole);
    let short_text = text(&written);
    // The states of this test are small (an empty world), so the bytes do not show it: a state that the log had
    // is a marker that names a place, and the markers are in the text for all five `before` states.
    assert_eq!(short_text.matches("same_as_state").count(), 5);
    let mut read: Vec<EconomyLogRecord> = short_text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    restore_catalogs(&mut read).unwrap();
    assert_eq!(read, whole);
    // A reader that holds the whole log gets the same records through the text of the whole log.
    let mut again: Vec<EconomyLogRecord> = whole_text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    restore_catalogs(&mut again).unwrap();
    assert_eq!(again, whole);
}

/// A command and its operation hold the same two states, and the operation comes later in the log (other
/// records between): the second record names them by their places. Red when the ring forgets a state too soon
/// (a state is written whole when it was in the list) or keeps one too long (a place that the reader has dropped).
#[test]
fn a_state_that_comes_back_after_other_states_is_found_by_its_place() {
    let states = states(40);
    let mut records = vec![EconomyLogRecord::Initial(states[0].clone())];
    records.push(tick(1, &states[1], &states[2]));
    for index in 3..30 {
        records.push(tick(index as u32, &states[index], &states[index + 1]));
    }
    // The first pair again, after 27 other states.
    records.push(tick(99, &states[1], &states[2]));
    let mut elider = LogElider::new(&states[0]);
    let mut written = records.clone();
    for record in written.iter_mut().skip(1) {
        let _ = elider.elide(record);
    }
    let last = serde_json::to_string(written.last().unwrap()).unwrap();
    assert_eq!(
        last.matches("same_as_state").count(),
        2,
        "{}",
        &last[..200.min(last.len())]
    );
    let mut read: Vec<EconomyLogRecord> = text(&written)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    restore_catalogs(&mut read).unwrap();
    assert_eq!(read, records);
}

/// The ring has a bound; a state that it let go is written whole. Red when the writer names a place that the
/// reader's list does not hold (the reader then refuses the log, or reads another state).
#[test]
fn a_state_older_than_the_ring_is_written_whole() {
    let states = states(300);
    let mut ring = StateRing::new(&states[0]);
    let mut first = states[1].clone();
    assert!(!ring.share_for_test(&mut first), "new");
    for state in &states[2..299] {
        let mut handle = state.clone();
        assert!(!ring.share_for_test(&mut handle));
    }
    let mut again = states[1].clone();
    assert!(
        !ring.share_for_test(&mut again),
        "after 297 other states the first is out of the ring"
    );
    assert!(again.wire().share.is_none());
}

/// A reference to a place that the list does not have is an error of the log, not an empty state. Red when
/// the reader leaves the marker (its empty body) in the record.
#[test]
fn a_reference_to_a_state_that_is_not_there_is_refused() {
    let states = states(3);
    let whole = chain(&states);
    let mut written = whole.clone();
    let _ = LogElider::new(&states[0]).elide(&mut written[1]);
    let mut text = text(&written);
    text = text.replacen("\"same_as_state\":0", "\"same_as_state\":9", 1);
    let mut read: Vec<EconomyLogRecord> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let error = restore_catalogs(&mut read).expect_err("a place that is not there");
    assert!(error.contains("not there"), "{error}");
}
