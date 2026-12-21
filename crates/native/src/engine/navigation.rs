//! Navigation over HID. No UI tree reads or application-specific coordinates.
use super::{Button, Controller, Duration, Input, Instant, Point, Result, ds};

const BACK: &str = "cmd+[";

// Use the existing key surface. Attaching a new hardware keyboard hides the
// software keyboard and adds an 800 ms delay. A row swipe is never a fallback:
// at the root of Messages it can change read state.
pub(super) async fn back(c: &mut Controller) -> Result<()> {
    let chord = ds::keyboard::parse_key(BACK)?;
    let step = Duration::from_millis(20);
    c.release_keys().await?;
    let press = async {
        for modifier in chord.modifiers {
            c.key(modifier, true).await?;
        }
        tokio::time::sleep(step).await;
        c.key(chord.usage, true).await?;
        tokio::time::sleep(step).await;
        c.key(chord.usage, false).await?;
        tokio::time::sleep(step).await;
        Ok(())
    }
    .await;
    // Tracked key reports let close() release held keys even on cancellation.
    let release = c.release_keys().await;
    press.and(release)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Controls,
    Alerts,
}

#[derive(Default)]
pub(super) enum Panels {
    #[default]
    Idle,
    Sent(Panel, Instant),
    Closing(Panel, Instant),
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Open,
    Dismiss,
    Wait,
}

// HID cannot tell us which panel is visible. Only infer a switch between
// adjacent panel commands for a few seconds. A new gesture invalidates it.
const RECENT: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(320);
const LATE: Duration = Duration::from_millis(350);

impl Panels {
    pub(super) fn observe(&mut self, cmd: &Input) {
        if !matches!(
            cmd,
            Input::Presented(_) | Input::CheckCable | Input::ControlCenter | Input::Notifications
        ) {
            *self = Self::Idle;
        }
    }

    fn plan(&mut self, panel: Panel, now: Instant) -> Plan {
        match *self {
            Self::Sent(last, at) if last != panel && now.duration_since(at) < RECENT => {
                Plan::Dismiss
            }
            Self::Closing(_, due) if now <= due + LATE => {
                // A third click during the animation changes the destination.
                // Never send a second Home that could launch the switcher.
                *self = Self::Closing(panel, due);
                Plan::Wait
            }
            _ => Plan::Open,
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        match self {
            Self::Closing(_, due) => Some(*due),
            _ => None,
        }
    }

    pub(super) fn due(&mut self, now: Instant) -> Option<Panel> {
        let Self::Closing(panel, due) = *self else {
            return None;
        };
        if now < due {
            return None;
        }
        *self = Self::Idle;
        (now <= due + LATE).then_some(panel)
    }

    pub(super) async fn request(
        &mut self,
        c: &mut Controller,
        panel: Panel,
        size: Point,
    ) -> Result<()> {
        match self.plan(panel, Instant::now()) {
            Plan::Open => {
                let x = size.0 * if panel == Panel::Controls { 0.86 } else { 0.14 };
                c.drag(
                    (x, 1.),
                    (x, size.1 * 0.60),
                    Duration::from_millis(220),
                    ds::Motion::Flick,
                )
                .await?;
                *self = Self::Sent(panel, Instant::now());
            }
            Plan::Dismiss => {
                // Bottom-edge swipes via this HID service scroll underlying
                // content. Use the same Home button as the viewer instead.
                c.button(Button::Home).await?;
                *self = Self::Closing(panel, Instant::now() + SETTLE);
            }
            Plan::Wait => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Panel::*, *};

    #[test]
    fn back_is_one_navigation_chord() {
        let chord = ds::keyboard::parse_key(BACK).unwrap();
        assert_eq!(chord.modifiers, [ds::keyboard::usage::LEFT_CMD]);
        assert_eq!(chord.usage, 0x2f);
    }

    #[test]
    fn switch_only_after_an_immediate_opposite_request() {
        let now = Instant::now();
        for (one, two) in [(Controls, Alerts), (Alerts, Controls)] {
            let mut panels = Panels::Idle;
            assert_eq!(panels.plan(one, now), Plan::Open);
            panels = Panels::Sent(one, now);
            panels.observe(&Input::Presented(now));
            panels.observe(&Input::CheckCable);
            assert_eq!(panels.plan(one, now), Plan::Open);
            assert_eq!(panels.plan(two, now), Plan::Dismiss);
            assert_eq!(panels.plan(two, now + RECENT), Plan::Open);
        }
    }

    #[test]
    fn pending_switch_tracks_last_click_and_never_replays_after_a_stall() {
        let now = Instant::now();
        let due = now + SETTLE;
        let mut panels = Panels::Closing(Controls, due);
        assert_eq!(panels.plan(Alerts, now), Plan::Wait);
        assert_eq!(panels.deadline(), Some(due));
        assert_eq!(panels.due(now), None);
        assert_eq!(panels.due(due), Some(Alerts));
        assert_eq!(panels.due(due), None);
        panels = Panels::Closing(Alerts, due);
        assert_eq!(panels.due(due + LATE + SETTLE), None);
        assert_eq!(panels.deadline(), None);
    }

    #[test]
    fn input_focus_loss_and_wake_cancel_both_panel_states() {
        for cmd in [
            Input::Touch(ds::TouchPhase::Down, Some((1., 2.))),
            Input::Key(42, true, crate::controls::Focus::new()),
            Input::Button(Button::Home),
            Input::Back,
            Input::Release,
            Input::Resume,
        ] {
            let now = Instant::now();
            let mut panels = Panels::Sent(Controls, now);
            panels.observe(&cmd);
            assert_eq!(panels.plan(Alerts, now), Plan::Open);
            panels = Panels::Closing(Alerts, now);
            panels.observe(&cmd);
            assert_eq!(panels.due(now), None);
        }
    }
}
