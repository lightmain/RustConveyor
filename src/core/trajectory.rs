//! Direct piecewise-linear non-decreasing trajectories over unified frame time
//! `t in [0, T]`. One or two linear runs live inline; longer sequences own a
//! contiguous array of cumulative `(time, movement)` endpoints.
use crate::item_queue::Distance;
use crate::motion_plan::{PlanningWork, Position};

fn zero() -> Distance {
    Distance::default()
}

fn mul_div_floor_i64(a: i64, num: i64, den: i64) -> i64 {
    debug_assert!(den > 0);
    let prod = (a as i128) * (num as i128);
    prod.div_euclid(den as i128) as i64
}

fn mul_div_ceil_i64(a: i64, num: i64, den: i64) -> i64 {
    debug_assert!(den > 0);
    let prod = (a as i128) * (num as i128);
    let d = den as i128;
    let q = prod.div_euclid(d);
    let r = prod.rem_euclid(d);
    (if r > 0 { q + 1 } else { q }) as i64
}

/// Conservative integer travel desired over `[t0, t1]` at speed `step` per `duration`.
/// Using cumulative differences guarantees `desired(0, t) + desired(t, T) == step`.
pub(crate) fn desired_travel(
    step: Distance,
    t0: Distance,
    t1: Distance,
    duration: Distance,
) -> Distance {
    let d = duration.units();
    if d <= 0 || step.units() <= 0 || t1.units() <= t0.units() {
        return zero();
    }
    if step.units() == d {
        return t1.minus(t0);
    }
    let a = mul_div_floor_i64(step.units(), t0.units(), d);
    let b = mul_div_floor_i64(step.units(), t1.units(), d);
    Distance::from_units((b - a).max(0))
}

/// Earliest time `t in [0, duration]` to cover `dist` at speed `step` per `duration`.
pub(crate) fn arrival_time_for_speed(
    dist: Distance,
    step: Distance,
    duration: Distance,
) -> Option<Distance> {
    if !dist.cmp(zero()).is_gt() {
        return Some(zero());
    }
    if step.units() <= 0 || duration.units() <= 0 || dist.cmp(step).is_gt() {
        return None;
    }
    if step == duration {
        return Some(dist);
    }
    let t = mul_div_ceil_i64(dist.units(), duration.units(), step.units()).min(duration.units());
    Some(Distance::from_units(t))
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Unified integer frame time horizon `T` for a set of segment steps.
/// - Uniform speed `s`: returns `s` (zero division, 1:1 time=distance).
/// - Mixed speeds: returns exact LCM of distinct positive steps up to `1_000_000_000`,
///   otherwise falls back to `1_000_000_000`.
pub(crate) fn frame_duration_for_steps(steps: impl IntoIterator<Item = u64>) -> Distance {
    const FALLBACK_HORIZON: u128 = 1_000_000_000;
    let mut first: Option<u64> = None;
    let mut uniform = true;
    let mut lcm = 1u128;
    let mut overflowed = false;
    for s in steps {
        match first {
            None => first = Some(s),
            Some(f) if f != s => uniform = false,
            _ => {}
        }
        if s > 0 && !overflowed {
            let su = u128::from(s);
            let g = gcd_u128(lcm, su);
            let next = (lcm / g).saturating_mul(su);
            if next > FALLBACK_HORIZON {
                overflowed = true;
            } else {
                lcm = next;
            }
        }
    }
    if uniform {
        return Distance::from_units(first.unwrap_or(0) as i64);
    }
    if overflowed {
        Distance::from_units(FALLBACK_HORIZON as i64)
    } else {
        Distance::from_units(lcm as i64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Knot {
    time: Distance,
    movement: Distance,
}

struct Knots(Vec<Knot>);
impl Knots {
    fn new(values: Vec<Knot>) -> Self {
        crate::allocation::trajectory_created(values.capacity() * std::mem::size_of::<Knot>());
        Self(values)
    }
    fn push(&mut self, knot: Knot) {
        if self.0.len() == self.0.capacity() {
            crate::allocation::trajectory_released();
            self.0.reserve(1);
            crate::allocation::trajectory_created(self.0.capacity() * std::mem::size_of::<Knot>());
        }
        self.0.push(knot);
    }
}
impl Clone for Knots {
    fn clone(&self) -> Self {
        Self::new(self.0.clone())
    }
}
impl Drop for Knots {
    fn drop(&mut self) {
        crate::allocation::trajectory_released();
    }
}

#[derive(Clone, Default)]
enum Repr {
    #[default]
    Empty,
    Uniform {
        duration: Distance,
        movement: Distance,
    },
    Two {
        duration: Distance,
        cut_time: Distance,
        cut_movement: Distance,
        movement: Distance,
    },
    Many {
        knots: Knots,
    },
}

fn collinear(dt1: i64, dx1: i64, dt2: i64, dx2: i64) -> bool {
    (dx1 as i128) * (dt2 as i128) == (dx2 as i128) * (dt1 as i128)
}

#[derive(Clone, Default)]
pub(crate) struct Curve(Repr);
impl Curve {
    pub(crate) fn interval_count(&self) -> usize {
        match &self.0 {
            Repr::Empty => 0,
            Repr::Uniform { .. } => 1,
            Repr::Two { .. } => 2,
            Repr::Many { knots } => knots.0.len(),
        }
    }
    fn record(&self, work: &mut PlanningWork) {
        work.max_trajectory_intervals = work.max_trajectory_intervals.max(self.interval_count());
    }
    pub(crate) fn uniform(duration: Distance, moving: bool, work: &mut PlanningWork) -> Self {
        Self::uniform_speed_with_start(duration, if moving { duration } else { zero() }, work, None)
    }
    #[cfg(test)]
    pub(crate) fn uniform_speed(
        duration: Distance,
        movement: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        Self::uniform_speed_with_start(duration, movement, work, None)
    }
    pub(crate) fn uniform_speed_with_start(
        duration: Distance,
        movement: Distance,
        work: &mut PlanningWork,
        start: Option<&mut Option<Distance>>,
    ) -> Self {
        let positive = duration.cmp(zero()).is_gt();
        let moving = positive && movement.cmp(zero()).is_gt();
        if let Some(start) = start {
            *start = moving.then_some(zero());
        }
        let curve = if positive {
            Self(Repr::Uniform {
                duration,
                movement: movement.max(zero()),
            })
        } else {
            Self::default()
        };
        curve.record(work);
        curve
    }
    pub(crate) fn duration(&self) -> Distance {
        match &self.0 {
            Repr::Empty => zero(),
            Repr::Uniform { duration, .. } | Repr::Two { duration, .. } => *duration,
            Repr::Many { knots } => knots.0.last().unwrap().time,
        }
    }
    pub(crate) fn end(&self) -> Distance {
        match &self.0 {
            Repr::Empty => zero(),
            Repr::Uniform { movement, .. } | Repr::Two { movement, .. } => *movement,
            Repr::Many { knots } => knots.0.last().unwrap().movement,
        }
    }
    pub(crate) fn first_movement_start(&self) -> Option<Distance> {
        match &self.0 {
            Repr::Empty => None,
            Repr::Uniform { movement, .. } => (*movement).cmp(zero()).is_gt().then_some(zero()),
            Repr::Two {
                cut_time,
                cut_movement,
                movement,
                ..
            } => {
                if (*cut_movement).cmp(zero()).is_gt() {
                    Some(zero())
                } else if (*movement).cmp(zero()).is_gt() {
                    Some(*cut_time)
                } else {
                    None
                }
            }
            Repr::Many { knots } => {
                let mut prev_t = zero();
                for k in &knots.0 {
                    if k.movement.cmp(zero()).is_gt() {
                        return Some(prev_t);
                    }
                    prev_t = k.time;
                }
                None
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn movement_start(&self, work: &mut PlanningWork) -> Option<Distance> {
        work.trajectory_queries += 1;
        self.first_movement_start()
    }
    pub(crate) fn clone_with_start(&self, start: Option<&mut Option<Distance>>) -> Self {
        if let Some(start) = start {
            *start = self.first_movement_start();
        }
        self.clone()
    }
    pub(crate) fn at(&self, time: Distance, work: &mut PlanningWork) -> Distance {
        work.trajectory_queries += 1;
        let dur = self.duration();
        let time = time.max(zero()).min(dur);
        if time == zero() {
            return zero();
        }
        if time == dur {
            return self.end();
        }
        match &self.0 {
            Repr::Empty => zero(),
            Repr::Uniform { duration, movement } => {
                if movement.units() == 0 {
                    zero()
                } else if movement == duration {
                    time
                } else {
                    Distance::from_units(mul_div_floor_i64(
                        movement.units(),
                        time.units(),
                        duration.units(),
                    ))
                }
            }
            Repr::Two {
                duration,
                cut_time,
                cut_movement,
                movement,
            } => {
                if !time.cmp(*cut_time).is_gt() {
                    if time == *cut_time {
                        *cut_movement
                    } else if cut_movement.units() == 0 {
                        zero()
                    } else {
                        Distance::from_units(mul_div_floor_i64(
                            cut_movement.units(),
                            time.units(),
                            cut_time.units(),
                        ))
                    }
                } else {
                    let dt = duration.minus(*cut_time).units();
                    let dx = movement.minus(*cut_movement).units();
                    if dx == 0 {
                        *cut_movement
                    } else {
                        cut_movement.combine(Distance::from_units(mul_div_floor_i64(
                            dx,
                            time.minus(*cut_time).units(),
                            dt,
                        )))
                    }
                }
            }
            Repr::Many { knots } => {
                let i = knots.0.partition_point(|k| k.time.cmp(time).is_lt());
                let after = knots.0[i];
                if time == after.time {
                    return after.movement;
                }
                let before = if i == 0 {
                    Knot {
                        time: zero(),
                        movement: zero(),
                    }
                } else {
                    knots.0[i - 1]
                };
                let dx = after.movement.minus(before.movement).units();
                if dx == 0 {
                    before.movement
                } else {
                    let dt = after.time.minus(before.time).units();
                    before
                        .movement
                        .combine(Distance::from_units(mul_div_floor_i64(
                            dx,
                            time.minus(before.time).units(),
                            dt,
                        )))
                }
            }
        }
    }
    /// Conservative earliest time `t in [0, duration]` where `self.at(t) >= movement`.
    pub(crate) fn arrival(&self, movement: Distance, work: &mut PlanningWork) -> Option<Distance> {
        work.trajectory_queries += 1;
        if !movement.cmp(zero()).is_gt() {
            return Some(zero());
        }
        if movement.cmp(self.end()).is_gt() {
            return None;
        }
        let target = movement.units();
        let t = match &self.0 {
            Repr::Empty => return None,
            Repr::Uniform {
                duration,
                movement: end_m,
            } => {
                if end_m == duration {
                    target
                } else {
                    mul_div_ceil_i64(duration.units(), target, end_m.units())
                }
            }
            Repr::Two {
                duration,
                cut_time,
                cut_movement,
                movement: end_m,
            } => {
                if !movement.cmp(*cut_movement).is_gt() {
                    mul_div_ceil_i64(cut_time.units(), target, cut_movement.units())
                } else {
                    let dt = duration.minus(*cut_time).units();
                    let dx = end_m.minus(*cut_movement).units();
                    cut_time.units() + mul_div_ceil_i64(dt, target - cut_movement.units(), dx)
                }
            }
            Repr::Many { knots } => {
                let i = knots
                    .0
                    .partition_point(|k| k.movement.cmp(movement).is_lt());
                let after = knots.0[i];
                let before = if i == 0 {
                    Knot {
                        time: zero(),
                        movement: zero(),
                    }
                } else {
                    knots.0[i - 1]
                };
                let dt = after.time.minus(before.time).units();
                let dx = after.movement.minus(before.movement).units();
                before.time.units() + mul_div_ceil_i64(dt, target - before.movement.units(), dx)
            }
        };
        Some(Distance::from_units(t.min(self.duration().units())))
    }

    fn append_segment(
        &mut self,
        dt: Distance,
        dx: Distance,
        work: &mut PlanningWork,
        start: Option<&mut Option<Distance>>,
    ) {
        if !dt.cmp(zero()).is_gt() {
            return;
        }
        let dx = dx.max(zero());
        if let Some(start) = start
            && start.is_none()
            && dx.cmp(zero()).is_gt()
        {
            *start = Some(self.duration());
        }
        match &mut self.0 {
            Repr::Empty => {
                self.0 = Repr::Uniform {
                    duration: dt,
                    movement: dx,
                };
            }
            Repr::Uniform { duration, movement } => {
                if collinear(duration.units(), movement.units(), dt.units(), dx.units()) {
                    *duration = duration.combine(dt);
                    *movement = movement.combine(dx);
                } else {
                    self.0 = Repr::Two {
                        duration: duration.combine(dt),
                        cut_time: *duration,
                        cut_movement: *movement,
                        movement: movement.combine(dx),
                    };
                }
            }
            Repr::Two {
                duration,
                cut_time,
                cut_movement,
                movement,
            } => {
                let prev_dt = duration.minus(*cut_time).units();
                let prev_dx = movement.minus(*cut_movement).units();
                if collinear(prev_dt, prev_dx, dt.units(), dx.units()) {
                    *duration = duration.combine(dt);
                    *movement = movement.combine(dx);
                } else {
                    self.0 = Repr::Many {
                        knots: Knots::new(vec![
                            Knot {
                                time: *cut_time,
                                movement: *cut_movement,
                            },
                            Knot {
                                time: *duration,
                                movement: *movement,
                            },
                            Knot {
                                time: duration.combine(dt),
                                movement: movement.combine(dx),
                            },
                        ]),
                    };
                }
            }
            Repr::Many { knots } => {
                let n = knots.0.len();
                let last = knots.0[n - 1];
                let prev = if n >= 2 {
                    knots.0[n - 2]
                } else {
                    Knot {
                        time: zero(),
                        movement: zero(),
                    }
                };
                let prev_dt = last.time.minus(prev.time).units();
                let prev_dx = last.movement.minus(prev.movement).units();
                let next = Knot {
                    time: last.time.combine(dt),
                    movement: last.movement.combine(dx),
                };
                if collinear(prev_dt, prev_dx, dt.units(), dx.units()) {
                    knots.0[n - 1] = next;
                } else {
                    knots.push(next);
                }
            }
        }
        self.record(work);
    }

    /// Iterate all linear pieces `(t0, x0, t1, x1)` of `self` clipped to `[begin, end]`.
    fn for_each_piece_in(
        &self,
        begin: Distance,
        end: Distance,
        mut visit: impl FnMut(i64, i64, i64, i64),
    ) {
        if !end.cmp(begin).is_gt() {
            return;
        }
        let b = begin.units();
        let e = end.units();
        let mut emit = |t0: i64, x0: i64, t1: i64, x1: i64| {
            if t1 <= b || t0 >= e {
                return;
            }
            let dt = t1 - t0;
            let dx = x1 - x0;
            let ct0 = t0.max(b);
            let ct1 = t1.min(e);
            if ct1 <= ct0 {
                return;
            }
            let cx0 = if ct0 == t0 || dx == 0 {
                x0
            } else {
                x0 + mul_div_floor_i64(dx, ct0 - t0, dt)
            };
            let cx1 = if ct1 == t1 {
                x1
            } else if dx == 0 {
                x0
            } else {
                x0 + mul_div_floor_i64(dx, ct1 - t0, dt)
            };
            visit(ct0, cx0, ct1, cx1.max(cx0));
        };
        match &self.0 {
            Repr::Empty => {}
            Repr::Uniform { duration, movement } => {
                emit(0, 0, duration.units(), movement.units());
            }
            Repr::Two {
                duration,
                cut_time,
                cut_movement,
                movement,
            } => {
                emit(0, 0, cut_time.units(), cut_movement.units());
                emit(
                    cut_time.units(),
                    cut_movement.units(),
                    duration.units(),
                    movement.units(),
                );
            }
            Repr::Many { knots } => {
                let first = knots.0.partition_point(|k| k.time.units() <= b);
                let mut prev = if first == 0 {
                    Knot {
                        time: zero(),
                        movement: zero(),
                    }
                } else {
                    knots.0[first - 1]
                };
                for k in &knots.0[first..] {
                    emit(
                        prev.time.units(),
                        prev.movement.units(),
                        k.time.units(),
                        k.movement.units(),
                    );
                    if k.time.units() >= e {
                        break;
                    }
                    prev = *k;
                }
            }
        }
    }

    /// Append follower trajectory over `[begin, end]` against `self` with ceiling
    /// `C(t) = self(t) + ceiling_offset` and max follower speed `follower_step` per `T`.
    #[allow(clippy::too_many_arguments)]
    fn append_followed_window(
        &self,
        begin: Distance,
        end: Distance,
        initial_f: i64,
        ceiling_offset: i64,
        follower_step: Distance,
        result: &mut Self,
        work: &mut PlanningWork,
        mut start: Option<&mut Option<Distance>>,
    ) {
        let horizon = self.duration().units();
        if horizon <= 0 || !end.cmp(begin).is_gt() {
            return;
        }
        let v_f = follower_step.units();
        if v_f <= 0 {
            result.append_segment(end.minus(begin), zero(), work, start);
            return;
        }
        let mut f_cur = initial_f;
        let mut t_base = begin.units();
        let mut f_base = initial_f;
        let unconstrained = |t: i64, tb: i64, fb: i64| -> i64 {
            if v_f == horizon {
                fb + (t - tb)
            } else {
                fb + mul_div_floor_i64(v_f, t - tb, horizon)
            }
        };
        self.for_each_piece_in(begin, end, |t0, l0, t1, l1| {
            let dt = t1 - t0;
            let dl = l1 - l0;
            let c0 = l0 + ceiling_offset;
            let c1 = l1 + ceiling_offset;
            if c0 < f_cur {
                // Subcase C: ceiling starts below follower -> must wait at f_cur until C rises to f_cur.
                if c1 <= f_cur {
                    result.append_segment(
                        Distance::from_units(dt),
                        zero(),
                        work,
                        start.as_deref_mut(),
                    );
                    t_base = t1;
                    f_base = f_cur;
                    return;
                }
                let dt_wait = mul_div_ceil_i64(dt, f_cur - c0, dl).clamp(1, dt);
                result.append_segment(
                    Distance::from_units(dt_wait),
                    zero(),
                    work,
                    start.as_deref_mut(),
                );
                let t_open = t0 + dt_wait;
                t_base = t_open;
                f_base = f_cur;
                let rem_dt = t1 - t_open;
                if rem_dt > 0 {
                    let u_end = unconstrained(t1, t_base, f_base);
                    let f_end = u_end.min(c1).max(f_cur);
                    result.append_segment(
                        Distance::from_units(rem_dt),
                        Distance::from_units(f_end - f_cur),
                        work,
                        start.as_deref_mut(),
                    );
                    f_cur = f_end;
                    if f_end == c1 {
                        t_base = t1;
                        f_base = f_cur;
                    }
                }
            } else if c0 == f_cur {
                // Subcase B: follower starts on the ceiling.
                t_base = t0;
                f_base = f_cur;
                let u_end = unconstrained(t1, t_base, f_base);
                if u_end <= c1 {
                    result.append_segment(
                        Distance::from_units(dt),
                        Distance::from_units((u_end - f_cur).max(0)),
                        work,
                        start.as_deref_mut(),
                    );
                    f_cur = u_end.max(f_cur);
                    if f_cur == c1 {
                        t_base = t1;
                        f_base = f_cur;
                    }
                } else {
                    let f_end = c1.max(f_cur);
                    result.append_segment(
                        Distance::from_units(dt),
                        Distance::from_units(f_end - f_cur),
                        work,
                        start.as_deref_mut(),
                    );
                    f_cur = f_end;
                    t_base = t1;
                    f_base = f_cur;
                }
            } else {
                // Subcase A: follower starts strictly below ceiling (`f_cur < c0`).
                let u_end = unconstrained(t1, t_base, f_base);
                if u_end <= c1 {
                    result.append_segment(
                        Distance::from_units(dt),
                        Distance::from_units((u_end - f_cur).max(0)),
                        work,
                        start.as_deref_mut(),
                    );
                    f_cur = u_end.max(f_cur);
                    if f_cur == c1 {
                        t_base = t1;
                        f_base = f_cur;
                    }
                } else if dt <= 1 {
                    let f_end = c1.min(u_end).max(f_cur);
                    result.append_segment(
                        Distance::from_units(dt),
                        Distance::from_units(f_end - f_cur),
                        work,
                        start.as_deref_mut(),
                    );
                    f_cur = f_end;
                    t_base = t1;
                    f_base = f_cur;
                } else {
                    // Follower catches ceiling strictly inside `(t0, t1)`.
                    let num = (c0 - f_cur) as i128 * (horizon as i128) * (dt as i128);
                    let den = (v_f as i128) * (dt as i128) - (dl as i128) * (horizon as i128);
                    if den <= 0 {
                        let f_end = c1.max(f_cur);
                        result.append_segment(
                            Distance::from_units(dt),
                            Distance::from_units(f_end - f_cur),
                            work,
                            start.as_deref_mut(),
                        );
                        f_cur = f_end;
                        t_base = t1;
                        f_base = f_cur;
                    } else {
                        let tau = ((num + den - 1) / den).clamp(1, (dt - 1) as i128) as i64;
                        let t_hit = t0 + tau;
                        let c_hit = c0 + mul_div_floor_i64(dl, tau, dt);
                        let u_hit = unconstrained(t_hit, t_base, f_base);
                        let f_hit = c_hit.min(u_hit).min(c1).max(f_cur);
                        result.append_segment(
                            Distance::from_units(tau),
                            Distance::from_units(f_hit - f_cur),
                            work,
                            start.as_deref_mut(),
                        );
                        let f_end = c1.max(f_hit);
                        result.append_segment(
                            Distance::from_units(dt - tau),
                            Distance::from_units(f_end - f_hit),
                            work,
                            start.as_deref_mut(),
                        );
                        f_cur = f_end;
                        t_base = t1;
                        f_base = f_cur;
                    }
                }
            }
        });
    }

    /// Uniform-speed convenience wrapper (`follower_step == self.duration()`).
    #[cfg(test)]
    pub(crate) fn follow(&self, gap: Distance, work: &mut PlanningWork) -> Self {
        self.follow_speed_with_start(gap, self.duration(), work, None)
    }

    /// Exact follower envelope for a follower with max speed `follower_step` per `T`.
    pub(crate) fn follow_speed(
        &self,
        gap: Distance,
        follower_step: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        self.follow_speed_with_start(gap, follower_step, work, None)
    }

    pub(crate) fn follow_speed_with_start(
        &self,
        gap: Distance,
        follower_step: Distance,
        work: &mut PlanningWork,
        mut start: Option<&mut Option<Distance>>,
    ) -> Self {
        work.trajectory_queries += 1;
        let duration = self.duration();
        if !duration.cmp(zero()).is_gt() {
            if let Some(s) = start {
                *s = None;
            }
            return Self::default();
        }
        if let Some(s) = start.as_deref_mut() {
            *s = None;
        }
        let mut result = Self::default();
        self.append_followed_window(
            zero(),
            duration,
            0,
            gap.units(),
            follower_step,
            &mut result,
            work,
            start,
        );
        result
    }

    /// Splice cross-speed continuation: keep `self` on `[0, cut_time]` reaching
    /// `boundary`, then continue on `[cut_time, T]` at `down_step` constrained by `leader`.
    pub(crate) fn continue_after(
        &self,
        cut_time: Distance,
        boundary: Distance,
        leader: &Position,
        minimum: Distance,
        down_step: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        work.trajectory_queries += 1;
        let duration = self.duration();
        let cut = cut_time.max(zero()).min(duration);
        let mut result = Self::default();
        if cut.cmp(zero()).is_gt() {
            // Copy prefix clipped to `[0, cut]`, capping movement cleanly at `boundary`.
            let b_units = boundary.units();
            let mut prev_x = 0i64;
            self.for_each_piece_in(zero(), cut, |t0, _x0, t1, x1| {
                let next_x = if t1 == cut.units() {
                    b_units
                } else {
                    x1.min(b_units).max(prev_x)
                };
                result.append_segment(
                    Distance::from_units(t1 - t0),
                    Distance::from_units((next_x - prev_x).max(0)),
                    work,
                    None,
                );
                prev_x = next_x;
            });
        }
        if cut.cmp(duration).is_lt() {
            let ceiling_offset = boundary.combine(leader.start).minus(minimum).units();
            leader.curve.append_followed_window(
                cut,
                duration,
                boundary.units(),
                ceiling_offset,
                down_step,
                &mut result,
                work,
                None,
            );
        }
        result
    }

    /// Keep `self` on `[0, cut_time]` reaching `boundary`, then continue freely
    /// at `step` per `T` on `[cut_time, T]`. Used when a departing head exits a
    /// splitter onto one branch and stops constraining the follower remaining on
    /// the splitter input segment after `cut_time`.
    pub(crate) fn release_after(
        &self,
        cut_time: Distance,
        boundary: Distance,
        step: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        work.trajectory_queries += 1;
        let duration = self.duration();
        let cut = cut_time.max(zero()).min(duration);
        let mut result = Self::default();
        if cut.cmp(zero()).is_gt() {
            let b_units = boundary.units();
            let mut prev_x = 0i64;
            self.for_each_piece_in(zero(), cut, |t0, _x0, t1, x1| {
                let next_x = if t1 == cut.units() {
                    b_units
                } else {
                    x1.min(b_units).max(prev_x)
                };
                result.append_segment(
                    Distance::from_units(t1 - t0),
                    Distance::from_units((next_x - prev_x).max(0)),
                    work,
                    None,
                );
                prev_x = next_x;
            });
        }
        if cut.cmp(duration).is_lt() {
            let rem_dt = duration.minus(cut);
            let rem_dx = desired_travel(step, cut, duration, duration);
            result.append_segment(rem_dt, rem_dx, work, None);
        }
        result
    }

    pub(crate) fn cap(&self, maximum: Distance, work: &mut PlanningWork) -> Self {
        self.cap_with_start(maximum, work, None)
    }

    pub(crate) fn cap_with_start(
        &self,
        maximum: Distance,
        work: &mut PlanningWork,
        mut start: Option<&mut Option<Distance>>,
    ) -> Self {
        let maximum = maximum.max(zero());
        if !maximum.cmp(self.end()).is_lt() {
            return self.clone_with_start(start);
        }
        work.trajectory_queries += 1;
        let duration = self.duration();
        if let Some(s) = start.as_deref_mut() {
            *s = None;
        }
        if !maximum.cmp(zero()).is_gt() {
            return Self::uniform_speed_with_start(duration, zero(), work, start);
        }
        let cut = self.arrival(maximum, work).unwrap_or(duration);
        let mut result = Self::default();
        if cut.cmp(zero()).is_gt() {
            let max_u = maximum.units();
            let mut prev_x = 0i64;
            self.for_each_piece_in(zero(), cut, |t0, _x0, t1, x1| {
                let next_x = if t1 == cut.units() {
                    max_u
                } else {
                    x1.min(max_u).max(prev_x)
                };
                result.append_segment(
                    Distance::from_units(t1 - t0),
                    Distance::from_units((next_x - prev_x).max(0)),
                    work,
                    start.as_deref_mut(),
                );
                prev_x = next_x;
            });
        }
        result.append_segment(duration.minus(cut), zero(), work, start);
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn gated(
        leader: &Position,
        start: Distance,
        boundary: Distance,
        admission: Distance,
        minimum: Distance,
        up_step: Distance,
        down_step: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        let duration = leader.curve.duration();
        let admission = admission.max(zero()).min(duration);
        let reach = arrival_time_for_speed(boundary, up_step, duration)
            .unwrap_or(admission)
            .min(admission);
        let mut result = Self::default();
        if reach.cmp(zero()).is_gt() {
            result.append_segment(reach, boundary, work, None);
        }
        if admission.cmp(reach).is_gt() {
            result.append_segment(admission.minus(reach), zero(), work, None);
        }
        if admission.cmp(duration).is_lt() {
            let ceiling_offset = leader.start.minus(start).minus(minimum).units();
            leader.curve.append_followed_window(
                admission,
                duration,
                boundary.units(),
                ceiling_offset,
                down_step,
                &mut result,
                work,
                None,
            );
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_returns_first_movement_at_exact_unit_cuts() {
        let mut work = PlanningWork::default();
        let small = Distance::from_units(1);
        let quarter = Distance::from_units(256);
        for first_moving in [false, true] {
            let mut curve = Curve::default();
            for i in 0..8 {
                let dt = if i % 3 == 0 { small } else { quarter };
                let dx = if (i % 2 == 0) == first_moving {
                    dt
                } else {
                    zero()
                };
                curve.append_segment(dt, dx, &mut work, None);
                for gap in [
                    zero(),
                    small,
                    zero().minus(small),
                    quarter,
                    zero().minus(quarter),
                ] {
                    let mut start = Some(Distance::from_units(-1));
                    let followed = curve.follow_speed_with_start(
                        gap,
                        curve.duration(),
                        &mut work,
                        Some(&mut start),
                    );
                    assert_eq!(start, followed.movement_start(&mut work));
                    for maximum in [zero(), small, quarter, curve.end()] {
                        let capped = followed.cap_with_start(maximum, &mut work, Some(&mut start));
                        assert_eq!(start, capped.movement_start(&mut work));
                    }
                }
            }
        }
    }

    #[test]
    fn arbitrary_intervals_match_pointwise_follow_cap_and_inverse() {
        let mut work = PlanningWork::default();
        let mut curve = Curve::default();
        for i in 0..1024 {
            let dt = Distance::from_units(2);
            let dx = if i % 2 == 0 { dt } else { zero() };
            curve.append_segment(dt, dx, &mut work, None);
        }
        assert_eq!(curve.interval_count(), 1024);
        for gap in [-256i64, 0, 256, 1536] {
            let gap = Distance::from_units(gap);
            let cap_limit = Distance::from_units(200);
            let next = curve.follow(gap, &mut work);
            let capped = next.cap(cap_limit, &mut work);
            for i in 0..=2048 {
                let time = Distance::from_units(i);
                let expected = time.min(curve.at(time, &mut work).combine(gap).max(zero()));
                assert_eq!(next.at(time, &mut work), expected);
                assert_eq!(capped.at(time, &mut work), expected.min(cap_limit));
            }
        }
        for i in 1..=512i64 {
            let amount = Distance::from_units(2 * i);
            assert_eq!(
                curve.arrival(amount, &mut work).unwrap(),
                Distance::from_units(2 * (2 * i - 1))
            );
        }
        assert_eq!(curve.arrival(zero(), &mut work).unwrap(), zero());
        assert!(
            curve
                .arrival(Distance::from_units(1025), &mut work)
                .is_none()
        );
        assert_eq!(work.trajectory_nodes, 0);
        assert_eq!(work.query_depth, 0);
        assert_eq!(std::mem::size_of::<Curve>(), 40);
    }

    #[test]
    fn delayed_gate_keeps_three_intervals_and_cleans_up_owned_buffers() {
        let before = crate::allocation::trajectory_counts();
        let mut work = PlanningWork::default();
        {
            let dur = Distance::from_units(1000);
            let leader = Position {
                start: Distance::from_units(250),
                curve: Curve::uniform_speed(dur, dur, &mut work),
            };
            let gate = Curve::gated(
                &leader,
                zero(),
                Distance::from_units(100),
                Distance::from_units(300),
                Distance::from_units(250),
                dur,
                dur,
                &mut work,
            );
            assert_eq!(gate.interval_count(), 3);
            assert_eq!(
                gate.at(Distance::from_units(200), &mut work),
                Distance::from_units(100)
            );
            assert_eq!(
                gate.at(Distance::from_units(400), &mut work),
                Distance::from_units(200)
            );
            let clone = gate.clone();
            assert_eq!(clone.interval_count(), 3);
        }
        let after = crate::allocation::trajectory_counts();
        assert_eq!(
            after.buffers - before.buffers,
            after.released - before.released
        );
        assert!(after.bytes > before.bytes);
    }

    #[test]
    fn inline_queries_preserve_unit_progress_and_earliest_arrival() {
        let mut work = PlanningWork::default();
        let small = Distance::from_units(1);
        let cut = Distance::from_units(1_000_000);
        let mut curve = Curve::uniform(cut, false, &mut work);
        curve.append_segment(small, small, &mut work, None);
        assert_eq!(curve.end(), small);
        assert_eq!(curve.arrival(small, &mut work).unwrap(), cut.combine(small));
        assert_eq!(curve.at(cut.combine(small), &mut work), small);
        let before = crate::allocation::trajectory_counts();
        let capped = curve.cap(small, &mut work);
        let followed = capped.follow(zero(), &mut work);
        assert_eq!(followed.interval_count(), 2);
        assert_eq!(
            before.buffers,
            crate::allocation::trajectory_counts().buffers
        );
    }

    #[test]
    fn cross_speed_follow_and_continue_after_respect_exact_slopes() {
        let mut work = PlanningWork::default();
        let horizon = frame_duration_for_steps([8, 16, 24]);
        assert_eq!(horizon, Distance::from_units(48));
        // Fast follower (step=24) behind slow leader (step=8) with gap=8:
        // catches leader at t = 8 / (24/48 - 8/48) = 8 / (1/3) = 24, at x = 12;
        // then throttles to slope 8/48, ending at x = 16 (= 8 + 8).
        let slow_leader = Curve::uniform_speed(horizon, Distance::from_units(8), &mut work);
        let fast_behind =
            slow_leader.follow_speed(Distance::from_units(8), Distance::from_units(24), &mut work);
        assert_eq!(
            fast_behind.at(Distance::from_units(24), &mut work),
            Distance::from_units(12)
        );
        assert_eq!(fast_behind.end(), Distance::from_units(16));

        // Cross-speed handoff: slow (8) -> fast (24), item at boundary=4 crosses at t=24,
        // then moves 24 * (24/48) = 12 on fast belt => total movement 4 + 12 = 16!
        let slow_approach = Curve::uniform_speed(horizon, Distance::from_units(8), &mut work);
        let empty_fast = Position {
            start: Distance::from_units(1024),
            curve: Curve::uniform_speed(horizon, zero(), &mut work),
        };
        let spliced = slow_approach.continue_after(
            Distance::from_units(24),
            Distance::from_units(4),
            &empty_fast,
            Distance::from_units(64),
            Distance::from_units(24),
            &mut work,
        );
        assert_eq!(
            spliced.at(Distance::from_units(24), &mut work),
            Distance::from_units(4)
        );
        assert_eq!(spliced.end(), Distance::from_units(16));
    }
}
