//! Read only the phone's battery domain on the active, verified tunnel.
//! Absence is normal on some versions of iOS. Never substitute PC power
//! information, cable presence or an estimate for an iPhone reading.
use idevice::{
    IdeviceError, RsdService, lockdown::LockdownClient, provider::RsdProvider,
    tcp::handle::AdapterHandle,
};
use plist::Value;
use std::time::Duration;

const DOMAIN: &str = "com.apple.mobile.battery";
const CAPACITY: &str = "BatteryCurrentCapacity";
const CHARGING: &str = "BatteryIsCharging";

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct PhoneBattery {
    pub percent: u8,
    pub charging: Option<bool>,
}

impl PhoneBattery {
    fn fields(capacity: &Value, charging: Option<&Value>) -> Option<Self> {
        let percent = capacity.as_unsigned_integer()?;
        (percent <= 100).then(|| Self {
            percent: percent as u8,
            charging: charging.and_then(Value::as_boolean),
        })
    }

    fn domain(value: &Value) -> Option<Self> {
        let d = value.as_dictionary()?;
        if d.get("HasBattery").and_then(Value::as_boolean) == Some(false) {
            return None;
        }
        Self::fields(d.get(CAPACITY)?, d.get(CHARGING))
    }
}

impl std::fmt::Display for PhoneBattery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}%", self.percent)?;
        match self.charging {
            Some(true) => f.write_str(" · Charging"),
            Some(false) => f.write_str(" · Not charging"),
            None => Ok(()),
        }
    }
}

/// A read-only client independent of the video, HID and lock-state services.
/// It holds no idle socket between polls. No usbmuxd or pairing fallback.
pub struct BatteryProbe {
    adapter: AdapterHandle,
    port: u16,
    single_keys: bool,
}

impl BatteryProbe {
    pub fn new(session: &crate::Session) -> Option<Self> {
        // Cache just the trusted service port, not the entire property and
        // service inventory. A new session always constructs a fresh probe.
        let port = session
            .rsd()
            .services
            .get(LockdownClient::rsd_service_name().as_ref())?
            .port;
        Some(Self {
            adapter: session.adapter().clone(),
            port,
            single_keys: false,
        })
    }

    pub async fn ask(&mut self) -> Option<PhoneBattery> {
        tokio::time::timeout(Duration::from_secs(2), self.query())
            .await
            .ok()?
    }

    async fn query(&mut self) -> Option<PhoneBattery> {
        let stream = self.adapter.connect_to_service_port(self.port).await.ok()?;
        let mut link = LockdownClient::from_stream(stream).await.ok()?;
        Self::read(&mut link, &mut self.single_keys).await
    }

    async fn read(link: &mut LockdownClient, single_keys: &mut bool) -> Option<PhoneBattery> {
        if !*single_keys {
            match link.get_value(None, Some(DOMAIN)).await {
                Ok(v) => return PhoneBattery::domain(&v),
                // Older providers sometimes accept only named properties.
                Err(IdeviceError::UnexpectedResponse(_)) => *single_keys = true,
                Err(_) => return None,
            }
        }
        let percent = link.get_value(Some(CAPACITY), Some(DOMAIN)).await.ok()?;
        let charging = link.get_value(Some(CHARGING), Some(DOMAIN)).await.ok();
        PhoneBattery::fields(&percent, charging.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(p: i64, charging: Value) -> Value {
        Value::Dictionary(plist::Dictionary::from_iter([
            (CAPACITY, Value::Integer(p.into())),
            (CHARGING, charging),
        ]))
    }

    #[test]
    fn zero_is_valid_and_charging_is_always_explicit() {
        let parse = |p, flag| PhoneBattery::domain(&battery(p, flag)).unwrap();
        assert_eq!(parse(0, true.into()).to_string(), "0% · Charging");
        assert_eq!(parse(100, false.into()).to_string(), "100% · Not charging");
        assert_eq!(parse(91, "yes".into()).to_string(), "91%");
        assert_eq!(
            PhoneBattery::fields(&64.into(), None).unwrap().charging,
            None
        );
    }

    #[tokio::test]
    async fn only_reads_the_battery_domain_and_remembers_named_key_providers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (client, mut phone) = tokio::io::duplex(4096);
        let mut link = LockdownClient::new(idevice::Idevice::new(Box::new(client), "test"));
        let server = async {
            for (key, value) in [
                (None, Some(battery(81, true.into()))),
                (None, None),
                (Some(CAPACITY), Some(82.into())),
                (Some(CHARGING), Some(false.into())),
                (Some(CAPACITY), Some(82.into())),
                (Some(CHARGING), None),
            ] {
                let mut buf = vec![0; phone.read_u32().await.unwrap() as usize];
                phone.read_exact(&mut buf).await.unwrap();
                let req: plist::Dictionary = plist::from_bytes(&buf).unwrap();
                assert_eq!(req["Request"].as_string(), Some("GetValue"));
                assert_eq!(req["Domain"].as_string(), Some("com.apple.mobile.battery"));
                assert_eq!(req.get("Key").and_then(Value::as_string), key);
                let mut reply = plist::Dictionary::new();
                if let Some(v) = value {
                    reply.insert("Value".into(), v);
                }
                buf.clear();
                Value::Dictionary(reply).to_writer_xml(&mut buf).unwrap();
                phone.write_u32(buf.len() as u32).await.unwrap();
                phone.write_all(&buf).await.unwrap();
            }
        };
        let reader = async {
            let mut keys = false;
            for expected in ["81% · Charging", "82% · Not charging", "82%"] {
                let value = BatteryProbe::read(&mut link, &mut keys).await.unwrap();
                assert_eq!(value.to_string(), expected);
            }
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(reader, server)
        })
        .await
        .unwrap();
    }

    #[test]
    fn impossible_or_missing_readings_never_render() {
        for p in [-1, 101, 255, 500, i64::MAX] {
            assert_eq!(PhoneBattery::domain(&battery(p, false.into())), None);
        }
        for value in [Value::Real(0.5), true.into(), "88".into()] {
            assert_eq!(PhoneBattery::fields(&value, None), None);
        }
        let mut absent = battery(67, true.into());
        absent
            .as_dictionary_mut()
            .unwrap()
            .insert("HasBattery".into(), false.into());
        assert_eq!(PhoneBattery::domain(&absent), None);
        assert_eq!(
            PhoneBattery::domain(&Value::Dictionary(Default::default())),
            None
        );
    }
}
