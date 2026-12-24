// SPDX-License-Identifier: GPL-2.0-or-later
//! What the check asks the memory bus, and nothing else.
//!
//! Ported from OpenRGB's ENESMBusControllerDetect.cpp and
//! ENESMBusController.cpp, reduced to recognising a controller. OpenRGB's
//! address change (remap), colour, mode and save writes are left out.

use std::fmt::Write as _;

/// The only addresses this program talks to. OpenRGB also uses 0x39-0x3D,
/// 0x4F, 0x66 and 0x67 for RAM lighting; they are left out because two sticks
/// never need them. The startup data (0x50-0x57), its page selectors
/// (0x30-0x37) and the power chips (0x48-0x4F) are out of reach.
pub const ADDRESSES: std::ops::RangeInclusive<u8> = 0x70..=0x77;
/// Every stick that has not been given its own address answers here.
pub const SHARED: u8 = 0x77;

const FIRMWARE: u16 = 0x1000;
const MICRON: u16 = 0x1030;
const LED_COUNT: u16 = 0x1C02;
/// Controllers that OpenRGB drives as RAM.
const KNOWN: [&str; 3] = ["DIMM_LED-0102", "DIMM_LED-0103", "AUDA0-E6K5-0101"];

/// One exchange on the bus. `Select` is the only one that sends something to
/// be stored: which register the next `Selected` returns. It changes no
/// colour, mode or address. There is no other write in this program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Read without a register: does anything answer?
    Presence,
    /// Read one of the registers that identify the controller family.
    Read(u8),
    /// Choose an information register.
    Select(u16),
    /// Read the chosen register.
    Selected,
}

/// Checked again by the Windows part directly before every exchange.
pub fn allowed(address: u8, request: Request) -> bool {
    ADDRESSES.contains(&address)
        && match request {
            Request::Presence | Request::Selected => true,
            Request::Read(register) => register == 0 || (0xA0..=0xAF).contains(&register),
            Request::Select(register) => {
                (FIRMWARE..FIRMWARE + 16).contains(&register)
                    || (MICRON..MICRON + 16).contains(&register)
                    || register == LED_COUNT
            }
        }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BusError {
    /// Nothing at this address. Expected for most addresses.
    NoAnswer,
    /// Anything else. The check stops at once.
    Failed(String),
}

pub trait Bus {
    /// Performs the requests in order without letting another program in
    /// between, and returns the last answer (0 for `Select`).
    fn run(&mut self, address: u8, requests: &[Request]) -> Result<u8, BusError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Ram {
        address: u8,
        firmware: String,
        leds: u8,
    },
    /// Recognised as the right family, but not a RAM controller we know.
    Unknown { address: u8, firmware: String },
    /// Something else answers here; it was only read once or a few times.
    Other { address: u8 },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub found: Vec<Found>,
    pub stopped: Option<String>,
}

pub fn look(bus: &mut impl Bus) -> Outcome {
    let mut outcome = Outcome::default();
    for address in ADDRESSES {
        match look_at(bus, address) {
            Ok(found) => outcome.found.push(found),
            Err(BusError::NoAnswer) => {}
            Err(BusError::Failed(why)) => {
                outcome.stopped = Some(format!("address 0x{address:02X}: {why}"));
                break;
            }
        }
    }
    outcome
}

fn look_at(bus: &mut impl Bus, address: u8) -> Result<Found, BusError> {
    match bus.run(address, &[Request::Presence]) {
        // Some controllers only answer when a register is named.
        Err(BusError::NoAnswer) => bus.run(address, &[Request::Read(0)])?,
        other => other?,
    };
    // Something is there now, so silence from here on is a fault.
    let mut ask = |requests: &[Request]| {
        bus.run(address, requests).map_err(|e| match e {
            BusError::NoAnswer => BusError::Failed("stopped answering halfway".into()),
            failed => failed,
        })
    };
    for i in 0..16 {
        if ask(&[Request::Read(0xA0 + i)])? != i {
            return Ok(Found::Other { address });
        }
    }
    let mut text = |start: u16| -> Result<String, BusError> {
        let mut bytes = Vec::new();
        for i in 0..16 {
            bytes.push(ask(&[Request::Select(start + i), Request::Selected])?);
        }
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Ok(bytes[..end]
            .iter()
            .map(|b| b.escape_ascii().to_string())
            .collect())
    };
    let maker = text(MICRON)?;
    let firmware = text(FIRMWARE)?;
    if maker == "Micron" || !KNOWN.contains(&firmware.as_str()) {
        return Ok(Found::Unknown { address, firmware });
    }
    let leds = ask(&[Request::Select(LED_COUNT), Request::Selected])?;
    Ok(Found::Ram {
        address,
        firmware,
        leds,
    })
}

/// The text shown and saved.
pub fn report(outcome: &Outcome) -> String {
    let mut out = String::new();
    let ram = |f: &&Found| matches!(f, Found::Ram { .. });
    let shared = |f: &Found| {
        matches!(
            f,
            Found::Ram {
                address: SHARED,
                ..
            }
        )
    };
    let own = outcome
        .found
        .iter()
        .filter(ram)
        .filter(|f| !shared(f))
        .count();
    let waiting = outcome.found.iter().any(shared);
    let summary = if let Some(why) = &outcome.stopped {
        format!("STOPPED at the first error, nothing more was tried.\nNo colour or setting was changed. Send ram-check.txt back.\n{why}")
    } else {
        match (own, waiting) {
            (0, false) => "No RAM lighting found.".into(),
            (0, true) => "RAM lighting found. All sticks still share one address.".into(),
            (n, false) => format!("RAM lighting found: {n} stick(s)."),
            (n, true) => format!(
                "RAM lighting found: {n} stick(s), and at least one more on the shared address."
            ),
        }
    };
    let _ = writeln!(out, "{summary}\n");
    for found in &outcome.found {
        let _ = match found {
            Found::Ram {
                address,
                firmware,
                leds,
            } => writeln!(
                out,
                "0x{address:02X}  RAM lighting, {firmware}, {leds} lights"
            ),
            Found::Unknown { address, firmware } => {
                writeln!(
                    out,
                    "0x{address:02X}  unknown lighting chip \"{firmware}\", left alone"
                )
            }
            Found::Other { address } => {
                writeln!(out, "0x{address:02X}  another part, left alone")
            }
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Simulated sticks. Panics on anything outside the allowed list.
    #[derive(Default)]
    struct Sim {
        chips: BTreeMap<u8, Chip>,
        log: Vec<(u8, Request)>,
        fail_at: Option<usize>,
    }
    struct Chip {
        firmware: &'static str,
        maker: &'static str,
        family: bool,
        named_only: bool,
        pointer: u16,
    }
    fn stick(firmware: &'static str) -> Chip {
        Chip {
            firmware,
            maker: "",
            family: true,
            named_only: false,
            pointer: 0,
        }
    }
    impl Bus for Sim {
        fn run(&mut self, address: u8, requests: &[Request]) -> Result<u8, BusError> {
            let mut last = 0;
            for &request in requests {
                assert!(allowed(address, request), "0x{address:02X} {request:?}");
                self.log.push((address, request));
                if self.fail_at == Some(self.log.len()) {
                    return Err(BusError::Failed("test".into()));
                }
                let chip = self.chips.get_mut(&address).ok_or(BusError::NoAnswer)?;
                let char_at = |s: &str, i: u16| s.as_bytes().get(usize::from(i)).copied();
                last = match request {
                    Request::Presence if chip.named_only => return Err(BusError::NoAnswer),
                    Request::Presence | Request::Read(0) => 0,
                    Request::Read(r) if chip.family => r - 0xA0,
                    Request::Read(_) => 0xFF,
                    Request::Select(r) => {
                        chip.pointer = r;
                        0
                    }
                    Request::Selected => match chip.pointer {
                        LED_COUNT => 8,
                        r if r >= MICRON => char_at(chip.maker, r - MICRON).unwrap_or(0),
                        r => char_at(chip.firmware, r - FIRMWARE).unwrap_or(0),
                    },
                };
            }
            Ok(last)
        }
    }

    const Z5: &str = "AUDA0-E6K5-0101";

    #[test]
    fn finds_two_sticks_with_their_own_address() {
        let mut sim = Sim::default();
        sim.chips.insert(0x70, stick(Z5));
        let mut second = stick(Z5);
        second.named_only = true;
        sim.chips.insert(0x71, second);
        let outcome = look(&mut sim);
        let ram = |address| Found::Ram {
            address,
            firmware: Z5.into(),
            leds: 8,
        };
        assert_eq!(outcome.found, [ram(0x70), ram(0x71)]);
        assert!(report(&outcome).starts_with("RAM lighting found: 2 stick(s)."));
    }

    #[test]
    fn sticks_on_the_shared_address_are_reported_and_not_moved() {
        let mut sim = Sim::default();
        sim.chips.insert(SHARED, stick(Z5));
        assert!(report(&look(&mut sim)).contains("still share one address"));
    }

    #[test]
    fn other_parts_never_get_a_register_choice() {
        let mut sim = Sim::default();
        let mut other = stick("");
        other.family = false;
        sim.chips.insert(0x72, other);
        assert_eq!(look(&mut sim).found, [Found::Other { address: 0x72 }]);
        assert!(!sim.log.iter().any(|(_, r)| matches!(r, Request::Select(_))));
    }

    #[test]
    fn unknown_and_micron_chips_are_left_alone() {
        let mut sim = Sim::default();
        sim.chips.insert(0x70, stick("LED-0116"));
        let mut micron = stick(Z5);
        micron.maker = "Micron";
        sim.chips.insert(0x71, micron);
        let outcome = look(&mut sim);
        assert!(outcome
            .found
            .iter()
            .all(|f| matches!(f, Found::Unknown { .. })));
        assert!(report(&outcome).starts_with("No RAM lighting found."));
    }

    #[test]
    fn an_error_at_any_moment_ends_all_traffic() {
        let fresh = || {
            let mut sim = Sim::default();
            sim.chips.insert(0x70, stick(Z5));
            sim.chips.insert(0x71, stick(Z5));
            sim
        };
        let mut whole = fresh();
        look(&mut whole);
        for n in 1..=whole.log.len() {
            let mut sim = fresh();
            sim.fail_at = Some(n);
            let outcome = look(&mut sim);
            assert_eq!(sim.log.len(), n);
            assert!(report(&outcome).starts_with("STOPPED"));
        }
    }

    #[test]
    fn everything_but_the_listed_requests_is_refused() {
        for address in 0..=u8::MAX {
            let ours = (0x70..=0x77).contains(&address);
            assert_eq!(allowed(address, Request::Presence), ours);
            assert_eq!(allowed(address, Request::Selected), ours);
            for register in 0..=u8::MAX {
                let ok = ours && (register == 0 || (0xA0..=0xAF).contains(&register));
                assert_eq!(allowed(address, Request::Read(register)), ok);
            }
        }
        // Colours, direct mode, mode, apply/save, slot and address registers.
        for register in 0x8000..=0x81FF {
            assert!(!allowed(0x70, Request::Select(register)));
        }
    }
}
