use super::ActiveSimulation;
use syngui::engine3d::geometry::primitives::{box_mesh, cylinder, plane_grid, prism, uv_sphere};
use syngui::engine3d::geometry::tet::voronoi_fracture;
use syngui::engine3d::materials::presets;
use syngui::engine3d::math::{DMat3, DQuat, DVec3, Vec3};
use syngui::engine3d::scene::graph::{MaterialHandle, MeshHandle};
use syngui::engine3d::{
    BodyType, BuoyancyFluid, ClothSim, ColliderShape, EntityId, FemSoftBody, ForceField,
    GpuFluidConfig, Joint3D, Light3D, LightKind, MeshLibrary, OpticalMaterial, PhysicalMaterial,
    PhysicsConfig, PhysicsWorld, RigidBody, Scene3D, TetMesh, Transform3D,
};

fn add_studio_floor_and_key_light(
    scene: &mut Scene3D,
    meshes: &mut MeshLibrary,
    world: &mut PhysicsWorld,
) {
    let floor_mesh = meshes.add(plane_grid(45.0, 45.0, 2, 2));
    let mat_floor = scene.add_material(presets::concrete());
    let floor = scene.spawn("floor", Transform3D::IDENTITY);
    scene.attach_mesh(floor, floor_mesh, mat_floor);

    world.add_body(RigidBody::new(
        BodyType::Static,
        ColliderShape::Plane {
            normal: DVec3::Y,
            offset: 0.0,
        },
        presets::concrete().physical,
        DVec3::ZERO,
        DQuat::IDENTITY,
    ));

    let mat_lamp = scene.add_material(presets::emissive(Vec3::new(1.0, 0.94, 0.86), 16.0));
    let lamp = scene.spawn(
        "key_lamp",
        Transform3D::from_position(DVec3::new(-2.8, 4.0, 2.2)),
    );
    scene.attach_mesh(lamp, meshes.add(box_mesh(Vec3::new(0.7, 0.04, 0.7))), mat_lamp);
    scene.attach_light(
        lamp,
        Light3D {
            kind: LightKind::RectArea {
                width: 1.4,
                height: 1.4,
            },
            color: Vec3::new(1.0, 0.94, 0.86),
            intensity: 18.0,
            temperature_k: 5200.0,
        },
    );
}

fn spawn_dyn_sphere(
    scene: &mut Scene3D,
    world: &mut PhysicsWorld,
    name: &str,
    mesh: MeshHandle,
    mat: MaterialHandle,
    phys: PhysicalMaterial,
    radius: f64,
    pos: DVec3,
    vel: DVec3,
) -> EntityId {
    let eid = scene.spawn(name, Transform3D::from_position(pos));
    scene.attach_mesh(eid, mesh, mat);
    let mut rb = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius },
        phys,
        pos,
        DQuat::IDENTITY,
    );
    rb.entity = Some(eid);
    rb.linear_velocity = vel;
    world.add_body(rb);
    eid
}

pub fn build_optics_and_fire() -> (Scene3D, MeshLibrary, ActiveSimulation) {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();
    let mut world = PhysicsWorld::new(PhysicsConfig::default());
    add_studio_floor_and_key_light(&mut scene, &mut meshes, &mut world);

    let sph = meshes.add(uv_sphere(0.55, 32, 48));
    let small_sph = meshes.add(uv_sphere(0.36, 28, 40));
    let cube = meshes.add(box_mesh(Vec3::splat(0.42)));
    let prism_m = meshes.add(prism(0.52, 1.25, 3));

    let mat_gold = scene.add_material(presets::gold());
    let mat_glass = scene.add_material(presets::crown_glass());
    let mat_diamond = scene.add_material(presets::diamond());
    let mat_marble = scene.add_material(presets::marble());
    let mat_copper = scene.add_material(presets::copper());
    let mat_car = scene.add_material(presets::car_paint(Vec3::new(0.84, 0.04, 0.06)));

    spawn_dyn_sphere(&mut scene, &mut world, "gold", sph, mat_gold, presets::gold().physical, 0.55, DVec3::new(-1.5, 2.3, 0.2), DVec3::new(0.8, 0.0, 0.0));
    spawn_dyn_sphere(&mut scene, &mut world, "glass", sph, mat_glass, presets::crown_glass().physical, 0.55, DVec3::new(0.0, 1.4, 0.55), DVec3::new(0.0, 0.0, -0.25));
    spawn_dyn_sphere(&mut scene, &mut world, "marble", sph, mat_marble, presets::marble().physical, 0.55, DVec3::new(1.5, 2.8, -0.1), DVec3::new(-0.85, 0.0, 0.1));
    spawn_dyn_sphere(&mut scene, &mut world, "copper", small_sph, mat_copper, presets::copper().physical, 0.36, DVec3::new(-0.35, 3.6, -0.55), DVec3::new(0.4, 0.0, 0.35));
    spawn_dyn_sphere(&mut scene, &mut world, "diamond", small_sph, mat_diamond, presets::diamond().physical, 0.36, DVec3::new(0.65, 4.1, 0.4), DVec3::new(-0.3, 0.0, -0.2));

    let c_pos = DVec3::new(-0.9, 1.6, -1.3);
    let c_rot = DQuat::from_axis_angle(DVec3::new(0.4, 1.0, 0.2), 0.75);
    let c_eid = scene.spawn("car_cube", Transform3D::from_position_rotation(c_pos, c_rot));
    scene.attach_mesh(c_eid, cube, mat_car);
    let mut c_rb = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Box {
            half_extents: DVec3::splat(0.42),
        },
        presets::car_paint(Vec3::ONE).physical,
        c_pos,
        c_rot,
    );
    c_rb.entity = Some(c_eid);
    c_rb.angular_velocity = DVec3::new(1.8, 2.4, -0.9);
    world.add_body(c_rb);

    let p_eid = scene.spawn(
        "prism",
        Transform3D::from_position_rotation(
            DVec3::new(1.3, 0.625, -1.35),
            DQuat::from_axis_angle(DVec3::Y, 0.45),
        ),
    );
    scene.attach_mesh(p_eid, prism_m, mat_glass);

    scene.gpu_fluid = GpuFluidConfig {
        enabled: true,
        dims: [28, 40, 28],
        bounds_min: Vec3::new(-1.0, 0.0, -3.1),
        bounds_max: Vec3::new(1.0, 2.9, -1.1),
        emitter_pos: Vec3::new(0.0, 0.35, -2.1),
        emitter_radius: 0.36,
        emitter_vel: Vec3::new(0.0, 2.2, 0.0),
        emitter_temp_k: 2950.0,
        emitter_density: 3.8,
        buoyancy: 0.0085,
        cooling: 1.3,
        pressure_iters: 10,
    };

    scene.camera.position = DVec3::new(0.3, 2.0, 5.1);
    scene.camera.target = DVec3::new(0.0, 0.75, -0.2);
    scene.camera.focal_length_mm = 38.0;
    scene.camera.f_stop = 2.8;
    scene.camera.focus_distance_m = 4.9;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.55, 0.36, 0.75).normalize();
    scene.sky.sun_intensity = 24.0;
    scene.update_world_transforms();

    (
        scene,
        meshes,
        ActiveSimulation {
            world,
            fem_bodies: Vec::new(),
            cloth: None,
            aquarium: None,
            paused: false,
            wind_strength: 0.0,
            sim_elapsed: 0.0,
        },
    )
}

pub fn build_fem_and_cloth() -> (Scene3D, MeshLibrary, ActiveSimulation) {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();
    let mut world = PhysicsWorld::new(PhysicsConfig::default());
    add_studio_floor_and_key_light(&mut scene, &mut meshes, &mut world);

    let mut rubber_mat = presets::rubber(Vec3::new(0.15, 0.72, 0.32));
    rubber_mat.physical.youngs_modulus = 1.6e5;
    rubber_mat.physical.poissons_ratio = 0.40;
    rubber_mat.physical.restitution = 0.65;
    let mat_rubber = scene.add_material(rubber_mat);

    let mut jelly_mat = presets::rubber(Vec3::new(0.92, 0.48, 0.08));
    jelly_mat.physical.youngs_modulus = 9.0e4;
    jelly_mat.physical.poissons_ratio = 0.42;
    jelly_mat.optical.clearcoat_weight = 0.6;
    jelly_mat.optical.roughness = 0.15;
    let mat_jelly = scene.add_material(jelly_mat);

    let tet1 = TetMesh::box_grid(Vec3::splat(0.38), 3, 3, 3);
    let fem1 = FemSoftBody::from_tet_mesh(&tet1, DVec3::new(-1.1, 1.5, 0.3), rubber_mat.physical);
    let mh1 = meshes.add(tet1.to_surface_mesh());
    let e1 = scene.spawn("fem_rubber", Transform3D::IDENTITY);
    scene.attach_mesh(e1, mh1, mat_rubber);

    let tet2 = TetMesh::box_grid(Vec3::splat(0.35), 3, 3, 3);
    let fem2 = FemSoftBody::from_tet_mesh(&tet2, DVec3::new(-0.2, 2.2, -0.1), jelly_mat.physical);
    let mh2 = meshes.add(tet2.to_surface_mesh());
    let e2 = scene.spawn("fem_jelly", Transform3D::IDENTITY);
    scene.attach_mesh(e2, mh2, mat_jelly);

    let mat_velvet = scene.add_material(presets::velvet(Vec3::new(0.55, 0.08, 0.18)));
    let mat_gold = scene.add_material(presets::gold());
    let sphere_pos = DVec3::new(1.15, 0.75, 0.35);
    let s_ent = scene.spawn("drape_sphere", Transform3D::from_position(sphere_pos));
    scene.attach_mesh(s_ent, meshes.add(uv_sphere(0.42, 28, 40)), mat_gold);

    let mut cloth = ClothSim::grid(14, 14, 1.6, 1.4, DVec3::new(1.15, 0.85, -0.35), 0.28, 1e-6, 8e-5);
    cloth.pin(0, 0);
    cloth.pin(6, 0);
    cloth.pin(13, 0);
    let cloth_mh = meshes.add(cloth.build_mesh());
    let cloth_ent = scene.spawn("velvet_cloth", Transform3D::IDENTITY);
    scene.attach_mesh(cloth_ent, cloth_mh, mat_velvet);

    scene.camera.position = DVec3::new(0.15, 1.9, 4.4);
    scene.camera.target = DVec3::new(0.1, 0.9, 0.0);
    scene.camera.focal_length_mm = 38.0;
    scene.camera.f_stop = 2.8;
    scene.camera.focus_distance_m = 4.3;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.5, 0.42, 0.75).normalize();
    scene.sky.sun_intensity = 24.0;
    scene.update_world_transforms();

    (
        scene,
        meshes,
        ActiveSimulation {
            world,
            fem_bodies: vec![(fem1, mh1), (fem2, mh2)],
            cloth: Some((cloth, cloth_mh, vec![(sphere_pos, 0.42)])),
            aquarium: None,
            paused: false,
            wind_strength: 6.5,
            sim_elapsed: 0.0,
        },
    )
}

pub fn build_fracture_and_dzhanibekov() -> (Scene3D, MeshLibrary, ActiveSimulation) {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();
    let mut world = PhysicsWorld::new(PhysicsConfig::default());
    add_studio_floor_and_key_light(&mut scene, &mut meshes, &mut world);

    let mat_glass = scene.add_material(presets::crown_glass());
    let mat_steel = scene.add_material(presets::brushed_steel());
    let mat_gold = scene.add_material(presets::gold());

    let seeds = vec![
        DVec3::new(-0.3, -0.3, -0.2),
        DVec3::new(0.35, -0.25, -0.15),
        DVec3::new(-0.2, 0.3, -0.25),
        DVec3::new(0.25, 0.35, -0.1),
        DVec3::new(-0.25, -0.2, 0.3),
        DVec3::new(0.3, -0.3, 0.25),
        DVec3::new(-0.15, 0.25, 0.3),
        DVec3::new(0.2, 0.2, 0.25),
        DVec3::new(0.0, 0.0, 0.0),
    ];
    let frags = voronoi_fracture(DVec3::new(0.55, 0.55, 0.55), &seeds);
    let drop_center = DVec3::new(-0.9, 1.85, 0.0);
    for (i, (offset, frag_mesh)) in frags.into_iter().enumerate() {
        let hull = syngui::engine3d::geometry::convex_hull_3d(&frag_mesh.dvec3_vertices());
        let mh = meshes.add(frag_mesh);
        let pos = drop_center + offset;
        let eid = scene.spawn(format!("shard_{i}"), Transform3D::from_position(pos));
        scene.attach_mesh(eid, mh, if i % 2 == 0 { mat_glass } else { mat_steel });
        let mut rb = RigidBody::new(
            BodyType::Dynamic,
            ColliderShape::ConvexHull(hull),
            presets::crown_glass().physical,
            pos,
            DQuat::IDENTITY,
        );
        rb.entity = Some(eid);
        rb.linear_velocity = offset.normalize_or(DVec3::Y) * 1.4 + DVec3::new(0.0, -1.5, 0.0);
        rb.angular_velocity = DVec3::new(offset.y * 8.0, offset.z * 6.0, -offset.x * 8.0);
        world.add_body(rb);
    }

    let dz_mesh = meshes.add(box_mesh(Vec3::new(0.14, 0.36, 0.72)));
    let dz_pos = DVec3::new(1.35, 1.45, 0.0);
    let dz_eid = scene.spawn("dzhanibekov_spinner", Transform3D::from_position(dz_pos));
    scene.attach_mesh(dz_eid, dz_mesh, mat_gold);

    let mut dz_mat = presets::gold().physical;
    dz_mat.linear_damping = 0.0;
    dz_mat.angular_damping = 0.0;
    let mut dz_rb = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Box {
            half_extents: DVec3::new(0.14, 0.36, 0.72),
        },
        dz_mat,
        dz_pos,
        DQuat::IDENTITY,
    );
    dz_rb.entity = Some(dz_eid);
    dz_rb.set_mass_and_inertia(2.0, DMat3::from_diagonal(DVec3::new(1.0, 2.0, 4.0)));
    dz_rb.angular_velocity = DVec3::new(0.08, 10.0, 0.08);
    let dz_h = world.add_body(dz_rb);

    let anchor_h = world.add_body(RigidBody::new(
        BodyType::Static,
        ColliderShape::Sphere { radius: 0.02 },
        dz_mat,
        dz_pos,
        DQuat::IDENTITY,
    ));
    world.add_joint(Joint3D::ball_socket(anchor_h, dz_h, DVec3::ZERO, DVec3::ZERO));

    scene.camera.position = DVec3::new(0.25, 1.85, 4.7);
    scene.camera.target = DVec3::new(0.15, 0.9, 0.0);
    scene.camera.focal_length_mm = 38.0;
    scene.camera.f_stop = 3.2;
    scene.camera.focus_distance_m = 4.6;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.55, 0.40, 0.72).normalize();
    scene.sky.sun_intensity = 24.0;
    scene.update_world_transforms();

    (
        scene,
        meshes,
        ActiveSimulation {
            world,
            fem_bodies: Vec::new(),
            cloth: None,
            aquarium: None,
            paused: false,
            wind_strength: 0.0,
            sim_elapsed: 0.0,
        },
    )
}

pub fn build_archimedes_and_pendulum() -> (Scene3D, MeshLibrary, ActiveSimulation) {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();
    let mut world = PhysicsWorld::new(PhysicsConfig::default());
    add_studio_floor_and_key_light(&mut scene, &mut meshes, &mut world);

    world.add_force_field(ForceField::Buoyancy(BuoyancyFluid {
        surface_y: 1.0,
        fluid_density: 998.2,
        linear_drag: 2.2,
        angular_drag: 1.2,
    }));

    let mut water_mat = presets::water();
    water_mat.optical.absorption_sigma = Vec3::new(0.35, 0.09, 0.03);
    let mat_water = scene.add_material(water_mat);
    let mat_oak = scene.add_material(presets::oak_wood());
    let mat_steel = scene.add_material(presets::brushed_steel());
    let mat_rubber = scene.add_material(presets::rubber(Vec3::new(0.85, 0.25, 0.12)));
    let mat_copper = scene.add_material(presets::copper());

    let water_vol = scene.spawn(
        "water_basin",
        Transform3D::from_position(DVec3::new(-0.8, 0.5, 0.0)),
    );
    scene.attach_mesh(water_vol, meshes.add(box_mesh(Vec3::new(1.5, 0.5, 1.2))), mat_water);

    let sph = meshes.add(uv_sphere(0.32, 28, 40));
    spawn_dyn_sphere(&mut scene, &mut world, "oak_float", sph, mat_oak, presets::oak_wood().physical, 0.32, DVec3::new(-1.5, 1.9, 0.1), DVec3::ZERO);
    spawn_dyn_sphere(&mut scene, &mut world, "rubber_buoy", sph, mat_rubber, presets::rubber(Vec3::ONE).physical, 0.32, DVec3::new(-0.8, 2.2, -0.2), DVec3::ZERO);
    spawn_dyn_sphere(&mut scene, &mut world, "steel_sink", sph, mat_steel, presets::brushed_steel().physical, 0.32, DVec3::new(-0.1, 2.0, 0.2), DVec3::ZERO);

    let post_m = meshes.add(cylinder(0.06, 2.6, 16));
    let post = scene.spawn("pendulum_post", Transform3D::from_position(DVec3::new(1.4, 1.3, 0.0)));
    scene.attach_mesh(post, post_m, mat_steel);

    let anchor_pos = DVec3::new(1.4, 2.5, 0.0);
    let anchor = world.add_body(RigidBody::new(
        BodyType::Static,
        ColliderShape::Sphere { radius: 0.04 },
        presets::brushed_steel().physical,
        anchor_pos,
        DQuat::IDENTITY,
    ));

    let bob_pos = DVec3::new(2.35, 1.9, 0.2);
    let bob_eid = scene.spawn("hooke_bob", Transform3D::from_position(bob_pos));
    scene.attach_mesh(bob_eid, meshes.add(uv_sphere(0.28, 28, 40)), mat_copper);
    let mut bob_rb = RigidBody::new(
        BodyType::Dynamic,
        ColliderShape::Sphere { radius: 0.28 },
        presets::copper().physical,
        bob_pos,
        DQuat::IDENTITY,
    );
    bob_rb.entity = Some(bob_eid);
    let bob_h = world.add_body(bob_rb);

    world.add_joint(Joint3D::spring_damper(
        anchor,
        bob_h,
        DVec3::ZERO,
        DVec3::ZERO,
        1.1,
        18000.0,
        25.0,
    ));

    let mat_glow = scene.add_material(syngui::engine3d::Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.2, 0.65, 1.0),
            emission_color: Vec3::new(0.2, 0.65, 1.0),
            emission_strength: 6.0,
            ..Default::default()
        },
        ..Default::default()
    });
    let cap = scene.spawn("anchor_cap", Transform3D::from_position(anchor_pos));
    scene.attach_mesh(cap, meshes.add(uv_sphere(0.09, 16, 24)), mat_glow);

    scene.camera.position = DVec3::new(0.3, 2.2, 4.9);
    scene.camera.target = DVec3::new(0.1, 0.9, 0.0);
    scene.camera.focal_length_mm = 36.0;
    scene.camera.f_stop = 3.5;
    scene.camera.focus_distance_m = 4.8;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.55, 0.45, 0.70).normalize();
    scene.sky.sun_intensity = 24.0;
    scene.update_world_transforms();

    (
        scene,
        meshes,
        ActiveSimulation {
            world,
            fem_bodies: Vec::new(),
            cloth: None,
            aquarium: None,
            paused: false,
            wind_strength: 0.0,
            sim_elapsed: 0.0,
        },
    )
}
