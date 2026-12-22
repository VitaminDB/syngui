use super::{Material3D, OpticalMaterial, PhysicalMaterial};
use crate::engine3d::math::Vec3;

pub fn gold() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(1.0, 0.78, 0.34),
            metallic: 1.0,
            roughness: 0.14,
            conductor_eta: Vec3::new(0.143, 0.374, 1.442),
            conductor_k: Vec3::new(3.983, 2.386, 1.603),
            use_conductor_nk: true,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 19300.0,
            youngs_modulus: 79.0e9,
            poissons_ratio: 0.44,
            yield_stress: 2.05e8,
            fracture_stress: 2.2e8,
            static_friction: 0.49,
            kinetic_friction: 0.38,
            restitution: 0.32,
            ..Default::default()
        },
    }
}

pub fn copper() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.96, 0.64, 0.54),
            metallic: 1.0,
            roughness: 0.2,
            conductor_eta: Vec3::new(0.200, 0.924, 1.102),
            conductor_k: Vec3::new(3.913, 2.453, 2.142),
            use_conductor_nk: true,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 8960.0,
            youngs_modulus: 117.0e9,
            poissons_ratio: 0.34,
            yield_stress: 7.0e7,
            fracture_stress: 2.2e8,
            static_friction: 0.53,
            kinetic_friction: 0.36,
            restitution: 0.42,
            ..Default::default()
        },
    }
}

pub fn brushed_steel() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.77, 0.78, 0.80),
            metallic: 1.0,
            roughness: 0.24,
            anisotropy: 0.45,
            conductor_eta: Vec3::new(2.76, 2.54, 2.27),
            conductor_k: Vec3::new(3.79, 3.43, 3.10),
            use_conductor_nk: true,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 7850.0,
            youngs_modulus: 205.0e9,
            poissons_ratio: 0.29,
            yield_stress: 2.5e8,
            fracture_stress: 4.5e8,
            static_friction: 0.74,
            kinetic_friction: 0.57,
            restitution: 0.58,
            ..Default::default()
        },
    }
}

pub fn crown_glass() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.99, 1.0, 0.99),
            metallic: 0.0,
            roughness: 0.008,
            ior: 1.52,
            transmission: 1.0,
            dispersion_abbe: 58.5,
            absorption_sigma: Vec3::new(0.12, 0.03, 0.06),
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 2520.0,
            youngs_modulus: 70.0e9,
            poissons_ratio: 0.22,
            yield_stress: 5.0e7,
            fracture_stress: 5.0e7,
            static_friction: 0.94,
            kinetic_friction: 0.40,
            restitution: 0.65,
            ..Default::default()
        },
    }
}

pub fn diamond() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::ONE,
            metallic: 0.0,
            roughness: 0.004,
            ior: 2.417,
            transmission: 1.0,
            dispersion_abbe: 55.3,
            absorption_sigma: Vec3::new(0.01, 0.01, 0.01),
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 3515.0,
            youngs_modulus: 1050.0e9,
            poissons_ratio: 0.20,
            yield_stress: 2.8e9,
            fracture_stress: 2.8e9,
            static_friction: 0.1,
            kinetic_friction: 0.08,
            restitution: 0.78,
            ..Default::default()
        },
    }
}

pub fn water() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::ONE,
            metallic: 0.0,
            roughness: 0.006,
            ior: 1.333,
            transmission: 1.0,
            dispersion_abbe: 55.7,
            absorption_sigma: Vec3::new(0.42, 0.08, 0.02),
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 998.2,
            youngs_modulus: 2.15e9,
            poissons_ratio: 0.49,
            yield_stress: 0.0,
            fracture_stress: 0.0,
            static_friction: 0.02,
            kinetic_friction: 0.01,
            restitution: 0.05,
            ..Default::default()
        },
    }
}

pub fn marble() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.88, 0.86, 0.82),
            metallic: 0.0,
            roughness: 0.18,
            ior: 1.486,
            subsurface_weight: 0.65,
            subsurface_radius: Vec3::new(0.022, 0.018, 0.014),
            clearcoat_weight: 0.35,
            clearcoat_roughness: 0.06,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 2710.0,
            youngs_modulus: 55.0e9,
            poissons_ratio: 0.25,
            yield_stress: 7.0e7,
            fracture_stress: 1.2e7,
            static_friction: 0.65,
            kinetic_friction: 0.50,
            restitution: 0.45,
            ..Default::default()
        },
    }
}

pub fn rubber(color: Vec3) -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: color,
            metallic: 0.0,
            roughness: 0.62,
            ior: 1.52,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 1150.0,
            youngs_modulus: 5.0e6,
            poissons_ratio: 0.47,
            yield_stress: 1.5e7,
            fracture_stress: 2.5e7,
            static_friction: 1.05,
            kinetic_friction: 0.85,
            restitution: 0.82,
            ..Default::default()
        },
    }
}

pub fn oak_wood() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.36, 0.22, 0.12),
            metallic: 0.0,
            roughness: 0.55,
            ior: 1.53,
            clearcoat_weight: 0.15,
            clearcoat_roughness: 0.25,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 740.0,
            youngs_modulus: 11.0e9,
            poissons_ratio: 0.35,
            yield_stress: 4.5e7,
            fracture_stress: 6.5e7,
            static_friction: 0.52,
            kinetic_friction: 0.38,
            restitution: 0.40,
            ..Default::default()
        },
    }
}

pub fn concrete() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::new(0.45, 0.44, 0.42),
            metallic: 0.0,
            roughness: 0.86,
            ior: 1.50,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 2400.0,
            youngs_modulus: 30.0e9,
            poissons_ratio: 0.20,
            yield_stress: 3.0e7,
            fracture_stress: 4.0e6,
            static_friction: 0.80,
            kinetic_friction: 0.65,
            restitution: 0.20,
            ..Default::default()
        },
    }
}

pub fn velvet(color: Vec3) -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: color,
            metallic: 0.0,
            roughness: 0.82,
            sheen_weight: 0.95,
            sheen_color: color * 1.35 + Vec3::splat(0.12),
            sheen_roughness: 0.35,
            ..Default::default()
        },
        physical: PhysicalMaterial {
            density: 320.0,
            youngs_modulus: 1.2e6,
            poissons_ratio: 0.30,
            static_friction: 0.72,
            kinetic_friction: 0.60,
            restitution: 0.08,
            ..Default::default()
        },
    }
}

pub fn car_paint(color: Vec3) -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: color,
            metallic: 0.35,
            roughness: 0.28,
            clearcoat_weight: 1.0,
            clearcoat_roughness: 0.03,
            clearcoat_ior: 1.54,
            ..Default::default()
        },
        physical: brushed_steel().physical,
    }
}

pub fn soap_bubble() -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::ONE,
            metallic: 0.0,
            roughness: 0.005,
            ior: 1.33,
            transmission: 0.98,
            thin_film_weight: 1.0,
            thin_film_thickness_nm: 520.0,
            thin_film_ior: 1.38,
            ..Default::default()
        },
        physical: water().physical,
    }
}

pub fn emissive(color: Vec3, strength: f32) -> Material3D {
    Material3D {
        optical: OpticalMaterial {
            base_color: Vec3::ZERO,
            roughness: 1.0,
            emission_color: color,
            emission_strength: strength,
            ..Default::default()
        },
        physical: PhysicalMaterial::default(),
    }
}
