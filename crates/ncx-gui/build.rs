#![forbid(unsafe_code)]

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/ncx-agent.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/ncx-agent.ico");
        res.set("ProductName", "NCX-Agent");
        res.set(
            "FileDescription",
            "NCX-Agent — Pure-Rust AI Agent Harness for NuCompute Exchange",
        );
        res.set("LegalCopyright", "Copyright (c) 2026 Y3TI (MIT License)");
        if let Err(err) = res.compile() {
            println!("cargo:warning=failed to embed Windows resource icon: {err}");
        }
    }
}
