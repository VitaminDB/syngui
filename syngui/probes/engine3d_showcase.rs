use std::sync::{Arc, Mutex};
use syngui::engine3d::geometry::primitives::{box_mesh, plane_grid, prism, uv_sphere};
use syngui::engine3d::materials::presets;
use syngui::engine3d::{
    BodyType, ColliderShape, DQuat, DVec3, FluidGrid3D, Light3D, LightKind, MeshLibrary,
    PhysicsConfig, PhysicsWorld, RenderMode, RenderQuality, RigidBody, Scene3D, Transform3D, Vec3,
    Viewport3D, Viewport3DState,
};
use syngui::prelude::*;

const MSS: &str = r#"
:root { --bg: #12141a; --panel: #1a1e28; --fg: #eef1f7; --muted: #9aa3b2; --accent: #5b8cff; --border: #2a3040; }
.root { background: var(--bg); }
.sidebar { width: 250px; background: var(--panel); padding: 16px; gap: 12px; border-right: 1px solid var(--border); }
.title { font-size: 16px; font-weight: 700; color: var(--fg); }
.subtitle { font-size: 12px; color: var(--muted); }
.stat { font-size: 12px; color: var(--accent); font-weight: 600; }
.btn { background: #262d3d; color: var(--fg); padding: 8px 12px; border-radius: 6px; border: 1px solid var(--border); }
.btn:hover { background: #313b50; }
.btn-primary { background: var(--accent); color: #ffffff; padding: 8px 12px; border-radius: 6px; }
"#;

struct SimController {
    world: PhysicsWorld,
    fluid: FluidGrid3D,
    paused: bool,
    fire_enabled: bool,
    dynamic_entities: Vec<(syngui::engine3d::EntityId, DVec3, DQuat, DVec3)>,
}

fn build_demo_scene() -> (Scene3D, MeshLibrary, SimController) {
    let mut scene = Scene3D::new();
    let mut meshes = MeshLibrary::new();

    let floor_mesh = meshes.add(plane_grid(40.0, 40.0, 2, 2));
    let sphere_mesh = meshes.add(uv_sphere(0.55, 32, 48));
    let small_sphere = meshes.add(uv_sphere(0.38, 28, 40));
    let cube_mesh = meshes.add(box_mesh(Vec3::splat(0.42)));
    let prism_mesh = meshes.add(prism(0.5, 1.15, 3));

    let mat_floor = scene.add_material(presets::concrete());
    let mat_gold = scene.add_material(presets::gold());
    let mat_glass = scene.add_material(presets::crown_glass());
    let mat_marble = scene.add_material(presets::marble());
    let mat_copper = scene.add_material(presets::copper());
    let mat_car = scene.add_material(presets::car_paint(Vec3::new(0.82, 0.04, 0.06)));
    let mat_light = scene.add_material(presets::emissive(Vec3::new(1.0, 0.94, 0.85), 16.0));

    let floor = scene.spawn("floor", Transform3D::IDENTITY);
    scene.attach_mesh(floor, floor_mesh, mat_floor);

    let mut world = PhysicsWorld::new(PhysicsConfig::default());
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

    let mut dynamic_entities = Vec::new();
    let mut add_dyn_sphere = |scene: &mut Scene3D,
                              world: &mut PhysicsWorld,
                              name: &str,
                              mesh: syngui::engine3d::scene::graph::MeshHandle,
                              mat_h: syngui::engine3d::scene::graph::MaterialHandle,
                              phys: syngui::engine3d::PhysicalMaterial,
                              radius: f64,
                              pos: DVec3,
                              vel: DVec3| {
        let eid = scene.spawn(name, Transform3D::from_position(pos));
        scene.attach_mesh(eid, mesh, mat_h);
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
        dynamic_entities.push((eid, pos, DQuat::IDENTITY, vel));
    };

    add_dyn_sphere(
        &mut scene,
        &mut world,
        "gold_ball",
        sphere_mesh,
        mat_gold,
        presets::gold().physical,
        0.55,
        DVec3::new(-1.4, 2.2, 0.1),
        DVec3::new(0.8, 0.0, 0.0),
    );
    add_dyn_sphere(
        &mut scene,
        &mut world,
        "glass_ball",
        sphere_mesh,
        mat_glass,
        presets::crown_glass().physical,
        0.55,
        DVec3::new(0.0, 1.5, 0.45),
        DVec3::new(0.0, 0.0, -0.3),
    );
    add_dyn_sphere(
        &mut scene,
        &mut world,
        "marble_ball",
        sphere_mesh,
        mat_marble,
        presets::marble().physical,
        0.55,
        DVec3::new(1.45, 2.8, -0.15),
        DVec3::new(-0.9, 0.0, 0.1),
    );
    add_dyn_sphere(
        &mut scene,
        &mut world,
        "copper_ball",
        small_sphere,
        mat_copper,
        presets::copper().physical,
        0.38,
        DVec3::new(-0.3, 3.6, -0.5),
        DVec3::new(0.4, 0.0, 0.4),
    );

    let c_pos = DVec3::new(-0.85, 1.4, -1.25);
    let c_rot = DQuat::from_axis_angle(DVec3::new(0.4, 1.0, 0.2), 0.7);
    let c_eid = scene.spawn("car_cube", Transform3D::from_position_rotation(c_pos, c_rot));
    scene.attach_mesh(c_eid, cube_mesh, mat_car);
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
    c_rb.angular_velocity = DVec3::new(1.5, 2.2, -0.8);
    world.add_body(c_rb);
    dynamic_entities.push((c_eid, c_pos, c_rot, DVec3::ZERO));

    let p_eid = scene.spawn(
        "glass_prism",
        Transform3D::from_position_rotation(
            DVec3::new(1.2, 0.58, -1.3),
            DQuat::from_axis_angle(DVec3::Y, 0.45),
        ),
    );
    scene.attach_mesh(p_eid, prism_mesh, mat_glass);

    let lamp = scene.spawn("key_lamp", Transform3D::from_position(DVec3::new(-2.4, 3.6, 1.8)));
    scene.attach_mesh(lamp, meshes.add(box_mesh(Vec3::new(0.65, 0.04, 0.65))), mat_light);
    scene.attach_light(
        lamp,
        Light3D {
            kind: LightKind::RectArea {
                width: 1.3,
                height: 1.3,
            },
            color: Vec3::new(1.0, 0.94, 0.85),
            intensity: 16.0,
            temperature_k: 5200.0,
        },
    );

    scene.camera.position = DVec3::new(0.25, 1.9, 4.9);
    scene.camera.target = DVec3::new(0.0, 0.7, -0.2);
    scene.camera.focal_length_mm = 38.0;
    scene.camera.f_stop = 2.8;
    scene.camera.focus_distance_m = 4.7;
    scene.camera.snapshot_previous();
    scene.sky.sun_direction = Vec3::new(0.55, 0.34, 0.76).normalize();
    scene.sky.sun_intensity = 24.0;
    scene.update_world_transforms();

    let fluid = FluidGrid3D::new(
        [20, 28, 20],
        Vec3::new(-0.9, 0.0, -2.9),
        Vec3::new(0.9, 2.6, -1.1),
    );

    let ctrl = SimController {
        world,
        fluid,
        paused: false,
        fire_enabled: true,
        dynamic_entities,
    };
    (scene, meshes, ctrl)
}

fn main() {
    let (scene, meshes, sim_ctrl) = build_demo_scene();
    let sim = Arc::new(Mutex::new(sim_ctrl));

    let quality = RenderQuality {
        mode: RenderMode::Realtime,
        spp_per_frame: 2,
        max_bounces: 6,
        adaptive_noise_threshold: 0.0,
        ..Default::default()
    };
    let vp_state = Arc::new(Mutex::new(Viewport3DState::new(scene, meshes, quality)));

    {
        let sim_tick = Arc::clone(&sim);
        vp_state.lock().unwrap().set_on_tick(move |scene, _meshes, dt| {
            let mut s = sim_tick.lock().unwrap();
            if !s.paused {
                s.world.step_frame(dt);
                s.world.sync_to_scene(scene);
                if s.fire_enabled {
                    s.fluid.inject_sphere(
                        Vec3::new(0.0, 0.35, -2.0),
                        0.36,
                        3.8,
                        2800.0,
                        Vec3::new(0.0, 2.2, 0.0),
                    );
                    s.fluid.step(dt.min(0.033) as f32, 8);
                    let (hdr, vox) = s.fluid.export_volume();
                    scene.set_volume(hdr, vox);
                }
            }
        });
    }

    let vp_ui = Arc::clone(&vp_state);
    let sim_ui = Arc::clone(&sim);

    App::new()
        .title("SynGui Engine3D — Реальная физика + GPU Path Tracing")
        .app_id("syngui-engine3d-showcase")
        .size(1280, 720)
        .with_styles_str(MSS)
        .run(move |_| {
            let paused_sig = use_signal(false);
            let cinema_sig = use_signal(false);
            let fire_sig = use_signal(true);

            let vp_pause = Arc::clone(&vp_ui);
            let sim_pause = Arc::clone(&sim_ui);
            let vp_reset = Arc::clone(&vp_ui);
            let sim_reset = Arc::clone(&sim_ui);
            let vp_mode = Arc::clone(&vp_ui);
            let sim_fire = Arc::clone(&sim_ui);
            let vp_fire = Arc::clone(&vp_ui);
            let vp_sun_low = Arc::clone(&vp_ui);
            let vp_sun_high = Arc::clone(&vp_ui);

            Box::new(
                Row::new()
                    .class("root")
                    .child(
                        Column::new()
                            .class("sidebar")
                            .child(Text::new("SynGui Engine3D").class("title"))
                            .child(
                                Text::new("ЛКМ — орбита • ПКМ — панорама • Колесо — зум")
                                    .class("subtitle"),
                            )
                            .child(
                                Button::new("Пауза / Старт физики")
                                    .class("btn-primary")
                                    .on_click(move || {
                                        let next = !paused_sig.get_untracked();
                                        paused_sig.set(next);
                                        if let Ok(mut s) = sim_pause.lock() {
                                            s.paused = next;
                                        }
                                        if let Ok(mut vp) = vp_pause.lock() {
                                            vp.quality.mode = if next {
                                                RenderMode::CinemaProgressive
                                            } else {
                                                RenderMode::Realtime
                                            };
                                            vp.quality.spp_per_frame = if next { 4 } else { 2 };
                                        }
                                    }),
                            )
                            .child(
                                Button::new("Сбросить тела")
                                    .class("btn")
                                    .on_click(move || {
                                        if let Ok(mut s) = sim_reset.lock() {
                                            let dyn_list = s.dynamic_entities.clone();
                                            for (idx, (_, pos, rot, vel)) in
                                                dyn_list.into_iter().enumerate()
                                            {
                                                if let Some(b) = s.world.bodies.get_mut(idx + 1) {
                                                    b.position = pos;
                                                    b.rotation = rot;
                                                    b.linear_velocity = vel;
                                                    b.angular_velocity = DVec3::new(0.8, 1.4, -0.5);
                                                    b.wake_up();
                                                }
                                            }
                                            if let Ok(mut vp) = vp_reset.lock() {
                                                s.world.sync_to_scene(&mut vp.scene);
                                            }
                                        }
                                    }),
                            )
                            .child(
                                Button::new("Режим: Кино / Реалтайм")
                                    .class("btn")
                                    .on_click(move || {
                                        let next = !cinema_sig.get_untracked();
                                        cinema_sig.set(next);
                                        if let Ok(mut vp) = vp_mode.lock() {
                                            vp.quality.mode = if next {
                                                RenderMode::CinemaProgressive
                                            } else {
                                                RenderMode::Realtime
                                            };
                                            vp.quality.spp_per_frame = if next { 4 } else { 2 };
                                            vp.quality.max_bounces = if next { 8 } else { 5 };
                                        }
                                    }),
                            )
                            .child(
                                Button::new("Пламя и дым (Навье–Стокс)")
                                    .class("btn")
                                    .on_click(move || {
                                        let next = !fire_sig.get_untracked();
                                        fire_sig.set(next);
                                        if let Ok(mut s) = sim_fire.lock() {
                                            s.fire_enabled = next;
                                            if !next {
                                                if let Ok(mut vp) = vp_fire.lock() {
                                                    vp.scene.set_volume(
                                                        syngui::engine3d::GpuVolumeHeader::default(),
                                                        vec![[0.0, 0.0]],
                                                    );
                                                }
                                            }
                                        }
                                    }),
                            )
                            .child(
                                Button::new("Закат (низкое солнце)")
                                    .class("btn")
                                    .on_click(move || {
                                        if let Ok(mut vp) = vp_sun_low.lock() {
                                            vp.scene.sky.sun_direction =
                                                Vec3::new(0.75, 0.11, 0.65).normalize();
                                            vp.scene.sky.sun_intensity = 28.0;
                                            vp.scene.bump_revision();
                                        }
                                    }),
                            )
                            .child(
                                Button::new("Полдень (высокое солнце)")
                                    .class("btn")
                                    .on_click(move || {
                                        if let Ok(mut vp) = vp_sun_high.lock() {
                                            vp.scene.sky.sun_direction =
                                                Vec3::new(0.45, 0.62, 0.64).normalize();
                                            vp.scene.sky.sun_intensity = 22.0;
                                            vp.scene.bump_revision();
                                        }
                                    }),
                            ),
                    )
                    .child(Viewport3D::new(Arc::clone(&vp_ui)).size(1030.0, 720.0)),
            )
        });
}
