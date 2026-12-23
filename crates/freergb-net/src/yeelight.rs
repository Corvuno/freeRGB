//! One Yeelight light on the local network: JSON lines over TCP port 55443
//! (Yeelight Inter-Operation Spec, public; command reference
//! <https://numberonebot.github.io/yeelight-client/commands>).
//!
//! Only `set_power` and `set_rgb` are sent, to the address the user entered.
//! LAN control must be switched on in the Yeelight app first. No SSDP discovery.
use freergb_core::Rgb;

pub const PORT: u16 = 55443;

/// `{"id":N,"method":"set_rgb","params":[rgb,"sudden",0]}` plus CRLF, where
/// rgb = r * 65536 + g * 256 + b.
pub fn set_rgb(id: u32, color: Rgb) -> String {
    let rgb = u32::from(color.r) * 65536 + u32::from(color.g) * 256 + u32::from(color.b);
    format!("{{\"id\":{id},\"method\":\"set_rgb\",\"params\":[{rgb},\"sudden\",0]}}\r\n")
}

/// `{"id":N,"method":"set_power","params":["on"|"off","sudden",0]}` plus CRLF.
pub fn set_power(id: u32, on: bool) -> String {
    let state = if on { "on" } else { "off" };
    format!("{{\"id\":{id},\"method\":\"set_power\",\"params\":[\"{state}\",\"sudden\",0]}}\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_rgb_line_matches_the_spec_format() {
        assert_eq!(
            set_rgb(7, Rgb::new(1, 2, 3)),
            "{\"id\":7,\"method\":\"set_rgb\",\"params\":[66051,\"sudden\",0]}\r\n"
        );
        assert_eq!(
            set_rgb(1, Rgb::new(255, 255, 255)),
            "{\"id\":1,\"method\":\"set_rgb\",\"params\":[16777215,\"sudden\",0]}\r\n"
        );
        assert_eq!(
            set_rgb(2, Rgb::BLACK),
            "{\"id\":2,\"method\":\"set_rgb\",\"params\":[0,\"sudden\",0]}\r\n"
        );
    }

    #[test]
    fn set_power_line_matches_the_spec_format() {
        assert_eq!(
            set_power(3, true),
            "{\"id\":3,\"method\":\"set_power\",\"params\":[\"on\",\"sudden\",0]}\r\n"
        );
        assert_eq!(
            set_power(4, false),
            "{\"id\":4,\"method\":\"set_power\",\"params\":[\"off\",\"sudden\",0]}\r\n"
        );
    }
}
