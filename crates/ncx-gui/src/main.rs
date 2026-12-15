#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod app;
mod highlight;
mod icons;
mod theme;
mod views;

use std::sync::Arc;

use eframe::egui;
use ncx_core::{AppStorage, NcxRuntime, OsKeyringVault, SecretVault};
use tracing_subscriber::EnvFilter;

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/ncx-agent-256.png");

fn main() -> eframe::Result {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();

    // Enforce a single running instance per user session. When a second copy is launched,
    // any existing NCX-Agent window is restored and focused on Windows and this process exits.
    let mut single_instance_warn: Option<String> = None;
    let single_instance_guard = match ncx_core::acquire_single_instance() {
        Ok(ncx_core::SingleInstanceOutcome::Primary(guard)) => Some(guard),
        Ok(ncx_core::SingleInstanceOutcome::AlreadyRunning) => return Ok(()),
        Err(err) => {
            single_instance_warn = Some(format!(
                "single-instance lock check failed ({err}); continuing startup"
            ));
            None
        }
    };

    let storage = AppStorage::default_location().unwrap_or_else(|_| {
        let fallback = std::env::temp_dir().join("ncx-agent-data");
        AppStorage::at_dir(fallback).expect("failed to initialize local storage")
    });
    let logs_dir = storage.logs_dir();
    ncx_core::install_crash_hook(logs_dir.clone());
    if let Some(msg) = single_instance_warn {
        ncx_core::append_rotating_log(&logs_dir, "WARN", &msg);
    }
    let vault: Arc<dyn SecretVault> = Arc::new(OsKeyringVault::new());

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("NCX-Agent v{}", ncx_core::APP_VERSION))
        .with_inner_size([1420.0, 900.0])
        .with_min_inner_size([960.0, 640.0]);

    let decoded_icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG).ok();
    if let Some(icon) = decoded_icon.clone() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        centered: true,
        // Native OS UI fonts are loaded explicitly in `theme::install_native_fonts`,
        // eliminating egui's runtime missing-glyph console spam.
        system_font_fallback: false,
        ..Default::default()
    };

    let run_result = eframe::run_native(
        "NCX-Agent",
        native_options,
        Box::new(move |cc| {
            theme::install_native_fonts(&cc.egui_ctx);
            let egui_ctx = cc.egui_ctx.clone();
            let wake_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                egui_ctx.request_repaint();
            });
            let runtime = NcxRuntime::start(storage, vault, wake_cb)
                .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))?;

            Ok(Box::new(app::NcxAgentApp::new(
                &cc.egui_ctx,
                runtime,
                decoded_icon,
                logs_dir,
            )))
        }),
    );
    drop(single_instance_guard);
    run_result
}
