use syngui::engine3d::geometry::primitives::{box_mesh, plane_grid, uv_sphere};
use syngui::engine3d::materials::presets;
use syngui::engine3d::math::{DQuat, DVec3, Vec2, Vec3};
use syngui::engine3d::scene::graph::MeshHandle;
use syngui::engine3d::{
    BodyHandle, BodyType, BuoyancyFluid, ColliderShape, EntityId, ForceField, Material3D, Mesh3D,
    MeshLibrary, OpticalMaterial, PhysicsConfig, PhysicsWorld, RigidBody, Scene3D, ShallowWaterSim,
    Transform3D, Vertex3D,
};

pub struct AquariumSim {
    pub water: ShallowWaterSim,
    pub water_mesh: MeshHandle,
    pub bubbles: Vec<(EntityId, DVec3, f64, f64)>,
    pub plants: Vec<(EntityId, DVec3, f64, f64)>,
    pub coupled_bodies: Vec<(BodyHandle, f64)>,
}

impl AquariumSim {
    pub fn step(
        &mut self,
        world: &PhysicsWorld,
        scene: &mut Scene3D,
        meshes: &mut MeshLibrary,
        dt: f64,
        elapsed: f64,
    ) {
        let out_amp = 0.045 * (elapsed * 2.4).sin() + 0.025 * (elapsed * 4.3).cos();
        self.water.add_splash(-0.74, -0.32, 0.18, out_amp * dt * 10.0);
        let bub_amp = 0.028 * (elapsed * 5.2).sin();
        self.water.add_splash(-0.68, -0.26, 0.13, bub_amp * dt * 8.0);

        for &(bh, radius) in &self.coupled_bodies {
            let rb = world.body(bh);
            self.water
                .interact_sphere(rb.position, rb.linear_velocity, radius, dt);
        }

        self.water.step(dt.min(0.02), 9.80665, 3);
        if let Some(m) = meshes.get_mut(self.water_mesh) {
            self.water.update_water_mesh(m);
        }

        let water_top = self.water.y_bottom + self.water.rest_height - 0.03;
        let bub_min = 0.48;
        let bub_span = (water_top - bub_min).max(0.2);
        for &(eid, base, phase, speed) in &self.bubbles {
            let cyc = (elapsed * speed + phase).rem_euclid(bub_span);
            let y = bub_min + cyc;
            let wob = (elapsed * 4.2 + phase * 7.0).sin() * 0.022;
            let wob_z = (elapsed * 3.6 + phase * 5.0).cos() * 0.018;
            if let Some(tr) = scene.components.locals.get_mut(eid) {
                tr.position = DVec3::new(base.x + wob, y, base.z + wob_z);
            }
        }

        for &(eid, base, yaw, phase) in &self.plants {
            let sway = (elapsed * 1.65 + phase).sin() * 0.12 + 0.05;
            let twist = (elapsed * 1.15 + phase * 1.3).cos() * 0.05;
            if let Some(tr) = scene.components.locals.get_mut(eid) {
                tr.position = base;
                tr.rotation = DQuat::from_axis_angle(DVec3::Y, yaw)
                    * DQuat::from_axis_angle(DVec3::Z, sway)
                    * DQuat::from_axis_angle(DVec3::X, twist);
            }
        }

        scene.update_world_transforms();
        scene.bump_revision();
    }
}

fn build_sand_bed_mesh() -> Mesh3D {
    let mut mesh = plane_grid(1.94, 0.98, 34, 18);
    for v in &mut mesh.vertices {
        let x = v.position[0];
        let z = v.position[2];
        let back_slope = ((0.50 - z) * 0.065).max(0.0);
        let mound_l = 0.042 * (-((x + 0.48).powi(2) * 3.6 + (z + 0.12).powi(2) * 5.0)).exp();
        let mound_r = 0.035 * (-((x - 0.52).powi(2) * 3.8 + (z + 0.18).powi(2) * 5.2)).exp();
        let ripple = 0.009 * (x * 11.5 + z * 4.2).sin() * (z * 7.0 - x * 3.0).cos();
        v.position[1] = 0.415 + back_slope + mound_l + mound_r + ripple;
    }
    mesh.recompute_normals();
    mesh.recompute_tangents();
    mesh
}

fn build_basalt_rock_mesh(radius: f32, seed: f32) -> Mesh3D {
    let mut mesh = uv_sphere(radius, 22, 30);
    for v in &mut mesh.vertices {
        let pos = Vec3::from_array(v.position);
        let d = pos.normalize_or(Vec3::Y);
        let f1 = (d.x * 2.6 + seed * 1.7).sin() * (d.z * 2.3 - seed).cos();
        let f2 = (d.y * 3.1 + d.x * 1.9 + seed * 2.3).cos();
        let disp = 1.0 + 0.14 * f1 + 0.07 * f2;
        let mut p = pos * disp;
        if p.y < -radius * 0.45 {
            p.y = -radius * 0.45 + (p.y + radius * 0.45) * 0.2;
        }
        v.position = p.to_array();
    }
    mesh.recompute_normals();
    mesh.recompute_tangents();
    mesh
}

fn build_plant_blade_mesh(height: f32, width: f32, bend: f32) -> Mesh3D {
    let segs = 10usize;
    let mut vertices = Vec::with_capacity((segs + 1) * 4);
    let mut indices = Vec::with_capacity(segs * 12);

    for side in [1.0f32, -1.0f32] {
        let base = vertices.len() as u32;
        for i in 0..=segs {
            let t = i as f32 / segs as f32;
            let y = t * height;
            let hw = width * 0.5 * (1.0 - t * 0.82) * (0.45 + 0.55 * (t * 3.14159).sin().max(0.25));
            let cx = bend * t * t;
            let cz = 0.018 * (t * 4.5).sin();
            let n = Vec3::new(-side * 0.15, 0.15, side).normalize();
            vertices.push(Vertex3D::new(
                Vec3::new(cx - hw, y, cz),
                n,
                Vec2::new(0.0, t),
            ));
            vertices.push(Vertex3D::new(
                Vec3::new(cx + hw, y, cz),
                n,
                Vec2::new(1.0, t),
            ));
        }
        for i in 0..segs {
            let a = base + (i * 2) as u32;
            let b = a + 1;
            let c = a + 2;
            let d = a + 3;
            if side > 0.0 {
                indices.extend_from_slice(&[a, b, d, a, d, c]);
            } else {
                indices.extend_from_slice(&[a, d, b, a, c, d]);
            }
        }
    }

    let mut mesh = Mesh3D::from_raw(vertices, indices);
    mesh.recompute_normals();
    mesh.recompute_tangents();
    mesh
}

pub fn build_aquarium_scene() -> (Scene3D, MeshLibrary, PhysicsWorld, AquariumSim) {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();
    let mut world = PhysicsWorld::new(PhysicsConfig::default());

    let floor_mesh = meshes.add(plane_grid(45.0, 45.0, 2, 2));
    let mut studio_floor = presets::concrete();
    studio_floor.optical.base_color = Vec3::new(0.42, 0.44, 0.47);
    studio_floor.optical.roughness = 0.72;
    let mat_floor = scene.add_material(studio_floor);
    let floor = scene.spawn("floor", Transform3D::IDENTITY);
    scene.attach_mesh(floor, floor_mesh, mat_floor);

    let mat_lamp = scene.add_material(presets::emissive(Vec3::new(1.0, 0.97, 0.92), 20.0));
    let lamp = scene.spawn("aquarium_light", Transform3D::from_position(DVec3::new(0.0, 2.35, 0.0)));
    scene.attach_mesh(lamp, meshes.add(box_mesh(Vec3::new(0.85, 0.025, 0.22))), mat_lamp);
    scene.attach_light(
        lamp,
        syngui::engine3d::Light3D {
            kind: syngui::engine3d::LightKind::RectArea {
                width: 1.7,
                height: 0.45,
            },
            color: Vec3::new(0.98, 0.99, 1.0),
            intensity: 26.0,
            temperature_k: 6500.0,
        },
    );

    let water_level = 1.12;
    world.add_force_field(ForceField::Buoyancy(BuoyancyFluid {
        surface_y: water_level,
        fluid_density: 998.2,
        linear_drag: 2.6,
        angular_drag: 1.6,
    }));

    let static_phys = presets::concrete().physical;
    for (n, off) in [
        (DVec3::Y, 0.44),
        (DVec3::X, -0.94),
        (-DVec3::X, -0.94),
        (DVec3::Z, -0.46),
        (-DVec3::Z, -0.46),
    ] {
        world.add_body(RigidBody::new(
            BodyType::Static,
            ColliderShape::Plane {
                normal: n,
                offset: off,
            },
            static_phys,
            DVec3::ZERO,
            DQuat::IDENTITY,
        ));
    }

    let mut stand_mat = presets::oak_wood();
    stand_mat.optical.base_color = Vec3::new(0.11, 0.12, 0.14);
    stand_mat.optical.roughness = 0.42;
    let mat_stand = scene.add_material(stand_mat);

    let mut trim_mat = presets::brushed_steel();
    trim_mat.optical.base_color = Vec3::new(0.08, 0.09, 0.10);
    trim_mat.optical.roughness = 0.25;
    trim_mat.optical.use_conductor_nk = false;
    let mat_trim = scene.add_material(trim_mat);

    let mut glass_mat = presets::crown_glass();
    glass_mat.optical.roughness = 0.002;
    glass_mat.optical.ior = 1.50;
    glass_mat.optical.absorption_sigma = Vec3::new(0.22, 0.04, 0.065);
    let mat_glass = scene.add_material(glass_mat);

    let mut water_mat = presets::water();
    water_mat.optical.roughness = 0.002;
    water_mat.optical.ior = 1.333;
    water_mat.optical.absorption_sigma = Vec3::new(0.68, 0.16, 0.065);
    let mat_water = scene.add_material(water_mat);

    let mut sand_mat = presets::concrete();
    sand_mat.optical.base_color = Vec3::new(0.75, 0.65, 0.46);
    sand_mat.optical.roughness = 0.88;
    let mat_sand = scene.add_material(sand_mat);

    let mut basalt_mat = presets::marble();
    basalt_mat.optical.base_color = Vec3::new(0.11, 0.13, 0.15);
    basalt_mat.optical.roughness = 0.40;
    basalt_mat.optical.clearcoat_weight = 0.40;
    let mat_basalt = scene.add_material(basalt_mat);

    let mut plant_mat = presets::rubber(Vec3::new(0.11, 0.46, 0.16));
    plant_mat.optical.roughness = 0.34;
    plant_mat.optical.subsurface_weight = 0.45;
    plant_mat.optical.subsurface_radius = Vec3::new(0.04, 0.12, 0.03);
    let mat_plant = scene.add_material(plant_mat);

    let mut plant_mat_b = presets::rubber(Vec3::new(0.18, 0.56, 0.14));
    plant_mat_b.optical.roughness = 0.32;
    plant_mat_b.optical.subsurface_weight = 0.5;
    plant_mat_b.optical.subsurface_radius = Vec3::new(0.05, 0.14, 0.03);
    let mat_plant_b = scene.add_material(plant_mat_b);

    let mat_gold = scene.add_material(presets::gold());
    let mat_copper = scene.add_material(presets::copper());

    let mut amber_mat = presets::oak_wood();
    amber_mat.optical.base_color = Vec3::new(0.76, 0.42, 0.14);
    amber_mat.optical.roughness = 0.22;
    amber_mat.optical.clearcoat_weight = 0.65;
    amber_mat.physical.density = 520.0;
    let mat_amber = scene.add_material(amber_mat);

    let mut bubble_mat = Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.95, 0.99, 1.0),
            roughness: 0.01,
            ior: 1.52,
            transmission: 0.85,
            clearcoat_weight: 1.0,
            ..Default::default()
        },
        ..Default::default()
    };
    bubble_mat.optical.absorption_sigma = Vec3::ZERO;
    let mat_bubble = scene.add_material(bubble_mat);

    let stand = scene.spawn("cabinet", Transform3D::from_position(DVec3::new(0.0, 0.175, 0.0)));
    scene.attach_mesh(stand, meshes.add(box_mesh(Vec3::new(1.04, 0.175, 0.56))), mat_stand);

    let pad = scene.spawn("tank_mat", Transform3D::from_position(DVec3::new(0.0, 0.362, 0.0)));
    scene.attach_mesh(pad, meshes.add(box_mesh(Vec3::new(1.00, 0.012, 0.52))), mat_trim);

    let sand_base = scene.spawn("sand_slab", Transform3D::from_position(DVec3::new(0.0, 0.398, 0.0)));
    scene.attach_mesh(sand_base, meshes.add(box_mesh(Vec3::new(0.972, 0.022, 0.492))), mat_sand);

    let sand_ent = scene.spawn("sand_bed", Transform3D::IDENTITY);
    scene.attach_mesh(sand_ent, meshes.add(build_sand_bed_mesh()), mat_sand);

    let wall_fb = meshes.add(box_mesh(Vec3::new(0.985, 0.475, 0.0055)));
    let wall_lr = meshes.add(box_mesh(Vec3::new(0.0055, 0.475, 0.505)));
    for (name, pos, mh) in [
        ("glass_f", DVec3::new(0.0, 0.85, 0.506), wall_fb),
        ("glass_b", DVec3::new(0.0, 0.85, -0.506), wall_fb),
        ("glass_l", DVec3::new(-0.986, 0.85, 0.0), wall_lr),
        ("glass_r", DVec3::new(0.986, 0.85, 0.0), wall_lr),
    ] {
        let e = scene.spawn(name, Transform3D::from_position(pos));
        scene.attach_mesh(e, mh, mat_glass);
    }

    let seam_m = meshes.add(box_mesh(Vec3::new(0.007, 0.48, 0.007)));
    for (name, x, z) in [
        ("seam_fl", -0.989, 0.509),
        ("seam_fr", 0.989, 0.509),
        ("seam_bl", -0.989, -0.509),
        ("seam_br", 0.989, -0.509),
    ] {
        let e = scene.spawn(name, Transform3D::from_position(DVec3::new(x, 0.85, z)));
        scene.attach_mesh(e, seam_m, mat_trim);
    }

    let rim_x = meshes.add(box_mesh(Vec3::new(0.996, 0.011, 0.011)));
    let rim_z = meshes.add(box_mesh(Vec3::new(0.011, 0.011, 0.516)));
    for y in [0.372, 1.326] {
        for z in [-0.509, 0.509] {
            let e = scene.spawn("rim_x", Transform3D::from_position(DVec3::new(0.0, y, z)));
            scene.attach_mesh(e, rim_x, mat_trim);
        }
        for x in [-0.989, 0.989] {
            let e = scene.spawn("rim_z", Transform3D::from_position(DVec3::new(x, y, 0.0)));
            scene.attach_mesh(e, rim_z, mat_trim);
        }
    }

    for (i, (pos, scale, rad, seed)) in [
        (DVec3::new(-0.46, 0.55, -0.14), DVec3::new(1.35, 1.05, 0.95), 0.19, 1.2),
        (DVec3::new(-0.24, 0.49, -0.04), DVec3::new(1.1, 0.85, 1.0), 0.12, 3.7),
        (DVec3::new(0.54, 0.53, -0.16), DVec3::new(1.25, 1.15, 0.9), 0.17, 5.4),
        (DVec3::new(0.32, 0.47, -0.22), DVec3::new(1.2, 0.72, 1.05), 0.11, 8.1),
        (DVec3::new(-0.66, 0.46, 0.18), DVec3::new(1.15, 0.65, 0.9), 0.095, 11.3),
    ]
    .into_iter()
    .enumerate()
    {
        let e = scene.spawn(
            format!("basalt_{i}"),
            Transform3D::from_position(pos).with_scale(scale),
        );
        scene.attach_mesh(e, meshes.add(build_basalt_rock_mesh(rad, seed)), mat_basalt);
    }

    let peb_m = meshes.add(uv_sphere(0.036, 14, 18));
    let peb_colors = [
        Vec3::new(0.62, 0.34, 0.22),
        Vec3::new(0.74, 0.62, 0.42),
        Vec3::new(0.30, 0.32, 0.35),
        Vec3::new(0.82, 0.78, 0.68),
    ];
    let peb_mats: Vec<_> = peb_colors
        .iter()
        .map(|&c| {
            let mut m = presets::marble();
            m.optical.base_color = c;
            m.optical.roughness = 0.28;
            m.optical.clearcoat_weight = 0.5;
            scene.add_material(m)
        })
        .collect();
    for (i, &(x, z, sx, sy, sz)) in [
        (-0.12, 0.22, 1.3, 0.55, 1.0),
        (0.08, 0.28, 1.1, 0.5, 1.2),
        (0.24, 0.14, 1.4, 0.6, 0.9),
        (-0.34, 0.26, 1.2, 0.55, 1.1),
        (0.62, 0.22, 1.3, 0.5, 1.0),
        (-0.02, -0.05, 1.1, 0.55, 0.9),
        (0.42, 0.31, 1.0, 0.5, 1.2),
        (-0.56, 0.06, 1.3, 0.55, 1.1),
    ]
    .iter()
    .enumerate()
    {
        let e = scene.spawn(
            format!("pebble_{i}"),
            Transform3D::from_position(DVec3::new(x, 0.445, z))
                .with_scale(DVec3::new(sx, sy, sz)),
        );
        scene.attach_mesh(e, peb_m, peb_mats[i % peb_mats.len()]);
    }

    let copper_e = scene.spawn("copper_orb", Transform3D::from_position(DVec3::new(-0.08, 0.535, 0.14)));
    scene.attach_mesh(copper_e, meshes.add(uv_sphere(0.095, 24, 32)), mat_copper);

    let mut plants = Vec::new();
    let blade_tall = meshes.add(build_plant_blade_mesh(0.56, 0.052, 0.11));
    let blade_med = meshes.add(build_plant_blade_mesh(0.42, 0.044, 0.09));
    for (i, &(x, z, yaw, phase, tall)) in [
        (-0.78, -0.34, 0.3, 0.0, true),
        (-0.72, -0.30, 1.1, 0.8, true),
        (-0.84, -0.24, 2.2, 1.6, false),
        (-0.64, -0.36, 0.7, 2.3, true),
        (-0.76, -0.18, 2.9, 3.1, false),
        (-0.60, -0.28, 1.7, 3.9, false),
        (0.76, -0.32, 2.6, 0.5, true),
        (0.82, -0.24, 1.8, 1.3, true),
        (0.70, -0.36, 3.4, 2.1, false),
        (0.64, -0.28, 0.4, 2.9, true),
        (0.84, -0.14, 2.1, 3.7, false),
        (0.74, -0.20, 1.2, 4.4, false),
        (-0.18, -0.36, 0.9, 1.9, false),
        (0.16, -0.35, 2.5, 2.7, false),
    ]
    .iter()
    .enumerate()
    {
        let base = DVec3::new(x, 0.44, z);
        let eid = scene.spawn(
            format!("plant_{i}"),
            Transform3D::from_position_rotation(base, DQuat::from_axis_angle(DVec3::Y, yaw)),
        );
        let mh = if tall { blade_tall } else { blade_med };
        let mat = if i % 2 == 0 { mat_plant } else { mat_plant_b };
        scene.attach_mesh(eid, mh, mat);
        plants.push((eid, base, yaw, phase));
    }

    let mut bubbles = Vec::new();
    let bub_sm = meshes.add(uv_sphere(0.014, 10, 14));
    let bub_xs = meshes.add(uv_sphere(0.009, 10, 14));
    for i in 0..12usize {
        let f = i as f64;
        let base = DVec3::new(-0.68 + (f * 1.7).sin() * 0.055, 0.48, -0.26 + (f * 2.3).cos() * 0.045);
        let eid = scene.spawn(format!("bubble_{i}"), Transform3D::from_position(base));
        scene.attach_mesh(eid, if i % 2 == 0 { bub_sm } else { bub_xs }, mat_bubble);
        bubbles.push((eid, base, f * 0.085, 0.22 + (i % 4) as f64 * 0.04));
    }

    let mut coupled_bodies = Vec::new();
    let gold_r = 0.145;
    let gold_pos = DVec3::new(0.22, 1.38, 0.04);
    let gold_eid = scene.spawn("gold_drop", Transform3D::from_position(gold_pos));
    scene.attach_mesh(gold_eid, meshes.add(uv_sphere(gold_r as f32, 32, 44)), mat_gold);
    let mut gold_rb = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: gold_r },
        presets::gold().physical,
        gold_pos,
        DQuat::IDENTITY,
    );
    gold_rb.entity = Some(gold_eid);
    gold_rb.linear_velocity = DVec3::new(-0.08, -0.5, 0.02);
    let gold_bh = world.add_body(gold_rb);
    coupled_bodies.push((gold_bh, gold_r));

    let float_r = 0.105;
    let float_pos = DVec3::new(-0.34, 1.18, 0.16);
    let float_eid = scene.spawn("floating_orb", Transform3D::from_position(float_pos));
    scene.attach_mesh(float_eid, meshes.add(uv_sphere(float_r as f32, 28, 36)), mat_amber);
    let mut float_rb = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: float_r },
        amber_mat.physical,
        float_pos,
        DQuat::IDENTITY,
    );
    float_rb.entity = Some(float_eid);
    float_rb.linear_velocity = DVec3::new(0.14, -0.35, -0.05);
    let float_bh = world.add_body(float_rb);
    coupled_bodies.push((float_bh, float_r));

    let mut water = ShallowWaterSim::new(40, 24, -0.978, 0.978, -0.498, 0.498, 0.39, water_level - 0.39);
    water.add_splash(0.18, 0.04, 0.22, -0.28);
    water.add_splash(-0.42, -0.12, 0.25, 0.18);
    water.step(0.08, 9.80665, 6);

    let water_mh = meshes.add(water.build_water_mesh());
    let water_ent = scene.spawn("aquarium_water", Transform3D::IDENTITY);
    scene.attach_mesh(water_ent, water_mh, mat_water);

    scene.camera.position = DVec3::new(1.28, 1.52, 2.95);
    scene.camera.target = DVec3::new(0.0, 0.80, 0.0);
    scene.camera.focal_length_mm = 42.0;
    scene.camera.f_stop = 4.0;
    scene.camera.focus_distance_m = 3.2;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.38, 0.78, 0.49).normalize();
    scene.sky.sun_intensity = 28.0;
    scene.update_world_transforms();

    let aq = AquariumSim {
        water,
        water_mesh: water_mh,
        bubbles,
        plants,
        coupled_bodies,
    };
    (scene, meshes, world, aq)
}
