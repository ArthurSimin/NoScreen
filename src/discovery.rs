use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
};

use anyhow::Result;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo, instance_name_unescaped};

use crate::wire::Pairing;

const SERVICE: &str = "_noscreen._tcp.local.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Computer {
    pub name: String,
    pub endpoint: SocketAddr,
    pub fingerprint: [u8; 32],
}

pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertisement {
    pub fn start(pairing: Pairing) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
        #[cfg(windows)]
        let hostname = std::env::var("COMPUTERNAME").ok();
        let computer = hostname
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "NoScreen PC".into());
        let computer: String = computer
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(42)
            .collect();
        let id = URL_SAFE_NO_PAD.encode(pairing.fingerprint);
        let host = format!(
            "noscreen-{:02x}{:02x}{:02x}{:02x}.local.",
            pairing.fingerprint[0],
            pairing.fingerprint[1],
            pairing.fingerprint[2],
            pairing.fingerprint[3]
        );
        let info = ServiceInfo::new(
            SERVICE,
            &computer,
            &host,
            pairing.address.ip().to_string(),
            pairing.address.port(),
            &[("id", id.as_str()), ("v", "3"), ("name", computer.as_str())][..],
        )?;
        let daemon = ServiceDaemon::new()?;
        let fullname = info.get_fullname().to_owned();
        daemon.register(info)?;
        Ok(Self { daemon, fullname })
    }
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        if let Ok(status) = self.daemon.unregister(&self.fullname) {
            let _ = status.recv_timeout(std::time::Duration::from_millis(200));
        }
        let _ = self.daemon.shutdown();
    }
}

pub struct Nearby {
    daemon: ServiceDaemon,
    receiver: mdns_sd::Receiver<ServiceEvent>,
    entries: BTreeMap<String, Computer>,
}

impl Nearby {
    pub fn browse() -> Result<Self> {
        let daemon = ServiceDaemon::new()?;
        let receiver = daemon.browse(SERVICE)?;
        Ok(Self {
            daemon,
            receiver,
            entries: BTreeMap::new(),
        })
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                ServiceEvent::ServiceResolved(service) => {
                    if service.get_property_val_str("v") != Some("3") {
                        continue;
                    }
                    let Some(fingerprint) = service
                        .get_property_val_str("id")
                        .and_then(|value| URL_SAFE_NO_PAD.decode(value).ok())
                        .and_then(|bytes| bytes.try_into().ok())
                    else {
                        continue;
                    };
                    let Some(address) = service.get_addresses_v4().into_iter().min() else {
                        continue;
                    };
                    let name = service
                        .get_property_val_str("name")
                        .map(str::to_owned)
                        .unwrap_or_else(|| instance_name_unescaped(service.get_fullname()));
                    let computer = Computer {
                        name,
                        fingerprint,
                        endpoint: SocketAddr::new(IpAddr::V4(address), service.get_port()),
                    };
                    let key = service.get_fullname().to_owned();
                    if self.entries.get(&key) != Some(&computer) {
                        self.entries.insert(key, computer);
                        changed = true;
                    }
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    changed |= self.entries.remove(&name).is_some()
                }
                _ => {}
            }
        }
        changed
    }

    pub fn computers(&self) -> impl Iterator<Item = &Computer> {
        self.entries.values()
    }
}

impl Drop for Nearby {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(SERVICE);
        let _ = self.daemon.shutdown();
    }
}
