use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy_egui::{
    EguiContexts, EguiFullOutput, EguiInput, EguiPlugin, EguiPostUpdateSet, EguiPreUpdateSet,
    EguiPrimaryContextPass, PrimaryEguiContext, egui,
};
use conveyor_viewer_shared::{Viewer, configure_context, from_args};
mod native_canvas;

struct Frontend {
    viewer: Viewer,
    configured: bool,
}

#[derive(Resource, Default)]
struct CaptureInbox(Vec<egui::Event>);
#[derive(Resource)]
struct HostClock(std::time::Instant);

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let Some(viewer) = from_args(&args) else {
        return;
    };
    let painter = args.iter().any(|a| a == "--painter");
    let [width, height] = conveyor_viewer_shared::window_size(&args);
    let mut app = App::new();
    app.insert_non_send_resource(Frontend {
        viewer,
        configured: false,
    })
    .insert_resource(HostClock(std::time::Instant::now()))
    .add_systems(First, |mut clock: ResMut<HostClock>| {
        clock.0 = std::time::Instant::now();
    })
    .init_resource::<CaptureInbox>()
    .add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "RustConveyor · 方格世界 · Bevy".into(),
            resolution: (width, height).into(),
            resize_constraints: bevy::window::WindowResizeConstraints {
                min_width: 850.0,
                min_height: 600.0,
                ..default()
            },
            ..default()
        }),
        ..default()
    }))
    .add_plugins(EguiPlugin::default())
    .add_systems(
        PreUpdate,
        prepare_input
            .after(EguiPreUpdateSet::ProcessInput)
            .before(EguiPreUpdateSet::BeginPass),
    )
    .add_systems(EguiPrimaryContextPass, draw_ui)
    .add_systems(
        PostUpdate,
        viewport_commands
            .after(EguiPostUpdateSet::EndPass)
            .before(EguiPostUpdateSet::ProcessOutput),
    )
    .add_systems(Last, record_profile);
    if painter {
        app.add_systems(Startup, |mut commands: Commands| {
            commands.spawn(Camera2d);
        });
    } else {
        app.add_plugins(native_canvas::NativeCanvasPlugin)
            .add_systems(Startup, native_canvas::setup)
            .add_systems(
                PostUpdate,
                native_canvas::submit_frame.after(bevy_egui::update_egui_textures_system),
            );
    }
    app.run();
}

fn record_profile(
    mut frontend: NonSendMut<Frontend>,
    mut contexts: EguiContexts,
    native: Option<Res<native_canvas::NativeCanvas>>,
    clock: Res<HostClock>,
) -> Result {
    let (tessellation, prepare, vertices) = native
        .map(|n| (n.tessellation_ns, n.upload_prepare_ns, n.vertices))
        .unwrap_or_default();
    frontend.viewer.record_host_timing(
        contexts.ctx_mut()?,
        clock.0.elapsed().as_nanos() as u64,
        tessellation,
        prepare,
        vertices,
    );
    Ok(())
}

fn prepare_input(
    mut frontend: NonSendMut<Frontend>,
    mut contexts: EguiContexts,
    mut inputs: Query<&mut EguiInput, With<PrimaryEguiContext>>,
    mut inbox: ResMut<CaptureInbox>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !frontend.configured {
        configure_context(ctx);
        frontend.configured = true;
    }
    let mut input = inputs.single_mut()?;
    input.0.events.append(&mut inbox.0);
    frontend.viewer.raw_input(&mut input.0);
    Ok(())
}

fn viewport_commands(
    mut commands: Commands,
    mut outputs: Query<&mut EguiFullOutput, With<PrimaryEguiContext>>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    frontend: NonSend<Frontend>,
    mut exit: MessageWriter<AppExit>,
) {
    for mut output in &mut outputs {
        let Some(output) = &mut output.0 else {
            continue;
        };
        for viewport in output.viewport_output.values_mut() {
            for command in viewport.commands.drain(..) {
                match command {
                    egui::ViewportCommand::InnerSize(size) => {
                        if let Ok(mut window) = windows.single_mut() {
                            window.resolution.set(size.x, size.y);
                        }
                    }
                    egui::ViewportCommand::Close => {
                        exit.write(AppExit::Success);
                    }
                    egui::ViewportCommand::Screenshot(user_data) => {
                        let requested_frame = frontend.viewer.simulation_frame();
                        commands.spawn(Screenshot::primary_window()).observe(
                            move |capture: On<ScreenshotCaptured>,
                                  frontend: NonSend<Frontend>,
                                  mut inbox: ResMut<CaptureInbox>| {
                                assert_eq!(
                                    frontend.viewer.simulation_frame(),
                                    requested_frame,
                                    "simulation changed during asynchronous capture"
                                );
                                let image = capture
                                    .image
                                    .clone()
                                    .try_into_dynamic()
                                    .expect("supported window screenshot format")
                                    .to_rgba8();
                                inbox.0.push(egui::Event::Screenshot {
                                    viewport_id: egui::ViewportId::ROOT,
                                    user_data: user_data.clone(),
                                    image: std::sync::Arc::new(
                                        egui::ColorImage::from_rgba_unmultiplied(
                                            [image.width() as usize, image.height() as usize],
                                            image.as_raw(),
                                        ),
                                    ),
                                });
                            },
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}

fn draw_ui(
    mut frontend: NonSendMut<Frontend>,
    mut contexts: EguiContexts,
    native: Option<Res<native_canvas::NativeCanvas>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if let Some(native) = native {
        frontend.viewer.enable_native_canvas(native.texture_id);
        frontend.viewer.update(ctx);
    } else {
        frontend.viewer.update(ctx);
    }
    Ok(())
}
