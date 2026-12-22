pub mod aquarium;
pub mod presets;

use aquarium::{build_aquarium_scene, AquariumSim};
use presets::{
    build_archimedes_and_pendulum, build_fem_and_cloth, build_fracture_and_dzhanibekov,
    build_optics_and_fire,
};
use syngui::engine3d::math::DVec3;
use syngui::engine3d::scene::graph::MeshHandle;
use syngui::engine3d::{ClothSim, FemSoftBody, GravityMode, MeshLibrary, PhysicsWorld, Scene3D};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoSceneKind {
    OpticsAndFire,
    MpmWaterTank,
    FemSoftAndCloth,
    FractureAndDzhanibekov,
    ArchimedesAndPendulum,
}

impl DemoSceneKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::OpticsAndFire => "1. Оптика, твёрдые тела и GPU-огонь",
            Self::MpmWaterTank => "2. Аквариум: вода, волны и оптика",
            Self::FemSoftAndCloth => "3. Мягкие тела FEM и ткань на ветру",
            Self::FractureAndDzhanibekov => "4. Разрушение Вороного и Джанибеков",
            Self::ArchimedesAndPendulum => "5. Плавучесть Архимеда и маятник",
        }
    }
}

pub struct ActiveSimulation {
    pub world: PhysicsWorld,
    pub fem_bodies: Vec<(FemSoftBody, MeshHandle)>,
    pub cloth: Option<(ClothSim, MeshHandle, Vec<(DVec3, f64)>)>,
    pub aquarium: Option<AquariumSim>,
    pub paused: bool,
    pub wind_strength: f64,
    pub sim_elapsed: f64,
}

impl ActiveSimulation {
    pub fn step(&mut self, scene: &mut Scene3D, meshes: &mut MeshLibrary, dt: f64) {
        if self.paused {
            return;
        }
        self.sim_elapsed += dt;
        self.world.step_frame(dt);
        self.world.sync_to_scene(scene);

        let g = match self.world.config.gravity {
            GravityMode::Uniform(v) => v,
            _ => DVec3::ZERO,
        };

        for (fem, mh) in &mut self.fem_bodies {
            fem.step(dt.min(0.025), g, 0.0, 10);
            if let Some(m) = meshes.get_mut(*mh) {
                fem.update_mesh(m);
            }
            scene.bump_revision();
        }

        if let Some((cloth, mh, spheres)) = &mut self.cloth {
            let gust = (self.sim_elapsed * 2.3).sin() * 0.4 + 1.0;
            let wind = DVec3::new(self.wind_strength * 0.4, 0.6, self.wind_strength * gust);
            cloth.step(dt.min(0.025), g, wind, 0.01, spheres, 4);
            if let Some(m) = meshes.get_mut(*mh) {
                cloth.update_mesh(m);
            }
            scene.bump_revision();
        }

        if let Some(aq) = &mut self.aquarium {
            aq.step(&self.world, scene, meshes, dt, self.sim_elapsed);
        }
    }
}

pub fn build_scene(kind: DemoSceneKind) -> (Scene3D, MeshLibrary, ActiveSimulation) {
    match kind {
        DemoSceneKind::OpticsAndFire => build_optics_and_fire(),
        DemoSceneKind::MpmWaterTank => {
            let (scene, meshes, world, aq) = build_aquarium_scene();
            (
                scene,
                meshes,
                ActiveSimulation {
                    world,
                    fem_bodies: Vec::new(),
                    cloth: None,
                    aquarium: Some(aq),
                    paused: false,
                    wind_strength: 0.0,
                    sim_elapsed: 0.0,
                },
            )
        }
        DemoSceneKind::FemSoftAndCloth => build_fem_and_cloth(),
        DemoSceneKind::FractureAndDzhanibekov => build_fracture_and_dzhanibekov(),
        DemoSceneKind::ArchimedesAndPendulum => build_archimedes_and_pendulum(),
    }
}
