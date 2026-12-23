use std::cmp::Ordering;

#[derive(Clone, Copy, Default)]
pub struct Quadric(pub [f64; 10]);

impl Quadric {
    pub fn from_plane(a: f64, b: f64, c: f64, d: f64, w: f64) -> Self {
        Self([
            a * a * w,
            a * b * w,
            a * c * w,
            a * d * w,
            b * b * w,
            b * c * w,
            b * d * w,
            c * c * w,
            c * d * w,
            d * d * w,
        ])
    }

    #[inline]
    pub fn add(&self, o: &Self) -> Self {
        let mut r = [0.0f64; 10];
        for i in 0..10 {
            r[i] = self.0[i] + o.0[i];
        }
        Self(r)
    }

    #[inline]
    pub fn add_assign(&mut self, o: &Self) {
        for i in 0..10 {
            self.0[i] += o.0[i];
        }
    }

    #[inline]
    pub fn eval(&self, p: [f64; 3]) -> f64 {
        let q = &self.0;
        let x = p[0];
        let y = p[1];
        let z = p[2];
        (q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9])
            .max(0.0)
    }

    pub fn solve_optimal(&self) -> Option<[f64; 3]> {
        let q = &self.0;
        let a00 = q[0];
        let a01 = q[1];
        let a02 = q[2];
        let a11 = q[4];
        let a12 = q[5];
        let a22 = q[7];
        let b0 = -q[3];
        let b1 = -q[6];
        let b2 = -q[8];

        let c00 = a11 * a22 - a12 * a12;
        let c01 = a02 * a12 - a01 * a22;
        let c02 = a01 * a12 - a02 * a11;
        let det = a00 * c00 + a01 * c01 + a02 * c02;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let c11 = a00 * a22 - a02 * a02;
        let c12 = a01 * a02 - a00 * a12;
        let c22 = a00 * a11 - a01 * a01;
        let x = (c00 * b0 + c01 * b1 + c02 * b2) * inv;
        let y = (c01 * b0 + c11 * b1 + c12 * b2) * inv;
        let z = (c02 * b0 + c12 * b1 + c22 * b2) * inv;
        if x.is_finite() && y.is_finite() && z.is_finite() {
            Some([x, y, z])
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
pub struct Tri {
    pub v: [u32; 3],
    pub uv: [[f32; 2]; 3],
    pub chart: u8,
    pub alive: bool,
}

#[derive(Clone, Copy)]
pub struct HeapEntry {
    pub cost: f64,
    pub u: u32,
    pub v: u32,
    pub ver_u: u32,
    pub ver_v: u32,
    pub mode: u8,
    pub p_new: [f64; 3],
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cost == other.cost && self.u == other.u && self.v == other.v
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| self.u.cmp(&other.u))
            .then_with(|| self.v.cmp(&other.v))
    }
}

#[inline]
pub fn uv_chart(uv: [[f32; 2]; 3]) -> u8 {
    let mu = (uv[0][0] + uv[1][0] + uv[2][0]) / 3.0;
    let mv = (uv[0][1] + uv[1][1] + uv[2][1]) / 3.0;
    let cu = (mu * 3.0).floor().clamp(0.0, 2.0) as u8;
    let cv = (mv * 2.0).floor().clamp(0.0, 1.0) as u8;
    cu * 2 + cv
}

#[inline]
pub fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub fn len3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

#[inline]
pub fn uv_dist_sq(a: [f32; 2], b: [f32; 2]) -> f32 {
    let du = a[0] - b[0];
    let dv = a[1] - b[1];
    du * du + dv * dv
}
