use std::f64::consts::PI;
use syngui::engine3d::assets::load_obj_str;
use syngui::engine3d::geometry::bvh::build_blas_sah;
use syngui::engine3d::geometry::primitives::{box_mesh, uv_sphere};
use syngui::engine3d::materials::presets;
use syngui::engine3d::math::{mesh_mass_properties, DMat3, DQuat, DVec3, Ray, Triangle, Vec3};
use syngui::engine3d::{
    AerodynamicsConfig, BodyType, BuoyancyFluid, ClothSim, ColliderShape, FemSoftBody,
    FluidGrid3D, ForceField, GravityMode, Joint3D, MpmMaterialKind, MpmSim, PhysicalMaterial,
    PhysicsConfig, PhysicsWorld, RigidBody, TetMesh,
};

#[test]
fn elastic_collision_conserves_momentum_and_energy() {
    let mut cfg = PhysicsConfig::default();
    cfg.gravity = GravityMode::None;
    cfg.aerodynamics.enabled = false;
    cfg.enable_sleeping = false;
    cfg.substeps = 8;
    cfg.velocity_iterations = 12;

    let mut world = PhysicsWorld::new(cfg);
    let mut mat = PhysicalMaterial::default();
    mat.restitution = 1.0;
    mat.linear_damping = 0.0;
    mat.angular_damping = 0.0;
    mat.static_friction = 0.0;
    mat.kinetic_friction = 0.0;

    let mut a = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: 0.5 },
        mat,
        DVec3::new(-2.0, 0.0, 0.0),
        DQuat::IDENTITY,
    );
    a.linear_velocity = DVec3::new(4.0, 0.0, 0.0);

    let mut b = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: 0.5 },
        mat,
        DVec3::new(2.0, 0.0, 0.0),
        DQuat::IDENTITY,
    );
    b.linear_velocity = DVec3::new(-2.0, 0.0, 0.0);

    let ha = world.add_body(a);
    let hb = world.add_body(b);
    world.recompute_diagnostics();

    let p0 = world.stats.total_linear_momentum;
    let e0 = world.stats.total_kinetic_energy;

    for _ in 0..90 {
        world.step(1.0 / 60.0);
    }

    let p1 = world.stats.total_linear_momentum;
    let e1 = world.stats.total_kinetic_energy;

    assert!((p1 - p0).length() < 1e-6, "momentum drift: {p0:?} vs {p1:?}");
    assert!(
        (e1 - e0).abs() / e0 < 0.02,
        "energy drift: e0={e0}, e1={e1}"
    );
    assert!(world.body(ha).linear_velocity.x < -1.5);
    assert!(world.body(hb).linear_velocity.x > 3.5);
}

#[test]
fn dzhanibekov_intermediate_axis_instability_and_angular_momentum() {
    let mut cfg = PhysicsConfig::default();
    cfg.gravity = GravityMode::None;
    cfg.aerodynamics.enabled = false;
    cfg.enable_sleeping = false;
    cfg.substeps = 8;

    let mut world = PhysicsWorld::new(cfg);
    let mut mat = PhysicalMaterial::default();
    mat.linear_damping = 0.0;
    mat.angular_damping = 0.0;

    let mut body = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Box {
            half_extents: DVec3::new(0.15, 0.4, 0.9),
        },
        mat,
        DVec3::ZERO,
        DQuat::IDENTITY,
    );
    body.set_mass_and_inertia(2.0, DMat3::from_diagonal(DVec3::new(1.0, 2.0, 4.0)));
    body.angular_velocity = DVec3::new(0.05, 12.0, 0.05);
    let h = world.add_body(body);
    world.recompute_diagnostics();

    let l0 = world.stats.total_angular_momentum;
    let mut min_wy_local = f64::INFINITY;
    for _ in 0..240 {
        world.step(1.0 / 60.0);
        let b = world.body(h);
        let w_loc = b.rotation.conjugate().rotate_vec3(b.angular_velocity);
        min_wy_local = min_wy_local.min(w_loc.y);
    }
    let l1 = world.stats.total_angular_momentum;

    assert!(
        (l1 - l0).length() / l0.length() < 0.02,
        "angular momentum not conserved: {l0:?} -> {l1:?}"
    );
    assert!(
        min_wy_local < -5.0,
        "expected Dzhanibekov flip on intermediate axis, min_wy={min_wy_local}"
    );
}

#[test]
fn coulomb_friction_static_hold_and_kinetic_slide() {
    let run_slope = |angle_deg: f64| -> f64 {
        let theta = angle_deg.to_radians();
        let mut cfg = PhysicsConfig::default();
        cfg.aerodynamics.enabled = false;
        cfg.enable_sleeping = false;
        cfg.substeps = 8;
        cfg.gravity = GravityMode::Uniform(DVec3::new(
            9.80665 * theta.sin(),
            -9.80665 * theta.cos(),
            0.0,
        ));
        let mut world = PhysicsWorld::new(cfg);
        let mut mat = PhysicalMaterial::default();
        mat.static_friction = 0.6;
        mat.kinetic_friction = 0.4;
        mat.restitution = 0.0;
        mat.linear_damping = 0.0;
        mat.angular_damping = 0.0;

        world.add_body(RigidBody::new(
            BodyType::Static,
            ColliderShape::Plane {
                normal: DVec3::Y,
                offset: 0.0,
            },
            mat,
            DVec3::ZERO,
            DQuat::IDENTITY,
        ));
        let h = world.add_body(RigidBody::new(
            BodyType::Dynamic,
            ColliderShape::Box {
                half_extents: DVec3::splat(0.25),
            },
            mat,
            DVec3::new(0.0, 0.25, 0.0),
            DQuat::IDENTITY,
        ));
        for _ in 0..90 {
            world.step(1.0 / 60.0);
        }
        world.body(h).position.x
    };

    let x_hold = run_slope(20.0);
    let x_slide = run_slope(40.0);
    assert!(x_hold.abs() < 0.02, "block should stay held by static friction, x={x_hold}");
    assert!(x_slide > 2.5, "block should slide down steep slope, x={x_slide}");
}

#[test]
fn archimedes_buoyancy_equilibrium() {
    let mut cfg = PhysicsConfig::default();
    cfg.aerodynamics.enabled = false;
    cfg.enable_sleeping = false;
    cfg.substeps = 4;
    let mut world = PhysicsWorld::new(cfg);
    world.add_force_field(ForceField::Buoyancy(BuoyancyFluid {
        surface_y: 0.0,
        fluid_density: 998.2,
        linear_drag: 2.5,
        angular_drag: 1.0,
    }));

    let oak = presets::oak_wood().physical;
    let r = 0.5;
    let h = world.add_body(RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: r },
        oak,
        DVec3::new(0.0, 0.5, 0.0),
        DQuat::IDENTITY,
    ));

    for _ in 0..360 {
        world.step(1.0 / 60.0);
    }

    let y = world.body(h).position.y;
    let sub_h = (0.0 - (y - r)).clamp(0.0, 2.0 * r);
    let sub_frac = (PI * sub_h * sub_h * (r - sub_h / 3.0)) / ((4.0 / 3.0) * PI * r * r * r);
    let expected = oak.density / 998.2;
    assert!(
        (sub_frac - expected).abs() < 0.03,
        "Archimedes waterline mismatch: got {sub_frac:.4}, expected {expected:.4}"
    );
}

#[test]
fn hooke_spring_harmonic_period() {
    let mut cfg = PhysicsConfig::default();
    cfg.gravity = GravityMode::None;
    cfg.aerodynamics.enabled = false;
    cfg.enable_sleeping = false;
    cfg.substeps = 16;
    let mut world = PhysicsWorld::new(cfg);
    let mut mat = PhysicalMaterial::default();
    mat.linear_damping = 0.0;
    mat.angular_damping = 0.0;

    let anchor = world.add_body(RigidBody::new(
        BodyType::Static,
        ColliderShape::Sphere { radius: 0.05 },
        mat,
        DVec3::ZERO,
        DQuat::IDENTITY,
    ));
    let mut bob = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: 0.1 },
        mat,
        DVec3::new(1.5, 0.0, 0.0),
        DQuat::IDENTITY,
    );
    bob.set_mass_and_inertia(2.0, DMat3::IDENTITY);
    let h_bob = world.add_body(bob);

    let k = 8.0 * PI * PI;
    world.add_joint(Joint3D::spring_damper(
        anchor,
        h_bob,
        DVec3::ZERO,
        DVec3::ZERO,
        1.0,
        k,
        0.0,
    ));

    let period = 2.0 * PI * (2.0 / k).sqrt();
    let steps = (period / (1.0 / 120.0)).round() as usize;
    for _ in 0..steps {
        world.step(1.0 / 120.0);
    }

    let x_after = world.body(h_bob).position.x;
    assert!(
        (x_after - 1.5).abs() < 0.02,
        "Hooke oscillator period mismatch: x={x_after} expected ~1.5"
    );
}

#[test]
fn mirtich_exact_cube_inertia_and_volume() {
    let cube = box_mesh(Vec3::new(0.5, 1.0, 1.5));
    let verts = cube.dvec3_vertices();
    let tris = cube.tri_indices();
    let density = 2500.0;
    let props = mesh_mass_properties(&verts, &tris, density);

    let expected_vol = 1.0 * 2.0 * 3.0;
    let expected_mass = expected_vol * density;
    let expected_ix = (expected_mass / 12.0) * (4.0 + 9.0);
    let expected_iy = (expected_mass / 12.0) * (1.0 + 9.0);
    let expected_iz = (expected_mass / 12.0) * (1.0 + 4.0);

    assert!((props.volume - expected_vol).abs() < 1e-5);
    assert!((props.mass - expected_mass).abs() < 1e-3);
    assert!((props.inertia_tensor.cols[0][0] - expected_ix).abs() < 1e-2);
    assert!((props.inertia_tensor.cols[1][1] - expected_iy).abs() < 1e-2);
    assert!((props.inertia_tensor.cols[2][2] - expected_iz).abs() < 1e-2);
}

#[test]
fn ccd_prevents_high_speed_tunneling() {
    let mut cfg = PhysicsConfig::default();
    cfg.gravity = GravityMode::None;
    cfg.aerodynamics = AerodynamicsConfig {
        enabled: false,
        ..Default::default()
    };
    cfg.enable_sleeping = false;
    let mut world = PhysicsWorld::new(cfg);
    let mat = presets::brushed_steel().physical;

    world.add_body(RigidBody::new(
        BodyType::Static,
        ColliderShape::Box {
            half_extents: DVec3::new(0.05, 5.0, 5.0),
        },
        mat,
        DVec3::new(1.0, 0.0, 0.0),
        DQuat::IDENTITY,
    ));
    let mut bullet = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: 0.05 },
        mat,
        DVec3::new(0.0, 0.0, 0.0),
        DQuat::IDENTITY,
    );
    bullet.linear_velocity = DVec3::new(120.0, 0.0, 0.0);
    let hb = world.add_body(bullet);

    for _ in 0..10 {
        world.step(1.0 / 60.0);
    }

    assert!(
        world.body(hb).position.x < 1.0,
        "bullet tunneled through wall: x={}",
        world.body(hb).position.x
    );
}

#[test]
fn fem_cloth_mpm_and_navier_stokes_stability() {
    let tet = TetMesh::box_grid(Vec3::splat(0.3), 2, 2, 2);
    let mut soft = FemSoftBody::from_tet_mesh(&tet, DVec3::new(0.0, 0.8, 0.0), presets::rubber(Vec3::ONE).physical);
    soft.step(0.05, DVec3::new(0.0, -9.81, 0.0), 0.0, 12);
    assert!(soft.positions.iter().all(|p| p.x.is_finite() && p.y >= -1e-6));

    let mut cloth = ClothSim::grid(6, 6, 1.0, 1.0, DVec3::new(0.0, 1.5, 0.0), 0.25, 1e-6, 1e-4);
    cloth.pin(0, 0);
    cloth.pin(5, 0);
    cloth.step(0.05, DVec3::new(0.0, -9.81, 0.0), DVec3::new(4.0, 0.0, 2.0), 0.0, &[], 4);
    assert!(cloth.positions[35].z > 0.0);

    let mut mpm = MpmSim::new([16, 16, 16], DVec3::ZERO, 0.1);
    mpm.spawn_block(
        DVec3::new(0.5, 0.5, 0.5),
        DVec3::new(0.8, 0.8, 0.8),
        0.05,
        MpmMaterialKind::Water,
        998.2,
        2.0e4,
        0.35,
    );
    mpm.step(0.02, DVec3::new(0.0, -9.81, 0.0), 4);
    assert!(mpm.particles.iter().all(|p| p.pos.y.is_finite() && p.pos.y >= 0.19));
    let water_mesh = mpm.extract_surface_mesh(0.6);
    assert!(water_mesh.triangle_count() > 0);

    let mut fluid = FluidGrid3D::new([16, 20, 16], Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.5, 1.0));
    fluid.inject_sphere(Vec3::new(0.0, 0.4, 0.0), 0.35, 4.0, 2200.0, Vec3::new(0.0, 1.5, 0.0));
    for _ in 0..8 {
        fluid.step(0.03, 10);
    }
    let (hdr, voxels) = fluid.export_volume();
    assert!(hdr.enabled && hdr.majorant > 0.5 && voxels.iter().all(|v| v[0].is_finite() && v[1].is_finite()));
}

#[test]
fn sah_bvh_matches_bruteforce_and_obj_loads() {
    let mesh = uv_sphere(1.0, 16, 24);
    let blas = build_blas_sah(&mesh);
    let rays = [
        Ray::new(Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, -1.0)),
        Ray::new(Vec3::new(0.4, 0.3, 3.0), Vec3::new(-0.1, -0.05, -1.0)),
        Ray::new(Vec3::new(2.5, 0.0, 3.0), Vec3::new(0.0, 0.0, -1.0)),
    ];
    for ray in rays {
        let mut bf_t = f32::INFINITY;
        for tri_idx in mesh.indices.chunks_exact(3) {
            let tri = Triangle {
                a: mesh.vertices[tri_idx[0] as usize].pos(),
                b: mesh.vertices[tri_idx[1] as usize].pos(),
                c: mesh.vertices[tri_idx[2] as usize].pos(),
            };
            if let Some((t, _, _)) = tri.intersect_ray(&ray, bf_t) {
                bf_t = t;
            }
        }
        let bvh_hit = blas.intersect_ray(&ray, 1e6);
        if bf_t.is_finite() {
            let (ht, _, _, _) = bvh_hit.expect("BVH missed valid hit");
            assert!((ht - bf_t).abs() < 1e-4, "BVH t={ht} vs bf={bf_t}");
        } else {
            assert!(bvh_hit.is_none());
        }
    }

    let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let loaded = load_obj_str(obj, None);
    assert_eq!(loaded.meshes.len(), 1);
    assert_eq!(loaded.meshes[0].2.triangle_count(), 1);
}
