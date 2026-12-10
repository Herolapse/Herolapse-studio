#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use herolapse_studio::app_info;
use herolapse_studio::ui::app::{load_embedded_app_icon, HerolapseApp};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        let info = app_info();
        println!("{} {}", info.name, info.version);
        return ExitCode::SUCCESS;
    }

    if !args.is_empty() {
        eprintln!(
            "error: unrecognized argument(s): {}\nusage: herolapse-studio [--version]",
            args.join(" ")
        );
        return ExitCode::from(2);
    }

    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1100.0, 750.0]);
    if let Ok(icon) = load_embedded_app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    match eframe::run_native(
        "Herolapse Studio",
        native_options,
        Box::new(|cc| Ok(Box::new(HerolapseApp::new(cc)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let msg = format!("Failed to launch Herolapse Studio:\n\n{e}");
            eprintln!("error launching GUI: {e}");
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Herolapse Studio")
                .set_description(&msg)
                .show();
            ExitCode::FAILURE
        }
    }
}
