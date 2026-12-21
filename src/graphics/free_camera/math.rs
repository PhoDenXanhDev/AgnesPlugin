//! Vectors, quaternions and camera pose math (pure, testable without the game).

use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[repr(C)]
pub(crate) struct Vec3 {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
}

impl Vec3 {
    pub(crate) const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub(super) fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    pub(super) fn scale(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }

    pub(super) fn mid(self, o: Self) -> Self {
        self.add(o).scale(0.5)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub(crate) struct Quat {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
    pub(crate) w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }
    }
}

impl Quat {
    pub(crate) fn mul(self, o: Self) -> Self {
        Self {
            w: self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            x: self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            y: self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            z: self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        }
    }

    pub(crate) fn rotate(self, v: Vec3) -> Vec3 {
        let p = Quat { x: v.x, y: v.y, z: v.z, w: 0.0 };
        let inv = Quat { x: -self.x, y: -self.y, z: -self.z, w: self.w };
        let r = self.mul(p).mul(inv);
        Vec3::new(r.x, r.y, r.z)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Input {
    pub(crate) forward: f32,
    pub(crate) right: f32,
    pub(crate) up: f32,
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,

    pub(crate) fov: f32,
    pub(crate) fast: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Pose {
    pub(crate) pos: Vec3,
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
}

impl Pose {
    pub(crate) fn from_transform(pos: Vec3, rot: Quat) -> Self {
        let (yaw, pitch) = yaw_pitch_of(rot);
        Self { pos, yaw, pitch }
    }

    pub(crate) fn rotation(&self) -> Quat {
        quat_from_yaw_pitch(self.yaw, self.pitch)
    }

    pub(crate) fn step(&mut self, input: Input, dt: f32, move_speed: f32, look_speed: f32, fast_mult: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.yaw = (self.yaw + input.yaw * look_speed * dt).rem_euclid(360.0);
        self.pitch = (self.pitch + input.pitch * look_speed * dt).clamp(-89.0, 89.0);
        let speed = move_speed * if input.fast { fast_mult } else { 1.0 } * dt;
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let fwd = Vec3 { x: sy * cp, y: -sp, z: cy * cp };
        let right = Vec3 { x: cy, y: 0.0, z: -sy };
        self.pos.x += (fwd.x * input.forward + right.x * input.right) * speed;
        self.pos.y += (fwd.y * input.forward + input.up) * speed;
        self.pos.z += (fwd.z * input.forward + right.z * input.right) * speed;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HeadOffset {
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    pub(crate) pos: Vec3,
}

impl HeadOffset {
    pub(crate) fn step(&mut self, input: Input, dt: f32, look_speed: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.yaw = (self.yaw + input.yaw * look_speed * dt).clamp(-170.0, 170.0);
        self.pitch = (self.pitch + input.pitch * look_speed * dt).clamp(-89.0, 89.0);
        let speed = FP_NUDGE_SPEED * dt;
        self.pos.x = (self.pos.x + input.right * speed).clamp(-1.0, 1.0);
        self.pos.y = (self.pos.y + input.up * speed).clamp(-1.0, 1.0);
        self.pos.z = (self.pos.z + input.forward * speed).clamp(-1.0, 1.0);
    }

    pub(crate) fn apply(&self, eye: Vec3, head: Quat, flip: bool, face: f32) -> (Vec3, Quat) {
        let base = if flip { head.mul(quat_from_yaw_pitch(180.0, 0.0)) } else { head };
        let rot = base.mul(quat_from_yaw_pitch(self.yaw, self.pitch));
        (eye.add(base.rotate(self.pos.add(Vec3::new(0.0, 0.0, face)))), rot)
    }
}

pub(crate) fn quat_from_yaw_pitch(yaw_deg: f32, pitch_deg: f32) -> Quat {
    let (sy, cy) = (yaw_deg.to_radians() * 0.5).sin_cos();
    let (sp, cp) = (pitch_deg.to_radians() * 0.5).sin_cos();
    Quat { x: cy * sp, y: sy * cp, z: -sy * sp, w: cy * cp }
}

pub(crate) fn forward_of(q: Quat) -> Vec3 {
    Vec3 {
        x: 2.0 * (q.x * q.z + q.w * q.y),
        y: 2.0 * (q.y * q.z - q.w * q.x),
        z: 1.0 - 2.0 * (q.x * q.x + q.y * q.y),
    }
}

pub(crate) fn yaw_pitch_of(q: Quat) -> (f32, f32) {
    let f = forward_of(q);
    let yaw = f.x.atan2(f.z).to_degrees();
    let pitch = (-f.y).clamp(-1.0, 1.0).asin().to_degrees();
    (yaw, pitch)
}

pub(crate) fn step_fov(fov: f32, input: f32, dt: f32) -> f32 {
    (fov + input * FOV_RATE * dt.clamp(0.0, 0.1)).clamp(FOV_MIN, FOV_MAX)
}
