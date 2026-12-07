use q3_shared::math::Vec3;

/// `vectoangles` (q_math.c). The QVM atan2 trap computes in double precision
/// and returns a float. On macOS arm64, atan2f(0, -1) rounds one ULP lower,
/// changing the network damageYaw for hits from directly behind.
pub(crate) fn vec_to_angles(v: Vec3) -> Vec3 {
    let [x, y, z] = v.0;
    if x == 0.0 && y == 0.0 {
        return Vec3([if z > 0.0 { -90.0 } else { -270.0 }, 0.0, 0.0]);
    }

    let degrees = |y: f32, x: f32| {
        let radians = f64::from(y).atan2(f64::from(x)) as f32;
        let angle = radians * 180.0 / std::f32::consts::PI;
        if angle < 0.0 { angle + 360.0 } else { angle }
    };
    let yaw = if x != 0.0 {
        degrees(y, x)
    } else if y > 0.0 {
        90.0
    } else {
        270.0
    };
    let forward = (x * x + y * y).sqrt();
    Vec3([-degrees(z, forward), yaw, 0.0])
}
