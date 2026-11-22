use crate::{Viewer, ViewerCommand, configure_context};
use rust_conveyor::simulation::Fault;

#[test]
fn stopped_core_halts_run_and_keeps_original_failure_in_both_drawing_modes() {
    for native in [false, true] {
        let ctx = egui::Context::default();
        configure_context(&ctx);
        let mut viewer = Viewer::new(6);
        if native {
            viewer.enable_native_canvas(egui::TextureId::User(1));
        }
        viewer
            .model
            .sim
            .step_centerline(None, Some(Fault::AfterPlan))
            .unwrap_err();
        let original = format!("{:?}", viewer.model.sim.failure());
        viewer.command(ViewerCommand::ToggleRun);
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 820.0),
                )),
                ..Default::default()
            },
            |ctx| viewer.update_with_time(ctx, 1.0 / 60.0),
        );
        assert!(!viewer.running);
        assert!(viewer.error);
        assert_eq!(format!("{:?}", viewer.model.sim.failure()), original);
        assert!(
            viewer
                .model
                .recorder
                .as_ref()
                .unwrap()
                .failure
                .as_ref()
                .unwrap()
                .view
                .is_some()
        );
    }
}
