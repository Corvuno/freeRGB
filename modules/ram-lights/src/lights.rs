// SPDX-License-Identifier: GPL-2.0-or-later
//! Shows colours on the sticks for one client, and hands them back.
//!
//! The order of the writes follows OpenRGB's ENESMBusController::SetDirect
//! and SetAllColorsDirect, and the address change its detector.

use crate::bus::{Bus, BusError, Request, Write, MAX_LEDS, SHARED, SLOTS};
use crate::check::{answers, look, look_at, Found};
use std::time::{Duration, SystemTime};

/// The only controller whose colour memory is known to sit where
/// `Write::Light` puts it.
const FIRMWARE: &str = "AUDA0-E6K5-0101";
/// The client reports every second. A longer silence means the PC slept, and
/// the sticks may have forgotten everything.
const SLEPT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// A stick no longer answers, as after sleep. Looking again may help.
    Lost,
    /// Any other error. Nothing more is sent.
    Stopped(String),
}

impl From<BusError> for Fault {
    fn from(error: BusError) -> Self {
        match error {
            BusError::NoAnswer => Fault::Lost,
            BusError::Failed(why) => Fault::Stopped(why),
        }
    }
}

/// Remembers the first error on the bus for as long as the service runs, so
/// that no new connection starts the traffic again.
#[derive(Debug, Default)]
pub struct Stop(Option<String>);

impl Stop {
    pub const fn new() -> Self {
        Self(None)
    }

    pub fn check(&self) -> Result<(), Fault> {
        match &self.0 {
            Some(why) => Err(Fault::Stopped(why.clone())),
            None => Ok(()),
        }
    }

    /// Passes a result on and remembers an error that ends all traffic.
    pub fn note<T>(&mut self, result: Result<T, Fault>) -> Result<T, Fault> {
        if let (None, Err(Fault::Stopped(why))) = (&self.0, &result) {
            self.0 = Some(why.clone());
        }
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stick {
    pub address: u8,
    pub leds: u8,
    direct: bool,
    shown: Vec<Option<[u8; 3]>>,
    wanted: Vec<[u8; 3]>,
}

pub struct Lights<B> {
    bus: B,
    sticks: Vec<Stick>,
    /// Sticks that share one address and may not be given their own.
    pub shared: bool,
    fault: Option<Fault>,
    heard: SystemTime,
}

impl<B: Bus> Lights<B> {
    pub fn open(mut bus: B, give_addresses: bool, now: SystemTime) -> Result<Self, Fault> {
        if give_addresses {
            separate(&mut bus)?;
        }
        let outcome = look(&mut bus);
        if let Some(why) = outcome.stopped {
            return Err(Fault::Stopped(why));
        }
        let mut shared = false;
        let mut sticks = Vec::new();
        for found in outcome.found {
            match found {
                Found::Ram {
                    address, firmware, ..
                } if address == SHARED => shared |= firmware == FIRMWARE,
                Found::Ram {
                    address,
                    firmware,
                    leds,
                } if firmware == FIRMWARE && (1..=MAX_LEDS).contains(&leds) => {
                    sticks.push(Stick {
                        address,
                        leds,
                        direct: false,
                        shown: vec![None; leds.into()],
                        wanted: Vec::new(),
                    });
                }
                _ => {}
            }
        }
        Ok(Self {
            bus,
            sticks,
            shared,
            fault: None,
            heard: now,
        })
    }

    pub fn sticks(&self) -> impl Iterator<Item = (u8, u8)> + '_ {
        self.sticks.iter().map(|s| (s.address, s.leds))
    }

    /// The client is still there. Repairs the lights after sleep.
    pub fn alive(&mut self, now: SystemTime) -> Result<(), Fault> {
        let slept = now.duration_since(self.heard).is_ok_and(|gap| gap > SLEPT);
        self.heard = now;
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        if slept {
            for stick in &mut self.sticks {
                if stick.direct {
                    stick.direct = false;
                    stick.shown.fill(None);
                }
            }
            for i in 0..self.sticks.len() {
                if !self.sticks[i].wanted.is_empty() {
                    self.show(i)?;
                }
            }
        }
        Ok(())
    }

    /// Shows one colour per light. `None`: no such stick or a wrong count.
    pub fn light(
        &mut self,
        address: u8,
        colours: &[[u8; 3]],
        now: SystemTime,
    ) -> Option<Result<(), Fault>> {
        let i = self.sticks.iter().position(|s| s.address == address)?;
        if colours.len() != usize::from(self.sticks[i].leds) {
            return None;
        }
        if let Err(fault) = self.alive(now) {
            return Some(Err(fault));
        }
        self.sticks[i].wanted = colours.to_vec();
        Some(self.show(i))
    }

    fn show(&mut self, i: usize) -> Result<(), Fault> {
        let stick = &mut self.sticks[i];
        let result = show(&mut self.bus, stick).map_err(Fault::from);
        if let Err(fault) = &result {
            self.fault = Some(fault.clone());
        }
        result
    }

    /// Gives a stick back to its own effect. After a fault nothing is sent.
    pub fn release(&mut self, address: u8) -> Result<(), Fault> {
        if self.fault.is_some() {
            return Ok(());
        }
        let Some(stick) = self.sticks.iter_mut().find(|s| s.address == address) else {
            return Ok(());
        };
        stick.wanted.clear();
        if !stick.direct {
            return Ok(());
        }
        stick.direct = false;
        stick.shown.fill(None);
        let result = self
            .bus
            .run(address, &[Request::Write(Write::Direct(false))])
            .and_then(|_| self.bus.run(address, &[Request::Write(Write::Apply)]))
            .map(|_| ())
            .map_err(Fault::from);
        if let Err(fault) = &result {
            self.fault = Some(fault.clone());
        }
        result
    }

    /// Hands back every stick, up to the first error.
    pub fn release_all(&mut self) -> Result<(), Fault> {
        let addresses: Vec<u8> = self.sticks.iter().map(|s| s.address).collect();
        addresses.into_iter().try_for_each(|a| self.release(a))
    }

    /// Another lighting program appeared: leave the bus to it, without a word.
    pub fn abandon(&mut self) {
        self.sticks.clear();
    }
}

fn show(bus: &mut impl Bus, stick: &mut Stick) -> Result<(), BusError> {
    if !stick.direct {
        bus.run(stick.address, &[Request::Write(Write::Direct(true))])?;
        bus.run(stick.address, &[Request::Write(Write::Apply)])?;
        stick.direct = true;
    }
    for (index, (&rgb, shown)) in (0u8..).zip(stick.wanted.iter().zip(&mut stick.shown)) {
        // Unchanged lights stay off the bus.
        if *shown != Some(rgb) {
            bus.run(
                stick.address,
                &[Request::Write(Write::Light { index, rgb })],
            )?;
            *shown = Some(rgb);
        }
    }
    Ok(())
}

/// Gives every stick on the shared address its own: 0x70 for the first memory
/// slot, 0x71 for the second and so on, where OpenRGB puts them too.
fn separate(bus: &mut impl Bus) -> Result<(), Fault> {
    for slot in 0..SLOTS {
        // Only when RAM lighting we know is there, checked before each slot.
        match look_at(bus, SHARED) {
            Ok(Found::Ram { firmware, .. }) if firmware == FIRMWARE => {}
            Ok(_) | Err(BusError::NoAnswer) => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        let address = 0x70 + slot;
        // In use already.
        if answers(bus, address)? {
            continue;
        }
        // All sticks here hear both, only the one in this slot moves. In an
        // empty slot nothing happens.
        bus.run(
            SHARED,
            &[
                Request::Write(Write::Slot(slot)),
                Request::Write(Write::Address(address)),
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{allowed, Limits, FIRMWARE as NAME, LED_COUNT};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone)]
    struct Chip {
        slot: u8,
        address: u8,
        pointer: u16,
        listening: bool,
        direct: bool,
        applied: bool,
        /// Only answers when a register is named.
        named_only: bool,
        colours: [[u8; 3]; 8],
    }

    struct World {
        limits: Limits,
        chips: Vec<Chip>,
        log: Vec<(u8, Request)>,
        fail_at: Option<usize>,
    }

    #[derive(Clone)]
    struct Sim(Rc<RefCell<World>>);

    impl Bus for Sim {
        fn run(&mut self, address: u8, requests: &[Request]) -> Result<u8, BusError> {
            let world = &mut *self.0.borrow_mut();
            let mut last = 0;
            for &request in requests {
                assert!(
                    allowed(world.limits, address, request),
                    "{address:02X} {request:?}"
                );
                world.log.push((address, request));
                if world.fail_at == Some(world.log.len()) {
                    return Err(BusError::Failed("test".into()));
                }
                let mut heard = false;
                for chip in world.chips.iter_mut().filter(|c| c.address == address) {
                    if chip.named_only && request == Request::Presence {
                        continue;
                    }
                    heard = true;
                    last = match request {
                        Request::Presence | Request::Read(0) => 0,
                        Request::Read(r) => r - 0xA0,
                        Request::Select(r) => {
                            chip.pointer = r;
                            0
                        }
                        Request::Selected if chip.pointer == LED_COUNT => 8,
                        Request::Selected => *FIRMWARE
                            .as_bytes()
                            .get(usize::from(chip.pointer.wrapping_sub(NAME)))
                            .unwrap_or(&0),
                        Request::Write(write) => {
                            match write {
                                Write::Direct(on) => chip.direct = on,
                                Write::Apply => chip.applied = chip.direct,
                                Write::Light { index, rgb } => {
                                    chip.colours[usize::from(index)] = rgb;
                                }
                                Write::Slot(slot) => chip.listening = slot == chip.slot,
                                Write::Address(new) if chip.listening => chip.address = new,
                                Write::Address(_) => {}
                            }
                            0
                        }
                    };
                }
                if !heard {
                    return Err(BusError::NoAnswer);
                }
            }
            Ok(last)
        }
    }

    /// Two sticks in the second and fourth slot, as in the PC this is for.
    fn sim(limits: Limits, addresses: [u8; 2]) -> Sim {
        let chip = |slot, address| Chip {
            slot,
            address,
            pointer: 0,
            listening: false,
            direct: false,
            applied: false,
            named_only: false,
            colours: [[9; 3]; 8],
        };
        Sim(Rc::new(RefCell::new(World {
            limits,
            chips: vec![chip(1, addresses[0]), chip(3, addresses[1])],
            log: Vec::new(),
            fail_at: None,
        })))
    }

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn writes(sim: &Sim) -> usize {
        let world = sim.0.borrow();
        world
            .log
            .iter()
            .filter(|(_, r)| matches!(r, Request::Write(_)))
            .count()
    }

    #[test]
    fn shows_colours_sends_only_changes_and_hands_back() {
        let sim = sim(Limits::Lights, [0x71, 0x73]);
        let mut lights = Lights::open(sim.clone(), false, at(0)).unwrap();
        assert_eq!(lights.sticks().collect::<Vec<_>>(), [(0x71, 8), (0x73, 8)]);
        assert_eq!(writes(&sim), 0, "finding them changes nothing");

        let mut frame = [[10, 20, 30]; 8];
        lights.light(0x71, &frame, at(1)).unwrap().unwrap();
        assert_eq!(writes(&sim), 2 + 8);
        lights.light(0x71, &frame, at(2)).unwrap().unwrap();
        assert_eq!(writes(&sim), 10);
        frame[3] = [1, 2, 3];
        lights.light(0x71, &frame, at(3)).unwrap().unwrap();
        assert_eq!(writes(&sim), 11);
        {
            let world = sim.0.borrow();
            assert!(world.chips[0].applied && !world.chips[1].applied);
            assert_eq!(world.chips[0].colours, frame);
            assert_eq!(world.chips[1].colours, [[9; 3]; 8]);
        }
        lights.release_all().unwrap();
        assert!(!sim.0.borrow().chips[0].applied);
        assert_eq!(writes(&sim), 13, "the untouched stick gets nothing");
    }

    #[test]
    fn wrong_sticks_and_counts_are_refused() {
        let mut lights = Lights::open(sim(Limits::Lights, [0x71, 0x73]), false, at(0)).unwrap();
        assert!(lights.light(0x72, &[[0; 3]; 8], at(0)).is_none());
        assert!(lights.light(0x71, &[[0; 3]; 7], at(0)).is_none());
    }

    #[test]
    fn sticks_that_share_an_address_stay_as_they_are_without_permission() {
        let sim = sim(Limits::Lights, [SHARED, SHARED]);
        let lights = Lights::open(sim.clone(), false, at(0)).unwrap();
        assert!(lights.shared && lights.sticks().next().is_none());
        assert_eq!(writes(&sim), 0);
    }

    #[test]
    fn with_permission_each_stick_gets_the_address_of_its_slot() {
        let sim = sim(Limits::LightsAndAddresses, [SHARED, SHARED]);
        let lights = Lights::open(sim.clone(), true, at(0)).unwrap();
        assert!(!lights.shared);
        assert_eq!(lights.sticks().collect::<Vec<_>>(), [(0x71, 8), (0x73, 8)]);
        assert_eq!(writes(&sim), 8, "two for each of the four slots");
        // The next start finds them there and changes nothing.
        Lights::open(sim.clone(), true, at(0)).unwrap();
        assert_eq!(writes(&sim), 8);
    }

    #[test]
    fn a_taken_address_is_never_given_out() {
        let sim = sim(Limits::LightsAndAddresses, [0x73, SHARED]);
        let lights = Lights::open(sim.clone(), true, at(0)).unwrap();
        assert!(lights.shared);
        let world = sim.0.borrow();
        assert!(!world
            .log
            .contains(&(SHARED, Request::Write(Write::Address(0x73)))));
    }

    #[test]
    fn colours_come_back_after_sleep() {
        let sim = sim(Limits::Lights, [0x71, 0x73]);
        let mut lights = Lights::open(sim.clone(), false, at(0)).unwrap();
        lights.light(0x71, &[[5; 3]; 8], at(1)).unwrap().unwrap();
        for second in 2..6 {
            lights.alive(at(second)).unwrap();
        }
        assert_eq!(writes(&sim), 10);
        sim.0.borrow_mut().chips[0].applied = false;
        lights.alive(at(500)).unwrap();
        assert!(sim.0.borrow().chips[0].applied);
        assert_eq!(writes(&sim), 20);
        // Asleep long enough to lose its address as well.
        sim.0.borrow_mut().chips[0].address = SHARED;
        assert_eq!(lights.alive(at(1000)), Err(Fault::Lost));
    }

    #[test]
    fn an_error_at_any_moment_ends_all_traffic() {
        let run = |fail_at| {
            let sim = sim(Limits::LightsAndAddresses, [SHARED, SHARED]);
            sim.0.borrow_mut().fail_at = fail_at;
            if let Ok(mut lights) = Lights::open(sim.clone(), true, at(0)) {
                for second in 1..4 {
                    for address in [0x71, 0x73] {
                        let _ = lights.light(address, &[[second as u8; 3]; 8], at(second));
                    }
                }
                let _ = lights.release_all();
                let _ = lights.alive(at(100));
            }
            let count = sim.0.borrow().log.len();
            count
        };
        let whole = run(None);
        for n in 1..=whole {
            assert_eq!(run(Some(n)), n);
        }
    }

    #[test]
    fn abandoning_sends_nothing() {
        let sim = sim(Limits::Lights, [0x71, 0x73]);
        let mut lights = Lights::open(sim.clone(), false, at(0)).unwrap();
        lights.light(0x71, &[[5; 3]; 8], at(1)).unwrap().unwrap();
        let before = sim.0.borrow().log.len();
        lights.abandon();
        lights.release_all().unwrap();
        assert_eq!(sim.0.borrow().log.len(), before);
    }

    #[test]
    fn an_address_that_only_answers_to_a_register_is_taken_too() {
        let sim = sim(Limits::LightsAndAddresses, [0x73, SHARED]);
        sim.0.borrow_mut().chips[0].named_only = true;
        Lights::open(sim.clone(), true, at(0)).unwrap();
        let world = sim.0.borrow();
        assert_eq!(world.chips[0].address, 0x73);
        assert_eq!(world.chips[1].address, SHARED, "stays where it was");
    }

    #[test]
    fn an_error_is_remembered_for_the_next_connection() {
        let mut stop = Stop::new();
        stop.check().unwrap();
        // Sleep is no reason to stop for good.
        let _ = stop.note::<()>(Err(Fault::Lost));
        stop.check().unwrap();
        let sim = sim(Limits::Lights, [0x71, 0x73]);
        sim.0.borrow_mut().fail_at = Some(1);
        assert!(stop.note(Lights::open(sim, false, at(0))).is_err());
        let first = stop.check();
        assert!(matches!(first, Err(Fault::Stopped(_))));
        let _ = stop.note::<()>(Err(Fault::Stopped("later".into())));
        assert_eq!(stop.check(), first);
    }
}
