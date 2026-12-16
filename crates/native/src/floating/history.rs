//! Store geometry for a phone on a particular display. The global placement
//! remains the startup location while discovery runs. Opening a different
//! phone restores its layout on the display the user is already looking at.
use super::*;
use sha2::{Digest, Sha256};
use std::cell::RefCell;

const LIMIT: usize = 64;

thread_local! {
    static HISTORY: RefCell<History> = RefCell::default();
}

struct Display {
    id: String,
    normal: RECT,
    compact: RECT,
    dpi: u32,
}

impl Display {
    fn current(hwnd: HWND, reference: RECT) -> Option<Self> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // Prefer the monitor interface path so a display number change after
        // docking does not make a known monitor look like a new one.
        let name = unsafe {
            let monitor = MonitorFromRect(&reference, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() {
                return None;
            }
            if EnumDisplayDevicesW(
                windows::core::PCWSTR(info.szDevice.as_ptr()),
                0,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
            .as_bool()
                && device.DeviceID[0] != 0
            {
                &device.DeviceID[..]
            } else {
                &info.szDevice[..]
            }
        };
        let len = name.iter().position(|&v| v == 0).unwrap_or(name.len());
        let compact = info.monitorInfo.rcWork;
        if len == 0 || compact.right <= compact.left || compact.bottom <= compact.top {
            return None;
        }
        // WINDOWPLACEMENT is in workspace coordinates. The phone popup uses
        // screen coordinates, including a taskbar docked to the top or left.
        let normal = normal_rect(info.monitorInfo.rcMonitor, info.monitorInfo);
        Some(Self {
            id: digest(&String::from_utf16_lossy(&name[..len])),
            normal,
            compact,
            dpi: unsafe { GetDpiForWindow(hwnd) }.clamp(96, 768),
        })
    }
}

fn digest(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

// Store window size and position within the available work area. Retaining
// the old work area lets a right-aligned phone stay right-aligned even after
// a resolution change, without accumulating errors from normalized floats.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Position([u16; 7]);

impl Position {
    fn read(v: &Value) -> Option<Self> {
        let mut values = [0u16; 7];
        let a = v.as_array().filter(|v| v.len() == values.len())?;
        for (out, item) in values.iter_mut().zip(a) {
            *out = item.as_u64()?.try_into().ok()?;
        }
        let [x, y, w, h, aw, ah, dpi] = values;
        (w > 0
            && h > 0
            && x.checked_add(w)? <= aw
            && y.checked_add(h)? <= ah
            && (96..=768).contains(&dpi))
        .then_some(Self(values))
    }

    fn capture(r: RECT, area: RECT, dpi: u32) -> Option<Self> {
        let aw = area.right - area.left;
        let ah = area.bottom - area.top;
        let w = (r.right - r.left).min(aw);
        let h = (r.bottom - r.top).min(ah);
        if w <= 0 || h <= 0 {
            return None;
        }
        let x = (r.left - area.left).clamp(0, aw - w);
        let y = (r.top - area.top).clamp(0, ah - h);
        Some(Self([
            x.try_into().ok()?,
            y.try_into().ok()?,
            w.try_into().ok()?,
            h.try_into().ok()?,
            aw.try_into().ok()?,
            ah.try_into().ok()?,
            dpi.try_into().ok()?,
        ]))
    }

    fn restore(self, area: RECT, dpi: u32) -> RECT {
        let [x, y, w, h, aw, ah, old_dpi] = self.0.map(f64::from);
        let scale = f64::from(dpi) / old_dpi;
        let axis = |pos: f64, size: f64, total: f64, start: i32, end: i32| {
            let length = ((size * scale).round() as i32).clamp(1, end - start);
            let fraction = if total > size {
                pos / (total - size)
            } else {
                0.5
            };
            let origin = start + (fraction * f64::from(end - start - length)).round() as i32;
            (origin, origin + length)
        };
        let (left, right) = axis(x, w, aw, area.left, area.right);
        let (top, bottom) = axis(y, h, ah, area.top, area.bottom);
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Layout {
    normal: Option<Position>,
    maximized: bool,
    compact: Option<Position>,
}

#[derive(Default)]
struct History {
    phone: Option<String>,
    entries: Vec<(String, Layout)>,
}

impl History {
    fn read(value: &Value) -> Self {
        let mut out = Self::default();
        if let Some(entries) = value.as_array() {
            for item in entries.iter().take(LIMIT) {
                let Some(id) = item["id"]
                    .as_str()
                    .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                else {
                    continue;
                };
                let layout = Layout {
                    normal: Position::read(&item["normal"]),
                    maximized: item["maximized"] == true,
                    compact: Position::read(&item["compact"]),
                };
                if layout.normal.is_some() || layout.compact.is_some() {
                    out.insert(id.to_owned(), layout);
                }
            }
        }
        out
    }

    fn write(&self) -> Value {
        Value::Array(
            self.entries
                .iter()
                .map(|(id, layout)| {
                    json!({
                        "id":id, "normal":layout.normal.map(|p| p.0), "maximized":layout.maximized,
                        "compact":layout.compact.map(|p| p.0),
                    })
                })
                .collect(),
        )
    }

    fn insert(&mut self, key: String, layout: Layout) {
        self.entries.retain(|(k, _)| *k != key);
        if self.entries.len() == LIMIT {
            self.entries.remove(0);
        }
        self.entries.push((key, layout));
    }

    fn key(&self, display: &Display) -> Option<String> {
        // Both components are fixed-width digests. Only the pair's digest
        // reaches the settings file, never a UDID or display interface path.
        Some(digest(&format!("{}{}", self.phone.as_ref()?, display.id)))
    }

    fn lookup(&self, key: &str) -> Layout {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, layout)| *layout)
            .unwrap_or_default()
    }

    fn remember(&mut self, display: &Display, r: RECT, full: Option<bool>) {
        let Some(key) = self.key(display) else { return };
        let mut layout = self.lookup(&key);
        let area = if full.is_some() {
            display.normal
        } else {
            display.compact
        };
        let Some(pos) = Position::capture(r, area, display.dpi) else {
            return;
        };
        if let Some(maximized) = full {
            layout.normal = Some(pos);
            layout.maximized = maximized;
        } else {
            layout.compact = Some(pos);
        }
        self.insert(key, layout);
    }
}

pub(super) fn load(value: &Value) {
    HISTORY.replace(History::read(value));
}

pub(super) fn save() -> Value {
    HISTORY.with_borrow(History::write)
}

pub(super) fn remember(hwnd: HWND) {
    if fullscreen::original().is_some()
        || study::temporary()
        || HISTORY.with_borrow(|h| h.phone.is_none())
    {
        return;
    }
    let (r, full) = if active() {
        let Some(r) = COMPACT.get() else { return };
        (r, None)
    } else {
        let Some(p) = placement(hwnd) else { return };
        (p.rcNormalPosition, Some(maximized(p)))
    };
    if let Some(display) = Display::current(hwnd, r) {
        HISTORY.with_borrow_mut(|h| h.remember(&display, r, full));
    }
}

pub(super) fn compact(hwnd: HWND, reference: RECT) -> Option<RECT> {
    let display = Display::current(hwnd, reference)?;
    let saved = HISTORY.with_borrow(|h| h.lookup(&h.key(&display)?).compact);
    saved
        .map(|p| p.restore(display.compact, display.dpi))
        .or_else(|| compact_on(display.compact))
}

fn compact_on(area: RECT) -> Option<RECT> {
    COMPACT.get().filter(|r| {
        r.right > area.left && r.left < area.right && r.bottom > area.top && r.top < area.bottom
    })
}

pub fn select_phone(hwnd: HWND, udid: &str) {
    if udid.is_empty() || active() {
        return;
    }
    let phone = digest(udid);
    if HISTORY.with_borrow(|h| h.phone.as_ref() == Some(&phone)) {
        return;
    }
    remember(hwnd);
    let migrate = HISTORY.with_borrow_mut(|h| {
        let first = h.phone.is_none() && h.entries.is_empty();
        h.phone = Some(phone);
        first
    });
    if !migrate {
        COMPACT.set(None);
    }
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return;
    }
    let Some(mut p) = placement(hwnd) else { return };
    let Some(display) = Display::current(hwnd, p.rcNormalPosition) else {
        return;
    };
    // Preserve an older same-display phone-only placement even when the
    // first session after upgrade only uses the full viewer.
    if migrate && let Some(rect) = compact_on(display.compact) {
        HISTORY.with_borrow_mut(|h| h.remember(&display, rect, None));
    }
    let Some(layout) = HISTORY.with_borrow(|h| h.key(&display).map(|key| h.lookup(&key))) else {
        return;
    };
    let Some(r) = layout.normal else { return };
    p.rcNormalPosition = r.restore(display.normal, display.dpi);
    p.showCmd = if layout.maximized {
        SW_SHOWMAXIMIZED
    } else {
        SW_SHOWNOACTIVATE
    }
    .0 as u32;
    unsafe {
        let _ = SetWindowPlacement(hwnd, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn display(name: &str) -> Display {
        Display {
            id: digest(name),
            normal: rect(-1920, 0, 0, 1040),
            compact: rect(-1920, 40, 0, 1080),
            dpi: 96,
        }
    }

    #[test]
    fn layout_roundtrip_separates_phones_displays_and_views() {
        let a = display("external");
        let b = display("builtin");
        let mut h = History::default();
        let normal = rect(-1520, 10, -950, 900);
        let compact = rect(-450, 100, -110, 830);
        // Initial discovery and the startup placement don't create a profile.
        h.remember(&a, normal, Some(true));
        assert!(h.entries.is_empty());
        h.phone = Some(digest("first-udid"));
        h.remember(&a, normal, Some(true));
        h.remember(&a, compact, None);
        h.remember(&b, b.normal, Some(false));
        h.phone = Some(digest("other-udid"));
        h.remember(&a, a.normal, Some(false));
        let saved = h.write();
        assert_eq!(saved.as_array().unwrap().len(), 3);
        assert!(!saved.to_string().contains("udid"));
        assert!(!saved.to_string().contains("external"));
        let mut h = History::read(&saved);
        h.phone = Some(digest("first-udid"));
        let original = h.lookup(&h.key(&a).unwrap());
        assert!(original.maximized);
        assert_eq!(original.normal.unwrap().restore(a.normal, a.dpi), normal);
        assert_eq!(original.compact.unwrap().restore(a.compact, a.dpi), compact);
        let different_monitor = h.lookup(&h.key(&b).unwrap());
        assert!(!different_monitor.maximized && different_monitor.compact.is_none());
        assert_eq!(
            different_monitor.normal.unwrap().restore(b.normal, b.dpi),
            b.normal
        );
        h.phone = Some(digest("other-udid"));
        let other = h.lookup(&h.key(&a).unwrap());
        assert!(!other.maximized && other.compact.is_none());
        assert_eq!(other.normal.unwrap().restore(a.normal, a.dpi), a.normal);
        assert!(h.lookup(&h.key(&b).unwrap()).normal.is_none());
    }

    #[test]
    fn dpi_changes_preserve_anchor_and_clamp_to_current_work_area() {
        let old = display("external");
        let pos = Position::capture(rect(-300, 480, 0, 1080), old.compact, old.dpi).unwrap();
        assert_eq!(
            pos.restore(rect(0, 0, 2560, 1440), 144),
            rect(2110, 540, 2560, 1440)
        );
        assert_eq!(
            pos.restore(rect(0, 0, 1080, 720), 120),
            rect(705, 0, 1080, 720)
        );
        assert_eq!(
            pos.restore(rect(100, 0, 470, 600), 192),
            rect(100, 0, 470, 600)
        );
        // A full-width window which shrinks after undocking remains reachable.
        let full = Position::capture(old.normal, old.normal, 192).unwrap();
        assert_eq!(
            full.restore(rect(0, 0, 1600, 900), 96),
            rect(320, 190, 1280, 710)
        );
    }

    #[test]
    fn malformed_or_excess_layouts_cannot_restore_invalid_geometry() {
        for invalid in [
            json!([0, 0, 0, 1, 1, 1, 96]),
            json!([0, 0, 1, 1, 1, 1, 0]),
            json!([0, 0, 1, 1, 1, 1, 10000]),
            json!([65535, 0, 1, 1, 65535, 10, 96]),
            json!([0, 0, 1, 80, 1, 70, 96]),
            json!([0, 0, 1, 1, 1, 1, -1]),
            json!([0, 0, 1, 1, 1, 1]),
        ] {
            assert!(Position::read(&invalid).is_none());
        }
        let mut h = History::default();
        let a = display("external");
        for i in 0..=LIMIT {
            h.phone = Some(digest(&i.to_string()));
            h.remember(&a, a.compact, None);
        }
        assert_eq!(h.entries.len(), LIMIT);
        h.phone = Some(digest("0"));
        assert!(h.lookup(&h.key(&a).unwrap()).compact.is_none());
        assert!(
            History::read(&json!([{"id":"raw-device-id","normal":[0,0,1,1,1,1,96]}]))
                .entries
                .is_empty()
        );
    }

    #[test]
    fn legacy_compact_position_is_specific_to_its_display() {
        let old = rect(-400, 40, -100, 650);
        let previous = COMPACT.replace(Some(old));
        assert_eq!(compact_on(rect(-1920, 40, 0, 1080)), Some(old));
        assert_eq!(compact_on(rect(0, 0, 1600, 960)), None);
        COMPACT.set(previous);
    }
}
