//! Companion interfaces: HID module API 5.
//!
//! API 5 is the API 1 protocol (messages keep `"v":1`) plus transport calls to
//! further HID interfaces of the *same physical device*. A module that needs
//! them declares API 5 only, so a host without this extension refuses it before
//! any I/O instead of sending every report to the main interface.
//!
//! The signed [`Policy`] in the package lists each interface under a port
//! number. The daemon resolves and opens them; a module can neither name nor
//! reach anything else. Port 0 is always the interface the module was assigned.
use crate::{ErrorCode, InterfaceInfo, ModuleError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Value in `hello`, the package manifest and the catalog.
pub const API: u32 = 5;
pub const VERSION: u32 = 1;
/// Highest port number; also the most companions one device can have.
pub const MAX_PORT: u8 = 4;

/// Signed package permission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub version: u32,
    pub interfaces: Vec<Interface>,
}

/// One further interface of the device `vid:pid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub port: u8,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
    /// `None` takes the lowest usage on that interface and page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<u16>,
}

impl Policy {
    pub fn validate(&self) -> Result<(), ModuleError> {
        let mut ports = BTreeSet::new();
        if self.version != VERSION
            || self.interfaces.is_empty()
            || self.interfaces.len() > 1024
            || self.interfaces.iter().any(|i| {
                i.port == 0
                    || i.port > MAX_PORT
                    || i.interface < 0
                    || !ports.insert((i.vid, i.pid, i.port))
            })
        {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "invalid companion policy",
            ));
        }
        Ok(())
    }

    /// The companions of one device model, in port order.
    pub fn for_device(&self, main: &InterfaceInfo) -> Vec<Interface> {
        let mut out: Vec<_> = self
            .interfaces
            .iter()
            .filter(|i| i.vid == main.vid && i.pid == main.pid)
            .cloned()
            .collect();
        out.sort_by_key(|i| i.port);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(port: u8) -> Interface {
        Interface {
            port,
            vid: 1,
            pid: 2,
            interface: 3,
            usage_page: 0xff00,
            usage: None,
        }
    }

    #[test]
    fn policy_refuses_the_main_port_duplicates_and_unknown_versions() {
        let ok = Policy {
            version: VERSION,
            interfaces: vec![rule(2), rule(1)],
        };
        ok.validate().unwrap();
        for bad in [
            Policy {
                version: VERSION + 1,
                ..ok.clone()
            },
            Policy {
                interfaces: vec![],
                ..ok.clone()
            },
            Policy {
                interfaces: vec![rule(0)],
                ..ok.clone()
            },
            Policy {
                interfaces: vec![rule(MAX_PORT + 1)],
                ..ok.clone()
            },
            Policy {
                interfaces: vec![rule(1), rule(1)],
                ..ok.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(serde_json::from_str::<Policy>(
            r#"{"version":1,"interfaces":[{"port":1,"vid":1,"pid":2,"interface":3,"usage_page":4,"path":"x"}]}"#
        )
        .is_err());
        let mut main = InterfaceInfo {
            vid: 1,
            pid: 2,
            interface: 1,
            usage_page: 1,
            usage: 1,
            product: None,
        };
        let ports =
            |m: &InterfaceInfo| -> Vec<u8> { ok.for_device(m).iter().map(|i| i.port).collect() };
        assert_eq!(ports(&main), [1, 2]);
        main.pid = 3;
        assert!(ports(&main).is_empty());
    }
}
