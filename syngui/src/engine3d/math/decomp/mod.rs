use super::mat::DMat3;
use super::vec::DVec3;

#[derive(Clone, Copy, Debug)]
pub struct Eigen3 {
    pub values: DVec3,
    pub vectors: DMat3,
}

pub fn eigen_symmetric_3x3(mat: DMat3) -> Eigen3 {
    let mut a = [
        [mat.cols[0][0], 0.5 * (mat.cols[0][1] + mat.cols[1][0]), 0.5 * (mat.cols[0][2] + mat.cols[2][0])],
        [0.5 * (mat.cols[0][1] + mat.cols[1][0]), mat.cols[1][1], 0.5 * (mat.cols[1][2] + mat.cols[2][1])],
        [0.5 * (mat.cols[0][2] + mat.cols[2][0]), 0.5 * (mat.cols[1][2] + mat.cols[2][1]), mat.cols[2][2]],
    ];
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    for _ in 0..32 {
        let mut p = 0;
        let mut q = 1;
        let mut max_off = a[0][1].abs();
        if a[0][2].abs() > max_off {
            p = 0;
            q = 2;
            max_off = a[0][2].abs();
        }
        if a[1][2].abs() > max_off {
            p = 1;
            q = 2;
            max_off = a[1][2].abs();
        }
        if max_off < 1e-14 {
            break;
        }
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;

        for r in 0..3 {
            if r != p && r != q {
                let arp = a[r][p];
                let arq = a[r][q];
                a[r][p] = c * arp - s * arq;
                a[p][r] = a[r][p];
                a[r][q] = s * arp + c * arq;
                a[q][r] = a[r][q];
            }
        }
        for r in 0..3 {
            let vrp = v[p][r];
            let vrq = v[q][r];
            v[p][r] = c * vrp - s * vrq;
            v[q][r] = s * vrp + c * vrq;
        }
    }

    let mut vectors = DMat3 { cols: v };
    if vectors.determinant() < 0.0 {
        vectors.cols[2][0] = -vectors.cols[2][0];
        vectors.cols[2][1] = -vectors.cols[2][1];
        vectors.cols[2][2] = -vectors.cols[2][2];
    }
    Eigen3 {
        values: DVec3::new(a[0][0], a[1][1], a[2][2]),
        vectors,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Svd3 {
    pub u: DMat3,
    pub sigma: DVec3,
    pub v: DMat3,
}

pub fn svd_3x3(f: DMat3) -> Svd3 {
    let ftf = f.transpose() * f;
    let eig = eigen_symmetric_3x3(ftf);
    let mut order = [0usize, 1, 2];
    let vals = [eig.values.x, eig.values.y, eig.values.z];
    order.sort_by(|&i, &j| vals[j].total_cmp(&vals[i]));

    let mut v = DMat3::from_cols(
        eig.vectors.col(order[0]),
        eig.vectors.col(order[1]),
        eig.vectors.col(order[2]),
    );
    if v.determinant() < 0.0 {
        let c2 = -v.col(2);
        v = DMat3::from_cols(v.col(0), v.col(1), c2);
    }

    let mut s = [
        vals[order[0]].max(0.0).sqrt(),
        vals[order[1]].max(0.0).sqrt(),
        vals[order[2]].max(0.0).sqrt(),
    ];

    let fv = f * v;
    let u0 = if s[0] > 1e-12 {
        fv.col(0) / s[0]
    } else {
        DVec3::X
    };
    let u1 = if s[1] > 1e-12 {
        let raw = fv.col(1) / s[1];
        (raw - u0 * raw.dot(u0)).normalize_or(u0.any_orthogonal())
    } else {
        u0.any_orthogonal()
    };
    let u2 = u0.cross(u1).normalize();
    let u = DMat3::from_cols(u0, u1, u2);

    if f.determinant() < 0.0 {
        s[2] = -s[2];
    }

    Svd3 {
        u,
        sigma: DVec3::new(s[0], s[1], s[2]),
        v,
    }
}

pub fn polar_decomposition_3x3(f: DMat3) -> (DMat3, DMat3) {
    let svd = svd_3x3(f);
    let r = svd.u * svd.v.transpose();
    let sym = svd.v * DMat3::from_diagonal(svd.sigma) * svd.v.transpose();
    (r, sym)
}
