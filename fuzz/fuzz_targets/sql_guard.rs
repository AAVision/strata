#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        // Must never panic. Anything accepted must be a single statement.
        if stratadb_pg_connector::guard::check(s).is_ok() {
            assert!(!s.trim().is_empty());
        }
    }
});
