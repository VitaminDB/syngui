mod scenes;

use scenes::{build_scene, DemoSceneKind};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use syngui::engine3d::{
    RenderMode, RenderQuality, ToneMapMode, Vec3, Viewport3D, Viewport3DState,
};
use syngui::prelude::*;

const MSS: &str = r#"
:root { --bg: #0f1218; --panel: #161b24; --card: #1d2330; --fg: #eef2f8; --muted: #8f9bb0; --accent: #4e8dff; --ok: #3cd070; --border: #2a3345; }
.root { background: var(--bg); }
.sidebar { width: 300px; background: var(--panel); padding: 14px; gap: 9px; border-right: 1px solid var(--border); }
.title { font-size: 16px; font-weight: 700; color: var(--fg); }
.section { font-size: 11px; font-weight: 700; color: var(--muted); }
.telemetry { background: var(--card); border: 1px solid var(--border); border-radius: 8px; padding: 10px; gap: 4px; }
.gpu-name { font-size: 11px; font-weight: 600; color: var(--ok); }
.stat-line { font-size: 11px; color: var(--fg); }
.hint { font-size: 11px; color: var(--muted); }
.btn { background: #232a3a; color: var(--fg); padding: 6px 10px; border-radius: 6px; border: 1px solid var(--border); font-size: 12px; }
.btn:hover { background: #2f3950; }
.btn-on { background: #224433; color: #b8ffd2; padding: 6px 10px; border-radius: 6px; border: 1px solid #357552; font-size: 12px; }
.btn-on:hover { background: #2b5942; }
.btn-primary { background: var(--accent); color: #ffffff; padding: 7px 10px; border-radius: 6px; font-size: 12px; font-weight: 600; }
.row-gap { gap: 6px; }
"#;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let initial_kind = args
        .windows(2)
        .find(|w| w[0] == "--scene")
        .map(|w| match w[1].as_str() {
            "water" | "2" => DemoSceneKind::MpmWaterTank,
            "fem" | "cloth" | "3" => DemoSceneKind::FemSoftAndCloth,
            "fracture" | "4" => DemoSceneKind::FractureAndDzhanibekov,
            "archimedes" | "5" => DemoSceneKind::ArchimedesAndPendulum,
            _ => DemoSceneKind::OpticsAndFire,
        })
        .unwrap_or(DemoSceneKind::OpticsAndFire);
    let (scene, meshes, active_sim) = build_scene(initial_kind);
    let sim = Arc::new(Mutex::new(active_sim));

    let quality = RenderQuality {
        mode: RenderMode::Realtime,
        spp_per_frame: 1,
        max_bounces: 14,
        adaptive_noise_threshold: 0.0,
        temporal_anti_flicker: true,
        temporal_blend_alpha: 0.35,
        lock_noise_seed: false,
        post: syngui::engine3d::PostProcessConfig {
            bloom_strength: 0.04,
            chromatic_aberration: 0.0,
            vignette_strength: 0.0,
            sensor_noise: 0.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let vp_state = Arc::new(Mutex::new(Viewport3DState::new(scene, meshes, quality)));

    {
        let sim_tick = Arc::clone(&sim);
        vp_state.lock().unwrap().set_on_tick(move |scene, meshes, dt| {
            if let Ok(mut s) = sim_tick.lock() {
                s.step(scene, meshes, dt);
            }
        });
    }

    let vp_ui = Arc::clone(&vp_state);
    let sim_ui = Arc::clone(&sim);

    App::new()
        .title("SynGui Engine3D Studio — GPU Path Tracing + Реальная физика")
        .app_id("syngui-engine3d-studio")
        .size(1440, 820)
        .gpu_power(GpuPowerPreference::HighPerformance)
        .vsync(false)
        .with_styles_str(MSS)
        .run(move |_| {
            let gpu_sig = use_signal(String::from("Инициализация GPU..."));
            let stats_sig = use_signal(String::from("FPS: -- | SPP: 0 | Треуг: 0"));
            let scene_sig = use_signal(initial_kind);
            let paused_sig = use_signal(false);
            let cinema_sig = use_signal(false);
            let shot_sig = use_signal(String::new());

            let temporal_sig = use_signal(true);
            let lock_seed_sig = use_signal(false);
            let denoiser_sig = use_signal(true);
            let dof_sig = use_signal(false);
            let mblur_sig = use_signal(false);
            let bloom_sig = use_signal(true);
            let ca_sig = use_signal(false);
            let vig_sig = use_signal(false);
            let noise_sig = use_signal(false);

            {
                let vp_poll = Arc::clone(&vp_ui);
                std::thread::spawn(move || loop {
                    std::thread::sleep(Duration::from_millis(250));
                    let tel = vp_poll.lock().ok().map(|v| v.telemetry.clone());
                    if let Some(t) = tel {
                        syngui::async_runtime::run_on_main_thread(move || {
                            if !t.adapter_name.is_empty() {
                                gpu_sig.set(t.adapter_name);
                            }
                            let mode_txt = if t.spp_accumulated == 0 {
                                "RT (0 шума)".to_string()
                            } else {
                                format!("Кино PT | SPP: {}", t.spp_accumulated)
                            };
                            stats_sig.set(format!(
                                "FPS: {:.1} ({:.1} мс) | {} | {}×{} | △{}",
                                t.fps,
                                t.frame_ms,
                                mode_txt,
                                t.resolution.0,
                                t.resolution.1,
                                t.triangles
                            ));
                        });
                    }
                });
            }

            let sync_camera_fx = move |vp: &mut Viewport3DState| {
                vp.scene.camera.dof_enabled = dof_sig.get_untracked();
                vp.scene.camera.motion_blur_enabled = mblur_sig.get_untracked();
            };

            let load_scene_btn = |kind: DemoSceneKind| {
                let vp_c = Arc::clone(&vp_ui);
                let sim_c = Arc::clone(&sim_ui);
                Button::new(kind.title()).class("btn").on_click(move || {
                    let (new_scene, new_meshes, new_sim) = build_scene(kind);
                    if let Ok(mut s) = sim_c.lock() {
                        *s = new_sim;
                    }
                    if let Ok(mut vp) = vp_c.lock() {
                        vp.replace_scene(new_scene, new_meshes);
                        sync_camera_fx(&mut vp);
                        vp.quality.mode = if cinema_sig.get_untracked() {
                            RenderMode::CinemaProgressive
                        } else {
                            RenderMode::Realtime
                        };
                    }
                    paused_sig.set(false);
                    scene_sig.set(kind);
                })
            };

            let toggle_btn = |label: &'static str,
                              sig: RwSignal<bool>,
                              on_apply: Arc<dyn Fn(bool) + Send + Sync>| {
                Reactive::new(move || {
                    let on = sig.get();
                    let text = format!("{label}: {}", if on { "ВКЛ" } else { "ВЫКЛ" });
                    let cls = if on { "btn-on" } else { "btn" };
                    let cb = Arc::clone(&on_apply);
                    vec![Box::new(Button::new(text).class(cls).on_click(move || {
                        let next = !sig.get_untracked();
                        sig.set(next);
                        cb(next);
                    }))]
                })
            };

            let vp_pause = Arc::clone(&vp_ui);
            let sim_pause = Arc::clone(&sim_ui);
            let vp_reset = Arc::clone(&vp_ui);
            let sim_reset = Arc::clone(&sim_ui);
            let vp_mode = Arc::clone(&vp_ui);
            let vp_sun_noon = Arc::clone(&vp_ui);
            let vp_sun_sunset = Arc::clone(&vp_ui);
            let vp_sun_night = Arc::clone(&vp_ui);
            let vp_f14 = Arc::clone(&vp_ui);
            let vp_f8 = Arc::clone(&vp_ui);
            let vp_tm = Arc::clone(&vp_ui);
            let vp_shot = Arc::clone(&vp_ui);
            let vp_clean = Arc::clone(&vp_ui);

            let vp_t = Arc::clone(&vp_ui);
            let vp_ls = Arc::clone(&vp_ui);
            let vp_dn = Arc::clone(&vp_ui);
            let vp_dof = Arc::clone(&vp_ui);
            let vp_mb = Arc::clone(&vp_ui);
            let vp_bl = Arc::clone(&vp_ui);
            let vp_ca = Arc::clone(&vp_ui);
            let vp_vg = Arc::clone(&vp_ui);
            let vp_ns = Arc::clone(&vp_ui);

            let sidebar = ScrollView::new().child(
                Column::new()
                    .class("sidebar")
                    .child(Text::new("SynGui Engine3D Studio").class("title"))
                    .child(
                        Column::new()
                            .class("telemetry")
                            .child(Reactive::new(move || {
                                vec![Box::new(Text::new(gpu_sig.get()).class("gpu-name"))]
                            }))
                            .child(Reactive::new(move || {
                                vec![Box::new(Text::new(stats_sig.get()).class("stat-line"))]
                            }))
                            .child(
                                Text::new("ЛКМ: орбита • ПКМ: панорама • Колесо: зум")
                                    .class("hint"),
                            ),
                    )
                    .child(Text::new("СЦЕНЫ ФИЗИКИ И ОПТИКИ").class("section"))
                    .child(load_scene_btn(DemoSceneKind::OpticsAndFire))
                    .child(load_scene_btn(DemoSceneKind::MpmWaterTank))
                    .child(load_scene_btn(DemoSceneKind::FemSoftAndCloth))
                    .child(load_scene_btn(DemoSceneKind::FractureAndDzhanibekov))
                    .child(load_scene_btn(DemoSceneKind::ArchimedesAndPendulum))
                    .child(Text::new("СИМУЛЯЦИЯ И РЕНДЕР").class("section"))
                    .child(
                        Row::new()
                            .class("row-gap")
                            .child(Reactive::new(move || {
                                let paused = paused_sig.get();
                                let label = if paused {
                                    "Старт физики"
                                } else {
                                    "Пауза физики"
                                };
                                let vp_p = Arc::clone(&vp_pause);
                                let sim_p = Arc::clone(&sim_pause);
                                vec![Box::new(Button::new(label).class("btn-primary").on_click(
                                    move || {
                                        let next = !paused_sig.get_untracked();
                                        paused_sig.set(next);
                                        if let Ok(mut s) = sim_p.lock() {
                                            s.paused = next;
                                        }
                                        if let Ok(mut vp) = vp_p.lock() {
                                            vp.gpu_fluid_paused = next;
                                        }
                                    },
                                ))]
                            }))
                            .child(Button::new("Сброс").class("btn").on_click(move || {
                                let k = scene_sig.get_untracked();
                                let (ns, nm, nsim) = build_scene(k);
                                if let Ok(mut s) = sim_reset.lock() {
                                    *s = nsim;
                                }
                                if let Ok(mut vp) = vp_reset.lock() {
                                    vp.replace_scene(ns, nm);
                                    sync_camera_fx(&mut vp);
                                }
                                paused_sig.set(false);
                            })),
                    )
                    .child(Reactive::new(move || {
                        let is_cinema = cinema_sig.get();
                        let label = if is_cinema {
                            "Режим: Кино Path Tracing (нажми -> RT)"
                        } else {
                            "Режим: Реалтайм RT 0 шума (нажми -> Кино)"
                        };
                        let cls = if is_cinema { "btn" } else { "btn-on" };
                        let vp_m = Arc::clone(&vp_mode);
                        vec![Box::new(Button::new(label).class(cls).on_click(move || {
                            let next = !cinema_sig.get_untracked();
                            cinema_sig.set(next);
                            if let Ok(mut vp) = vp_m.lock() {
                                vp.quality.mode = if next {
                                    RenderMode::CinemaProgressive
                                } else {
                                    RenderMode::Realtime
                                };
                                vp.quality.spp_per_frame = if next { 4 } else { 1 };
                                vp.quality.max_bounces = if next { 8 } else { 5 };
                            }
                        }))]
                    }))
                    .child(Text::new("АНТИ-МЕРЦАНИЕ И ЭФФЕКТЫ").class("section"))
                    .child(
                        Button::new("Чистая картинка (RT 0 шума, без эффектов)")
                            .class("btn-primary")
                            .on_click(move || {
                                cinema_sig.set(false);
                                temporal_sig.set(false);
                                lock_seed_sig.set(false);
                                denoiser_sig.set(false);
                                dof_sig.set(false);
                                mblur_sig.set(false);
                                bloom_sig.set(false);
                                ca_sig.set(false);
                                vig_sig.set(false);
                                noise_sig.set(false);
                                if let Ok(mut vp) = vp_clean.lock() {
                                    vp.quality.mode = RenderMode::Realtime;
                                    vp.quality.spp_per_frame = 1;
                                    vp.quality.max_bounces = 5;
                                    vp.quality.temporal_anti_flicker = false;
                                    vp.quality.lock_noise_seed = false;
                                    vp.quality.denoiser.enabled = false;
                                    vp.scene.camera.dof_enabled = false;
                                    vp.scene.camera.motion_blur_enabled = false;
                                    vp.quality.post.bloom_strength = 0.0;
                                    vp.quality.post.chromatic_aberration = 0.0;
                                    vp.quality.post.vignette_strength = 0.0;
                                    vp.quality.post.sensor_noise = 0.0;
                                    vp.scene.bump_revision();
                                }
                            }),
                    )
                    .child(toggle_btn(
                        "Анти-мерцание (SVGF)",
                        temporal_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_t.lock() {
                                vp.quality.temporal_anti_flicker = on;
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Фикс. шум (0 мерцания)",
                        lock_seed_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_ls.lock() {
                                vp.quality.lock_noise_seed = on;
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Денойзер (A-Trous)",
                        denoiser_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_dn.lock() {
                                vp.quality.denoiser.enabled = on;
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "DoF / Боке",
                        dof_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_dof.lock() {
                                vp.scene.camera.dof_enabled = on;
                                vp.scene.bump_revision();
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Motion Blur (3D)",
                        mblur_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_mb.lock() {
                                vp.scene.camera.motion_blur_enabled = on;
                                vp.scene.bump_revision();
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Bloom (ореол)",
                        bloom_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_bl.lock() {
                                vp.quality.post.bloom_strength = if on { 0.06 } else { 0.0 };
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Хроматическая аберрация",
                        ca_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_ca.lock() {
                                vp.quality.post.chromatic_aberration = if on { 0.0015 } else { 0.0 };
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Виньетирование",
                        vig_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_vg.lock() {
                                vp.quality.post.vignette_strength = if on { 0.22 } else { 0.0 };
                            }
                        }),
                    ))
                    .child(toggle_btn(
                        "Шум сенсора",
                        noise_sig,
                        Arc::new(move |on| {
                            if let Ok(mut vp) = vp_ns.lock() {
                                vp.quality.post.sensor_noise = if on { 0.04 } else { 0.0 };
                            }
                        }),
                    ))
                    .child(Text::new("СВЕТ И КАМЕРА").class("section"))
                    .child(
                        Row::new()
                            .class("row-gap")
                            .child(Button::new("Полдень").class("btn").on_click(move || {
                                if let Ok(mut vp) = vp_sun_noon.lock() {
                                    vp.scene.sky.enabled = true;
                                    vp.scene.sky.sun_direction =
                                        Vec3::new(0.45, 0.62, 0.64).normalize();
                                    vp.scene.sky.sun_intensity = 24.0;
                                    vp.scene.bump_revision();
                                }
                            }))
                            .child(Button::new("Закат").class("btn").on_click(move || {
                                if let Ok(mut vp) = vp_sun_sunset.lock() {
                                    vp.scene.sky.enabled = true;
                                    vp.scene.sky.sun_direction =
                                        Vec3::new(0.76, 0.10, 0.64).normalize();
                                    vp.scene.sky.sun_intensity = 30.0;
                                    vp.scene.bump_revision();
                                }
                            }))
                            .child(Button::new("Ночь").class("btn").on_click(move || {
                                if let Ok(mut vp) = vp_sun_night.lock() {
                                    vp.scene.sky.enabled = false;
                                    vp.scene.ambient_color = Vec3::new(0.015, 0.022, 0.04);
                                    vp.scene.bump_revision();
                                }
                            })),
                    )
                    .child(
                        Row::new()
                            .class("row-gap")
                            .child(Button::new("f/1.4 Боке").class("btn").on_click(move || {
                                dof_sig.set(true);
                                if let Ok(mut vp) = vp_f14.lock() {
                                    vp.scene.camera.f_stop = 1.4;
                                    vp.scene.camera.dof_enabled = true;
                                    vp.scene.bump_revision();
                                }
                            }))
                            .child(Button::new("f/8 Резко").class("btn").on_click(move || {
                                if let Ok(mut vp) = vp_f8.lock() {
                                    vp.scene.camera.f_stop = 8.0;
                                    vp.scene.bump_revision();
                                }
                            }))
                            .child(Button::new("AgX / ACES").class("btn").on_click(move || {
                                if let Ok(mut vp) = vp_tm.lock() {
                                    vp.quality.post.tonemap = match vp.quality.post.tonemap {
                                        ToneMapMode::AgX => ToneMapMode::Aces,
                                        _ => ToneMapMode::AgX,
                                    };
                                }
                            })),
                    )
                    .child(
                        Button::new("Снимок кадра -> /tmp/engine3d_studio.png")
                            .class("btn-primary")
                            .on_click(move || {
                                let p = "/tmp/engine3d_studio.png";
                                if let Ok(mut vp) = vp_shot.lock() {
                                    vp.request_snapshot(p);
                                }
                                shot_sig.set(format!("Сохранено: {p}"));
                            }),
                    )
                    .child(Reactive::new(move || {
                        let txt = shot_sig.get();
                        if txt.is_empty() {
                            vec![]
                        } else {
                            vec![Box::new(Text::new(txt).class("gpu-name"))]
                        }
                    })),
            );

            Box::new(
                Row::new()
                    .class("root")
                    .child(sidebar)
                    .child(Viewport3D::new(Arc::clone(&vp_ui)).size(1140.0, 820.0)),
            )
        });
}
