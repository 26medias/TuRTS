//! Probe: validate an economy log with turts_audit.
fn main() {
    let path = std::env::args().nth(1).expect("usage: audit_log FILE");
    let records = match turts_audit::read_jsonl_file(&path) {
        Ok(records) => records,
        Err(error) => {
            println!("READ ERROR: {error}");
            std::process::exit(2);
        }
    };
    match turts_audit::validate_records(&records) {
        Ok(()) => println!("AUDIT OK: {} records", records.len()),
        Err(error) => {
            println!("AUDIT FAIL: {error}");
            std::process::exit(1);
        }
    }
}
