// SPDX-License-Identifier: GPL-2.0-or-later
//! Everything these programs can ask of the memory bus.
//!
//! Register numbers and values come from OpenRGB's ENESMBusController.

/// The only addresses these programs talk to. OpenRGB also uses 0x39-0x3D,
/// 0x4F, 0x66 and 0x67 for RAM lighting; they are left out because up to four
/// sticks never need them. The startup data (0x50-0x57), its page selectors
/// (0x30-0x37) and the power chips (0x48-0x4F) are out of reach.
pub const ADDRESSES: std::ops::RangeInclusive<u8> = 0x70..=0x77;
/// Every stick that has not been given its own address answers here.
pub const SHARED: u8 = 0x77;
/// Memory slots of a desktop board.
pub const SLOTS: u8 = 4;
/// Lights the controller can hold.
pub const MAX_LEDS: u8 = 10;

pub const FIRMWARE: u16 = 0x1000;
pub const MICRON: u16 = 0x1030;
pub const LED_COUNT: u16 = 0x1C02;
const COLOURS: u16 = 0x8100;
const DIRECT: u16 = 0x8020;
const APPLY: u16 = 0x80A0;
const SLOT: u16 = 0x80F8;
const ADDRESS: u16 = 0x80F9;

/// How much a program is allowed to do. Set once, when the bus is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limits {
    /// Recognise controllers, change nothing.
    Look,
    /// Also show colours.
    Lights,
    /// Also give sticks that share one address their own.
    LightsAndAddresses,
}

/// One exchange on the bus.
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
    /// Choose a register and fill it.
    Write(Write),
}

/// Every change these programs can make. None of them is kept by the stick
/// when the power goes; the controller's save command (0xAA to the apply
/// register) cannot be expressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// Show our colours (true) or the stick's own effect (false).
    Direct(bool),
    /// Put the choice above into effect.
    Apply,
    /// Colour of one light.
    Light { index: u8, rgb: [u8; 3] },
    /// The stick in this memory slot listens to the next `Address`.
    Slot(u8),
    /// The address that stick answers to until the power goes.
    Address(u8),
}

impl Write {
    /// The register and what goes into it.
    pub fn parts(self) -> (u16, Data) {
        match self {
            Write::Direct(on) => (DIRECT, Data::Byte(on.into())),
            Write::Apply => (APPLY, Data::Byte(1)),
            // The controller stores red, blue, green.
            Write::Light {
                index,
                rgb: [r, g, b],
            } => (COLOURS + u16::from(index) * 3, Data::Three([r, b, g])),
            Write::Slot(slot) => (SLOT, Data::Byte(slot)),
            Write::Address(address) => (ADDRESS, Data::Byte(address << 1)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Data {
    Byte(u8),
    Three([u8; 3]),
}

/// Checked again by the Windows part directly before every exchange.
pub fn allowed(limits: Limits, address: u8, request: Request) -> bool {
    ADDRESSES.contains(&address)
        && match request {
            Request::Presence | Request::Selected => true,
            Request::Read(register) => register == 0 || (0xA0..=0xAF).contains(&register),
            Request::Select(register) => {
                (FIRMWARE..FIRMWARE + 16).contains(&register)
                    || (MICRON..MICRON + 16).contains(&register)
                    || register == LED_COUNT
            }
            Request::Write(write) => match write {
                Write::Direct(_) | Write::Apply => limits != Limits::Look && address != SHARED,
                Write::Light { index, .. } => {
                    limits != Limits::Look && address != SHARED && index < MAX_LEDS
                }
                Write::Slot(slot) => {
                    limits == Limits::LightsAndAddresses && address == SHARED && slot < SLOTS
                }
                Write::Address(new) => {
                    limits == Limits::LightsAndAddresses
                        && address == SHARED
                        && (0x70..0x70 + SLOTS).contains(&new)
                }
            },
        }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BusError {
    /// Nothing at this address. Expected for most addresses.
    NoAnswer,
    /// Anything else. The caller stops at once.
    Failed(String),
}

pub trait Bus {
    /// Performs the requests in order without letting another program in
    /// between, and returns the last answer (0 for `Select` and `Write`).
    fn run(&mut self, address: u8, requests: &[Request]) -> Result<u8, BusError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Limits; 3] = [Limits::Look, Limits::Lights, Limits::LightsAndAddresses];

    #[test]
    fn no_request_leaves_the_lighting_addresses() {
        let writes = [
            Write::Direct(true),
            Write::Apply,
            Write::Light {
                index: 0,
                rgb: [1, 2, 3],
            },
            Write::Slot(1),
            Write::Address(0x71),
        ];
        for limits in ALL {
            for address in (0..=u8::MAX).filter(|a| !(0x70..=0x77).contains(a)) {
                assert!(!allowed(limits, address, Request::Presence));
                assert!(!allowed(limits, address, Request::Selected));
                for register in 0..=u8::MAX {
                    assert!(!allowed(limits, address, Request::Read(register)));
                }
                for register in 0..=u16::MAX {
                    assert!(!allowed(limits, address, Request::Select(register)));
                }
                for write in writes {
                    assert!(!allowed(limits, address, Request::Write(write)));
                }
            }
        }
    }

    #[test]
    fn looking_never_writes_and_choosing_reaches_information_only() {
        for address in ADDRESSES {
            for on in [false, true] {
                let write = Request::Write(Write::Direct(on));
                assert!(!allowed(Limits::Look, address, write));
            }
            for value in 0..=u8::MAX {
                let light = Write::Light {
                    index: value,
                    rgb: [0; 3],
                };
                for write in [
                    light,
                    Write::Slot(value),
                    Write::Address(value),
                    Write::Apply,
                ] {
                    assert!(!allowed(Limits::Look, address, Request::Write(write)));
                }
            }
            for register in 0x2000..=u16::MAX {
                assert!(!allowed(Limits::Look, address, Request::Select(register)));
            }
        }
    }

    #[test]
    fn colours_stay_in_the_colour_memory_and_nothing_can_be_saved() {
        for index in 0..=u8::MAX {
            let write = Write::Light {
                index,
                rgb: [1, 2, 3],
            };
            let ok = allowed(Limits::Lights, 0x71, Request::Write(write));
            assert_eq!(ok, index < 10);
            if ok {
                let (register, data) = write.parts();
                assert!((0x8100..=0x811B).contains(&register));
                assert_eq!(data, Data::Three([1, 3, 2]));
            }
        }
        assert_eq!(Write::Apply.parts(), (0x80A0, Data::Byte(1)));
        assert_eq!(Write::Direct(true).parts(), (0x8020, Data::Byte(1)));
        // Colours never go to several sticks at once.
        assert!(!allowed(
            Limits::LightsAndAddresses,
            SHARED,
            Request::Write(Write::Apply)
        ));
    }

    #[test]
    fn addresses_need_permission_and_stay_in_the_range() {
        for value in 0..=u8::MAX {
            for address in ADDRESSES {
                let slot = Request::Write(Write::Slot(value));
                let new = Request::Write(Write::Address(value));
                assert!(!allowed(Limits::Lights, address, slot));
                assert!(!allowed(Limits::Lights, address, new));
                let full = Limits::LightsAndAddresses;
                assert_eq!(allowed(full, address, slot), address == SHARED && value < 4);
                assert_eq!(
                    allowed(full, address, new),
                    address == SHARED && (0x70..=0x73).contains(&value)
                );
            }
        }
        assert_eq!(Write::Address(0x71).parts(), (0x80F9, Data::Byte(0xE2)));
    }
}
