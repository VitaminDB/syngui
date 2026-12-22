pub mod animation;
pub mod assets;
pub mod camera;
pub mod geometry;
pub mod materials;
pub mod math;
pub mod physics;
pub mod post;
pub mod render;
pub mod scene;
pub mod video_export;
pub mod widget;

pub use animation::{apply_skinning_to_mesh, solve_fabrik_ik, ActiveRagdollDrive, Bone, Skeleton, SkinWeight};
pub use camera::{Camera3D, FlyController, OrbitController, SplineTrack};
pub use geometry::{Mesh3D, MeshLibrary, TetMesh, Vertex3D};
pub use materials::{Material3D, OpticalMaterial, PhysicalMaterial, Texture3D};
pub use math::{DMat3, DQuat, DVec3, Mat3, Mat4, Quat, Ray, Vec2, Vec3, Vec4};
pub use physics::cloth::ClothSim;
pub use physics::fem::FemSoftBody;
pub use physics::fluid_grid::{FluidGrid3D, GpuFluidConfig, GpuFluidSolver};
pub use physics::mpm::{MpmMaterialKind, MpmSim};
pub use physics::shallow_water::ShallowWaterSim;
pub use physics::{
    AerodynamicsConfig, BodyHandle, BodyType, BuoyancyFluid, ColliderShape, ForceField,
    GravityMode, Joint3D, JointKind, PhysicsConfig, PhysicsStats, PhysicsWorld, RigidBody,
};
pub use post::{PostProcessConfig, ToneMapMode};
pub use render::{DenoiserConfig, Engine3dRenderer, GpuVolumeHeader, RenderMode, RenderQuality};
pub use scene::{EntityId, Light3D, LightKind, Scene3D, SkyConfig, Transform3D};
pub use video_export::{CinemaExporter, VideoExportConfig};
pub use widget::{pick_entity, pick_entity_cached, PickHit, Viewport3D, Viewport3DState, ViewportTelemetry};
