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

pub use animation::{
    apply_skinning_to_mesh, solve_fabrik_ik, ActiveRagdollDrive, AnimationClip, AnimationPlayer,
    Bone, BoneChannel, GpuSkinVertexIn, GpuSkinnedMesh, GpuSkinningPipeline, QuatKeyframe,
    Skeleton, SkinWeight, VecKeyframe,
};
pub use camera::{Camera3D, FlyController, OrbitController, SplineTrack};
pub use geometry::{
    decimate_watertight, decimate_with_options, decimate_with_report, DecimateOptions,
    DecimateReport, DecimateStageStats, Mesh3D, MeshLibrary, TetMesh, Vertex3D,
};
pub use materials::{Material3D, OpticalMaterial, PhysicalMaterial, Texture3D, TextureFormat3D};
pub use render::gpu_scene::bc_compress::{bc_mip_level_bytes, bc_mipchain_bytes, GpuBcCompressor};
pub use math::{DMat3, DQuat, DVec3, Mat3, Mat4, Quat, Ray, Vec2, Vec3, Vec4};
pub use physics::cloth::ClothSim;
pub use physics::fem::FemSoftBody;
pub use physics::fluid_grid::{FluidGrid3D, GpuFluidConfig, GpuFluidSolver};
pub use physics::mpm::{MpmMaterialKind, MpmSim};
pub use physics::shallow_water::ShallowWaterSim;
pub use physics::{
    ray_intersect_aabb_slab, ray_intersect_capsule, raycast_penetrating, ActorHit,
    AerodynamicsConfig, BodyHandle, BodyType, BuoyancyFluid, CharacterCapsule, CharacterConfig,
    ColliderShape, ForceField, GravityMode, HitZone, HitboxCapsule, Joint3D, JointKind,
    PenetratingRayResult, PhysicsConfig, PhysicsStats, PhysicsWorld, RigidBody, StaticColliderBox,
    WorldHit,
};
pub use post::{PostProcessConfig, ToneMapMode};
pub use render::{
    Decal3D, DecalKind, DenoiserConfig, Dlss5Config, Engine3dRenderer, GpuDecal, GpuParticle,
    GpuParticleSystem, GpuVolumeHeader, ParticleSpawn, RenderMode, RenderQuality, ResolvedUpscaler,
    ShadingMode, UpscalerMode,
};
pub use scene::{EntityId, Light3D, LightKind, Scene3D, SkyConfig, Transform3D};
pub use video_export::{CinemaExporter, VideoExportConfig};
pub use widget::{pick_entity, pick_entity_cached, PickHit, Viewport3D, Viewport3DState, ViewportTelemetry};
