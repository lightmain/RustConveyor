use crate::model::{coord, rectangle, route};
use crate::{Viewer, ViewerCommand, configure_context};
use rust_conveyor::grid_adapter::Fault;

#[test]
fn shared_gestures_delete_the_rectangle_and_replay_the_same_port_intents() {
    for native in [false, true] {
        let mut v = Viewer::new(9);
        if native {
            v.enable_native_canvas(egui::TextureId::User(1));
        }
        for y in -1..=1 {
            v.commit_gesture(crate::Gesture {
                start: coord(-1, y),
                end: coord(1, y),
                erase: false,
                vertical_first: false,
            });
            assert!(!v.error);
        }
        assert_eq!(v.model.cells.len(), 9);
        v.commit_gesture(crate::Gesture {
            start: coord(-1, -1),
            end: coord(1, 1),
            erase: true,
            vertical_first: false,
        });
        assert!(v.model.world.is_empty());
        assert_eq!(rectangle(coord(1, 1), coord(-1, -1)).unwrap().len(), 9);
        v.diagnostic_snapshot().replay().unwrap();
    }
}

#[test]
fn boxes_do_not_update_ports_and_endpoint_overwrite_clears_only_that_cell() {
    use rust_conveyor::grid_adapter::{Direction as D, PortState as P};
    let mut v = Viewer::new(9);
    v.model
        .build(&route(coord(14, 4), coord(16, 4), false), D::East)
        .unwrap();
    v.model
        .seed_items(&[
            (coord(15, 4), 0.375),
            (coord(16, 4), 0.25),
            (coord(16, 4), 0.75),
        ])
        .unwrap();
    let ports = v.model.cells[&coord(16, 4)].ports();
    v.model
        .apply_patch([(coord(16, 3), Some(crate::Tile::Source))].into())
        .unwrap();
    assert_eq!(v.model.cells[&coord(16, 4)].ports(), ports);
    assert_eq!(v.model.sim.stats().removed, 0);
    v.model.erase(&[coord(16, 3)]).unwrap();
    assert_eq!(v.model.cells[&coord(16, 4)].ports(), ports);
    v.commit_gesture(crate::Gesture {
        start: coord(16, 4),
        end: coord(16, 3),
        erase: false,
        vertical_first: false,
    });
    assert!(!v.error);
    assert_eq!(
        v.model.cells[&coord(16, 4)].ports(),
        [P::Output, P::Closed, P::Closed, P::Input]
    );
    assert_eq!(v.model.sim.stats().removed, 2);
    assert_eq!(v.model.sim.stats().items, 1);
    // Failed route through a box keeps all items and ports.
    v.model
        .apply_patch([(coord(17, 4), Some(crate::Tile::Source))].into())
        .unwrap();
    let before = v.model.sim.export().unwrap();
    let cells = v.model.cells.clone();
    v.commit_gesture(crate::Gesture {
        start: coord(16, 4),
        end: coord(17, 4),
        erase: false,
        vertical_first: false,
    });
    assert!(v.error);
    assert_eq!(v.model.sim.export().unwrap(), before);
    assert_eq!(v.model.cells, cells);
    v.diagnostic_snapshot().replay().unwrap();
}

#[test]
fn original_endpoint_gesture_at_sixteen_four_builds_and_runs_the_open_west_exit() {
    use rust_conveyor::grid_adapter::Direction as D;
    let mut v = Viewer::new(9);
    for (start, end) in [(coord(16, 6), coord(16, 3)), (coord(16, 4), coord(14, 4))] {
        v.commit_gesture(crate::Gesture {
            start,
            end,
            erase: false,
            vertical_first: false,
        });
        assert!(!v.error, "{}", v.message);
    }
    let cell = v.model.cells[&coord(16, 4)];
    assert_eq!(cell.inputs[0], Some(D::South));
    assert_eq!(
        cell.outputs.into_iter().flatten().collect::<Vec<_>>(),
        vec![D::North, D::West]
    );
    v.model
        .apply_patch([(coord(13, 4), Some(crate::Tile::Source))].into())
        .unwrap();
    v.model
        .seed_items(&[
            (coord(16, 4), 0.25),
            (coord(16, 4), 0.5),
            (coord(16, 4), 0.75),
            (coord(16, 3), 0.0),
            (coord(16, 3), 0.25),
            (coord(16, 3), 0.5),
            (coord(16, 3), 0.75),
            (coord(16, 3), 1.0),
        ])
        .unwrap();
    let head = rust_conveyor::ItemId(1);
    let before = v.model.sim.grid_point(head).unwrap();
    v.model.step().unwrap();
    assert!(v.model.sim.grid_point(head).unwrap()[1] < before[1]);
    for _ in 0..180 {
        v.model.step().unwrap();
    }
    assert!(v.model.sim.locate(head).is_err());
    assert_eq!(v.model.sim.stats().consumed, 1);
    v.diagnostic_snapshot().replay().unwrap();
}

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

#[test]
fn configure_context_loads_cjk_glyphs_when_system_font_is_present() {
    let ctx = egui::Context::default();
    configure_context(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        if cfg!(target_os = "windows") || cfg!(target_os = "macos") {
            for font_id in [
                egui::FontId::proportional(14.0),
                egui::FontId::monospace(14.0),
            ] {
                let galley = ctx.fonts_mut(|fonts| {
                    fonts.layout_no_wrap("传\u{FFFD}".into(), font_id.clone(), egui::Color32::WHITE)
                });
                let glyphs = &galley.rows[0].glyphs;
                assert_eq!(glyphs.len(), 2);
                assert_ne!(
                    glyphs[0].uv_rect, glyphs[1].uv_rect,
                    "expected CJK glyph for '传' not to fall back to replacement tofu in {font_id:?}"
                );
            }
        }
    });
}

#[test]
fn mid_belt_tool_inserts_rejects_collisions_extracts_and_replays_cleanly() {
    use rust_conveyor::grid_adapter::Direction as D;
    let mut v = Viewer::new(9);
    v.command(ViewerCommand::MidBeltTool);
    assert_eq!(v.tool, crate::Tool::MidBelt);
    v.model
        .build(&route(coord(0, 0), coord(3, 0), false), D::East)
        .unwrap();
    // Project onto cell (1, 0) outgoing arm center (x = 1.75, y = 0.5)
    let (arm, local, _) = v.model.project_arm([1.75, 0.5]).unwrap();
    assert!(!arm.incoming);
    assert!((local - 0.25).abs() < 1e-9);
    assert!(v.model.can_insert_mid_belt(arm, local));

    let item = v.model.insert_mid_belt(arm, local).unwrap();
    assert_eq!(v.model.sim.stats().items, 1);
    assert!(!v.model.can_insert_mid_belt(arm, local + 0.1));
    assert!(v.model.insert_mid_belt(arm, local + 0.1).is_err());
    assert_eq!(v.model.sim.stats().items, 1);
    assert!(v.model.sim.failure().is_none());

    // Nearest item lookup finds the inserted item and extracts it cleanly.
    let (found, _) = v.model.nearest_item([1.76, 0.52], 0.38).unwrap();
    assert_eq!(found, item);
    v.model.extract_mid_belt_item(found).unwrap();
    assert_eq!(v.model.sim.stats().items, 0);

    // Insert again, tick, and extract via arm helper.
    let item2 = v.model.insert_mid_belt(arm, 0.05).unwrap();
    v.model.step().unwrap();
    let extracted = v.model.extract_mid_belt_on_arm(arm).unwrap().unwrap();
    assert_eq!(extracted.0, item2);
    assert_eq!(v.model.sim.stats().items, 0);

    v.model.validate_layout().unwrap();
    // Diagnostic snapshot replays the entire mid-belt sequence identically!
    v.diagnostic_snapshot().replay().unwrap();
}

#[test]
fn viewer_split_routing_and_tagged_items_sort_and_replay_cleanly() {
    use rust_conveyor::grid_adapter::{Direction as D, ItemTag, SlotFilter, SplitRouting};
    // Preset 8: "一入三出" (west source feeding center split at (0, 0) with North/East/South outputs).
    let mut v = Viewer::new(8);
    let split = coord(0, 0);
    let cell = v.model.cells[&split];
    assert!(cell.is_split());
    let mut filters = [SlotFilter::Any; 3];
    for (slot, side) in cell.outputs.into_iter().flatten().enumerate() {
        filters[slot] = match side {
            D::East => SlotFilter::Only(ItemTag(1)),
            D::North => SlotFilter::Only(ItemTag(2)),
            _ => SlotFilter::Any,
        };
    }
    v.model
        .set_split_routing(
            split,
            SplitRouting::Filter {
                filters,
                strict: true,
            },
        )
        .unwrap();
    // Set the west source (-6, 0) to emit Tag(2) so all produced items route exclusively to North!
    v.model.set_source_tag(coord(-6, 0), ItemTag(2)).unwrap();
    assert_eq!(v.model.source_tag(coord(-6, 0)), ItemTag(2));
    for _ in 0..480 {
        v.model.step().unwrap();
    }
    let mut saw_north_t2 = false;
    // Every item on the North/South/East output branches must match the filter!
    for (item, _, _) in v.model.sim.export().unwrap() {
        let loc = v.model.sim.grid_location(item).unwrap();
        let tag = v.model.sim.item_tag(item).unwrap();
        if loc.position.x > 0 {
            assert_eq!(tag, ItemTag(1), "East arm should only receive Tag(1)");
        } else if loc.position.y < 0 {
            assert_eq!(tag, ItemTag(2), "North arm should only receive Tag(2)");
            saw_north_t2 = true;
        } else if loc.position.y > 0 {
            assert_ne!(tag, ItemTag(1));
            assert_ne!(tag, ItemTag(2));
        }
    }
    assert!(
        saw_north_t2,
        "expected Tag(2) items to route onto North arm"
    );
    v.model.validate_layout().unwrap();
    v.diagnostic_snapshot().replay().unwrap();
}

#[test]
fn viewer_tiered_segment_speeds_preserve_cross_speed_spacing_and_replay_cleanly() {
    // Preset 8: "一入三出" — set input segment to 2x (128_000), East output to 3x (192_000),
    // North output to 0.5x (32_000), South output to 1x (64_000).
    let mut v = Viewer::new(8);
    let input_cell = coord(-2, 0);
    let east_cell = coord(2, 0);
    let north_cell = coord(0, -2);
    v.model.set_segment_step(input_cell, 128_000).unwrap();
    v.model.set_segment_step(east_cell, 192_000).unwrap();
    v.model.set_segment_step(north_cell, 32_000).unwrap();
    assert_eq!(v.model.segment_step(input_cell), Some(128_000));
    assert_eq!(v.model.segment_step(east_cell), Some(192_000));
    assert_eq!(v.model.segment_step(north_cell), Some(32_000));
    for _ in 0..300 {
        v.model.step().unwrap();
    }
    v.model.validate_layout().unwrap();
    v.diagnostic_snapshot().replay().unwrap();
}

#[test]
fn compact_snapshot_serialization_and_inspector_report_stay_concise_and_replayable() {
    use crate::diagnostics::Snapshot;
    use crate::inspect::{InspectOptions, format_report};

    let mut v = Viewer::new(8);
    v.model.set_segment_step(coord(-2, 0), 192_000).unwrap();
    v.model.set_segment_step(coord(0, -2), 128_000).unwrap();
    for _ in 0..120 {
        v.model.step().unwrap();
    }
    let snap = v.diagnostic_snapshot();
    let compact = snap.to_compact_json().unwrap();
    let pretty = serde_json::to_string_pretty(&snap).unwrap();
    assert!(
        compact.lines().count() * 4 < pretty.lines().count(),
        "expected >4x line reduction: compact={} vs pretty={}",
        compact.lines().count(),
        pretty.lines().count()
    );
    let decoded = Snapshot::decode(compact.as_bytes()).unwrap();
    decoded.replay().unwrap();

    let report = format_report(
        &decoded,
        &InspectOptions {
            segments: vec![],
            show_ops: true,
            show_world: true,
            replay: true,
            trace_frames: 5,
        },
    )
    .unwrap();
    assert!(report.contains("Replay   | STRICT OK"));
    assert!(report.contains("3.00x"));
    assert!(report.contains("2.00x"));
    assert!(report.contains("World Grid"));
    assert!(report.contains("Trace (+5 frames"));
}

#[test]
fn viewer_one_plus_one_merge_into_two_x_saturates_and_survives_adjacent_edit_and_replay() {
    use rust_conveyor::grid_adapter::Direction as D;
    // Preset 7: "三入一出" — North/West/South 1x sources merging at (0, 0) into East output.
    // Upgrade ONLY the East output at (0, 0) to 3x (192_000): all 3 incoming 0.5m arms inside
    // (0, 0) auto-upgrade to 3x so 1x + 1x + 1x -> 3x saturates to 100%!
    let mut v = Viewer::new(7);
    let merge = coord(0, 0);
    v.model.set_segment_step(merge, 192_000).unwrap();
    for _ in 0..450 {
        v.model.step().unwrap();
    }
    let before = v.model.sim.stats().consumed;
    for _ in 0..300 {
        v.model.step().unwrap();
    }
    assert_eq!(
        v.model.sim.stats().consumed - before,
        60,
        "1x + 1x + 1x -> 3x must saturate 3x output (60 items / 300 ticks)"
    );
    // Delete a cell on the South branch and rebuild it while merge stays 3x:
    // edit_centerlines must keep the merge incoming arm at 3x and pass validation + replay!
    v.model.erase(&[coord(0, 2)]).unwrap();
    v.model
        .build(&route(coord(0, 2), coord(0, 1), false), D::North)
        .unwrap();
    for _ in 0..60 {
        v.model.step().unwrap();
    }
    v.model.validate_layout().unwrap();
    v.diagnostic_snapshot().replay().unwrap();
}
