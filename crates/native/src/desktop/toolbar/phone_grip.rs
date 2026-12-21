//! Six horizontal dots move the whole phone. The individual rails use a
//! smaller two-row pattern inside their own draggable surface.
use crate::{
    draw::{Canvas, light, set_light},
    layout::Box2,
};

pub const WIDTH: f32 = 62.;
pub const HEIGHT: f32 = 19.;

pub fn paint(c: &mut Canvas, hovered: bool) {
    let restore = light();
    set_light(false);
    let (fill, ink) = if hovered {
        (0xc9bcff, 0x211742)
    } else {
        (0x242538, 0xe2ddff)
    };
    c.rect(Box2(0., 0., WIDTH, HEIGHT), HEIGHT / 2., fill);
    for i in 0..6 {
        c.circle(
            WIDTH / 2. + (i as f32 - 2.5) * 8.,
            HEIGHT / 2.,
            1.65,
            ink,
            0.,
        );
    }
    set_light(restore);
}
