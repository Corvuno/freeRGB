//! An OpenRGB controller as a freeRGB device.
use crate::link::{Entry, Handle, LinkError, Sent};
use crate::wire::{self, id, Controller, NO_LED};
use freergb_core::layout::{Led, LedLayout};
use freergb_core::{Frame, Rgb};
use freergb_device_api::{
    check_frame, DeviceError, DeviceId, DeviceInfo, DeviceKind, DeviceStatus, RgbDevice,
    TransportError,
};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Shortest time between two colour packets for one controller. OpenRGB may
/// queue them, and GPU and memory buses are slow.
pub const MIN_INTERVAL: Duration = Duration::from_millis(33);

pub struct OpenRgbDevice {
    info: DeviceInfo,
    layout: LedLayout,
    entry: Entry,
    generation: u64,
    link: Handle,
    connected: bool,
    /// The controller was switched to its direct mode and must be restored.
    taken: bool,
    shown: Option<Vec<[u8; 3]>>,
    waiting: Option<Vec<[u8; 3]>>,
    sent_at: Option<Instant>,
}

impl OpenRgbDevice {
    /// `entry` must come from list `generation` of the same link.
    pub fn new(entry: Entry, generation: u64, link: Handle) -> Self {
        let c = &entry.controller;
        let text = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        Self {
            info: DeviceInfo {
                id: DeviceId(entry.id.clone()),
                name: c.name.clone(),
                vendor: text(&c.vendor).unwrap_or_else(|| "OpenRGB".into()),
                kind: kind(c.kind),
                usb_vid: None,
                usb_pid: None,
                serial: text(&c.serial),
                firmware: text(&c.version),
            },
            layout: layout(c),
            entry,
            generation,
            link,
            connected: false,
            taken: false,
            shown: None,
            waiting: None,
            sent_at: None,
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<Sent, DeviceError> {
        match self.link.send(self.generation, bytes) {
            // Both mean this device object is finished; a new one follows.
            Ok(Sent::Outdated) | Err(LinkError::Closed) => {
                self.connected = false;
                Err(TransportError::Disconnected.into())
            }
            Ok(sent) => Ok(sent),
            Err(error) => {
                self.connected = false;
                tracing::warn!(device = %self.info.id, %error, "OpenRGB write failed");
                Err(TransportError::Disconnected.into())
            }
        }
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.sent_at.is_some_and(|at| at.elapsed() < MIN_INTERVAL) {
            return Ok(());
        }
        let Some(colors) = self.waiting.take() else {
            return Ok(());
        };
        let index = self.entry.index;
        if !self.taken {
            if self.send(&wire::packet(index, id::SET_CUSTOM_MODE, &[]))? == Sent::Later {
                self.waiting = Some(colors);
                return Ok(());
            }
            self.taken = true;
        }
        if self.send(&wire::update_leds(index, &colors))? == Sent::Later {
            self.waiting = Some(colors);
            return Ok(());
        }
        self.sent_at = Some(Instant::now());
        self.shown = Some(colors);
        Ok(())
    }

    /// Gives back the mode and colours from before freeRGB took over.
    fn restore(&mut self) -> Result<(), DeviceError> {
        let before = self.entry.baseline.clone();
        let Some(mode) = usize::try_from(before.mode)
            .ok()
            .and_then(|i| before.controller.modes.get(i))
        else {
            return Ok(());
        };
        if mode.flags & wire::MODE_AUTOMATIC_SAVE != 0 {
            tracing::info!(device = %self.info.id, mode = %mode.name,
                "previous mode not restored: selecting it writes device memory");
            return Ok(());
        }
        let index = self.entry.index;
        self.send(&wire::update_mode(index, before.mode, &mode.raw))?;
        if mode.color_mode == wire::COLORS_PER_LED && !before.controller.colors.is_empty() {
            self.send(&wire::update_leds(index, &before.controller.colors))?;
        }
        Ok(())
    }
}

impl RgbDevice for OpenRgbDevice {
    fn poll(&mut self) -> Result<(), DeviceError> {
        if !self.link.is_current(self.generation) {
            self.connected = false;
            return Err(TransportError::Disconnected.into());
        }
        self.flush()
    }

    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn connect(&mut self) -> Result<(), DeviceError> {
        if !self.link.is_current(self.generation) {
            return Err(TransportError::Disconnected.into());
        }
        self.connected = true;
        Ok(())
    }

    fn layout(&self) -> &LedLayout {
        &self.layout
    }

    fn push_frame(&mut self, frame: &Frame) -> Result<(), DeviceError> {
        if !self.connected {
            return Err(DeviceError::NotConnected);
        }
        check_frame(&self.layout, frame)?;
        let colors: Vec<_> = frame.colors().iter().map(|c| c.to_array()).collect();
        // Unchanged pictures cost no bus traffic.
        self.waiting = (self.shown.as_ref() != Some(&colors)).then_some(colors);
        self.flush()
    }

    fn status(&self) -> DeviceStatus {
        if self.connected {
            DeviceStatus::Connected
        } else {
            DeviceStatus::Disconnected
        }
    }

    fn disconnect(&mut self, final_color: Option<Rgb>) -> Result<(), DeviceError> {
        let usable = self.connected && self.link.is_current(self.generation);
        self.waiting = None;
        self.shown = None;
        if usable && self.taken {
            if let Some(color) = final_color {
                let colors = vec![color.to_array(); self.layout.len()];
                self.send(&wire::update_leds(self.entry.index, &colors))?;
            }
            self.restore()?;
        }
        self.taken = false;
        self.connected = false;
        Ok(())
    }
}

fn kind(value: i32) -> DeviceKind {
    match value {
        0 | 4 => DeviceKind::LightingController,
        1 => DeviceKind::Memory,
        3 => DeviceKind::Cooler,
        5 | 18 => DeviceKind::Keyboard,
        6 => DeviceKind::Mouse,
        8 => DeviceKind::Headset,
        _ => DeviceKind::Other,
    }
}

/// Zones below each other, each stretched to the full width. LED order is the
/// wire order, so frames need no mapping.
fn layout(c: &Controller) -> LedLayout {
    struct Placed {
        width: u32,
        height: u32,
        cells: Vec<(u32, u32)>,
    }
    let mut zones: Vec<(String, Placed)> = c
        .zones
        .iter()
        .filter(|z| z.leds > 0)
        .map(|z| {
            let row = Placed {
                width: z.leds,
                height: 1,
                cells: (0..z.leds).map(|i| (i, 0)).collect(),
            };
            let placed = match &z.matrix {
                Some(m) => {
                    let mut cells = vec![(0, 0); z.leds as usize];
                    for (i, led) in m.cells.iter().enumerate().filter(|(_, l)| **l != NO_LED) {
                        if let Some(cell) = cells.get_mut(*led as usize) {
                            *cell = (i as u32 % m.width, i as u32 / m.width);
                        }
                    }
                    Placed {
                        width: m.width,
                        height: m.height,
                        cells,
                    }
                }
                None => row,
            };
            (z.name.clone(), placed)
        })
        .collect();
    let covered: usize = zones.iter().map(|(_, p)| p.cells.len()).sum();
    let rest = (c.leds.len() - covered.min(c.leds.len())) as u32;
    if rest > 0 {
        zones.push((
            "Other".into(),
            Placed {
                width: rest,
                height: 1,
                cells: (0..rest).map(|i| (i, 0)).collect(),
            },
        ));
    }
    let width = zones.iter().map(|(_, p)| p.width).max().unwrap_or(1).max(1);
    let mut names = HashSet::new();
    let mut leds = Vec::with_capacity(c.leds.len());
    let mut top = 0;
    for (zone, placed) in &zones {
        for &(x, y) in &placed.cells {
            let own = &c.leds[leds.len()];
            let base = if own.is_empty() || names.contains(own) {
                format!("{zone}: {own}")
            } else {
                own.clone()
            };
            let mut name = base.clone();
            let mut n = 2;
            while !names.insert(name.clone()) {
                name = format!("{base} ({n})");
                n += 1;
            }
            let x = (2 * u64::from(x) + 1) * u64::from(width) / (2 * u64::from(placed.width));
            leds.push(Led {
                name,
                pos: (x as u16, (top + y) as u16),
            });
        }
        top += placed.height;
    }
    LedLayout {
        width: width as u16,
        height: top.max(1) as u16,
        leds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Matrix, Zone};

    #[test]
    fn zones_are_stacked_and_stretched_with_unique_names() {
        let mut c = crate::sim::controller("Board", 7);
        c.leds = ["A", "B", "C", "LED", "LED", "LED", ""]
            .map(String::from)
            .to_vec();
        c.zones = vec![
            Zone {
                name: "Keys".into(),
                leds: 3,
                matrix: Some(Matrix {
                    width: 4,
                    height: 2,
                    cells: vec![0, NO_LED, NO_LED, 2, NO_LED, 1, NO_LED, 99],
                }),
            },
            Zone {
                name: "Empty".into(),
                leds: 0,
                matrix: None,
            },
            Zone {
                name: "Strip".into(),
                leds: 2,
                matrix: None,
            },
        ];
        let l = layout(&c);
        l.validate().unwrap();
        assert_eq!((l.width, l.height, l.len()), (4, 4, 7));
        let pos: Vec<_> = l.leds.iter().map(|l| l.pos).collect();
        // Seven LEDs, five in zones: the other two get a row of their own.
        assert_eq!(
            pos,
            [(0, 0), (1, 1), (3, 0), (1, 2), (3, 2), (1, 3), (3, 3)]
        );
        assert_eq!(l.leds[4].name, "Strip: LED");
        assert_eq!(l.leds[5].name, "Other: LED");
    }

    #[test]
    fn very_long_strips_stay_inside_the_grid() {
        let c = crate::sim::controller("Long", 60_000);
        let l = layout(&c);
        assert_eq!(l.width, 60_000);
        l.validate().unwrap();
    }
}
