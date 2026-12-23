//! One network target as a freeRGB device.
use crate::{channels, ddp, e131, lifx, wled};
use freergb_core::layout::LedLayout;
use freergb_core::{Frame, Rgb};
use freergb_device_api::{
    check_frame, DeviceError, DeviceId, DeviceInfo, DeviceKind, DeviceStatus, RgbDevice,
};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

pub const MAX_LEDS: usize = 4096;
const SOURCE: &str = "freeRGB";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Ddp,
    E131,
    /// DDP, with the LED count read from the controller.
    Wled,
    /// One LIFX light, unicast over the LAN protocol (port 56700).
    Lifx,
}

/// What the user entered for one strip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub name: String,
    /// An IP address, not a host name.
    pub address: IpAddr,
    pub protocol: Protocol,
    /// Required for DDP and E1.31; WLED reports it itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leds: Option<usize>,
    /// First E1.31 universe (default 1); further ones follow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub universe: Option<u16>,
    /// Strip with a white channel; WLED reports it itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rgbw: bool,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    #[error("name must be 1..64 characters")]
    Name,
    #[error("address must be a single device in the local network")]
    Address,
    #[error("leds must be 1..{MAX_LEDS}")]
    Leds,
    #[error("universe is for e131 only and all universes must be within 1..63999")]
    Universe,
    #[error("wled reads leds and rgbw from the controller; do not set them")]
    Wled,
    #[error("lifx is one light: leds, universe and rgbw must not be set")]
    Lifx,
}

/// Private, link-local or loopback unicast.
fn local(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(a) => {
            (a.is_private() || a.is_loopback() || a.is_link_local())
                // The highest address of the usual subnet is its broadcast.
                && a.octets()[3] != 255
        }
        IpAddr::V6(a) => {
            let first = a.segments()[0];
            a.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    }
}

impl Target {
    pub fn check(&self) -> Result<(), TargetError> {
        if self.name.trim().is_empty() || self.name.chars().count() > 64 {
            return Err(TargetError::Name);
        }
        if !local(self.address) {
            return Err(TargetError::Address);
        }
        if self.protocol == Protocol::Lifx {
            if self.leds.is_some() || self.rgbw || self.universe.is_some() {
                return Err(TargetError::Lifx);
            }
            return Ok(());
        }
        if self.protocol == Protocol::Wled {
            if self.leds.is_some() || self.rgbw || self.universe.is_some() {
                return Err(TargetError::Wled);
            }
            return Ok(());
        }
        let leds = self.leds.filter(|n| (1..=MAX_LEDS).contains(n));
        let leds = leds.ok_or(TargetError::Leds)?;
        match (self.protocol, self.universes(leds)) {
            (Protocol::E131, Some((first, last)))
                if first >= 1 && last <= u32::from(e131::MAX_UNIVERSE) => {}
            (Protocol::Ddp, _) if self.universe.is_none() => {}
            _ => return Err(TargetError::Universe),
        }
        Ok(())
    }

    fn universes(&self, leds: usize) -> Option<(u32, u32)> {
        (self.protocol == Protocol::E131).then(|| {
            let first = u32::from(self.universe.unwrap_or(1));
            let count = e131::universes(leds, self.rgbw) as u32;
            (first, first + count.saturating_sub(1))
        })
    }

    /// Whether both would write to the same LEDs.
    pub fn overlaps(&self, other: &Target) -> bool {
        if self.address != other.address {
            return false;
        }
        let range = |t: &Target| t.universes(t.leds.unwrap_or(1));
        match (range(self), range(other)) {
            (Some(a), Some(b)) => a.0 <= b.1 && b.0 <= a.1,
            (None, None) => true,
            _ => false,
        }
    }

    pub fn id(&self) -> DeviceId {
        let address = self.address;
        DeviceId(match self.protocol {
            Protocol::Ddp => format!("net:ddp:{address}"),
            Protocol::Wled => format!("net:wled:{address}"),
            Protocol::E131 => format!("net:e131:{address}:{}", self.universe.unwrap_or(1)),
            Protocol::Lifx => format!("net:lifx:{address}"),
        })
    }
}

pub struct NetDevice {
    info: DeviceInfo,
    target: Target,
    /// Where colours go.
    data: SocketAddr,
    /// Where WLED answers HTTP.
    http: SocketAddr,
    cid: [u8; 16],
    layout: LedLayout,
    rgbw: bool,
    socket: Option<UdpSocket>,
    /// DDP counts packets, E1.31 counts per universe.
    ddp_sequence: u8,
    sequences: Vec<u8>,
    /// LIFX: the colour last sent, so unchanged frames send nothing.
    last_color: Option<Rgb>,
}

impl NetDevice {
    /// `target` must have passed [`Target::check`]. `cid` identifies this
    /// installation as an E1.31 source.
    pub fn new(target: Target, cid: [u8; 16]) -> Self {
        let port = match target.protocol {
            Protocol::E131 => e131::PORT,
            Protocol::Lifx => lifx::PORT,
            Protocol::Ddp | Protocol::Wled => ddp::PORT,
        };
        let data = SocketAddr::new(target.address, port);
        let http = SocketAddr::new(target.address, 80);
        Self::with_endpoints(target, cid, data, http)
    }

    fn with_endpoints(target: Target, cid: [u8; 16], data: SocketAddr, http: SocketAddr) -> Self {
        Self {
            info: DeviceInfo {
                id: target.id(),
                name: target.name.clone(),
                vendor: match target.protocol {
                    Protocol::Ddp => "DDP",
                    Protocol::E131 => "E1.31",
                    Protocol::Wled => "WLED",
                    Protocol::Lifx => "LIFX",
                }
                .into(),
                kind: DeviceKind::LightingController,
                usb_vid: None,
                usb_pid: None,
                serial: None,
                firmware: None,
            },
            layout: LedLayout::strip(target.leds.unwrap_or(1) as u16),
            rgbw: target.rgbw,
            target,
            data,
            http,
            cid,
            socket: None,
            ddp_sequence: 0,
            sequences: Vec::new(),
            last_color: None,
        }
    }

    fn send(&mut self, colors: &[Rgb], terminated: bool) -> Result<(), DeviceError> {
        let socket = self.socket.as_ref().ok_or(DeviceError::NotConnected)?;
        let data = channels(colors, self.rgbw);
        let packets = if self.target.protocol == Protocol::Lifx {
            // A single light: the colour is the first (only) LED.
            let color = colors.first().copied().unwrap_or(Rgb::BLACK);
            if self.last_color == Some(color) {
                return Ok(());
            }
            self.last_color = Some(color);
            vec![lifx::set_color([0; 6], lifx::hsbk(color), 0)]
        } else if self.target.protocol == Protocol::E131 {
            let size = e131::pixels_per_universe(self.rgbw) * if self.rgbw { 4 } else { 3 };
            let first = self.target.universe.unwrap_or(1);
            self.sequences.resize(data.len().div_ceil(size), 0);
            data.chunks(size)
                .zip(&mut self.sequences)
                .zip(first..)
                .map(|((chunk, sequence), universe)| {
                    let n = *sequence;
                    *sequence = n.wrapping_add(1);
                    e131::packet(&self.cid, SOURCE, universe, n, terminated, chunk)
                })
                .collect()
        } else {
            ddp::packets(&data, self.rgbw, &mut self.ddp_sequence)
        };
        for packet in packets {
            socket
                .send(&packet)
                .map_err(|e| DeviceError::Protocol(format!("send to {}: {e}", self.data)))?;
        }
        Ok(())
    }
}

impl RgbDevice for NetDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn connect(&mut self) -> Result<(), DeviceError> {
        if self.socket.is_some() {
            return Ok(());
        }
        if self.target.protocol == Protocol::Wled {
            let info = wled::info(self.http).map_err(DeviceError::Protocol)?;
            if !(1..=MAX_LEDS).contains(&info.leds.count) {
                return Err(DeviceError::Refused(format!(
                    "WLED reports {} LEDs, supported are 1..{MAX_LEDS}",
                    info.leds.count
                )));
            }
            self.layout = LedLayout::strip(info.leds.count as u16);
            self.rgbw = info.leds.rgbw;
            self.info.firmware = (!info.ver.is_empty()).then_some(info.ver);
        }
        if self.target.protocol == Protocol::Lifx {
            self.layout = LedLayout::strip(1);
        }
        let any: IpAddr = if self.data.is_ipv4() {
            Ipv4Addr::UNSPECIFIED.into()
        } else {
            Ipv6Addr::UNSPECIFIED.into()
        };
        let io = |e: std::io::Error| DeviceError::Protocol(format!("socket: {e}"));
        let socket = UdpSocket::bind((any, 0)).map_err(io)?;
        // Never stall the render worker on a full network buffer.
        socket.set_nonblocking(true).map_err(io)?;
        socket.connect(self.data).map_err(io)?;
        self.socket = Some(socket);
        if self.target.protocol == Protocol::Lifx {
            // A light that is off ignores colour changes, so switch it on once.
            self.send_raw(&lifx::set_light_power([0; 6], u16::MAX, 0))?;
        }
        Ok(())
    }

    fn layout(&self) -> &LedLayout {
        &self.layout
    }

    fn push_frame(&mut self, frame: &Frame) -> Result<(), DeviceError> {
        check_frame(&self.layout, frame)?;
        self.send(frame.colors(), false)
    }

    /// UDP has no connection: "connected" means ready to send.
    fn status(&self) -> DeviceStatus {
        if self.socket.is_some() {
            DeviceStatus::Connected
        } else {
            DeviceStatus::Disconnected
        }
    }

    /// WLED and most DDP receivers return to their own effect after a short
    /// silence; E1.31 receivers are told that the stream ends.
    fn disconnect(&mut self, final_color: Option<Rgb>) -> Result<(), DeviceError> {
        if self.socket.is_none() {
            return Ok(());
        }
        let colors = vec![final_color.unwrap_or(Rgb::BLACK); self.layout.len()];
        let mut result = Ok(());
        if final_color.is_some() {
            result = self.send(&colors, false);
        }
        if self.target.protocol == Protocol::E131 {
            // The standard asks for three terminating packets.
            for _ in 0..3 {
                result = result.and(self.send(&colors, true));
            }
        }
        self.socket = None;
        self.last_color = None;
        result
    }
}

impl NetDevice {
    fn send_raw(&self, packet: &[u8]) -> Result<(), DeviceError> {
        let socket = self.socket.as_ref().ok_or(DeviceError::NotConnected)?;
        socket
            .send(packet)
            .map(|_| ())
            .map_err(|e| DeviceError::Protocol(format!("send to {}: {e}", self.data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    fn target(protocol: Protocol, leds: Option<usize>) -> Target {
        Target {
            name: "Desk".into(),
            address: Ipv4Addr::LOCALHOST.into(),
            protocol,
            leds,
            universe: None,
            rgbw: false,
        }
    }

    fn receiver() -> (UdpSocket, SocketAddr) {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let address = socket.local_addr().unwrap();
        (socket, address)
    }

    fn receive(socket: &UdpSocket) -> Vec<u8> {
        let mut buffer = [0; 2000];
        let n = socket.recv(&mut buffer).unwrap();
        buffer[..n].to_vec()
    }

    #[test]
    fn only_local_single_devices_are_accepted() {
        let with = |address: &str| Target {
            address: address.parse().unwrap(),
            ..target(Protocol::Ddp, Some(1))
        };
        for good in [
            "192.168.1.20",
            "10.0.0.2",
            "169.254.3.4",
            "fd00::2",
            "fe80::1",
        ] {
            assert_eq!(with(good).check(), Ok(()), "{good}");
        }
        for bad in [
            "8.8.8.8",
            "255.255.255.255",
            "192.168.1.255",
            "239.255.0.1",
            "0.0.0.0",
            "ff02::1",
            "2001:db8::1",
        ] {
            assert_eq!(with(bad).check(), Err(TargetError::Address), "{bad}");
        }
    }

    #[test]
    fn invalid_settings_are_refused() {
        assert_eq!(target(Protocol::Ddp, None).check(), Err(TargetError::Leds));
        assert_eq!(
            target(Protocol::Ddp, Some(MAX_LEDS + 1)).check(),
            Err(TargetError::Leds)
        );
        assert_eq!(
            target(Protocol::Wled, Some(3)).check(),
            Err(TargetError::Wled)
        );
        let last = Target {
            universe: Some(e131::MAX_UNIVERSE),
            ..target(Protocol::E131, Some(171))
        };
        assert_eq!(last.check(), Err(TargetError::Universe));
        let a = target(Protocol::E131, Some(340));
        let mut b = a.clone();
        b.universe = Some(2);
        assert!(a.overlaps(&b));
        b.universe = Some(3);
        assert!(!a.overlaps(&b));
    }

    #[test]
    fn e131_splits_universes_and_terminates_the_stream() {
        let (socket, address) = receiver();
        let mut device =
            NetDevice::with_endpoints(target(Protocol::E131, Some(171)), [1; 16], address, address);
        device.connect().unwrap();
        device
            .push_frame(&Frame::solid(171, Rgb::new(9, 8, 7)))
            .unwrap();
        let (first, second) = (receive(&socket), receive(&socket));
        assert_eq!((first.len(), second.len()), (636, 129));
        assert_eq!(first[113..115], [0, 1]);
        assert_eq!(second[113..115], [0, 2]);
        assert_eq!(second[126..], [9, 8, 7]);
        device.disconnect(None).unwrap();
        for _ in 0..3 {
            for universe in [1, 2] {
                let p = receive(&socket);
                assert_eq!((p[112], p[114]), (0x40, universe));
            }
        }
    }

    #[test]
    fn wled_supplies_count_and_white_channel() {
        let (socket, data) = receiver();
        let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = http.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = http.accept().unwrap();
            let mut request = [0; 512];
            let n = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.0 200 OK\r\n\r\n{\"leds\":{\"count\":2,\"rgbw\":true}}")
                .unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        let mut device =
            NetDevice::with_endpoints(target(Protocol::Wled, None), [0; 16], data, address);
        device.connect().unwrap();
        assert!(server.join().unwrap().starts_with("GET /json/info "));
        assert_eq!(device.layout().len(), 2);
        device
            .push_frame(&Frame::solid(2, Rgb::new(10, 30, 20)))
            .unwrap();
        assert_eq!(receive(&socket)[10..], [0, 20, 10, 10, 0, 20, 10, 10]);
    }

    #[test]
    fn lifx_powers_on_once_and_sends_only_changes() {
        let (socket, address) = receiver();
        let mut device =
            NetDevice::with_endpoints(target(Protocol::Lifx, None), [0; 16], address, address);
        device.connect().unwrap();
        let power = receive(&socket);
        assert_eq!((power.len(), power[32]), (42, 117));
        device
            .push_frame(&Frame::solid(1, Rgb::new(0, 255, 0)))
            .unwrap();
        device
            .push_frame(&Frame::solid(1, Rgb::new(0, 255, 0)))
            .unwrap();
        let color = receive(&socket);
        assert_eq!((color.len(), color[32]), (49, 102));
        assert_eq!(color[37..39], [0x55, 0x55]); // hue 21845
        socket.set_nonblocking(true).unwrap();
        let mut spare = [0; 200];
        assert!(socket.recv(&mut spare).is_err(), "unchanged frame was sent");
        assert_eq!(device.layout().len(), 1);
    }
}
