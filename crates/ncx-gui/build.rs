#![forbid(unsafe_code)]

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/ncx-agent.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/ncx-agent.ico");
        res.set("ProductName", "NCX-Agent");
        res.set("CompanyName", "Zioteria LTD");
        res.set(
            "FileDescription",
            "NCX-Agent — AI Agent Workspace for NuCompute Exchange",
        );
        res.set(
            "LegalCopyright",
            "Copyright (c) 2026 Zioteria LTD — Coded and Developed by Zioteria LTD on behalf of NuCompute Exchange",
        );
        if let Err(err) = res.compile() {
            println!("cargo:warning=failed to embed Windows resource icon: {err}");
        }
    }
}
