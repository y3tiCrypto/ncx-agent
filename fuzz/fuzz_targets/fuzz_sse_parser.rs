#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        // Exercise secret redaction and JSON chunk deserialization on arbitrary SSE payloads.
        let _ = ncx_core::redact_secrets(s);
        let _ = serde_json::from_str::<serde_json::Value>(s);
    }
});
