//! The real service process under conditions a unit test cannot produce.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

struct Service {
    child: Child,
    runtime: PathBuf,
}

impl Service {
    /// `limit` is the number of files the process may open.
    fn start(name: &str, limit: u32) -> Self {
        let runtime = std::env::temp_dir().join(format!("frgb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&runtime);
        std::fs::create_dir_all(&runtime).unwrap();
        let child = Command::new("sh")
            .args(["-c", &format!("ulimit -n {limit}; exec \"$0\" \"$@\"")])
            .arg(env!("CARGO_BIN_EXE_freergbd"))
            .args(["--no-hardware", "--no-state", "--no-modules"])
            .env("XDG_RUNTIME_DIR", &runtime)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let service = Self { child, runtime };
        assert!(wait(|| service.answers()), "service did not start");
        service
    }

    fn connect(&self) -> std::io::Result<UnixStream> {
        let stream = UnixStream::connect(self.runtime.join("freergb.sock"))?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        Ok(stream)
    }

    fn answers(&self) -> bool {
        let call = || {
            let mut stream = self.connect()?;
            stream.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"daemon.version\"}\n")?;
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line)?;
            std::io::Result::Ok(line.contains("daemon_version"))
        };
        call().unwrap_or(false)
    }

    fn signal(&self, name: &str) {
        let id = self.child.id().to_string();
        let sent = Command::new("kill").args(["-s", name, &id]).status();
        assert!(sent.unwrap().success());
    }

    fn end(&mut self) -> ExitStatus {
        assert!(wait(|| self.child.try_wait().unwrap().is_some()));
        self.child.wait().unwrap()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.runtime);
    }
}

fn wait(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// systemd sends both when a session ends. The devices must still be released.
#[test]
fn the_end_of_a_session_is_an_orderly_shutdown() {
    let mut service = Service::start("hup", 1024);
    service.signal("TERM");
    service.signal("HUP");
    assert_eq!(service.end().code(), Some(0));
}

#[test]
fn too_many_clients_do_not_end_the_service() {
    let service = Service::start("files", 48);
    let clients: Vec<_> = (0..80).map(|_| service.connect()).collect();
    std::thread::sleep(Duration::from_millis(500));
    drop(clients);
    assert!(wait(|| service.answers()));
}
