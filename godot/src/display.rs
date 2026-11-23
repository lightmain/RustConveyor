//! Rebuildable host geometry, independent of engine objects and transport state.
use rust_conveyor::api::{Error, Network, SamplePage, SegmentKey};

#[derive(Clone)]
pub(crate) struct Cell {
    pub segment: SegmentKey,
    pub start: f64,
    pub length: f64,
    pub center: [f32; 3],
    pub incoming: [f32; 3],
    pub outgoing: [f32; 3],
    pub ports: [[f32; 3]; 3],
    pub rise: f64,
}

pub(crate) fn surface(cell: &Cell, progress: f64, incoming: [f32; 3], span: f64) -> [f32; 3] {
    // Match the host's f64 scalar -> f32 Vector3 -> f32 additions order.
    let direction = if cell.rise != 0.0 || progress >= 0.5 {
        cell.outgoing
    } else {
        incoming
    };
    let scalar = ((progress - 0.5) * span) as f32;
    let mut point = std::array::from_fn(|i| cell.center[i] + direction[i] * scalar);
    if cell.rise != 0.0 {
        let dot: f32 = (point[0] - cell.center[0]) * cell.outgoing[0]
            + (point[2] - cell.center[2]) * cell.outgoing[2];
        let slope_progress = 0.5 + f64::from(dot) / span;
        let elevation = if cell.rise > 0.0 {
            slope_progress * cell.rise
        } else {
            (1.0 - slope_progress) * -cell.rise
        };
        point[1] = (f64::from(point[1]) + elevation) as f32;
    }
    point
}

pub(crate) fn pages(
    network: &Network,
    cells: &[Cell],
    indices: &[usize],
    limit: usize,
) -> Result<(Vec<SamplePage>, usize), Error> {
    let mut sorted: Vec<(usize, &Cell)> = indices
        .iter()
        .enumerate()
        .map(|(row, &index)| {
            cells
                .get(index)
                .map(|cell| (row, cell))
                .ok_or(Error::InvalidConfig)
        })
        .collect::<Result<_, _>>()?;
    sorted.sort_by(|a, b| {
        a.1.segment
            .0
            .cmp(&b.1.segment.0)
            .then_with(|| a.1.start.total_cmp(&b.1.start))
    });
    let mut output: Vec<Option<SamplePage>> = (0..indices.len()).map(|_| None).collect();
    let mut queries = 0;
    let mut cursor = 0;
    while cursor < sorted.len() {
        let mut end = cursor + 1;
        while end < sorted.len()
            && sorted[end].1.segment == sorted[cursor].1.segment
            && sorted[end - 1].1.start + sorted[end - 1].1.length == sorted[end].1.start
        {
            end += 1;
        }
        let first = sorted[cursor].1;
        let mut boundaries = vec![first.start];
        for &(_, cell) in &sorted[cursor..end] {
            boundaries.push(cell.start + cell.length);
        }
        let rows = network.sample_adjacent_ranges(first.segment, &boundaries, limit)?;
        for (&(row, _), page) in sorted[cursor..end].iter().zip(rows) {
            output[row] = Some(page);
        }
        queries += 1;
        cursor = end;
    }
    Ok((
        output
            .into_iter()
            .map(|page| page.ok_or(Error::Invariant))
            .collect::<Result<_, _>>()?,
        queries,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_conveyor::api::{Config, EntryPolicy, ExitPolicy, ItemId, Seed, SegmentSpec};

    fn cell(start: f64) -> Cell {
        Cell {
            segment: SegmentKey(1),
            start,
            length: 0.5,
            center: [0.25, 0.08, 0.25],
            incoming: [0.0, 0.0, -1.0],
            outgoing: [1.0, 0.0, 0.0],
            ports: [[0.0; 3]; 3],
            rise: 0.0,
        }
    }

    #[test]
    fn turning_ore_and_all_slope_directions_keep_surface_height() {
        let mut c = cell(0.0);
        assert_eq!(surface(&c, 0.0, c.incoming, 0.5), [0.25, 0.08, 0.5]);
        assert_eq!(surface(&c, 1.0, c.incoming, 0.5), [0.5, 0.08, 0.25]);
        for direction in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ] {
            c.outgoing = direction;
            for rise in [-0.5, 0.5] {
                c.rise = rise;
                for (progress, height) in [
                    (0.0, if rise > 0.0 { 0.08 } else { 0.58 }),
                    (0.5, 0.33),
                    (1.0, if rise > 0.0 { 0.58 } else { 0.08 }),
                ] {
                    assert!(
                        (f64::from(surface(&c, progress, c.incoming, 0.5)[1]) - height).abs()
                            < 1e-7
                    );
                }
            }
        }
    }

    #[test]
    fn adjacency_keeps_caller_order_duplicates_limits_and_exact_boundaries() {
        let mut net = Network::new(Config {
            speed: 1.0,
            dt: 0.01,
            minimum: 0.1,
        })
        .unwrap();
        net.add_segment(
            SegmentSpec {
                key: SegmentKey(1),
                length: 2.0,
                entry: EntryPolicy::Single,
                exit: ExitPolicy::Single,
            },
            &[
                Seed {
                    id: ItemId(1),
                    position: 2.0,
                },
                Seed {
                    id: ItemId(2),
                    position: 1.5,
                },
                Seed {
                    id: ItemId(3),
                    position: 1.0,
                },
                Seed {
                    id: ItemId(4),
                    position: 0.75,
                },
                Seed {
                    id: ItemId(5),
                    position: 0.5,
                },
                Seed {
                    id: ItemId(6),
                    position: 0.25,
                },
            ],
        )
        .unwrap();
        let cells: Vec<Cell> = (0..4).map(|i| cell(f64::from(i) * 0.5)).collect();
        let snapshot = net.snapshot().unwrap();
        for (indices, expected_queries) in [
            (vec![3, 0, 2, 1], 1),
            (vec![0, 2], 2),
            (vec![0, 1, 0], 2),
            (vec![], 0),
        ] {
            for limit in [0, 1, 4] {
                let (rows, queries) = pages(&net, &cells, &indices, limit).unwrap();
                assert_eq!(queries, expected_queries);
                assert_eq!(rows.len(), indices.len());
                for (&index, row) in indices.iter().zip(rows) {
                    let expected = net
                        .sample(
                            SegmentKey(1),
                            cells[index].start,
                            cells[index].start + 0.5,
                            limit,
                        )
                        .unwrap();
                    assert_eq!(row.required, expected.required);
                    assert_eq!(row.items, expected.items);
                }
            }
        }
        assert!(pages(&net, &cells, &[4], 1).is_err());
        assert_eq!(net.snapshot().unwrap(), snapshot);
    }

    #[test]
    fn compensated_items_with_identical_rounded_positions_keep_distinct_ownership() {
        use rust_conveyor::api::SeedGap;
        for (correction, owner) in [(2f64.powi(-56), 0), (0.0, 1), (-2f64.powi(-56), 1)] {
            let mut net = Network::new(Config {
                speed: 1.0,
                dt: 0.01,
                minimum: 0.1,
            })
            .unwrap();
            net.add_segment_gaps(
                SegmentSpec {
                    key: SegmentKey(1),
                    length: 1.0,
                    entry: EntryPolicy::Single,
                    exit: ExitPolicy::Single,
                },
                &[SeedGap {
                    id: ItemId(1),
                    distance: 0.5,
                    correction,
                }],
            )
            .unwrap();
            assert_eq!(
                net.sample(SegmentKey(1), 0.0, 1.0, 1).unwrap().items[0].position,
                0.5
            );
            let (rows, queries) = pages(&net, &[cell(0.0), cell(0.5)], &[0, 1], 1).unwrap();
            assert_eq!(queries, 1);
            assert_eq!(rows[owner].required, 1);
            assert_eq!(rows[1 - owner].required, 0);
            let restored = Network::restore(&net.snapshot().unwrap()).unwrap();
            assert_eq!(
                pages(&restored, &[cell(0.0), cell(0.5)], &[0, 1], 1)
                    .unwrap()
                    .0[owner]
                    .required,
                1
            );
        }
    }
}
