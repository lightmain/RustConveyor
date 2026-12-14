use conveyor_viewer_shared::{Viewer, ViewerCommand, configure_context};
use egui::{Event, Key, Modifiers, RawInput};

fn frame(viewer: &mut Viewer, ctx: &egui::Context, seconds: f64, events: Vec<Event>) {
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 820.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| viewer.update_with_time(ctx, seconds),
    );
}

#[test]
fn shared_clock_caps_wall_time_and_clears_fractional_steps_on_resume() {
    let ctx = egui::Context::default();
    configure_context(&ctx);
    let mut viewer = Viewer::new(9);
    viewer.command(ViewerCommand::ToggleRun);
    frame(&mut viewer, &ctx, 10.0, vec![]);
    assert_eq!(viewer.simulation_frame(), 15);
    frame(&mut viewer, &ctx, 0.5 / 60.0, vec![]);
    assert_eq!(viewer.simulation_frame(), 15);
    viewer.command(ViewerCommand::ToggleRun);
    viewer.command(ViewerCommand::ToggleRun);
    frame(&mut viewer, &ctx, 0.5 / 60.0, vec![]);
    assert_eq!(viewer.simulation_frame(), 15);
    frame(&mut viewer, &ctx, 0.5 / 60.0, vec![]);
    assert_eq!(viewer.simulation_frame(), 16);
}

#[test]
fn one_key_action_executes_one_step_and_keyboard_focus_suppresses_it() {
    let ctx = egui::Context::default();
    configure_context(&ctx);
    let mut viewer = Viewer::new(9);
    let key = |pressed| Event::Key {
        key: Key::Period,
        physical_key: Some(Key::Period),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    frame(&mut viewer, &ctx, 0.25, vec![key(true)]);
    assert_eq!(viewer.simulation_frame(), 1);
    frame(&mut viewer, &ctx, 0.25, vec![key(false)]);
    assert_eq!(viewer.simulation_frame(), 1);
    ctx.memory_mut(|m| m.request_focus(egui::Id::new("test-number-input")));
    frame(&mut viewer, &ctx, 0.25, vec![key(true)]);
    assert_eq!(viewer.simulation_frame(), 1);
}
