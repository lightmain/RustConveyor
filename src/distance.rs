//! Compensated distances preserve sub-ULP progress through edits and motion.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Distance {
    pub(crate) main: f64,
    pub(crate) correction: f64,
}

impl Distance {
    pub(crate) fn new(value: f64) -> Self {
        Self {
            main: value,
            correction: 0.0,
        }
    }
    pub(crate) fn add(&mut self, change: f64) {
        let sum = self.main + change;
        let part = sum - self.main;
        let error = (self.main - (sum - part)) + (change - part);
        let low = self.correction + error;
        self.main = sum + low;
        self.correction = low - (self.main - sum);
    }
    pub(crate) fn combine(mut self, other: Self) -> Self {
        self.add(other.main);
        self.add(other.correction);
        self
    }
    pub(crate) fn scaled(count: usize, minimum: f64) -> Self {
        let main = count as f64 * minimum;
        Self {
            main,
            correction: (count as f64).mul_add(minimum, -main),
        }
    }
    pub(crate) fn value(self) -> f64 {
        self.main + self.correction
    }
    pub(crate) fn excess(self, minimum: f64) -> f64 {
        (self.main - minimum) + self.correction
    }
    pub(crate) fn minus(self, other: Self) -> Self {
        self.combine(Self {
            main: -other.main,
            correction: -other.correction,
        })
    }
    pub(crate) fn cmp(self, other: Self) -> std::cmp::Ordering {
        let diff = self.minus(other);
        diff.main
            .partial_cmp(&0.0)
            .expect("finite compensated distance")
            .then_with(|| {
                diff.correction
                    .partial_cmp(&0.0)
                    .expect("finite correction")
            })
    }
    pub(crate) fn min(self, other: Self) -> Self {
        if self.cmp(other).is_gt() { other } else { self }
    }
    pub(crate) fn max(self, other: Self) -> Self {
        if self.cmp(other).is_lt() { other } else { self }
    }
}
