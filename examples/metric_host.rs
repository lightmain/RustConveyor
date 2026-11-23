//! The geometry lives in the host: the package sees arc lengths only.
use rust_conveyor::api::{
    Config, ItemId, Network, PieceId, PieceSpec, Seed, SegmentKey, SegmentSpec,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = [
        (0.0_f64, 0.0_f64, 0.0_f64),
        (0.5, 0.5, 0.0),
        (0.5, 0.5, 1.3),
    ];
    let mut network = Network::new(Config::default())?;
    let mut pieces = Vec::new();
    for (rank, pair) in path.windows(2).enumerate() {
        let a = pair[0];
        let b = pair[1];
        let length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2) + (b.2 - a.2).powi(2)).sqrt();
        pieces.push(PieceSpec {
            id: PieceId(rank as u64 + 1),
            length,
        });
    }
    network.add_path(
        SegmentSpec::new(SegmentKey(1), 1.0),
        &pieces,
        &[Seed {
            id: ItemId(42),
            position: 0.0,
        }],
    )?;
    // Restore and edit through the public package without sharing runtime handles.
    network = Network::restore(&network.snapshot()?)?;
    network.split_before(PieceId(2), SegmentKey(2), SegmentKey(3))?;
    network.join_paths(SegmentKey(2), SegmentKey(3), SegmentKey(4))?;
    for _ in 0..60 {
        network.tick()?;
    }
    let (piece, position) = network.locate_on_path(ItemId(42))?;
    let a = path[piece.0 as usize - 1];
    let b = path[piece.0 as usize];
    let length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2) + (b.2 - a.2).powi(2)).sqrt();
    let t = position / length;
    println!(
        "item 42 at ({:.6}, {:.6}, {:.6}), after 1 second",
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t
    );
    network.validate()?;
    Ok(())
}
