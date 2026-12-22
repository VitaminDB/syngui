use std::sync::{Arc, Mutex};
use syngui::engine3d::geometry::primitives::{box_mesh, plane_grid, prism, uv_sphere};
use syngui::engine3d::materials::presets;
use syngui::engine3d::{
    DQuat, DVec3, Light3D, LightKind, MeshLibrary, RenderMode, RenderQuality, Scene3D,
    Transform3D, Vec3, Viewport3D, Viewport3DState,
};
use syngui::offscreen::Offscreen;

fn main() {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();

    let floor_mesh = meshes.add(plane_grid(30.0, 30.0, 2, 2));
    let sphere_mesh = meshes.add(uv_sphere(0.65, 32, 48));
    let cube_mesh = meshes.add(box_mesh(Vec3::splat(0.5)));
    let prism_mesh = meshes.add(prism(0.55, 1.3, 3));

    let mat_floor = scene.add_material(presets::concrete());
    let mat_gold = scene.add_material(presets::gold());
    let mat_glass = scene.add_material(presets::crown_glass());
    let mat_marble = scene.add_material(presets::marble());
    let mat_car = scene.add_material(presets::car_paint(Vec3::new(0.75, 0.04, 0.06)));
    let mat_light = scene.add_material(presets::emissive(Vec3::new(1.0, 0.92, 0.8), 18.0));

    let floor = scene.spawn("floor", Transform3D::IDENTITY);
    scene.attach_mesh(floor, floor_mesh, mat_floor);

    let s_gold = scene.spawn(
        "gold_sphere",
        Transform3D::from_position(DVec3::new(-1.5, 0.65, 0.0)),
    );
    scene.attach_mesh(s_gold, sphere_mesh, mat_gold);

    let s_glass = scene.spawn(
        "glass_sphere",
        Transform3D::from_position(DVec3::new(0.0, 0.65, 0.4)),
    );
    scene.attach_mesh(s_glass, sphere_mesh, mat_glass);

    let s_marble = scene.spawn(
        "marble_sphere",
        Transform3D::from_position(DVec3::new(1.5, 0.65, -0.2)),
    );
    scene.attach_mesh(s_marble, sphere_mesh, mat_marble);

    let c_car = scene.spawn(
        "car_cube",
        Transform3D::from_position_rotation(
            DVec3::new(-0.7, 0.5, -1.6),
            DQuat::from_axis_angle(DVec3::Y, 0.55),
        ),
    );
    scene.attach_mesh(c_car, cube_mesh, mat_car);

    let p_glass = scene.spawn(
        "glass_prism",
        Transform3D::from_position_rotation(
            DVec3::new(0.85, 0.65, -1.5),
            DQuat::from_axis_angle(DVec3::Y, 0.3),
        ),
    );
    scene.attach_mesh(p_glass, prism_mesh, mat_glass);

    let lamp = scene.spawn(
        "area_lamp",
        Transform3D::from_position(DVec3::new(-2.0, 3.2, 1.5)),
    );
    scene.attach_mesh(
        lamp,
        meshes.add(box_mesh(Vec3::new(0.6, 0.05, 0.6))),
        mat_light,
    );
    scene.attach_light(
        lamp,
        Light3D {
            kind: LightKind::RectArea {
                width: 1.2,
                height: 1.2,
            },
            color: Vec3::new(1.0, 0.92, 0.8),
            intensity: 14.0,
            temperature_k: 4800.0,
        },
    );

    scene.camera.position = DVec3::new(0.2, 1.75, 4.4);
    scene.camera.target = DVec3::new(0.0, 0.65, -0.2);
    scene.camera.focal_length_mm = 38.0;
    scene.camera.f_stop = 2.8;
    scene.camera.focus_distance_m = 4.2;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.55, 0.36, 0.75).normalize();
    scene.sky.sun_intensity = 22.0;
    scene.update_world_transforms();

    let quality = RenderQuality {
        mode: RenderMode::CinemaProgressive,
        spp_per_frame: 4,
        max_bounces: 8,
        adaptive_noise_threshold: 0.0,
        ..Default::default()
    };

    let state = Arc::new(Mutex::new(Viewport3DState::new(scene, meshes, quality)));
    let mut off = Offscreen::new((1280, 720), "").expect("offscreen init");

    let mut rgba = Vec::new();
    for _ in 0..24 {
        let st = Arc::clone(&state);
        rgba = off
            .render(move || Box::new(Viewport3D::new(st).size(1280.0, 720.0)))
            .expect("render frame");
    }

    let out_path = "/tmp/engine3d_hello.png";
    image::save_buffer(out_path, &rgba, 1280, 720, image::ColorType::Rgba8)
        .expect("save png");
    println!("saved {out_path}");
}
