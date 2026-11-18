use crate::path::Path;
use rust_conveyor::alpha_bench::{Case, Layout};
use rust_conveyor::ports::Output;
use rust_conveyor::simulation::{Config, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{ItemId, LogicalKey, SegmentId};
use std::collections::{BTreeMap, BTreeSet};

pub const SCENES: [&str; 9] = [
    "Continuous seam",
    "One long belt",
    "Split equivalent route",
    "Two-segment micro gap ring",
    "Eight-segment micro gap ring",
    "Tight stopped ring",
    "Junction competition",
    "Editable empty ring",
    "Open route for merge / cut",
];
pub struct Model {
    pub sim: Simulator,
    pub paths: BTreeMap<SegmentId, Path>,
    pub moved: BTreeSet<ItemId>,
    pub observed: bool,
}
impl Model {
    pub fn new(scene: usize) -> Result<Self, Box<dyn std::error::Error>> {
        let mut sim = Simulator::new(Config::default())?;
        let mut paths = BTreeMap::new();
        match scene {
            0 => {
                let a = sim.add_segment_with_key(LogicalKey(1), 1, &[0.25 - (1.0 - 0.76)])?;
                let b = sim.add_segment_with_key(LogicalKey(2), 1, &[0.76])?;
                sim.link(a, b, 0)?;
                sim.set_output(
                    b,
                    Output::Consumer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
                paths.insert(a, Path::line(0.0, 0.0, 1.0));
                paths.insert(b, Path::line(1.0, 0.0, 1.0));
            }
            1 | 2 | 8 => {
                let original = sim.add_segment_with_key(
                    LogicalKey(1),
                    8,
                    &[0.125, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
                )?;
                sim.set_output(
                    original,
                    Output::Consumer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
                paths.insert(original, Path::line(0.0, 0.0, 8.0));
                if scene == 1 {
                    sim.step(None, None)?;
                }
                if scene != 1 {
                    let f = sim.step(
                        Some(Edit::Cut {
                            segment: original,
                            at: 4.0,
                        }),
                        None,
                    )?;
                    let EditResult::Cut {
                        upstream,
                        downstream,
                    } = f.edit.unwrap()
                    else {
                        unreachable!()
                    };
                    paths.remove(&original);
                    paths.insert(upstream, Path::line(0.0, 0.0, 4.0));
                    paths.insert(downstream, Path::line(4.0, 0.0, 4.0));
                    if scene == 2 {
                        sim.link(upstream, downstream, 0)?;
                    }
                }
            }
            3 | 4 | 5 | 7 => {
                let count = if scene == 3 { 2 } else { 8 };
                let layout = match scene {
                    5 => Layout::Tight,
                    7 => Layout::Empty,
                    _ => Layout::Internal,
                };
                sim = Case {
                    name: "viewer",
                    segments: count,
                    length: if scene == 7 { 2 } else { 1 },
                    layout,
                }
                .build()?;
                for (id, path) in sim
                    .active_ids()
                    .zip(Path::ring(count, if scene == 7 { 2.0 } else { 1.0 }))
                {
                    paths.insert(id, path);
                }
            }
            6 => {
                let old = sim.add_segment_with_key(LogicalKey(1), 1, &[])?;
                let f = sim.step(
                    Some(Edit::Junction {
                        segment: old,
                        at: 0.0,
                        side: None,
                    }),
                    None,
                )?;
                let EditResult::Junction { node, .. } = f.edit.unwrap() else {
                    unreachable!()
                };
                let a = sim.add_segment_with_key(LogicalKey(2), 2, &[0.01, 0.5, 0.5])?;
                let b = sim.add_segment_with_key(LogicalKey(3), 2, &[0.01, 0.5, 0.5])?;
                sim.link(a, node, 0)?;
                sim.link(b, node, 1)?;
                sim.set_output(
                    node,
                    Output::Consumer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
                paths.insert(node, Path::line(2.0, 0.0, 1.0));
                paths.insert(a, Path::line(0.0, 0.0, 2.0));
                // Side endpoint shares the junction entrance; length remains exactly 2.
                paths.insert(
                    b,
                    Path(vec![
                        crate::path::Point::new(2.0, -2.0),
                        crate::path::Point::new(2.0, 0.0),
                    ]),
                );
            }
            _ => return Err("unknown scene".into()),
        }
        sim.capture_diagnostics(true);
        let model = Self {
            sim,
            paths,
            moved: BTreeSet::new(),
            observed: false,
        };
        model.validate_layout()?;
        Ok(model)
    }
    pub fn validate_layout(&self) -> Result<(), Box<dyn std::error::Error>> {
        for id in self.sim.active_ids() {
            if (self.paths[&id].length() - self.sim.object(id)?.length as f64).abs() > 1e-9 {
                return Err("layout length does not equal simulation length".into());
            }
        }
        Ok(())
    }
    pub fn step(&mut self, edit: Option<Edit>) -> Result<(), String> {
        // Geometry is fully prepared before the transaction; failed edits publish neither.
        let prepared = match edit {
            Some(Edit::Connect {
                upstream,
                downstream,
            }) => Some(self.paths[&upstream].concat(&self.paths[&downstream])?),
            _ => None,
        };
        let before: BTreeMap<_, _> = self
            .sim
            .export()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(i, s, p)| (i, (s, p, self.paths[&s].at(p))))
            .collect();
        let frame = self.sim.step(edit, None).map_err(|e| e.to_string())?;
        match (edit, frame.edit) {
            (
                Some(Edit::Cut { segment, at }),
                Some(EditResult::Cut {
                    upstream,
                    downstream,
                }),
            ) => {
                let old = self.paths.remove(&segment).unwrap();
                self.paths.insert(upstream, old.slice(0.0, at));
                self.paths.insert(downstream, old.slice(at, old.length()));
            }
            (
                Some(Edit::Connect {
                    upstream,
                    downstream,
                }),
                Some(EditResult::Connected(id)),
            ) => {
                self.paths.remove(&upstream);
                self.paths.remove(&downstream);
                self.paths.insert(id, prepared.unwrap());
            }
            (
                Some(Edit::Junction { segment, at, .. }),
                Some(EditResult::Junction {
                    node,
                    upstream,
                    downstream,
                }),
            ) => {
                let old = self.paths.remove(&segment).unwrap();
                self.paths.insert(node, old.slice(at, old.length()));
                if let Some(id) = upstream {
                    self.paths.insert(id, old.slice(0.0, at));
                }
                if let Some(id) = downstream {
                    self.paths.insert(id, old.slice(at + 1.0, old.length()));
                }
            }
            _ => {}
        }
        self.moved = self
            .sim
            .export()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter_map(|(i, s, p)| {
                (before.get(&i).is_some_and(|&(old, position, point)| {
                    if old == s {
                        (position - p).abs() > 1e-12
                    } else {
                        point.distance(self.paths[&s].at(p)) > 1e-12
                    }
                }))
                .then_some(i)
            })
            .collect();
        self.observed = true;
        self.validate_layout().map_err(|e| e.to_string())
    }
}
