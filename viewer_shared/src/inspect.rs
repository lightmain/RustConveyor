//! Compact summary and drill-down diagnostics for `diagnostics::Snapshot`.
use crate::diagnostics::{Operation, QueueItem, Segment, Snapshot, State, TileData};
use rust_conveyor::grid_adapter::Config;
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Clone, Debug, Default)]
pub struct InspectOptions {
    pub segments: Vec<u32>,
    pub show_ops: bool,
    pub show_world: bool,
    pub replay: bool,
    pub trace_frames: u64,
}

fn dir_label(side: usize) -> &'static str {
    match side {
        0 => "N",
        1 => "E",
        2 => "S",
        3 => "W",
        _ => "?",
    }
}

fn dir_arrow(side: usize) -> char {
    match side {
        0 => '^',
        1 => '>',
        2 => 'v',
        3 => '<',
        _ => '+',
    }
}

fn compact_port_expr(raw: &str) -> String {
    let mut parts = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(i) = rest.find("Producer {") {
            let tail = &rest[i..];
            if let Some(end) = tail.find('}') {
                let inner = &tail[..end];
                let enabled = inner.contains("enabled: true");
                let quota = inner
                    .split("quota: ")
                    .nth(1)
                    .map(|s| s.trim())
                    .unwrap_or("?");
                parts.push(if enabled {
                    format!("Prod(q={quota})")
                } else {
                    format!("Prod(off,q={quota})")
                });
                rest = &tail[end + 1..];
                continue;
            }
        }
        if let Some(i) = rest.find("Consumer {") {
            let tail = &rest[i..];
            if let Some(end) = tail.find('}') {
                let inner = &tail[..end];
                let enabled = inner.contains("enabled: true");
                let quota = inner
                    .split("quota: ")
                    .nth(1)
                    .map(|s| s.trim())
                    .unwrap_or("?");
                parts.push(if enabled {
                    format!("Cons(q={quota})")
                } else {
                    format!("Cons(off,q={quota})")
                });
                rest = &tail[end + 1..];
                continue;
            }
        }
        if let Some(i) = rest.find("UpstreamPort {") {
            let tail = &rest[i..];
            if let Some(end) = tail.find('}') {
                let inner = &tail[..end];
                let seg = extract_number_after(inner, "SegmentId(").unwrap_or("?");
                let out = inner
                    .split("output: ")
                    .nth(1)
                    .map(|s| s.trim())
                    .unwrap_or("?");
                parts.push(format!("S{seg}:{out}"));
                rest = &tail[end + 1..];
                continue;
            }
        }
        if let Some(i) = rest.find("Upstream(SegmentId(") {
            let tail = &rest[i + "Upstream(SegmentId(".len()..];
            if let Some(end) = tail.find(')') {
                parts.push(format!("S{}", &tail[..end]));
                rest = &tail[end + 1..];
                continue;
            }
        }
        if let Some(i) = rest.find("Downstream {") {
            let tail = &rest[i..];
            if let Some(end) = tail.find('}') {
                let inner = &tail[..end];
                let seg = extract_number_after(inner, "SegmentId(").unwrap_or("?");
                let inp = inner
                    .split("input: ")
                    .nth(1)
                    .map(|s| s.trim())
                    .unwrap_or("?");
                parts.push(format!("S{seg}:{inp}"));
                rest = &tail[end + 1..];
                continue;
            }
        }
        break;
    }
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join(",")
    }
}

fn extract_number_after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let start = text.find(prefix)? + prefix.len();
    let tail = &text[start..];
    let end = tail
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(tail.len());
    Some(&tail[..end])
}

fn summarize_gaps(queue: &[QueueItem], min_spacing: f64) -> String {
    if queue.is_empty() {
        return "empty".into();
    }
    let head = queue[0].distance;
    if queue.len() == 1 {
        return format!("head={head:.4}m (1 item)");
    }
    let gaps = &queue[1..];
    let mut min_g = f64::INFINITY;
    let mut max_g = f64::NEG_INFINITY;
    let mut sum_g = 0.0;
    let mut below_min = 0usize;
    for item in gaps {
        let d = item.distance;
        min_g = min_g.min(d);
        max_g = max_g.max(d);
        sum_g += d;
        if d < min_spacing - 1e-9 {
            below_min += 1;
        }
    }
    let avg = sum_g / gaps.len() as f64;
    let mut s = if (max_g - min_g).abs() < 1e-6 {
        format!("head={head:.4}m | gaps={avg:.4}x{}", gaps.len())
    } else {
        let sample: Vec<String> = gaps
            .iter()
            .take(6)
            .map(|q| format!("{:.4}", q.distance))
            .collect();
        let ellipsis = if gaps.len() > 6 { ", ..." } else { "" };
        format!(
            "head={head:.4}m | gaps min={min_g:.4} max={max_g:.4} avg={avg:.4} [{}{ellipsis}]",
            sample.join(",")
        )
    };
    if below_min > 0 {
        let _ = write!(s, " [WARN: {below_min} < min]");
    }
    s
}

fn format_operation(op: &Operation) -> String {
    match op {
        Operation::SeedGrid { items } => format!("seed_grid ({} items)", items.len()),
        Operation::Gesture {
            intent,
            changes,
            error,
        } => format!(
            "gesture {intent:?} ({} changes, err={error:?})",
            changes.len()
        ),
        Operation::MergePriorities { cell, levels } => {
            format!("merge_priorities ({},{}) = {levels:?}", cell[0], cell[1])
        }
        Operation::Steps { count } => format!("steps x{count}"),
        Operation::FailedStep { error } => format!("failed_step err={error:?}"),
        Operation::Edit { changes, error } => {
            format!("edit ({} changes, err={error:?})", changes.len())
        }
        Operation::Import { world, items } => {
            format!("import ({} tiles, {} items)", world.len(), items.len())
        }
        Operation::MidBeltInsert {
            placement,
            tag,
            error,
        } => format!("mid_belt_insert {placement:?} tag={tag} err={error:?}"),
        Operation::MidBeltExtract { item, error } => {
            format!("mid_belt_extract #{item} err={error:?}")
        }
        Operation::SplitRouting {
            cell,
            mode,
            values,
            strict,
        } => format!(
            "split_routing ({},{}) mode={mode} values={values:?} strict={strict}",
            cell[0], cell[1]
        ),
        Operation::SourceTag { cell, tag } => {
            format!("source_tag ({},{}) = T{tag}", cell[0], cell[1])
        }
        Operation::SegmentStep { cell, step } => {
            let ratio = *step as f64 / Config::default().step as f64;
            format!(
                "segment_step ({},{}) = {step}u ({ratio:.2}x)",
                cell[0], cell[1]
            )
        }
    }
}

fn render_ascii_world(world: &[(i32, i32, TileData)]) -> String {
    if world.is_empty() {
        return "  (empty world)\n".into();
    }
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_y = i32::MAX;
    let mut max_y = i32::MIN;
    let mut grid = BTreeMap::new();
    for (x, y, tile) in world {
        min_x = min_x.min(*x);
        max_x = max_x.max(*x);
        min_y = min_y.min(*y);
        max_y = max_y.max(*y);
        let ch = match tile {
            TileData::Source => 'S',
            TileData::Ports { ports } => {
                let ins: Vec<usize> = ports
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &p)| (p == 1).then_some(i))
                    .collect();
                let outs: Vec<usize> = ports
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &p)| (p == 2).then_some(i))
                    .collect();
                match (ins.len(), outs.len()) {
                    (1, 1) => dir_arrow(outs[0]),
                    (i, o) if i >= 2 && o >= 2 => 'X',
                    (i, 1) if i >= 2 => 'M',
                    (1, o) if o >= 2 => 'Y',
                    _ => '+',
                }
            }
            TileData::Belt {
                facing, branches, ..
            } => {
                if branches.is_empty() {
                    dir_arrow(*facing)
                } else {
                    'Y'
                }
            }
        };
        grid.insert((*x, *y), ch);
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "  Legend: S=source, ^>v<=belt, M=merge, Y=split, X=merge+split (x: {min_x}..={max_x}, y: {min_y}..={max_y})"
    );
    for y in min_y..=max_y {
        let _ = write!(out, "  y={y:>3} | ");
        for x in min_x..=max_x {
            let ch = grid.get(&(x, y)).copied().unwrap_or('.');
            out.push(ch);
            out.push(' ');
        }
        out.push('\n');
    }
    out
}

fn write_segments_summary(out: &mut String, state: &State, min_spacing: f64, default_step: u64) {
    let _ = writeln!(out, "Segments ({}):", state.segments.len());
    for seg in &state.segments {
        let step = if seg.step_units == 0 && seg.step_units != default_step {
            0
        } else {
            seg.step_units
        };
        let mult = step as f64 / default_step.max(1) as f64;
        let inp = compact_port_expr(&seg.inputs);
        let outp = compact_port_expr(&seg.outputs);
        let gaps = summarize_gaps(&seg.queue, min_spacing);
        let first_cell = seg
            .path
            .first()
            .map(|c| format!("({},{})", c[0], c[1]))
            .unwrap_or_else(|| "-".into());
        let last_cell = seg
            .path
            .last()
            .map(|c| format!("({},{})", c[0], c[1]))
            .unwrap_or_else(|| "-".into());
        let _ = writeln!(
            out,
            "  S{:<3} {:>4.2}x ({:>6}u) L={:<4.1} n={:<3} free={:<7.4} {first_cell}->{last_cell} | in:[{inp}] -> out:[{outp}] | {gaps}",
            seg.id,
            mult,
            step,
            seg.length,
            seg.queue.len(),
            seg.entrance_space
        );
        let mut extras = Vec::new();
        if !seg.split_routing.is_empty() {
            extras.push(format!("routing={}", seg.split_routing));
        }
        if !seg.merge_priorities.is_empty() {
            extras.push(format!("merge_levels={:?}", seg.merge_priorities));
        }
        if seg.node_hold != "input None" && !seg.node_hold.is_empty() {
            extras.push(format!("hold={}", seg.node_hold));
        }
        if !extras.is_empty() {
            let _ = writeln!(out, "        {}", extras.join(" | "));
        }
    }
}

fn write_segment_detail(out: &mut String, seg: &Segment, default_step: u64) {
    let mult = seg.step_units as f64 / default_step.max(1) as f64;
    let _ = writeln!(
        out,
        "\nSegment S{} detail: speed={:.2}x ({}u) L={:.2}m items={} free_in={:.6}m in_prio={} out_prio={}",
        seg.id,
        mult,
        seg.step_units,
        seg.length,
        seg.queue.len(),
        seg.entrance_space,
        seg.input_priority,
        seg.output_priority
    );
    let _ = writeln!(out, "  inputs:  {}", seg.inputs);
    let _ = writeln!(out, "  outputs: {}", seg.outputs);
    if !seg.split_routing.is_empty() {
        let _ = writeln!(out, "  routing: {}", seg.split_routing);
    }
    let _ = writeln!(
        out,
        "  arms ({}): {}",
        seg.arm_records.len(),
        seg.arm_records
            .iter()
            .map(|a| format!(
                "({},{})/{}{}",
                a.cell[0],
                a.cell[1],
                dir_label(a.side),
                if a.incoming { "in" } else { "out" }
            ))
            .collect::<Vec<_>>()
            .join(" -> ")
    );
    let _ = writeln!(out, "  queue ({}):", seg.queue.len());
    for (idx, q) in seg.queue.iter().enumerate() {
        let tag = if q.tag == 0 {
            String::new()
        } else {
            format!(" T{}", q.tag)
        };
        let _ = writeln!(
            out,
            "    [{idx:>2}] #{:<4}{tag:<4} d={:.6}m pos={:.6}m cell=({},{}) prog={:.4}",
            q.id, q.distance, q.position, q.cell[0], q.cell[1], q.progress
        );
    }
}

pub fn format_report(snapshot: &Snapshot, opts: &InspectOptions) -> Result<String, String> {
    let default_cfg = Config::default();
    let default_step = default_cfg.step;
    let min_spacing = snapshot.config[2];
    let mut out = String::new();
    let frame = snapshot.state.as_ref().map_or(0, |s| s.frame);
    let time = snapshot.state.as_ref().map_or(0.0, |s| s.time);
    let err_text = snapshot.error.as_deref().unwrap_or("none");
    let _ = writeln!(
        out,
        "Snapshot | schema=v{} | scene=#{} {:?} | frame={} (t={:.4}s) | error={}",
        snapshot.schema, snapshot.scene, snapshot.scene_name, frame, time, err_text
    );
    let _ = writeln!(
        out,
        "Config   | step={:.6}m (default {}u) | min={:.4}m | ops={}",
        snapshot.config[1],
        default_step,
        min_spacing,
        snapshot.operations.len()
    );
    if let Some(state) = &snapshot.state {
        let valid = state.validation_error.as_deref().unwrap_or("ok");
        let _ = writeln!(
            out,
            "Stats    | items={} (init={} +prod={} -cons={} -rem={}) | transferred={} | valid={}",
            state.items,
            state.initial,
            state.produced,
            state.consumed,
            state.removed,
            state.transferred,
            valid
        );
    }
    if let Some(err) = &snapshot.state_capture_error {
        let _ = writeln!(out, "StateCaptureError: {err}");
    }

    // Operations section
    if opts.show_ops || snapshot.operations.len() <= 10 {
        let _ = writeln!(out, "Operations ({}):", snapshot.operations.len());
        for (i, op) in snapshot.operations.iter().enumerate() {
            let _ = writeln!(out, "  [{i:>2}] {}", format_operation(op));
        }
    } else {
        let n = snapshot.operations.len();
        let _ = writeln!(out, "Operations ({n}, use --ops to list all):");
        for (i, op) in snapshot.operations.iter().enumerate().take(4) {
            let _ = writeln!(out, "  [{i:>2}] {}", format_operation(op));
        }
        let _ = writeln!(out, "  ... ({} omitted) ...", n - 7);
        for (i, op) in snapshot.operations.iter().enumerate().skip(n - 3) {
            let _ = writeln!(out, "  [{i:>2}] {}", format_operation(op));
        }
    }

    if let Some(state) = &snapshot.state {
        write_segments_summary(&mut out, state, min_spacing, default_step);
        if !state.junctions.is_empty() {
            let _ = writeln!(out, "Junctions ({}):", state.junctions.len());
            for j in &state.junctions {
                let hold = j
                    .hold
                    .map(|(id, side)| format!("#{id}@{}", dir_label(side)))
                    .unwrap_or_else(|| "none".into());
                let _ = writeln!(
                    out,
                    "  ({},{}) in_cursor={} out_cursor={} levels={:?} hold={hold}",
                    j.cell[0],
                    j.cell[1],
                    dir_label(j.input_cursor),
                    dir_label(j.output_cursor),
                    j.levels
                );
            }
        }
        if !state.self_edge_guards.is_empty() {
            let _ = writeln!(
                out,
                "SelfEdgeGuards ({}): {:?}",
                state.self_edge_guards.len(),
                state.self_edge_guards
            );
        }
        if opts.show_world {
            let _ = writeln!(out, "\nWorld Grid ({} tiles):", state.world.len());
            out.push_str(&render_ascii_world(&state.world));
        }
        for &seg_id in &opts.segments {
            if let Some(seg) = state.segments.iter().find(|s| s.id == seg_id) {
                write_segment_detail(&mut out, seg, default_step);
            } else {
                let _ = writeln!(out, "\nSegment S{seg_id}: not found");
            }
        }
    }

    if opts.replay {
        match snapshot.replay() {
            Ok(model) => {
                let _ = writeln!(
                    out,
                    "\nReplay   | STRICT OK (frame={}, items={})",
                    model.sim.stats().frame,
                    model.sim.stats().items
                );
            }
            Err(err) => {
                let _ = writeln!(out, "\nReplay   | FAILED: {err}");
            }
        }
    }

    if opts.trace_frames > 0 {
        let mut model = snapshot.replay_operations()?;
        let _ = writeln!(
            out,
            "\nTrace (+{} frames from frame {}):",
            opts.trace_frames,
            model.sim.stats().frame
        );
        for step in 1..=opts.trace_frames {
            match model.sim.step_centerline(None, None) {
                Ok(frame) => {
                    let show_line = opts.trace_frames <= 30
                        || !frame.transfers.is_empty()
                        || !frame.exchanges.is_empty();
                    if show_line {
                        let transfers: Vec<String> = frame
                            .transfers
                            .iter()
                            .map(|t| {
                                format!(
                                    "#{} S{}:{}->S{}:{}",
                                    t.item.0, t.source.0, t.output, t.target.0, t.input
                                )
                            })
                            .collect();
                        let prod: usize = frame.exchanges.iter().filter(|e| e.produced).count();
                        let cons: usize = frame.exchanges.iter().filter(|e| !e.produced).count();
                        let _ = writeln!(
                            out,
                            "  f={:<4} (+{step:<2}) prod={prod} cons={cons} xfer=[{}]",
                            frame.stats.frame,
                            transfers.join(", ")
                        );
                    }
                }
                Err(err) => {
                    let _ = writeln!(out, "  step +{step} FAILED: {err}");
                    break;
                }
            }
        }
        let after = State::capture(&model)?;
        let _ = writeln!(out, "After trace (frame={}):", after.frame);
        write_segments_summary(&mut out, &after, min_spacing, default_step);
    }

    Ok(out)
}
