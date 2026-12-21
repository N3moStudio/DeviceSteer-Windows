//! A control panel alongside the live phone. Extra tools replace the last
//! rows of the panel, so opening More never moves the iPhone or its targets.
use super::View;
use super::*;
use Action::*;

pub(super) fn fits(width: f32, aspect: f32) -> bool {
    width >= if aspect > 1. { 700. } else { 448. }
}

impl Ui {
    fn workspace_label<'a>(&self, lang: &'a Catalog, action: Action) -> (&'static str, &'a str) {
        let t = |k| lang.t(k);
        match action {
            Back => ("back", t("native.back")),
            Home => ("home", t("deviceBar.home")),
            Switcher => ("switcher", t("bar.apps")),
            Controls => ("control-center", t("bar.controls")),
            Alerts => ("alerts", t("bar.alerts")),
            More => (
                "tools",
                t(if self.expanded {
                    "bar.less"
                } else {
                    "bar.more"
                }),
            ),
            Down => ("vol-", t("bar.down")),
            Up => ("vol+", t("bar.up")),
            Lock => (
                "power",
                t(if self.locked { "bar.wake" } else { "bar.sleep" }),
            ),
            Keyboard => ("keyboard", t("keyboard.label")),
            Float => ("float", "Float"),
            Dock => ("dock", if self.side { "Move right" } else { "Move left" }),
            Share => ("share", "Share"),
            Study => ("study", "Study"),
            ViewOnly => (
                "view",
                if self.view_only {
                    "Control"
                } else {
                    "View only"
                },
            ),
            Customize => ("edit", "Customize"),
            AudioPanel => ("speaker", "Sound"),
            Shot => ("camera", "Screenshot"),
            Record(true) => ("record", "Record screen"),
            Record(false) => ("finish", "Stop recording"),
            _ => unreachable!("Unexpected workspace action"),
        }
    }

    pub(super) fn workspace(
        &self,
        c: &mut Canvas,
        lang: &Catalog,
        model: &str,
        link: &str,
    ) -> View {
        let mut v = View {
            hover: self.hover,
            pressed: self.pressed,
            ..Default::default()
        };
        let (w, h) = (c.p.width() as f32 / c.s, c.p.height() as f32 / c.s);
        // Desktop scales down the chrome below 595 logical pixels.
        let extra = (h - 595.).clamp(0., 220.);
        let panel_w = (w - (h - 86.) * self.aspect - 36.)
            .round()
            .clamp(202., (w * 0.46).clamp(216., 286.));
        let stage_x = if self.side { panel_w } else { 0. };
        let panel_x = if self.side { 0. } else { w - panel_w };
        let stage_w = w - panel_w;
        let margin = (panel_w * 0.072).round();
        let x = panel_x + margin;
        let width = panel_w - 2. * margin;
        c.rect(Box2(0., 0., w, 50.), 0., SIDE);
        c.rect(Box2(panel_x, 50., panel_w, h - 50.), 0., SIDE);
        c.rect(
            Box2(
                if self.side { panel_w - 1. } else { stage_w },
                50.,
                1.,
                h - 50.,
            ),
            0.,
            LINE,
        );
        c.rect(Box2(0., 49., w, 1.), 0., LINE);
        c.brand(14., 12., 26.);
        let hint = match self.hover {
            Some(Quick) => "Quick settings",
            Some(Tools) => "Settings",
            Some(Pin) if self.pinned => "Unpin window",
            Some(Pin) => "Always on top",
            Some(FitWindow) => "Fit window",
            Some(KeyTarget) if self.view_only => "Allow control",
            Some(KeyTarget) if self.keyboard => "Type on PC",
            Some(KeyTarget) => "Type on iPhone",
            Some(LinkPanel) => "Connection",
            _ => "",
        };
        let key = if self.view_only {
            "View only"
        } else if self.keyboard {
            "iPhone"
        } else {
            "Windows"
        };
        let wide = w >= 520.;
        let mut right = w - 10.;
        for (id, icon, label, span) in [
            (Tools, "settings", "", 36.),
            (Pin, "pin", "", 36.),
            (Quick, "control-center", "", 36.),
            (
                if self.fullscreen {
                    Fullscreen
                } else {
                    FitWindow
                },
                "expand",
                if self.fullscreen { "Exit" } else { "Fit" },
                if wide { 62. } else { 52. },
            ),
            (Float, "float", "Float", if wide { 75. } else { 64. }),
            (
                KeyTarget,
                if self.view_only { "view" } else { "keyboard" },
                if wide { key } else { "" },
                if wide { 108. } else { 35. },
            ),
        ] {
            right -= span;
            let b = Box2(right, 7., span - 2., 35.);
            let selected = match id {
                Pin => self.pinned,
                KeyTarget => self.view_only || self.keyboard,
                _ => false,
            };
            let (ink, dy) = v.tool_base(c, self, id, b, selected, false);
            let tx = if label.is_empty() {
                b.0 + b.2 / 2.
            } else {
                b.0 + if wide { 18. } else { 14. }
            };
            c.icon(tx, 24.5 + dy, icon, ink);
            if !label.is_empty() {
                c.fit(
                    Box2(tx + 14., 24.5 + dy, b.0 + b.2 - tx - 15., 0.),
                    label,
                    11.5,
                    ink,
                    true,
                );
            }
        }

        if hint.is_empty() {
            c.text(48., 25., lang.t("local.brand"), 14., WHITE, true);
        } else {
            c.fit(Box2(48., 25., right - 51., 0.), hint, 11.5, DIM, true);
        }

        let mut top = 68.;
        let mut banner = |text: &str, action: Option<Action>| {
            let rect = Box2(stage_x + 10., top - 10., stage_w - 20., 30.);
            if let Some(a) = action {
                v.targets.push((rect, a));
            }
            c.rect(rect, 8., if action.is_some() { 0x193c37 } else { SIDE });
            c.fit(
                Box2(rect.0 + 10., rect.1 + 15., rect.2 - 20., 0.),
                text,
                11.,
                if action.is_some() { MINT } else { WHITE },
                true,
            );
            top += 36.;
        };
        if !self.stats.is_empty() {
            banner(&self.stats, None);
        }
        if self.exported.is_some() && !self.locked && !self.paused {
            banner(lang.t("p5.drag"), Some(Export));
        }
        let screen =
            Box2(stage_x + 13., top, stage_w - 26., h - top - 18.).fit(self.aspect.max(0.15));
        let Box2(sx, sy, sw, sh) = screen;
        c.rect(
            Box2(sx - 2., sy - 2., sw + 4., sh + 4.),
            sw.min(sh) * 0.077 + 2.,
            0x030304,
        );
        v.screen = Some(screen);

        let base = 80. + extra * 0.06;
        let state = if self.paused {
            "Reconnecting"
        } else if self.locked {
            "Locked"
        } else if self.recording {
            "Recording"
        } else if self.view_only {
            "View only"
        } else {
            "Connected"
        };
        let device_box = Box2(x, base - 16., width, 53.);
        let state_ink = if self.hover == Some(LinkPanel) {
            MINT
        } else {
            DIM
        };
        // Keep the mirror and hit targets still when a notification expires.
        if !self.toast.is_empty() && self.hover != Some(LinkPanel) {
            c.rect(device_box, 8., BASE);
            c.wrap(
                Box2(x + width * 0.5, base - 5., width - 12., 33.),
                &self.toast,
                10.5,
                WHITE,
            );
        } else {
            c.fit(
                Box2(x, base, width, 0.),
                model,
                if width < 190. { 16. } else { 17.5 },
                WHITE,
                true,
            );
            let dot = if self.paused || self.locked {
                0xffca89
            } else if self.recording {
                0xff676f
            } else {
                0x22c78a
            };
            c.circle(x + 5., base + 25., 3.6, dot, 0.);
            let subtitle = format!("{state}  ·  {link}");
            c.fit(
                Box2(x + 16., base + 25., width - 16., 0.),
                &subtitle,
                11.5,
                state_ink,
                false,
            );
        }
        v.targets.push((device_box, LinkPanel));
        let gap = 6.;
        let nav_y = base + 62. + extra * 0.08;
        let tile_h = 52. + extra * 0.066;
        let tile_w = ((width - 2. * gap) / 3.).floor();
        c.text(x, nav_y - 17., "NAVIGATION", 10.5, DIM, true);
        for (i, a) in self.toolbar.buttons().take(6).enumerate() {
            let b = Box2(
                x + (i % 3) as f32 * (tile_w + gap),
                nav_y + (i / 3) as f32 * (tile_h + gap),
                tile_w,
                tile_h,
            );
            let (icon, label) = self.workspace_label(lang, a);
            let selected = matches!(a, More) && self.expanded
                || a == Keyboard && self.keyboard
                || a == ViewOnly && self.view_only;
            let (ink, dy) = v.tool_base(c, self, a, b, selected, true);
            let mx = b.0 + tile_w / 2.;
            let my = b.1 + tile_h / 2. + dy;
            c.icon(mx, my - 8., icon, ink);
            let size = (11. * (tile_w - 5.) / c.width(label, 11., true).max(1.)).min(11.);
            c.center(mx, my + 12., label, size, ink, true);
        }
        let tools_y = nav_y + tile_h * 2. + gap + 34. + extra * 0.06;
        c.text(x, tools_y - 14., "TOOLS", 10.5, DIM, true);
        let row = 33. + extra * 0.086;
        let end = h - 60. - extra * 0.06;
        let sound = match self.output_status {
            "Receiver open" if width < 185. => "Receiver",
            "Receiver open" => "Laptop receiver",
            "iPhone decides" => "iPhone",
            "BT disconnected" => "Disconnected",
            v => v,
        };
        for (n, a) in [AudioPanel, Shot, Record(!self.recording)]
            .into_iter()
            .enumerate()
        {
            let r = Box2(x, tools_y + row * n as f32, width, row - 1.);
            let tail = if a == AudioPanel {
                sound
            } else if self.recording && matches!(a, Record(_)) {
                if self.waiting_for_frame {
                    "Starting…"
                } else {
                    ""
                }
            } else {
                ""
            };
            v.workspace_row(c, self, lang, r, a, tail);
        }
        let more_y = tools_y + 3. * row + 2.;
        if self.expanded {
            let step = ((end - more_y - 4.) / 5.).min(41.);
            let cell = (width - 4.) / 2.;
            for (i, a) in self.toolbar.buttons().skip(6).enumerate() {
                let r = Box2(
                    x + (i % 2) as f32 * (cell + 4.),
                    more_y + step * (i / 2) as f32,
                    cell,
                    step - 1.,
                );
                v.workspace_row(c, self, lang, r, a, "");
            }
        } else {
            for (n, a) in [Study, Share]
                .into_iter()
                .filter(|a| !self.toolbar.favorites().contains(a))
                .enumerate()
            {
                let r = Box2(x, more_y + n as f32 * row, width, row - 1.);
                v.workspace_row(c, self, lang, r, a, if a == Study { "Open" } else { "" });
            }
        }
        v.button(
            c,
            Box2(x, end + 4., width, 39.),
            Stop,
            "Stop mirroring",
            "stop",
            false,
        );
        v
    }
}

impl View {
    fn tool_base(
        &mut self,
        c: &mut Canvas,
        u: &Ui,
        id: Action,
        r: Box2,
        selected: bool,
        tile: bool,
    ) -> (u32, f32) {
        let enabled = u.can_activate(id);
        let over = enabled && self.hover == Some(id);
        let pressed = over && self.pressed == Some(id);
        if enabled {
            self.targets.push((r, id));
        }
        if over || selected || tile {
            let bg = if selected || pressed {
                0x193c37
            } else if over {
                0x303037
            } else {
                BASE
            };
            c.rect(if pressed { inset(r) } else { r }, 9., bg);
        }
        let ink = if !enabled {
            0x74747d
        } else if id == Action::Record(false) {
            0xff858c
        } else if over || selected {
            MINT
        } else {
            WHITE
        };
        (ink, if pressed { 1. } else { 0. })
    }
    fn workspace_row(
        &mut self,
        c: &mut Canvas,
        u: &Ui,
        lang: &Catalog,
        r: Box2,
        id: Action,
        tail: &str,
    ) {
        let (icon, label) = u.workspace_label(lang, id);
        let small = r.2 < 145.;
        let (ink, dy) = self.tool_base(c, u, id, r, id == Action::ViewOnly && u.view_only, false);
        let y = r.1 + r.3 * 0.5 + dy;
        let left = r.0 + if small { 26. } else { 33. };
        let mut right = r.0 + r.2 - 3.;
        c.icon(r.0 + if small { 11. } else { 14. }, y, icon, ink);
        if !tail.is_empty() {
            c.icon(right - 5., y, "next", DIM);
            let width = c.width(tail, 11., false).min(r.2 - 95.);
            right -= 15. + width;
            c.fit(Box2(right, y, width + 0.5, 0.), tail, 11., DIM, false);
            right -= 5.;
        }
        let size = if small {
            (10.5 * (right - left) / c.width(label, 10.5, true).max(1.)).clamp(9., 10.5)
        } else {
            12.5
        };
        c.fit(Box2(left, y, right - left, 0.), label, size, ink, small);
    }
}
