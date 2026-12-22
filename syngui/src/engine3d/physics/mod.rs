pub mod character;
pub mod cloth;
pub mod collision;
pub mod fem;
pub mod fields;
pub mod fluid_grid;
pub mod joints;
pub mod mpm;
pub mod raycast;
pub mod rigid;
pub mod shallow_water;
pub mod solver;
pub mod world;

pub use character::{CharacterCapsule, CharacterConfig, StaticColliderBox};
pub use collision::{ContactManifold, ContactPoint};
pub use fields::{AerodynamicsConfig, BuoyancyFluid, ForceField, GravityMode};
pub use joints::{Joint3D, JointKind};
pub use raycast::{
    ray_intersect_aabb_slab, ray_intersect_capsule, raycast_penetrating, ActorHit, HitZone,
    HitboxCapsule, PenetratingRayResult, WorldHit,
};
pub use rigid::{BodyHandle, BodyType, ColliderShape, RigidBody};
pub use world::{PhysicsConfig, PhysicsStats, PhysicsWorld};
