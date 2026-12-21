//! A pointer crossing a button never needs a new phone frame. Reuse the same
//! layout and drawing code as a normal paint, localized to the changed pixels.
use super::*;

impl Ui {
    pub(crate) fn repaint_controls(
        &self,
        view: &View,
        lang: &Catalog,
        size: (f32, f32),
        scale: f32,
        changes: [Option<Action>; 2],
        mut paint: impl FnMut(&mut Canvas, i32, i32),
    ) -> bool {
        let Some(screen) = view.screen else {
            return false;
        };
        if !self.live() || self.audio_only || self.floating || size.0 <= 0. || size.1 <= 0. {
            return false;
        }
        let workspace = workspace::fits(size.0, self.aspect);
        let mut repaint = |Box2(x, y, w, h): Box2| {
            let left = ((x * scale).floor() as i32 - 1).max(0);
            let top = ((y * scale).floor() as i32 - 1).max(0);
            let right = ((x + w) * scale).ceil() as i32 + 1;
            let bottom = ((y + h) * scale).ceil() as i32 + 1;
            // Decline if the paint would erase any part of the live image.
            if right <= left
                || bottom <= top
                || (right > (screen.0 * scale).round() as i32
                    && bottom > (screen.1 * scale).round() as i32
                    && left < ((screen.0 + screen.2) * scale).round() as i32
                    && top < ((screen.1 + screen.3) * scale).round() as i32)
            {
                return false;
            }
            let mut c = Canvas::new((right - left) as u32, (bottom - top) as u32, scale);
            c.offset(left, top);
            let next = self.render_at(&mut c, lang, size);
            if next.screen != view.screen || next.targets != view.targets {
                return false;
            }
            paint(&mut c, left, top);
            true
        };
        // Compact headers show a hover description for every button.
        // Workspace has descriptions only for a handful of toolbar items.
        if !workspace {
            if !repaint(Box2(0., 0., size.0.min(520.), 61.)) {
                return false;
            }
        } else if changes.iter().flatten().any(|a| {
            matches!(
                a,
                Action::Quick
                    | Action::Tools
                    | Action::Minimize
                    | Action::Pin
                    | Action::FitWindow
                    | Action::Fullscreen
                    | Action::LinkPanel
            )
        }) && !repaint(Box2(0., 1., 159., 47.))
        {
            return false;
        }
        for &(b, action) in &view.targets {
            if changes.contains(&Some(action)) && !repaint(b) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn button_transitions_skip_the_phone_and_only_paint_small_regions() {
        let lang = Catalog::load("en");
        use Action::*;
        for (w, h, s) in [
            (365, 595, 1.),
            (450, 595, 1.),
            (536, 641, 1.),
            (804, 962, 1.5),
            (1920, 1080, 1.25),
        ] {
            let mut u = Ui {
                aspect: 0.46,
                mode: Mode::Live,
                ..Default::default()
            };
            let mut original = Canvas::new(w, h, s);
            let view = u.render(&mut original, &lang);
            for next in [
                Some(Switcher),
                Some(Home),
                Some(Alerts),
                None,
                Some(KeyTarget),
                Some(Fullscreen),
                Some(FitWindow),
                Some(Tools),
                None,
            ] {
                let old = u.hover;
                u.hover = next;
                let mut changed = 0;
                let mut count = 0;
                let ok = u.repaint_controls(
                    &view,
                    &lang,
                    (w as f32 / s, h as f32 / s),
                    s,
                    [old, next],
                    |c, x, y| {
                        count += 1;
                        let ww = c.p.width() as usize;
                        let hh = c.p.height() as usize;
                        changed += ww * hh;
                        for (i, line) in c.p.data().chunks_exact(ww * 4).enumerate() {
                            let len = ww.min(w as usize - x as usize) * 4;
                            if i + y as usize >= h as usize {
                                break;
                            }
                            let off = ((i + y as usize) * w as usize + x as usize) * 4;
                            original.p.data_mut()[off..off + len].copy_from_slice(&line[..len]);
                        }
                    },
                );
                assert!(
                    ok && count > 0 && changed * 5 < (w * h) as usize,
                    "{w} {next:?} {changed}"
                );
                if next == Some(Home) {
                    eprintln!(
                        "Apps to Home at {w}x{h} painted {changed} of {} pixels",
                        w * h
                    );
                }
                let mut reference = Canvas::new(w, h, s);
                u.render(&mut reference, &lang);
                // A translated antialiased path can round a coverage fraction differently.
                let diff = original
                    .p
                    .data()
                    .iter()
                    .zip(reference.p.data())
                    .filter(|(a, b)| a.abs_diff(**b) > 4)
                    .count();
                assert!(diff < 80, "{w} {next:?} {diff} channels");
            }
        }
    }
}
