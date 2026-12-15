//! Modal, single-use address prompt. Pairing is checked by the connection worker.
use crate::ui::Catalog;
use std::net::Ipv4Addr;
use windows::Win32::{
    Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};

const FIELD: i32 = 100;
const INVALID: i32 = 101;

fn private_host(ip: Ipv4Addr) -> bool {
    let [a, b, _, last] = ip.octets();
    !matches!(last, 0 | 255) && (ip.is_private() || (a == 100 && (64..=127).contains(&b)))
}

// A standard DLGTEMPLATE followed by DLGITEMTEMPLATEs. Coordinates are dialog
// units, so Windows scales the controls and the Segoe UI font together at high DPI.
fn template(lang: &Catalog, hotspot: bool, suggestion: Option<Ipv4Addr>) -> Vec<u32> {
    let initial = suggestion.map(|ip| ip.to_string()).unwrap_or_default();
    let (title, help) = if !hotspot {
        (lang.t("p4.address"), lang.t("p4.addressHelp"))
    } else if suggestion.is_some() {
        (
            "Review Wi-Fi gateway",
            "Only connect if you joined your own iPhone hotspot. This could be a router. Check the address first.",
        )
    } else {
        (
            "Check your iPhone hotspot",
            "No single Wi-Fi gateway found. Join your iPhone hotspot or enter its private address.",
        )
    };
    // Predefined system classes in the Win32 dialog resource format.
    const BUTTON: u16 = 0x80;
    const EDIT: u16 = 0x81;
    const STATIC: u16 = 0x82;
    let visible = WS_CHILD | WS_VISIBLE;
    let tab = visible | WS_TABSTOP;
    let controls = [
        (STATIC, -1, visible.0, [12, 10, 244, 27], help),
        (
            EDIT,
            FIELD,
            (tab | WS_BORDER).0 | ES_AUTOHSCROLL as u32,
            [12, 39, 244, 16],
            initial.as_str(),
        ),
        (
            STATIC,
            INVALID,
            WS_CHILD.0,
            [12, 60, 244, 20],
            lang.t("p4.badAddress"),
        ),
        (
            BUTTON,
            IDOK.0,
            tab.0 | BS_DEFPUSHBUTTON as u32,
            [112, 82, 69, 17],
            lang.t("p4.connect"),
        ),
        (
            BUTTON,
            IDCANCEL.0,
            tab.0,
            [187, 82, 69, 17],
            lang.t("common.cancel"),
        ),
    ];
    let style =
        (WS_POPUP | WS_CAPTION | WS_SYSMENU).0 | (DS_MODALFRAME | DS_CENTER | DS_SETFONT) as u32;
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        controls.len() as u16,
        0,
        0,
        268,
        110,
        0,
        0, // no menu, default dialog class
    ];
    words.extend(title.encode_utf16().chain([0, 10]));
    words.extend("Segoe UI".encode_utf16().chain([0]));
    for (class, id, style, bounds, label) in controls {
        // Each item must begin on a DWORD boundary, including after translated text.
        words.resize(words.len().next_multiple_of(2), 0);
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(bounds);
        words.extend([id as u16, 0xffff, class]);
        words.extend(label.encode_utf16().chain([0, 0])); // NUL, no creation data
    }
    // Vec<u16> alone would not guarantee DWORD alignment of the template itself.
    words.resize(words.len().next_multiple_of(2), 0);
    words
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u32::from(p[0]) | (u32::from(p[1]) << 16))
        .collect()
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: WPARAM, _: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => return 1, // first tab stop is the address field
            WM_CLOSE => {
                let _ = EndDialog(hwnd, 0);
            }
            WM_COMMAND => match wp.0 as u16 as i32 {
                id if id == IDCANCEL.0 => {
                    let _ = EndDialog(hwnd, 0);
                }
                id if id == IDOK.0 => {
                    // IPv4 needs at most 15 characters. Read one extra so an
                    // invalid longer input cannot silently become a valid host.
                    let mut buf = [0; 17];
                    let n = GetDlgItemTextW(hwnd, FIELD, &mut buf) as usize;
                    let ip = String::from_utf16_lossy(&buf[..n])
                        .parse()
                        .ok()
                        .filter(|ip| private_host(*ip));
                    if let Some(ip) = ip {
                        let _ = EndDialog(hwnd, u32::from(ip) as isize);
                    } else {
                        if let Ok(label) = GetDlgItem(Some(hwnd), INVALID) {
                            let _ = ShowWindow(label, SW_SHOWNA);
                        }
                        if let Ok(edit) = GetDlgItem(Some(hwnd), FIELD) {
                            // The dialog manager selects the edit text for correction.
                            SendMessageW(
                                hwnd,
                                WM_NEXTDLGCTL,
                                Some(WPARAM(edit.0 as usize)),
                                Some(LPARAM(1)),
                            );
                        }
                    }
                }
                FIELD if wp.0 >> 16 == EN_CHANGE as usize => {
                    if let Ok(label) = GetDlgItem(Some(hwnd), INVALID) {
                        let _ = ShowWindow(label, SW_HIDE);
                    }
                }
                _ => return 0,
            },
            _ => return 0,
        }
        1
    }
}

pub(super) fn ask(hwnd: HWND, lang: &Catalog, hotspot: bool) -> Option<Ipv4Addr> {
    // Only an explicit Review gateway command reads local adapter data.
    // This is an editable suggestion. Discovery starts only after Connect.
    let suggestion = if hotspot {
        super::hotspot::suggestion()
    } else {
        None
    };
    let data = template(lang, hotspot, suggestion);
    // The modal call keeps the template alive. No application borrow, IP
    // history or pointer to caller-owned state crosses the message loop.
    let result = unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
        DialogBoxIndirectParamW(
            Some(instance),
            data.as_ptr().cast(),
            Some(hwnd),
            Some(dialog),
            LPARAM(0),
        )
    };
    let ip = Ipv4Addr::from(result as u32);
    private_host(ip).then_some(ip) // also excludes cancellation (0) and failure (-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hotspot_review_prompt_offers_a_gateway() {
        let lang = Catalog::load("en");
        let dialog = |auto, ip| {
            let bytes: Vec<_> = template(&lang, auto, ip)
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let words: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .collect();
            String::from_utf16_lossy(&words)
        };
        let ip = "172.20.10.1";
        assert!(dialog(true, Some(ip.parse().unwrap())).contains(ip));
        assert!(dialog(true, None).contains("No single Wi-Fi gateway"));
        assert!(!dialog(false, None).contains(ip));
    }
    #[test]
    fn only_private_and_shared_unicast_hosts() {
        for s in [
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.5",
            "100.64.0.1",
            "100.127.255.254",
        ] {
            assert!(private_host(s.parse().unwrap()), "{s}");
        }
        for s in [
            "0.0.0.0",
            "127.0.0.1",
            "169.254.0.1",
            "172.15.255.1",
            "172.32.0.1",
            "100.63.0.1",
            "100.128.0.1",
            "192.168.1.0",
            "10.0.0.255",
            "255.255.255.255",
        ] {
            assert!(!private_host(s.parse().unwrap()), "{s}");
        }
    }
}
