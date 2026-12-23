//! Reads the LED count from a WLED controller: `GET /json/info`
//! (<https://kno.wled.ge/interfaces/json-api/>). Colours go out as DDP.
use serde::Deserialize;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(1500);
const LIMIT: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Info {
    #[serde(default)]
    pub ver: String,
    pub leds: Leds,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Leds {
    pub count: usize,
    #[serde(default)]
    pub rgbw: bool,
}

/// Plain HTTP/1.0 without redirects, so only `address` is contacted.
pub fn info(address: SocketAddr) -> Result<Info, String> {
    let error = |e: std::io::Error| format!("WLED at {address}: {e}");
    let end = Instant::now() + TIMEOUT;
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT).map_err(error)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(error)?;
    // One write: small web servers may answer before a second segment arrives.
    let request = format!(
        "GET /json/info HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
        match address.ip() {
            IpAddr::V4(ip) => ip.to_string(),
            IpAddr::V6(ip) => format!("[{ip}]"),
        }
    );
    stream.write_all(request.as_bytes()).map_err(error)?;
    let mut reply = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || reply.len() as u64 > LIMIT {
            return Err(format!("WLED at {address}: reply too slow or too long"));
        }
        stream.set_read_timeout(Some(left)).map_err(error)?;
        match stream.read(&mut buffer).map_err(error)? {
            0 => break,
            n => reply.extend(&buffer[..n]),
        }
    }
    parse(&reply).ok_or_else(|| format!("WLED at {address}: not a WLED info reply"))
}

fn parse(reply: &[u8]) -> Option<Info> {
    let text = std::str::from_utf8(reply).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.lines().next()?.split_whitespace().nth(1)?;
    (status == "200").then(|| serde_json::from_str(body).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_count_and_white_channel() {
        let reply = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ver\":\"0.15\",\"leds\":{\"count\":30,\"rgbw\":true,\"fps\":1},\"name\":\"x\"}";
        let info = parse(reply).unwrap();
        assert_eq!((info.leds.count, info.leds.rgbw), (30, true));
        assert!(parse(b"HTTP/1.0 404 Not Found\r\n\r\n{\"leds\":{\"count\":1}}").is_none());
        assert!(parse(b"HTTP/1.0 200 OK\r\n\r\n<html>").is_none());
    }
}
