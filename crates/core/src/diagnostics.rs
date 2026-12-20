//! Connection guidance for the viewer. Only report observations from discovery
//! and the requested connection. A silent phone may be asleep, on another
//! network or behind client isolation. Silence says nothing about its trust.

use crate::{DeviceInfo, DeviceList, Transport, UsbmuxdMissing, WifiUnanswered};

/// Outcomes of the two independent discovery paths. Neither error prevents a
/// saved phone or a phone found over the other transport from being listed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Discovery {
    pub(crate) wifi_failed: bool,
    pub(crate) usb_failed: bool,
}

impl Discovery {
    /// Recompute when selecting another device from the same list.
    pub fn diagnostic(
        self,
        phone: Option<&DeviceInfo>,
        saved: bool,
        unreadable: bool,
    ) -> ConnectionDiagnostic {
        use ConnectionDiagnostic::*;
        if let Some(phone) = phone {
            if phone.unsupported.is_some() {
                return UnsupportedOs;
            }
            if phone.setup.is_some() {
                return SetupRequired;
            }
            if phone.error.is_some() {
                return ConnectionDiagnostic::mux_failure(phone.transports.first().copied());
            }
            if phone.transports.contains(&Transport::Wifi) {
                return WifiFound;
            }
        }
        if saved {
            return if self.wifi_failed {
                WifiDiscoveryFailed
            } else if phone.is_some_and(|d| d.transports.contains(&Transport::Usb)) {
                WifiSaved
            } else {
                WifiUnanswered
            };
        }
        if unreadable {
            PairingUnreadable
        } else if phone.is_some_and(|d| d.transports.contains(&Transport::Usb)) {
            UsbFound
        } else if self.usb_failed {
            UsbUnavailable
        } else {
            NoDevice
        }
    }
}

impl DeviceList {
    /// Guidance for the selected viewer row, or for an empty device list.
    pub fn diagnostic(&self, selected: usize) -> ConnectionDiagnostic {
        let phone = self.devices.get(selected);
        let saved = phone.is_some_and(|p| self.wifi_saved.contains(&p.udid));
        self.discovery
            .diagnostic(phone, saved, self.wifi_unreadable)
    }
}

/// Safe to display or copy. No addresses, device identifiers, secrets or raw
/// driver messages are held in a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionDiagnostic {
    NoDevice,
    UsbUnavailable,
    UsbFound,
    UsbLive,
    UsbConnectionFailed,
    SetupRequired,
    UnsupportedOs,
    WifiSaved,
    WifiFound,
    WifiLive,
    WifiDiscoveryFailed,
    WifiUnanswered,
    NoPairing,
    PairingUnreadable,
    PairingWriteFailed,
    PairingUnavailable,
    PairingNoReply,
    PairingIncomplete,
    PairingFailed,
    PairingApprovalTimeout,
    PairingCodeUnverified,
    PairingCodeInterrupted,
    PairingCodeExpired,
    PairingRejected,
    IdentityMismatch,
    AddressFailed,
    WifiUnreachable,
    WifiReachTimeout,
    WifiHandshakeTimeout,
    WifiInterrupted,
    WifiTunnelFailed,
    WifiTunnelTimeout,
    ConnectionTimedOut,
}

impl ConnectionDiagnostic {
    /// Never infer a rejection from free-form error text. An unrelated video
    /// or input error must not override the most recent connection status.
    pub fn from_error(error: &anyhow::Error) -> Option<Self> {
        if let Some(d) = error.downcast_ref::<Self>() {
            Some(*d)
        } else if error.is::<WifiUnanswered>() {
            Some(Self::WifiUnanswered)
        } else if error.is::<UsbmuxdMissing>() {
            Some(Self::UsbUnavailable)
        } else {
            None
        }
    }

    pub fn for_transport(transport: Transport) -> Self {
        match transport {
            Transport::Usb => Self::UsbLive,
            Transport::Wifi => Self::WifiLive,
        }
    }

    pub(crate) fn mux_failure(transport: Option<Transport>) -> Self {
        match transport {
            Some(Transport::Usb) => Self::UsbConnectionFailed,
            Some(Transport::Wifi) => Self::WifiUnreachable,
            None => Self::UsbUnavailable,
        }
    }

    pub fn title(self) -> &'static str {
        self.message().0
    }

    pub fn advice(self) -> &'static str {
        self.message().1
    }

    fn message(self) -> (&'static str, &'static str) {
        use ConnectionDiagnostic::*;
        match self {
            NoDevice => (
                "No iPhone found",
                "Check the USB connection or pair an unlocked iPhone on the same Wi-Fi network.",
            ),
            UsbUnavailable => (
                "USB service unavailable",
                "Open Apple Devices, check the USB connection and refresh. Saved Wi-Fi pairings work independently.",
            ),
            UsbFound => (
                "Found over USB",
                "Choose View Screen. For wireless use, pair over Wi-Fi once.",
            ),
            UsbLive => (
                "Connected over USB",
                "Keep the cable connected while viewing.",
            ),
            UsbConnectionFailed => (
                "USB connection failed",
                "Unlock the iPhone, reconnect its data cable and check that Apple Devices sees it.",
            ),
            SetupRequired => (
                "iPhone setup required",
                "Unlock the iPhone and finish the setup step shown for this device.",
            ),
            UnsupportedOs => (
                "iOS update required",
                "Screen sharing needs iOS 27 or later. Check Software Update on the iPhone.",
            ),
            WifiSaved => (
                "Wi-Fi pairing saved",
                "To use Wi-Fi, wake the iPhone on this network and refresh. No new code is needed.",
            ),
            WifiFound => (
                "Found on Wi-Fi",
                "Choose View Screen to connect. Keep the phone awake while connecting.",
            ),
            WifiLive => (
                "Connected over Wi-Fi",
                "Stay on the same local network while viewing.",
            ),
            WifiDiscoveryFailed => (
                "Wi-Fi discovery failed",
                "Check this PC’s network connection and refresh. The Wi-Fi pairing is still saved.",
            ),
            WifiUnanswered => (
                "Saved iPhone didn’t reply",
                "Wake and unlock it on the same Wi-Fi. Guest networks may isolate devices. Your pairing is still saved.",
            ),
            NoPairing => (
                "No saved Wi-Fi pairing",
                "Check the Windows account used to pair. For first use, choose Pair over Wi-Fi.",
            ),
            PairingUnreadable => (
                "Wi-Fi pairing unreadable",
                "Check your Windows account and access to DeviceSteer’s local data. Keep the existing files.",
            ),
            PairingWriteFailed => (
                "Couldn’t save pairing",
                "Check free disk space and access to DeviceSteer’s local data, then retry.",
            ),
            PairingUnavailable => (
                "Pairing service unavailable",
                "Use the same trusted Wi-Fi. Check that Windows allows DeviceSteer on private networks.",
            ),
            PairingNoReply => (
                "No iPhone reached this PC",
                "Pair again on trusted home Wi-Fi. School and guest networks can block device discovery.",
            ),
            PairingIncomplete => (
                "Incomplete pairing data",
                "The iPhone sent incomplete pairing data. Unlock it and retry. Your saved files are unchanged.",
            ),
            PairingFailed => (
                "Pairing stopped before the code",
                "Keep the iPhone unlocked. Try again and select DeviceSteer in Developer Mode.",
            ),
            PairingApprovalTimeout => (
                "Timed out before the code",
                "The iPhone connected but setup timed out. Unlock it, try again and approve pairing on the phone.",
            ),
            PairingCodeUnverified => (
                "Couldn’t verify the pairing code",
                "Try again. Enter the new six digits from this PC only when the iPhone asks for the DeviceSteer code.",
            ),
            PairingCodeInterrupted => (
                "Pairing interrupted at code step",
                "The iPhone connected but verification stopped. Dismiss its prompt, try again and use the new code.",
            ),
            PairingCodeExpired => (
                "Pairing code expired",
                "Try again and select DeviceSteer on your iPhone. Use the new code while it’s on screen.",
            ),
            PairingRejected => (
                "iPhone rejected pairing",
                "Unlock your iPhone and retry the saved connection. Pair again only if you forgot this PC or the rejection continues.",
            ),
            IdentityMismatch => (
                "Couldn’t verify iPhone",
                "Refresh and select the same saved iPhone. If using a private IP, check the address.",
            ),
            AddressFailed => (
                "Private IP check failed",
                "Check the iPhone’s private IPv4 address. If this network blocks direct discovery, try USB.",
            ),
            WifiUnreachable => (
                "Wi-Fi connection failed",
                "Check that the phone and PC can reach each other on this network. Try USB on guest Wi-Fi.",
            ),
            WifiReachTimeout => (
                "iPhone connection timed out",
                "The phone was found. Wake it and check that the network allows devices to reach each other.",
            ),
            WifiHandshakeTimeout => (
                "Wi-Fi verification timed out",
                "The phone answered. Keep it unlocked and retry the connection. Your pairing is still saved.",
            ),
            WifiInterrupted => (
                "Wi-Fi connection interrupted",
                "Unlock the iPhone and retry verification. Your pairing is still saved.",
            ),
            WifiTunnelFailed => (
                "Wi-Fi tunnel failed",
                "Pairing verified. Keep the phone awake and try again on a stable network or use USB.",
            ),
            WifiTunnelTimeout => (
                "Wi-Fi tunnel timed out",
                "Pairing verified. Keep the phone awake and retry, or connect by USB.",
            ),
            ConnectionTimedOut => (
                "Connection timed out",
                "Unlock the iPhone and retry. Check the data cable or local network.",
            ),
        }
    }
}

impl std::fmt::Display for ConnectionDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}. {}", self.title(), self.advice())
    }
}

impl std::error::Error for ConnectionDiagnostic {}
