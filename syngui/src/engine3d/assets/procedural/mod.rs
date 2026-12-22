use crate::engine3d::math::Vec3;

#[derive(Clone, Debug)]
pub struct Texture2D {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

#[inline]
fn hash3(ix: i32, iy: i32, iz: i32) -> f32 {
    let mut h = (ix as u32).wrapping_mul(374761393)
        ^ (iy as u32).wrapping_mul(668265263)
        ^ (iz as u32).wrapping_mul(2147483647);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0x00FF_FFFF) as f32 / 16777216.0
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

pub fn simplex_3d(p: Vec3) -> f32 {
    let ix = p.x.floor() as i32;
    let iy = p.y.floor() as i32;
    let iz = p.z.floor() as i32;
    let fx = fade(p.x - ix as f32);
    let fy = fade(p.y - iy as f32);
    let fz = fade(p.z - iz as f32);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let c000 = hash3(ix, iy, iz);
    let c100 = hash3(ix + 1, iy, iz);
    let c010 = hash3(ix, iy + 1, iz);
    let c110 = hash3(ix + 1, iy + 1, iz);
    let c001 = hash3(ix, iy, iz + 1);
    let c101 = hash3(ix + 1, iy, iz + 1);
    let c011 = hash3(ix, iy + 1, iz + 1);
    let c111 = hash3(ix + 1, iy + 1, iz + 1);
    let x00 = lerp(c000, c100, fx);
    let x10 = lerp(c010, c110, fx);
    let x01 = lerp(c001, c101, fx);
    let x11 = lerp(c011, c111, fx);
    let y0 = lerp(x00, x10, fy);
    let y1 = lerp(x01, x11, fy);
    lerp(y0, y1, fz) * 2.0 - 1.0
}

pub fn fbm_3d(mut p: Vec3, octaves: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    for _ in 0..octaves {
        sum += amp * simplex_3d(p);
        p *= 2.03;
        amp *= 0.5;
    }
    sum
}

pub fn worley_3d(p: Vec3) -> f32 {
    let ix = p.x.floor() as i32;
    let iy = p.y.floor() as i32;
    let iz = p.z.floor() as i32;
    let mut min_d2 = f32::INFINITY;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let cx = ix + dx;
                let cy = iy + dy;
                let cz = iz + dz;
                let fp = Vec3::new(
                    cx as f32 + hash3(cx, cy, cz),
                    cy as f32 + hash3(cx + 17, cy + 31, cz + 7),
                    cz as f32 + hash3(cx + 53, cy + 11, cz + 41),
                );
                min_d2 = min_d2.min((fp - p).length_sq());
            }
        }
    }
    min_d2.sqrt()
}

pub fn generate_checker_texture(size: u32, cells: u32, a: [u8; 4], b: [u8; 4]) -> Texture2D {
    let mut rgba8 = vec![0u8; (size * size * 4) as usize];
    let step = (size / cells.max(1)).max(1);
    for y in 0..size {
        for x in 0..size {
            let col = if ((x / step) + (y / step)) % 2 == 0 { a } else { b };
            let o = ((y * size + x) * 4) as usize;
            rgba8[o..o + 4].copy_from_slice(&col);
        }
    }
    Texture2D {
        width: size,
        height: size,
        rgba8,
    }
}
