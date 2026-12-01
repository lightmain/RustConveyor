use conveyor_bench::alpha_bench::{Case, Layout};
use rust_conveyor::ports::{Input, Output};
use rust_conveyor::simulation::{Config, Frame, Simulator};
use rust_conveyor::topology::Edit;
use rust_conveyor::{Error, LogicalKey, SegmentId};

pub fn build(name: &str) -> Result<Simulator, Error> {
    if name == "multi_gaps" {
        return Case {
            name: "multi_gaps",
            segments: 8192,
            length: 1,
            layout: Layout::Scattered,
        }
        .build();
    }
    let mut s = Simulator::new(Config {
        dt: 1.0 / 64.0,
        minimum: 0.2499,
        speed: if name == "zero_speed" { 0.0 } else { 1.0 },
    })?;
    for ring in 0..3u128 {
        let ids: Vec<_> = (0..7)
            .map(|i| {
                s.add_segment_with_key(
                    LogicalKey(ring * 10 + i + 1),
                    1,
                    &[
                        0.125,
                        if i % 3 == 0 { 0.25 } else { 0.2499 },
                        0.2499,
                        0.2499,
                    ],
                )
            })
            .collect::<Result<_, _>>()?;
        for i in 0..ids.len() {
            s.link(ids[i], ids[(i + 1) % ids.len()], 0)?;
        }
    }
    // Four independent DAG terminals, alongside three unrelated cycles.
    for branch in 0..4u128 {
        let mut previous = None;
        for i in 0..5 {
            let id = s.add_segment_with_key(
                LogicalKey(100 + branch * 10 + i),
                2,
                if i == 0 { &[0.0, 0.5] } else { &[] },
            )?;
            if let Some(up) = previous {
                s.link(up, id, 0)?;
            } else {
                s.set_input(
                    id,
                    0,
                    Input::Producer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
            }
            previous = Some(id);
        }
        s.set_output(
            previous.unwrap(),
            Output::Consumer {
                enabled: true,
                quota: 1,
            },
        )?;
    }
    Ok(s)
}

pub fn step(s: &mut Simulator, name: &str, tick: usize) -> Result<Frame, Error> {
    if name == "multi_gaps" {
        return s.step(None, None);
    }
    if tick.is_multiple_of(100) {
        for tail in [26, 31, 36, 41] {
            s.set_output(
                SegmentId(tail),
                Output::Consumer {
                    enabled: (tick / 100).is_multiple_of(2),
                    quota: 1,
                },
            )?;
        }
    }
    let edit = match tick {
        400 => Some(Edit::Unlink {
            upstream: SegmentId(7),
        }),
        800 => Some(Edit::Link {
            upstream: SegmentId(7),
            downstream: SegmentId(1),
            input: 0,
        }),
        _ => None,
    };
    s.step(edit, None)
}
