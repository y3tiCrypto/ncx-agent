#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data)
        && let Ok(guard) = ncx_core::WorkspacePathGuard::new(&std::env::temp_dir())
    {
        let _ = guard.resolve_existing(s);
        let _ = guard.resolve_for_write(s);
    }
});
