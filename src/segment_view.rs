//! Read-only planning data. Geometry roots, arm indexes and edit journals are
//! absent from this interface; the simulator resolves physical length once.
use crate::distance::Distance;
use crate::item_queue::ItemQueue;
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output, SplitRouting};
use crate::{Error, ItemId, LogicalKey};

#[derive(Clone, Copy)]
pub struct SegmentView<'a> {
    pub queue: &'a ItemQueue,
    pub inputs: [Input; 3],
    pub output: Output,
    pub extra_outputs: [Output; 2],
    pub entry: EntryPolicy,
    pub exit: ExitPolicy,
    pub priority: usize,
    pub output_priority: usize,
    pub(crate) split_routing: SplitRouting,
    pub(crate) ratio_weights: [i64; 3],
    pub key: LogicalKey,
    pub(crate) length: Distance,
    pub(crate) step: Distance,
    pub(crate) centerline: bool,
    pub(crate) levels: &'a [u32],
    pub(crate) hold: Option<(ItemId, usize)>,
}
impl SegmentView<'_> {
    pub(crate) fn length_distance(&self) -> Distance {
        self.length
    }
    pub fn is_centerline(&self) -> bool {
        self.centerline
    }
    pub fn input_count(&self) -> usize {
        self.entry.port_count()
    }
    pub fn output_count(&self) -> usize {
        self.exit.port_count()
    }
    pub fn output_at(&self, slot: usize) -> Result<Output, Error> {
        if slot >= self.output_count() {
            return Err(Error::UnsupportedObject);
        }
        Ok(if slot == 0 {
            self.output
        } else {
            self.extra_outputs[slot - 1]
        })
    }
    pub fn node_reservation(&self) -> Option<(ItemId, usize)> {
        self.hold
    }
    pub fn merge_priorities(&self) -> &[u32] {
        self.levels
    }
}
