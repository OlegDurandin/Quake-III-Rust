//! Vector operations used by native AAS traces and reachability. Clang on
//! arm64 contracts products within each C expression before rounding to f32.
use q3_shared::math::Vec3;

pub(super) trait AasVector {
    fn aas_dot(self, b: Vec3) -> f32;
    fn aas_cross(self, b: Vec3) -> Vec3;
    fn aas_length(self) -> f32;
    fn aas_normalize(&mut self) -> f32;
    fn aas_ma(self, scale: f32, b: Vec3) -> Vec3;
}
impl AasVector for Vec3 {
    /// `DotProduct`.
    fn aas_dot(self, b: Vec3) -> f32 {
        self[2].mul_add(b[2], self[0].mul_add(b[0], self[1] * b[1]))
    }
    /// `CrossProduct`.
    fn aas_cross(self, b: Vec3) -> Vec3 {
        Vec3(std::array::from_fn(|i| {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            self[j].mul_add(b[k], -(self[k] * b[j]))
        }))
    }
    /// `VectorLength` in the botlib translation units includes q_shared.h.
    fn aas_length(self) -> f32 {
        self.aas_dot(self).sqrt()
    }
    /// `VectorNormalize`.
    fn aas_normalize(&mut self) -> f32 {
        let length = self.aas_length();
        if length != 0.0 {
            *self *= 1.0 / length;
        }
        length
    }
    /// `VectorMA`.
    fn aas_ma(self, scale: f32, b: Vec3) -> Vec3 {
        Vec3(std::array::from_fn(|i| b[i].mul_add(scale, self[i])))
    }
}
