use devicesteer_core::Rotation;

// The status bar scales with the displayed image. Use the same boundary
// for the pointer gesture, menu activation and menu placement.
pub fn status_height(height: f32) -> f32 {
    (height * 0.052).max(12.)
}
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Box2(pub f32, pub f32, pub f32, pub f32);
impl Box2 {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }
    pub fn point(self, x: f32, y: f32, (w, h): (f64, f64)) -> (f64, f64) {
        (
            (((x - self.0) / self.2) as f64 * w).clamp(0., w - 0.01),
            (((y - self.1) / self.3) as f64 * h).clamp(0., h - 0.01),
        )
    }
    pub fn fit(self, aspect: f32) -> Self {
        let w = self.2.min(self.3 * aspect);
        let h = w / aspect;
        Self(
            (self.0 + (self.2 - w) / 2.).round(),
            (self.1 + (self.3 - h) / 2.).round(),
            w.round(),
            h.round(),
        )
    }
}
pub fn placement(Box2(x, y, w, h): Box2, r: Rotation) -> (f32, f32, f32, f32, f32) {
    match r {
        Rotation::R0 => (x, y, w, h, 0.),
        Rotation::R90 => (x + w, y, h, w, 90.),
        Rotation::R180 => (x + w, y + h, w, h, 180.),
        Rotation::R270 => (x, y + h, h, w, 270.),
    }
}
// Windows virtual keys to USB HID usages on the hardware keyboard.
pub fn key_usage(v: usize) -> Option<u8> {
    Some(match v {
        0x41..=0x5a => v as u8 - 0x41 + 4,
        0x31..=0x39 => v as u8 - 0x31 + 30,
        0x30 => 39,
        // Use the same digits for the Windows numeric keypad (Num Lock on).
        0x60 => 39,
        0x61..=0x69 => v as u8 - 0x61 + 30,
        0x6a => 85,
        0x6b => 87,
        0x6d => 86,
        0x6e => 55,
        0x6f => 84,
        0x21 => 75,
        0x22 => 78,
        0x23 => 77,
        0xe2 => 100,
        13 => 40,
        8 => 42,
        9 => 43,
        32 => 44,
        0xbd => 45,
        0xbb => 46,
        0xdb => 47,
        0xdd => 48,
        0xdc => 49,
        0xba => 51,
        0xde => 52,
        0xc0 => 53,
        0xbc => 54,
        0xbe => 55,
        0xbf => 56,
        0x2e => 76,
        0x27 => 79,
        0x25 => 80,
        0x28 => 81,
        0x26 => 82,
        16 => 225,
        17 => 227,
        _ => return None,
    })
}
