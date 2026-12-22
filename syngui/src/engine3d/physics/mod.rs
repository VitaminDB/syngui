pub mod cloth;
pub mod collision;
pub mod fem;
pub mod fields;
pub mod fluid_grid;
pub mod joints;
pub mod mpm;
pub mod rigid;
pub mod shallow_water;
pub mod solver;
pub mod world;

pub use collision::{ContactManifold, ContactPoint};
pub use fields::{AerodynamicsConfig, BuoyancyFluid, ForceField, GravityMode};
pub use joints::{Joint3D, JointKind};
pub use rigid::{BodyHandle, BodyType, ColliderShape, RigidBody};
pub use world::{PhysicsConfig, PhysicsStats, PhysicsWorld};
