//! 2D four-connected grid adapter over the metric centerline transport kernel.
//!
//! Host applications that manage a 2D tile grid can either:
//! - Map half-cell [`LineArm`] paths to weighted [`crate::api::PieceSpec`]
//!   segments on [`crate::api::Network`] using [`arm_pieces`], or
//! - Drive the incremental 2D centerline delta interface ([`Simulator`],
//!   [`CenterlineDelta`], [`build`], [`delete`]) directly for live-edit tooling
//!   and inspection viewers.

pub mod belt_operation;
pub(crate) mod centerline;
pub mod centerline_delta;
pub(crate) mod centerline_edit;
pub mod grid;
pub(crate) mod grid_world;
pub mod line_path;

pub use crate::ports::{
    EntryPolicy, ExitPolicy, Input, MAX_FILTER_TAGS, Output, RatioMode, SlotFilter, SmallTagSet,
    SplitRouting,
};
pub use crate::simulation::{Config, DEFAULT_UNITS_PER_METER, Fault, Frame, MAX_UNITS, Simulator};
pub use crate::{Error, ItemId, ItemTag, SegmentId};
pub use belt_operation::{build, delete};
pub use centerline_delta::{CellChange, CenterlineDelta, SourceChange};
pub use grid::{Cell, CellId, Coord, Direction, JunctionState, LineArm, PortState};

use crate::api::{PieceId, PieceSpec};

/// Physical metric length of a single half-cell centerline arm.
pub const HALF_CELL_LENGTH: f64 = 0.5;

/// Converts a sequence of half-cell `(PieceId, LineArm)` entries into weighted
/// [`PieceSpec`] records suitable for [`crate::api::Network::add_path`].
pub fn arm_pieces(arms: &[(PieceId, LineArm)]) -> Vec<PieceSpec> {
    arms.iter()
        .map(|&(id, _)| PieceSpec {
            id,
            length: HALF_CELL_LENGTH,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Network, Seed, SegmentKey, SegmentSpec};

    #[test]
    fn grid_arms_adapt_cleanly_to_metric_network_weighted_paths() {
        let arms = [
            (
                PieceId(1),
                LineArm {
                    position: Coord { x: 0, y: 0 },
                    side: Direction::West,
                    incoming: true,
                },
            ),
            (
                PieceId(2),
                LineArm {
                    position: Coord { x: 0, y: 0 },
                    side: Direction::East,
                    incoming: false,
                },
            ),
            (
                PieceId(3),
                LineArm {
                    position: Coord { x: 1, y: 0 },
                    side: Direction::West,
                    incoming: true,
                },
            ),
            (
                PieceId(4),
                LineArm {
                    position: Coord { x: 1, y: 0 },
                    side: Direction::East,
                    incoming: false,
                },
            ),
        ];
        let pieces = arm_pieces(&arms);
        let mut network = Network::new(Config::default()).unwrap();
        network
            .add_path(
                SegmentSpec::new(SegmentKey(1), 0.0),
                &pieces,
                &[Seed {
                    id: ItemId(10),
                    position: 0.25,
                }],
            )
            .unwrap();
        for _ in 0..30 {
            network.tick().unwrap();
        }
        let (piece, local) = network.locate_on_path(ItemId(10)).unwrap();
        assert_eq!(piece, PieceId(2));
        assert!((local - 0.25).abs() < 1e-9);
        let split = network
            .split_before(PieceId(3), SegmentKey(2), SegmentKey(3))
            .unwrap();
        assert_eq!(split.retired, vec![SegmentKey(1)]);
        assert_eq!(split.created, vec![SegmentKey(2), SegmentKey(3)]);
        let (piece_after, local_after) = network.locate_on_path(ItemId(10)).unwrap();
        assert_eq!(piece_after, PieceId(2));
        assert!((local_after - 0.25).abs() < 1e-9);
        let joined = network
            .join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))
            .unwrap();
        assert_eq!(joined.created, vec![SegmentKey(4)]);
        network.validate().unwrap();
    }
}
