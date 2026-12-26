//! Removes personal data from text that may be published: user and computer
//! name, paths, serial numbers, network addresses and names the user chose.
//! It errs towards removing too much.

/// What this computer and this user are called.
#[derive(Default)]
pub struct Redactor {
    /// Exact strings and what replaces them, longest first.
    known: Vec<(String, String)>,
    /// Module ids, which are public and stay readable in device ids.
    modules: Vec<String>,
}

impl Redactor {
    pub fn new(modules: Vec<String>) -> Self {
        Self {
            known: Vec::new(),
            modules,
        }
    }

    /// Replaces `secret` wherever it stands alone, ignoring ASCII case.
    pub fn hide(&mut self, secret: &str, with: &str) {
        let secret = secret.trim();
        if secret.chars().count() >= 3 {
            self.known.push((secret.to_owned(), with.to_owned()));
            self.known.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
        }
    }

    /// `hid:1b1c:1bfd:SERIAL` keeps what names the model and loses the rest.
    pub fn device_id(&self, id: &str) -> String {
        let hex = |s: &str| s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit());
        id.split(':')
            .enumerate()
            .map(|(i, part)| {
                if i == 0 || hex(part) || self.modules.iter().any(|m| m == part) {
                    part
                } else {
                    "*"
                }
            })
            .collect::<Vec<_>>()
            .join(":")
    }

    pub fn line(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for (secret, with) in &self.known {
            text = replace_word(&text, secret, with);
        }
        cut_paths(&text)
            .split_inclusive(is_separator)
            .map(|piece| {
                let token = piece.trim_end_matches(is_separator);
                let rest = &piece[token.len()..];
                format!("{}{rest}", self.token(token))
            })
            .collect()
    }

    fn token(&self, token: &str) -> String {
        let core = token.trim_matches(|c: char| matches!(c, '.' | ':' | '-'));
        if core.is_empty() {
            return token.to_owned();
        }
        let replaced = if ["hid:", "module:", "net:", "openrgb:", "virtual:"]
            .iter()
            .any(|p| core.starts_with(p))
        {
            self.device_id(core)
        } else if is_address(core) {
            "<address>".into()
        } else if core.contains('@') && core.contains('.') {
            "<mail>".into()
        } else if core.ends_with(".local") || core.ends_with(".lan") {
            "<host>".into()
        } else if is_serial(core) {
            "<serial>".into()
        } else {
            return token.to_owned();
        };
        token.replace(core, &replaced)
    }
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '=' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '/'
        )
}

fn replace_word(text: &str, secret: &str, with: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let needle = secret.to_ascii_lowercase();
    let mut out = String::new();
    let mut done = 0;
    for (at, found) in lower.match_indices(&needle) {
        let before = text[..at].chars().next_back();
        let after = text[at + found.len()..].chars().next();
        if before.is_some_and(char::is_alphanumeric) || after.is_some_and(char::is_alphanumeric) {
            continue;
        }
        out.push_str(&text[done..at]);
        out.push_str(with);
        done = at + found.len();
    }
    out.push_str(&text[done..]);
    out
}

/// Where a file path or URL starts, everything up to the closing quote (or the
/// end of the line) goes: folder names may contain spaces.
fn cut_paths(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = path_start(rest) {
        out.push_str(&rest[..at]);
        out.push_str("<path>");
        let quote = out[..out.len() - 6]
            .chars()
            .next_back()
            .filter(|c| matches!(c, '"' | '\''));
        let tail = &rest[at..];
        let end = quote.and_then(|q| tail.find(q)).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn path_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    (0..bytes.len()).find(|&i| {
        let at_edge = i == 0
            || matches!(
                bytes[i - 1],
                b' ' | b'"' | b'\'' | b'=' | b'(' | b'[' | b':'
            );
        if !at_edge || !text.is_char_boundary(i) {
            return false;
        }
        let tail = &bytes[i..];
        let drive = tail.len() > 2
            && tail[0].is_ascii_alphabetic()
            && tail[1] == b':'
            && matches!(tail[2], b'\\' | b'/');
        let unix = tail.len() > 1 && tail[0] == b'/' && tail[1] != b' ';
        let home = tail.starts_with(b"~/");
        let share = tail.starts_with(b"\\\\");
        let url = ["http://", "https://", "file://", "ws://"]
            .iter()
            .any(|p| tail.starts_with(p.as_bytes()));
        drive || unix || home || share || url
    })
}

/// IPv4, IPv6 or a hardware address, with or without a port.
fn is_address(token: &str) -> bool {
    if token.parse::<std::net::IpAddr>().is_ok() || token.parse::<std::net::SocketAddr>().is_ok() {
        return true;
    }
    let bare = token.split('%').next().unwrap_or(token);
    if bare.parse::<std::net::Ipv6Addr>().is_ok() {
        return true;
    }
    let parts: Vec<_> = token.split([':', '-']).collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Long runs of letters and digits: serial numbers, ids and tokens.
fn is_serial(token: &str) -> bool {
    // Times, versions and code paths have dots or colons.
    !token.contains(['.', ':'])
        && token.split(['-', '_', '#', '&', '\\']).any(|part| {
            part.len() >= 8
                && part.bytes().all(|b| b.is_ascii_alphanumeric())
                && part.bytes().filter(u8::is_ascii_digit).count() >= 4
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor() -> Redactor {
        let mut r = Redactor::new(vec!["luxafor".into()]);
        r.hide("harald", "<user>");
        r.hide("Haralds-PC", "<computer>");
        r.hide("Nachtschicht", "<name>");
        r
    }

    #[test]
    fn personal_data_is_removed() {
        let r = redactor();
        for (input, private) in [
            (
                "cannot write /home/harald/.config/freergb/state.json",
                "freergb/",
            ),
            (
                r#"path="C:\Users\Harald Ritz\AppData\x.json" failed"#,
                "Ritz",
            ),
            (r"open \\server\share\file", "share"),
            ("user HARALD on haralds-pc", "aralds"),
            ("WLED at 192.168.178.23:4048 silent", "178"),
            ("lamp fe80::1ff:fe23:4567:890a%eth0", "4567"),
            ("mac aa:bb:cc:dd:ee:ff", "cc:dd"),
            ("lamp desk.local answered", "desk"),
            ("serial 0F02A91B7C114D5E lost", "0F02A91B"),
            ("device hid:1b1c:1bfd:AB12CD34EF faulted", "AB12"),
            (r"HID\VID_1B1C&PID_1BFD&1a2b3c4d5e gone", "1a2b3c4d"),
            ("GET http://nas.example:80/x?token=abc", "nas"),
            ("mail someone@example.org", "example"),
            ("profile \"Nachtschicht\" loaded", "Nachtschicht"),
        ] {
            let output = r.line(input);
            assert!(!output.contains(private), "{input:?} -> {output:?}");
        }
    }

    #[test]
    fn useful_text_stays() {
        let r = redactor();
        for line in [
            "2026-12-23T10:00:00.123456Z  INFO freergb_daemon::engine: device added",
            "version 0.1.0-beta.9 usb 1b1c:1bfd frames 120 dropped 0",
            "module:luxafor:04d8:f372:* faulted: timeout after 250 ms",
        ] {
            assert_eq!(r.line(line), line);
        }
        assert_eq!(
            r.device_id("module:luxafor:04d8:f372:SN1"),
            "module:luxafor:04d8:f372:*"
        );
        assert_eq!(r.device_id("net:192.168.0.2:4048"), "net:*:4048");
    }
}
