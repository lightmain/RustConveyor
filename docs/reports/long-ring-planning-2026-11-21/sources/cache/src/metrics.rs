//! Every emitted row has completed loop timing. The current row is held back
//! while completed rows are flushed; final drain time is reported separately.
use crate::simulation::Frame;
use std::io::{self, Write};
use std::time::Instant;

pub const BUFFER_CAPACITY: usize = 8192;
pub const HEADER: &str = "case,repeat,attempt,success,error,frame,B,I,M,J,Q,K,produced,consumed,transferred,height,visited_nodes,visited_blocks,visited_items,lazy_covers,moved_items,undo_entries,allocated_nodes,released_nodes,numerical_repairs,edit_ns,boundary_plan_ns,motion_ns,boundary_commit_ns,stats_ns,rollback_ns,record_ns,frame_total_ns,loop_total_ns,finalize_ns,before_B,before_I,before_M,before_J,before_Q,predictions,seed_predictions,seeds,finalizations,notifications,enqueues,dequeues,reservations,trajectory_nodes,trajectory_queries,query_depth,boundary_queries,trajectory_released,trajectory_bytes,scratch_bytes,read_nodes,read_blocks,read_items,topology_neighbors,trajectory_buffers,trajectory_buffers_released,max_trajectory_intervals";

struct Record {
    case: &'static str,
    repeat: usize,
    attempt: usize,
    frame: Frame,
    record_ns: u64,
    loop_total_ns: u64,
    finalize_ns: u64,
}

pub struct Recorder<W: Write> {
    writer: W,
    records: Vec<Record>,
    capacity: usize,
    pub rows: usize,
    pub flushes: usize,
    pub final_drain_ns: u64,
}
impl<W: Write> Recorder<W> {
    pub fn new(mut writer: W, capacity: usize) -> io::Result<Self> {
        if capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "zero record capacity",
            ));
        }
        write!(writer, "{HEADER}")?;
        // #region debug-point A,C: buffered phase evidence, no timed HTTP I/O
        #[cfg(long_ring_probe)]
        write!(writer, ",plan_setup_ns,plan_ready_ns,plan_seed_predict_ns,plan_sort_ns,plan_propagate_ns,plan_fallback_ns,plan_objects_ns,plan_cleanup_ns,permit_ns,predict_ns,finalize_ns,planning_cpu_ns,debug_seed_candidates,debug_view_cache_bytes")?;
        // #endregion
        writeln!(writer)?;
        Ok(Self {
            writer,
            records: Vec::with_capacity(capacity),
            capacity,
            rows: 0,
            flushes: 0,
            final_drain_ns: 0,
        })
    }
    pub fn record(
        &mut self,
        case: &'static str,
        repeat: usize,
        attempt: usize,
        frame: Frame,
        loop_start: Instant,
    ) -> io::Result<()> {
        // Only older, finalized rows are output. I/O belongs to this loop.
        if self.records.len() == self.capacity {
            self.flush()?;
        }
        let record_start = Instant::now();
        let index = self.records.len();
        self.records.push(Record {
            case,
            repeat,
            attempt,
            frame,
            record_ns: 0,
            loop_total_ns: 0,
            finalize_ns: 0,
        });
        let record_ns = nanos(record_start);
        let record = &mut self.records[index];
        record.record_ns = record_ns;
        record.frame.frame_total_ns += record_ns;
        let finalize = Instant::now();
        record.loop_total_ns = nanos(loop_start);
        record.finalize_ns = nanos(finalize).max(1);
        self.rows += 1;
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        for r in &self.records {
            debug_assert!(r.loop_total_ns > 0);
            let f = &r.frame;
            let s = f.stats;
            let w = f.work;
            let b = f.before;
            write!(
                self.writer,
                "{},{},{},{},{:?},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                r.case,
                r.repeat,
                r.attempt,
                f.success,
                f.error,
                s.frame,
                s.blocks,
                s.items,
                s.segments,
                s.junctions,
                s.storage_blocks,
                w.pushes + w.pops,
                s.produced,
                s.consumed,
                s.transferred,
                s.height,
                w.visited_nodes,
                w.visited_blocks,
                w.visited_items,
                w.lazy_covers,
                w.moved_items,
                w.undo_entries,
                w.allocated_nodes,
                w.released_nodes,
                w.numerical_repairs,
                f.edit_ns,
                f.boundary_plan_ns,
                f.motion_ns,
                f.boundary_commit_ns,
                f.stats_ns,
                f.rollback_ns,
                r.record_ns,
                f.frame_total_ns,
                r.loop_total_ns,
                r.finalize_ns,
                b.blocks,
                b.items,
                b.segments,
                b.junctions,
                b.storage_blocks
            )?;
            let p = f.planning;
            write!(
                self.writer,
                ",{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                p.predictions,
                p.seed_predictions,
                p.seeds,
                p.finalizations,
                p.notifications,
                p.enqueues,
                p.dequeues,
                p.reservations,
                p.trajectory_nodes,
                p.trajectory_queries,
                p.query_depth,
                p.boundary_queries,
                p.trajectory_released,
                p.trajectory_bytes,
                p.scratch_bytes,
                w.read_nodes,
                w.read_blocks,
                w.read_items,
                f.topology_neighbors
            )?;
            write!(
                self.writer,
                ",{},{},{}",
                p.trajectory_buffers, p.trajectory_buffers_released, p.max_trajectory_intervals
            )?;
            // #region debug-point A,C: buffered phase evidence
            #[cfg(long_ring_probe)]
            for ns in p.phase_ns {
                write!(self.writer, ",{ns}")?;
            }
            #[cfg(long_ring_probe)]
            {
                for ns in p.detail_ns {
                    write!(self.writer, ",{ns}")?;
                }
                write!(self.writer, ",{},{},{}", p.planning_cpu_ns, p.debug_seed_candidates, p.debug_view_cache_bytes)?;
            }
            // #endregion
            writeln!(self.writer)?;
        }
        self.writer.flush()?;
        self.records.clear();
        self.flushes += 1;
        Ok(())
    }
    pub fn finish(mut self) -> io::Result<W> {
        let t = Instant::now();
        self.flush()?;
        self.final_drain_ns = nanos(t);
        writeln!(
            self.writer,
            "# final_drain_ns={},rows={},flushes={}",
            self.final_drain_ns, self.rows, self.flushes
        )?;
        self.writer.flush()?;
        Ok(self.writer)
    }
}
pub fn nanos(t: Instant) -> u64 {
    t.elapsed().as_nanos().min(u64::MAX as u128) as u64
}
