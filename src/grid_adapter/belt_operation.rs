//! Player operations resolve against a frozen world; centerlines only derive
//! from the returned cells. No neighbor outside the trigger set is rewritten.
use crate::Error;
use crate::centerline_delta::{CellChange, CenterlineDelta, SourceChange};
use crate::grid::{Cell, Coord, Direction, PortState as P};
use std::collections::{BTreeMap, BTreeSet};

fn direction(a: Coord, b: Coord) -> Result<Direction, Error> {
    Direction::ALL
        .into_iter()
        .find(|&d| a.neighbor(d).ok() == Some(b))
        .ok_or(Error::InvalidCell)
}
fn change(position: Coord, before: Option<Cell>, after: Option<Cell>) -> Option<CellChange> {
    if before.zip(after).is_some_and(|(a, b)| a.same_ports(b)) || before == after {
        None
    } else {
        Some(CellChange {
            position,
            before,
            after,
        })
    }
}

pub fn build(
    path: &[Coord],
    facing: Direction,
    cell_at: impl Fn(Coord) -> Option<Cell>,
    source_at: impl Fn(Coord) -> bool,
) -> Result<CenterlineDelta, Error> {
    let mut candidates = BTreeMap::new();
    let mut confirmed = BTreeMap::new();
    for (i, &p) in path.iter().enumerate() {
        if source_at(p) {
            return Err(Error::OccupiedCell);
        }
        let old = cell_at(p);
        if path.len() == 1 && old.is_some() {
            return Ok(CenterlineDelta::default());
        }
        let next = path.get(i + 1).map(|&q| direction(p, q)).transpose()?;
        let previous = i
            .checked_sub(1)
            .map(|j| direction(p, path[j]))
            .transpose()?;
        // A closed route confirms both ends at its repeated first cell.
        let closed = path.len() > 2 && path.first() == path.last();
        let output = if closed && i + 1 == path.len() {
            direction(p, path[1])?
        } else if let Some(d) = next {
            d
        } else {
            old.and_then(|c| {
                Direction::ALL
                    .into_iter()
                    .find(|&d| c.ports()[d as usize] == P::Output && Some(d) != previous)
            })
            .unwrap_or(previous.map_or(facing, Direction::opposite))
        };
        let input = if closed && i == 0 {
            direction(p, path[path.len() - 2])?
        } else if let Some(d) = previous {
            d
        } else {
            old.and_then(|c| {
                Direction::ALL
                    .into_iter()
                    .find(|&d| c.ports()[d as usize] == P::Input && d != output)
            })
            .unwrap_or(output.opposite())
        };
        if input == output {
            return Err(Error::InvalidCell);
        }
        if let Some(old_pair) = confirmed.insert(p, (input, output))
            && old_pair != (input, output)
        {
            return Err(Error::InvalidCell);
        }
        let mut ports = old.map_or([P::Closed; 4], Cell::ports);
        ports[input as usize] = P::Input;
        ports[output as usize] = P::Output;
        candidates.insert(p, ports);
    }
    let mut delta = CenterlineDelta::default();
    for (&p, &ports) in &candidates {
        let mut final_ports = ports;
        let (input, output) = confirmed[&p];
        if cell_at(p).is_some() {
            for side in Direction::ALL {
                if side == input || side == output {
                    continue;
                }
                let q = p.neighbor(side)?;
                let own = ports[side as usize];
                let other = candidates
                    .get(&q)
                    .copied()
                    .or_else(|| cell_at(q).map(Cell::ports))
                    .map_or(P::Closed, |ps| ps[side.opposite() as usize]);
                let both_extra = cell_at(q).is_some()
                    && confirmed
                        .get(&q)
                        .is_some_and(|&(a, b)| a != side.opposite() && b != side.opposite());
                final_ports[side as usize] = if source_at(q) {
                    if own == P::Closed { P::Input } else { own }
                } else if both_extra && other == P::Closed && own != P::Closed {
                    // The opposite closed extra port opens in this same pass.
                    own
                } else if own == P::Closed {
                    other.opposite()
                } else if other == own.opposite() {
                    own
                } else {
                    P::Closed
                };
            }
        }
        if final_ports.iter().filter(|&&s| s == P::Input).count() == 2
            && final_ports.iter().filter(|&&s| s == P::Output).count() == 2
        {
            for side in Direction::ALL {
                if side != input && final_ports[side as usize] == P::Input {
                    final_ports[side as usize] = P::Closed;
                }
            }
        }
        let after = Cell::from_ports(p, final_ports)?;
        if let Some(c) = change(p, cell_at(p), Some(after)) {
            delta.cells.push(c);
        }
    }
    Ok(delta)
}

pub fn delete(
    region: &[Coord],
    cell_at: impl Fn(Coord) -> Option<Cell>,
    source_at: impl Fn(Coord) -> bool,
) -> Result<CenterlineDelta, Error> {
    let region: BTreeSet<_> = region.iter().copied().collect();
    let deleted: BTreeSet<_> = region
        .iter()
        .copied()
        .filter(|&p| cell_at(p).is_some())
        .collect();
    let mut survivors = BTreeSet::new();
    for &p in &deleted {
        for side in Direction::ALL {
            let q = p.neighbor(side)?;
            if !region.contains(&q) && cell_at(q).is_some() {
                survivors.insert(q);
            }
        }
    }
    let mut delta = CenterlineDelta::default();
    for &p in &region {
        if let Some(c) = change(p, cell_at(p), None) {
            delta.cells.push(c);
        }
        if source_at(p) {
            delta.sources.push(SourceChange {
                position: p,
                before: true,
                after: false,
            });
        }
    }
    for p in survivors {
        let before = cell_at(p).ok_or(Error::InvalidCell)?;
        let mut ports = before.ports();
        for side in Direction::ALL {
            if deleted.contains(&p.neighbor(side)?) {
                ports[side as usize] = P::Closed;
            }
        }
        let after = Cell::from_ports(p, ports).unwrap_or_else(|_| {
            if before.is_split() {
                Cell::ordinary(
                    p,
                    before.inputs[0].unwrap(),
                    before.inputs[0].unwrap().opposite(),
                )
            } else if before.is_merge() {
                Cell::ordinary(
                    p,
                    before.outputs[0].unwrap().opposite(),
                    before.outputs[0].unwrap(),
                )
            } else {
                before
            }
        });
        if let Some(c) = change(p, Some(before), Some(after)) {
            delta.cells.push(c);
        }
    }
    Ok(delta)
}
