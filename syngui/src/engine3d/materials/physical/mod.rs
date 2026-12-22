#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalMaterial {
    pub density: f64,
    pub youngs_modulus: f64,
    pub poissons_ratio: f64,
    pub yield_stress: f64,
    pub fracture_stress: f64,
    pub static_friction: f64,
    pub kinetic_friction: f64,
    pub rolling_friction: f64,
    pub restitution: f64,
    pub linear_damping: f64,
    pub angular_damping: f64,
}

impl Default for PhysicalMaterial {
    fn default() -> Self {
        Self {
            density: 1200.0,
            youngs_modulus: 2.0e9,
            poissons_ratio: 0.35,
            yield_stress: 4.0e7,
            fracture_stress: 6.0e7,
            static_friction: 0.55,
            kinetic_friction: 0.45,
            rolling_friction: 0.01,
            restitution: 0.35,
            linear_damping: 0.005,
            angular_damping: 0.005,
        }
    }
}

impl PhysicalMaterial {
    pub fn lame_mu(&self) -> f64 {
        self.youngs_modulus / (2.0 * (1.0 + self.poissons_ratio))
    }

    pub fn lame_lambda(&self) -> f64 {
        let nu = self.poissons_ratio.clamp(-0.99, 0.495);
        (self.youngs_modulus * nu) / ((1.0 + nu) * (1.0 - 2.0 * nu))
    }

    pub fn bulk_modulus(&self) -> f64 {
        let nu = self.poissons_ratio.clamp(-0.99, 0.495);
        self.youngs_modulus / (3.0 * (1.0 - 2.0 * nu))
    }
}
