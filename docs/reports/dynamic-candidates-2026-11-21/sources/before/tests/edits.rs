use rust_conveyor::simulation::{Config, Fault, Simulator};
use rust_conveyor::topology::{Edit, EditResult};
use rust_conveyor::{Error, ItemId};

#[test]
fn cut_join_boundary_positions_handles_and_rollback() {
    let mut s = Simulator::new(Config {
        speed: 0.0,
        ..Config::default()
    })
    .unwrap();
    let original = s.add_segment(4, &[0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
    let before = s.export().unwrap();
    assert_eq!(
        s.step(
            Some(Edit::Cut {
                segment: original,
                at: 2.0
            }),
            Some(Fault::AfterEdit)
        )
        .unwrap_err(),
        Error::Injected
    );
    assert_eq!(s.export().unwrap(), before);
    assert_eq!(s.stats().objects, 1);
    let f = s
        .step(
            Some(Edit::Cut {
                segment: original,
                at: 2.0,
            }),
            None,
        )
        .unwrap();
    let EditResult::Cut {
        upstream,
        downstream,
    } = f.edit.unwrap()
    else {
        panic!()
    };
    assert_eq!(upstream.0, original.0 + 1);
    assert_eq!(s.object(original).err(), Some(Error::InvalidSegment));
    assert_eq!(s.locate(ItemId(3)).unwrap(), (downstream, 0.0));
    assert_eq!(s.locate(ItemId(4)).unwrap(), (upstream, 1.0));
    let f = s
        .step(
            Some(Edit::Connect {
                upstream,
                downstream,
            }),
            None,
        )
        .unwrap();
    let EditResult::Connected(joined) = f.edit.unwrap() else {
        panic!()
    };
    for (id, _, pos) in before {
        assert_eq!(s.locate(id).unwrap(), (joined, pos));
    }
    s.validate().unwrap();
}

#[test]
fn invalid_edits_and_empty_sides_are_atomic() {
    for distances in [vec![], vec![0.0], vec![4.0]] {
        let mut s = Simulator::new(Config {
            speed: 0.0,
            ..Config::default()
        })
        .unwrap();
        let a = s.add_segment(4, &distances).unwrap();
        let before = s.export().unwrap();
        for at in [0.0, 4.0, 1.5, f64::NAN] {
            assert!(s.step(Some(Edit::Cut { segment: a, at }), None).is_err());
            assert_eq!(s.export().unwrap(), before);
        }
        let f = s
            .step(
                Some(Edit::Cut {
                    segment: a,
                    at: 2.0,
                }),
                None,
            )
            .unwrap();
        let EditResult::Cut {
            upstream,
            downstream,
        } = f.edit.unwrap()
        else {
            panic!()
        };
        s.step(
            Some(Edit::Connect {
                upstream,
                downstream,
            }),
            None,
        )
        .unwrap();
        s.validate().unwrap();
    }
}

#[test]
fn large_coordinates_and_adjacent_float_cut_positions_use_exact_query_rule() {
    let length = 1u32 << 30;
    let cut = (length / 2) as f64;
    for head in [
        cut,
        f64::from_bits(cut.to_bits() - 1),
        f64::from_bits(cut.to_bits() + 1),
    ] {
        let mut sim = Simulator::new(Config {
            speed: 0.0,
            ..Config::default()
        })
        .unwrap();
        let old = sim.add_segment(length, &[head, 0.25, 0.25]).unwrap();
        let before = sim.export().unwrap();
        let f = sim
            .step(
                Some(Edit::Cut {
                    segment: old,
                    at: cut,
                }),
                None,
            )
            .unwrap();
        let EditResult::Cut {
            upstream,
            downstream,
        } = f.edit.unwrap()
        else {
            panic!()
        };
        for &(item, _, position) in &before {
            assert_eq!(
                sim.locate(item).unwrap().0,
                if position >= cut {
                    downstream
                } else {
                    upstream
                }
            );
        }
        let f = sim
            .step(
                Some(Edit::Connect {
                    upstream,
                    downstream,
                }),
                None,
            )
            .unwrap();
        let EditResult::Connected(id) = f.edit.unwrap() else {
            panic!()
        };
        for (item, _, position) in before {
            let (owner, actual) = sim.locate(item).unwrap();
            assert_eq!(owner, id);
            assert!(
                (actual - position).abs() <= rust_conveyor::simulation::tolerance(length as f64)
            );
        }
        sim.validate().unwrap();
    }
}

#[test]
fn insufficient_seam_and_occupied_endpoint_are_not_tolerance_exceptions() {
    let mut sim = Simulator::new(Config {
        speed: 0.0,
        ..Config::default()
    })
    .unwrap();
    let up = sim.add_segment(1, &[0.0]).unwrap();
    let down = sim.add_segment(1, &[1.0 - 0.24999999]).unwrap();
    let before = sim.export().unwrap();
    assert_eq!(
        sim.step(
            Some(Edit::Connect {
                upstream: up,
                downstream: down
            }),
            None
        )
        .unwrap_err(),
        Error::InsufficientSpace
    );
    assert_eq!(sim.export().unwrap(), before);
    sim.set_output(
        up,
        rust_conveyor::ports::Output::Consumer {
            enabled: false,
            quota: 1,
        },
    )
    .unwrap();
    assert_eq!(
        sim.step(
            Some(Edit::Connect {
                upstream: up,
                downstream: down
            }),
            None
        )
        .unwrap_err(),
        Error::OccupiedEndpoint
    );
    sim.validate().unwrap();
}

#[test]
fn repeated_edits_preserve_sub_ulp_head_progress() {
    let length = 1u32 << 30;
    let config = Config {
        dt: 1e-9,
        ..Config::default()
    };
    let mut edited = Simulator::new(config).unwrap();
    let mut control = Simulator::new(config).unwrap();
    let mut id = edited.add_segment(length, &[length as f64 * 0.75]).unwrap();
    let control_id = control
        .add_segment(length, &[length as f64 * 0.75])
        .unwrap();
    let mut halves = None;
    for _ in 0..100000 {
        let edit = if let Some((upstream, downstream)) = halves {
            Edit::Connect {
                upstream,
                downstream,
            }
        } else {
            Edit::Cut {
                segment: id,
                at: length as f64 * 0.5,
            }
        };
        let frame = edited.step(Some(edit), None).unwrap();
        match frame.edit.unwrap() {
            EditResult::Cut {
                upstream,
                downstream,
            } => halves = Some((upstream, downstream)),
            EditResult::Connected(next) => {
                id = next;
                halves = None;
            }
            _ => panic!(),
        }
        control.step(None, None).unwrap();
    }
    assert!(control.locate(ItemId(1)).unwrap().1 > length as f64 * 0.25);
    assert_eq!(
        edited.locate(ItemId(1)).unwrap(),
        (id, control.locate(ItemId(1)).unwrap().1)
    );
    assert_eq!(control.object(control_id).unwrap().queue.len(), 1);
    edited.validate().unwrap();
}

#[test]
fn long_delayed_reconnections_preserve_legal_seams() {
    use rust_conveyor::ports::Output;
    let mut sim = Simulator::new(Config::default()).unwrap();
    let mut id = sim
        .add_generated(100000, 100000, |i| if i == 0 { 0.0 } else { 1.0 })
        .unwrap();
    sim.set_output(
        id,
        Output::Consumer {
            enabled: true,
            quota: 1,
        },
    )
    .unwrap();
    let mut halves = None;
    let mut seed = rust_conveyor::scenarios::SEED;
    for operation in 0..10000 {
        let edit = if let Some((upstream, downstream)) = halves {
            Edit::Connect {
                upstream,
                downstream,
            }
        } else {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let at = match operation % 8 {
                0 => 1000,
                2 => 50000,
                4 => 99000,
                _ => 1 + seed as usize % 99999,
            };
            Edit::Cut {
                segment: id,
                at: at as f64,
            }
        };
        let f = sim
            .step(Some(edit), None)
            .unwrap_or_else(|error| panic!("operation={operation}, seed={seed}, error={error:?}"));
        match f.edit.unwrap() {
            EditResult::Cut {
                upstream,
                downstream,
            } => halves = Some((upstream, downstream)),
            EditResult::Connected(next) => {
                id = next;
                halves = None;
            }
            _ => unreachable!(),
        }
        if operation % 4 >= 2 {
            for _ in 0..120 {
                sim.step(None, None).unwrap();
            }
        }
    }
    sim.validate().unwrap();
}

#[test]
fn chain_edit_rollback_keeps_reciprocal_links_and_allows_closure() {
    let mut sim = Simulator::new(Config::default()).unwrap();
    let mut ids = Vec::new();
    for _ in 0..128 {
        ids.push(sim.add_segment(2, &[]).unwrap());
    }
    for pair in ids.windows(2) {
        sim.link(pair[0], pair[1], 0).unwrap();
    }
    for _ in 0..20 {
        let edit = Edit::Cut {
            segment: ids[64],
            at: 1.0,
        };
        assert_eq!(
            sim.step(Some(edit), Some(Fault::AfterEdit)).unwrap_err(),
            Error::Injected
        );
        sim.validate().unwrap();
        let f = sim.step(Some(edit), None).unwrap();
        let EditResult::Cut {
            upstream,
            downstream,
        } = f.edit.unwrap()
        else {
            panic!()
        };
        let f = sim
            .step(
                Some(Edit::Connect {
                    upstream,
                    downstream,
                }),
                None,
            )
            .unwrap();
        let EditResult::Connected(next) = f.edit.unwrap() else {
            panic!()
        };
        ids[64] = next;
        sim.validate().unwrap();
    }
    sim.link(ids[127], ids[0], 0).unwrap();
    sim.step(None, None).unwrap();
    sim.validate().unwrap();
}

#[test]
fn transactional_link_unlink_roll_back_and_touch_two_neighbors() {
    use rust_conveyor::ports::{Input, Output};
    let mut sim = Simulator::new(Config::default()).unwrap();
    let a = sim.add_segment(1, &[]).unwrap();
    let b = sim.add_segment(1, &[]).unwrap();
    for _ in 0..1024 {
        sim.add_segment(1, &[]).unwrap();
    }
    let edit = Edit::Link {
        upstream: a,
        downstream: b,
        input: 0,
    };
    assert_eq!(
        sim.step(Some(edit), Some(Fault::AfterEdit)).unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.object(a).unwrap().output, Output::Free);
    assert_eq!(sim.object(b).unwrap().inputs[0], Input::Free);
    assert_eq!(sim.step(Some(edit), None).unwrap().topology_neighbors, 2);
    let edit = Edit::Unlink { upstream: a };
    assert_eq!(
        sim.step(Some(edit), Some(Fault::AfterPlan)).unwrap_err(),
        Error::Injected
    );
    assert_eq!(sim.object(b).unwrap().inputs[0], Input::Upstream(a));
    assert_eq!(sim.step(Some(edit), None).unwrap().topology_neighbors, 2);
    assert_eq!(sim.object(a).unwrap().output, Output::Free);
    sim.validate().unwrap();
}

#[test]
fn edits_reject_generated_objects_that_violate_length_assumptions() {
    for config in [
        Config {
            minimum: 2.0,
            dt: 0.25,
            speed: 1.0,
        },
        Config {
            minimum: 1.0,
            dt: 1.0,
            speed: 1.0,
        },
    ] {
        let mut sim = Simulator::new(config).unwrap();
        let old = sim.add_segment(4, &[]).unwrap();
        let before = sim.stats();
        for edit in [
            Edit::Cut {
                segment: old,
                at: 1.0,
            },
            Edit::Junction {
                segment: old,
                at: 0.0,
                side: None,
            },
        ] {
            assert_eq!(
                sim.step(Some(edit), None).unwrap_err(),
                Error::InvalidConfig
            );
            assert_eq!(sim.stats(), before);
            assert_eq!(sim.active_ids().collect::<Vec<_>>(), vec![old]);
            sim.validate().unwrap();
        }
        // Legal halves still publish the next available IDs, after failed edits.
        let f = sim
            .step(
                Some(Edit::Cut {
                    segment: old,
                    at: 2.0,
                }),
                None,
            )
            .unwrap();
        let EditResult::Cut {
            upstream,
            downstream,
        } = f.edit.unwrap()
        else {
            panic!()
        };
        assert_eq!((upstream.0, downstream.0), (2, 3));
        assert_eq!(sim.object(upstream).unwrap().length(), 2);
    }
}

#[test]
fn consumer_output_edit_and_its_consumption_share_one_undo_transaction() {
    use rust_conveyor::ports::Output;
    let mut sim = Simulator::new(Config::default()).unwrap();
    let id = sim.add_segment(1, &[0.0]).unwrap();
    let before = sim.export().unwrap();
    let edit = Edit::Output {
        segment: id,
        output: Output::Consumer {
            enabled: true,
            quota: 1,
        },
    };
    for fault in [Fault::AfterEdit, Fault::AfterCommit, Fault::FinalCheck] {
        assert_eq!(
            sim.step(Some(edit), Some(fault)).unwrap_err(),
            Error::Injected
        );
        assert_eq!(sim.object(id).unwrap().output, Output::Free);
        assert_eq!(sim.export().unwrap(), before);
        assert_eq!(sim.stats().frame, 0);
    }
    sim.step(Some(edit), None).unwrap();
    assert_eq!(sim.stats().consumed, 1);
    assert_eq!(sim.stats().frame, 1);
    sim.validate().unwrap();
}
