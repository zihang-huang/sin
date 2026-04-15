mod app;
mod cli;
mod icon;
mod lzari;
mod memcard;
mod ps2;
mod save;

use anyhow::Result;
use app::SinApp;

fn main() -> Result<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.is_empty() {
        return run_gui();
    }

    let first = args[0].to_string_lossy();
    if matches!(first.as_ref(), "gui") {
        return run_gui();
    }

    cli::run(args)
}

fn run_gui() -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([980.0, 640.0]),
        ..Default::default()
    };

    eframe::run_native("sin", options, Box::new(|cc| Ok(Box::new(SinApp::new(cc)))))
        .map_err(|error| anyhow::anyhow!(error.to_string()))
}
