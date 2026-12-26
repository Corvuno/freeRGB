//! Linux only: tells the user when the system keeps supported devices closed
//! and installs the udev rules after the system's own password prompt.

use crate::ctx::{on_ui, Ctx};
use crate::i18n::{t, tf};
use crate::prefs;
use crate::ui::{Access, Onboarding};
use slint::ComponentHandle;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const RULES: &str = include_str!("../../../packaging/linux/60-freergb.rules");
const TARGET: &str = "/etc/udev/rules.d/60-freergb.rules";
/// Set once the user said "not now"; the devices page keeps the notice.
const DECLINED: &str = "device-access-declined.json";
const CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// Runs as root. The rules arrive on stdin, because root cannot read the
/// mounted AppImage and a file of the user could change in between.
const INSTALL: &str = "set -e
umask 022
mkdir -p /etc/udev/rules.d
new=$(mktemp /etc/udev/rules.d/.freergb.XXXXXX)
trap 'rm -f \"$new\"' EXIT
cat > \"$new\"
chmod 644 \"$new\"
mv -f \"$new\" /etc/udev/rules.d/60-freergb.rules
udevadm control --reload-rules
udevadm trigger --subsystem-match=hidraw
udevadm settle --timeout=5 || true";

/// Also runs as root when the kernel keeps fans closed. The rules hand them to
/// a group, which counts from the next login; until then the user owns them.
const FANS: &str = "
getent group freergb >/dev/null || groupadd -r freergb
user=$(id -nu \"$PKEXEC_UID\")
usermod -aG freergb \"$user\"
udevadm trigger --action=add --subsystem-match=hwmon
udevadm settle --timeout=5 || true
for file in /sys/class/hwmon/hwmon*/pwm[0-9]*; do
  if [ \"$(stat -c %G \"$file\" 2>/dev/null)\" = freergb ]; then chown \"$PKEXEC_UID\" \"$file\" || true; fi
done";

/// Whether the rules cover a device, by lower-case hex vendor and product.
fn covered(vendor: &str, product: &str) -> bool {
    let vendor = format!("ATTRS{{idVendor}}==\"{vendor}\"");
    RULES
        .lines()
        .filter(|line| line.starts_with("SUBSYSTEM==\"hidraw\"") && line.contains(&vendor))
        .filter_map(|line| line.split("ATTRS{idProduct}==\"").nth(1)?.split('"').next())
        .any(|products| products.split('|').any(|p| p == product))
}

/// Whether the rules open the fans of a hwmon chip, by its driver name.
pub fn covers_fans(chip: &str) -> bool {
    RULES
        .split("SUBSYSTEM==\"hwmon\", ATTR{name}==\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .is_some_and(|names| {
            names.split('|').any(|name| match name.strip_suffix('*') {
                Some(start) => chip.starts_with(start),
                None => chip == name,
            })
        })
}

/// Name of a supported device from the kernel's `uevent` text.
fn supported(uevent: &str) -> Option<String> {
    let value = |key: &str| uevent.lines().find_map(|line| line.strip_prefix(key));
    // Bus, vendor and product: 0003:00001B1C:00001BFD
    let mut id = value("HID_ID=")?.split(':').skip(1);
    let mut hex = || Some(id.next()?.get(4..)?.to_ascii_lowercase());
    let (vendor, product) = (hex()?, hex()?);
    covered(&vendor, &product).then(|| {
        value("HID_NAME=")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or_else(|| format!("{vendor}:{product}"), str::to_owned)
    })
}

#[cfg(target_os = "linux")]
fn may_open(node: &Path) -> bool {
    // Asks for the rights without opening the device.
    use rustix::fs::{access, Access};
    access(node, Access::READ_OK | Access::WRITE_OK).is_ok()
}
#[cfg(not(target_os = "linux"))]
fn may_open(_: &Path) -> bool {
    true
}

/// Connected devices freeRGB supports but may not open.
fn blocked(class: &Path, may_open: impl Fn(&Path) -> bool) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(class)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !may_open(&Path::new("/dev").join(entry.file_name())))
        .filter_map(|entry| {
            supported(&std::fs::read_to_string(entry.path().join("device/uevent")).ok()?)
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn check(ctx: &Ctx) {
    let names = blocked(Path::new("/sys/class/hidraw"), may_open);
    let ui = ctx.ui();
    let g = ui.global::<Access>();
    g.set_devices(names.join(", ").into());
    let fans = !g.get_fans().is_empty();
    g.set_rules(
        if fans {
            format!("{RULES}\n{}", FANS.trim_start())
        } else {
            RULES.into()
        }
        .into(),
    );
    if names.is_empty() {
        // Granted meanwhile, for example by hand.
        if !fans && !g.get_busy() {
            g.set_open(false);
        }
    } else if !g.get_asked() && !ui.global::<Onboarding>().get_active() {
        g.set_asked(true);
        g.set_open(!prefs::read::<bool>(DECLINED));
    }
}

/// Loads the driver of the motherboard's fan chip, now and at every start. Linux
/// does not do that by itself. A driver that finds no chip is taken out again.
const DRIVER: &str = "
[ -d \"/lib/modules/$(uname -r)\" ] || exit 22
chip() {
  for file in /sys/class/hwmon/hwmon*/name; do
    case \"$(cat \"$file\" 2>/dev/null)\" in nct6*|it8*|f7*|f8*) return 0;; esac
  done
  return 1
}
found= reserved=
for driver in nct6775 it87 f71882fg nct6683; do
  before=no
  if [ -d \"/sys/module/$driver\" ]; then before=yes; fi
  if ! error=$(LC_ALL=C modprobe \"$driver\" 2>&1); then
    case \"$error\" in *busy*) reserved=yes;; esac
    continue
  fi
  sleep 1
  if chip; then found=$driver; break; fi
  reserved=yes
  if [ $before = no ]; then modprobe -r \"$driver\" || true; fi
done
if [ -z \"$found\" ]; then
  if [ -n \"$reserved\" ]; then exit 21; fi
  exit 20
fi
mkdir -p /etc/modules-load.d
echo \"$found\" > /etc/modules-load.d/freergb-fans.conf";

pub enum Driver {
    Loaded,
    Declined,
    /// No driver knows the chip.
    Unknown,
    /// A driver knows it, but the BIOS keeps the chip to itself.
    Reserved,
    /// The running kernel was updated and its drivers are gone.
    Restart,
    Failed(String),
}

/// One password prompt for the driver and the right to use its fans.
pub fn load_fan_driver() -> Driver {
    match run(&format!("{INSTALL}{DRIVER}{FANS}")) {
        Ok(true) => Driver::Loaded,
        Ok(false) => Driver::Declined,
        Err((Some(20), _)) => Driver::Unknown,
        Err((Some(21), _)) => Driver::Reserved,
        Err((Some(22), _)) => Driver::Restart,
        Err((_, error)) => Driver::Failed(error),
    }
}

fn install(fans: bool) -> Result<bool, String> {
    let script = if fans {
        format!("{INSTALL}{FANS}")
    } else {
        INSTALL.to_owned()
    };
    run(&script).map_err(|(_, error)| error)
}

/// Runs a script as root with the rules on its input. `Ok(false)` means that the
/// user closed the password prompt.
fn run(script: &str) -> Result<bool, (Option<i32>, String)> {
    let mut child = Command::new("pkexec")
        .args(["/bin/sh", "-c", script])
        // An AppImage's libraries are not for system programs.
        .env_remove("LD_LIBRARY_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| (None, format!("pkexec: {error}")))?;
    // Fails if the prompt is refused; the exit code tells more.
    let _ = child
        .stdin
        .take()
        .map(|mut stdin| stdin.write_all(RULES.as_bytes()));
    let output = child
        .wait_with_output()
        .map_err(|error| (None, error.to_string()))?;
    let text = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    match output.status.code() {
        Some(0) => Ok(true),
        Some(126) => Ok(false),
        // Not authorized, usually because no desktop agent shows the prompt.
        Some(127) => Err((None, "polkit: no password prompt".to_owned())),
        code if text.is_empty() => Err((code, output.status.to_string())),
        code => Err((code, text)),
    }
}

pub fn init(ctx: &Ctx) {
    if !cfg!(target_os = "linux") || crate::service::sandboxed() || !Path::new("/run/udev").exists()
    {
        return;
    }
    let ui = ctx.ui();
    let g = ui.global::<Access>();
    g.set_available(true);
    g.set_path(TARGET.into());
    g.set_rules(RULES.into());
    let c = ctx.clone();
    g.on_decline(move || {
        c.ui().global::<Access>().set_open(false);
        if let Err(error) = prefs::write(DECLINED, &true) {
            c.toast_error(&error.to_string());
        }
    });
    let c = ctx.clone();
    g.on_install(move || {
        let ui = c.ui();
        let g = ui.global::<Access>();
        g.set_busy(true);
        g.set_problem("".into());
        let fans = !g.get_fans().is_empty();
        std::thread::spawn(move || {
            let result = install(fans);
            on_ui(move |ctx| {
                let ui = ctx.ui();
                let g = ui.global::<Access>();
                g.set_busy(false);
                match result {
                    Ok(true) => {
                        g.set_open(false);
                        ctx.toast(&t("access.done"));
                        check(ctx);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        g.set_problem(tf("access.failed", &[("error", &error)]).into());
                    }
                }
            });
        });
    });
    check(ctx);
    ctx.every(CHECK_INTERVAL, check);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_and_module_devices_are_covered_but_nothing_else() {
        assert!(covered("1b1c", "1bfd"), "built in");
        assert!(covered("3061", "4701"), "from a module list");
        assert!(!covered("1b1c", "ffff"));
        assert!(!covered("046a", "1bfd"), "the vendor counts too");
    }

    #[test]
    fn fans_of_board_chips_are_covered_but_not_graphics_cards() {
        assert!(covers_fans("nct6799") && covers_fans("thinkpad"));
        assert!(!covers_fans("amdgpu") && !covers_fans("thinkpad2"));
    }

    #[test]
    fn only_supported_devices_without_access_are_named() {
        let class = std::env::temp_dir().join(format!("freergb-hidraw-{}", std::process::id()));
        for (node, id, name) in [
            ("hidraw0", "0003:00001B1C:00001BFD", "Corsair K70 CORE"),
            ("hidraw1", "0003:00001B1C:00001BFD", "Corsair K70 CORE"),
            ("hidraw2", "0003:0000FFFF:00000001", "Unknown"),
            ("hidraw3", "0003:00003061:00004701", "Open already"),
        ] {
            let device = class.join(node).join("device");
            std::fs::create_dir_all(&device).unwrap();
            let text = format!("DRIVER=x\nHID_ID={id}\nHID_NAME={name}\n");
            std::fs::write(device.join("uevent"), text).unwrap();
        }
        let names = blocked(&class, |node| node == Path::new("/dev/hidraw3"));
        std::fs::remove_dir_all(&class).unwrap();
        assert_eq!(names, ["Corsair K70 CORE"]);
    }

    /// Runs the driver part with stand-ins for the kernel, never on the real one.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_driver_that_finds_the_chip_is_kept() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("freergb-driver-{}", std::process::id()));
        let try_with = |modprobe: &str, kernel: bool| {
            let _ = std::fs::remove_dir_all(&root);
            let write = |path: &str, text: &str| {
                let path = root.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, text).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            write("sys/class/hwmon/hwmon0/name", "k10temp\n");
            write("bin/uname", "#!/bin/sh\necho 7.4\n");
            write("bin/sleep", "#!/bin/sh\n");
            write(
                "bin/modprobe",
                &format!("#!/bin/sh\ncd {}\n{modprobe}", root.display()),
            );
            if kernel {
                write("lib/modules/7.4/x", "");
            }
            let at = root.display();
            let script = format!("set -e{DRIVER}")
                .replace("/sys/", &format!("{at}/sys/"))
                .replace("/lib/modules/", &format!("{at}/lib/modules/"))
                .replace("/etc/", &format!("{at}/etc/"));
            let status = Command::new("/bin/sh")
                .args(["-c", &script])
                .env("PATH", format!("{at}/bin:/usr/bin:/bin"))
                .status()
                .unwrap();
            let kept = std::fs::read_to_string(root.join("etc/modules-load.d/freergb-fans.conf"));
            let taken_out = root.join("removed").exists();
            let _ = std::fs::remove_dir_all(&root);
            (status.code(), kept.unwrap_or_default(), taken_out)
        };
        const NONE: &str = "echo 'No such device' >&2; exit 1";
        let second = format!(
            "[ $1 = it87 ] || {{ {NONE}; }}\nmkdir sys/class/hwmon/hwmon1\necho it8688 > sys/class/hwmon/hwmon1/name"
        );
        assert_eq!(try_with(&second, true), (Some(0), "it87\n".into(), false));
        assert_eq!(try_with(NONE, true), (Some(20), String::new(), false));
        // Loads, but the BIOS claims the chip: nothing appears.
        let silent =
            format!("[ $1 = -r ] && {{ touch removed; exit; }}\n[ $1 = nct6775 ] || {{ {NONE}; }}");
        assert_eq!(try_with(&silent, true), (Some(21), String::new(), true));
        let busy = "echo 'Device or resource busy' >&2; exit 1";
        assert_eq!(try_with(busy, true).0, Some(21));
        assert_eq!(try_with(NONE, false).0, Some(22));
    }

    #[test]
    fn the_shown_path_is_the_installed_one() {
        assert!(INSTALL.contains(&format!("mv -f \"$new\" {TARGET}\n")));
    }
}
