#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = ncx_core::parse_slash_command(s);
        let _ = ncx_core::classify_command(s);
    }
});
