use conveyor_viewer_shared::{Viewer, configure_context, from_args};
use eframe::egui;

struct EframeViewer(Viewer);

impl eframe::App for EframeViewer {
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        self.0.raw_input(raw);
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.update(ctx);
        self.0.record_host_timing(
            ctx,
            (frame.info().cpu_usage.unwrap_or(0.0) as f64 * 1e9) as u64,
            0,
            0,
            0,
        );
    }
}

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let Some(viewer) = from_args(&args) else {
        return Ok(());
    };
    let [width, height] = conveyor_viewer_shared::window_size(&args);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([width as f32, height as f32])
            .with_min_inner_size([850.0, 600.0])
            .with_title("conveyor-belt-engine · 方格世界"),
        ..Default::default()
    };
    eframe::run_native(
        "conveyor-belt-engine · 方格世界",
        options,
        Box::new(move |cc| {
            configure_context(&cc.egui_ctx);
            Ok(Box::new(EframeViewer(viewer)))
        }),
    )
}
