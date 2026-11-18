//! Geometry uses simulation distance units. Rendering applies one shared scale.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn distance(self, b: Self) -> f64 {
        (self.x - b.x).hypot(self.y - b.y)
    }
    fn lerp(self, b: Self, t: f64) -> Self {
        Self::new(self.x + (b.x - self.x) * t, self.y + (b.y - self.y) * t)
    }
}
#[derive(Clone)]
pub struct Path(pub Vec<Point>);
impl Path {
    pub fn line(x: f64, y: f64, length: f64) -> Self {
        Self(vec![Point::new(x, y), Point::new(x + length, y)])
    }
    pub fn length(&self) -> f64 {
        self.0.windows(2).map(|w| w[0].distance(w[1])).sum()
    }
    pub fn at(&self, mut position: f64) -> Point {
        for w in self.0.windows(2) {
            let length = w[0].distance(w[1]);
            if position <= length {
                return w[0].lerp(w[1], (position / length).clamp(0.0, 1.0));
            }
            position -= length;
        }
        *self.0.last().unwrap()
    }
    pub fn slice(&self, from: f64, to: f64) -> Self {
        let mut points = vec![self.at(from)];
        let mut distance = 0.0;
        for w in self.0.windows(2) {
            distance += w[0].distance(w[1]);
            if distance > from + 1e-12 && distance < to - 1e-12 {
                points.push(w[1]);
            }
        }
        points.push(self.at(to));
        Self(points)
    }
    pub fn concat(&self, b: &Self) -> Result<Self, String> {
        if self.at(self.length()).distance(b.at(0.0)) > 1e-9 {
            return Err(
                "Merge requires adjoining drawn paths. Use Link for separate paths.".into(),
            );
        }
        let mut points = self.0.clone();
        points.extend_from_slice(&b.0[1..]);
        Ok(Self(points))
    }
    pub fn ring(count: usize, length: f64) -> Vec<Self> {
        let edges = count.max(8);
        let circumference = count as f64 * length;
        let radius =
            circumference / (2.0 * edges as f64 * (std::f64::consts::PI / edges as f64).sin());
        let mut points: Vec<_> = (0..edges)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / edges as f64;
                Point::new(radius * angle.cos(), radius * angle.sin())
            })
            .collect();
        points.push(points[0]);
        let whole = Self(points);
        (0..count)
            .map(|i| whole.slice(i as f64 * length, (i + 1) as f64 * length))
            .collect()
    }
}
