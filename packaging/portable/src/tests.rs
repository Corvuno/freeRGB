use crate::package::{installed, sign, Manifest, Package, MANIFEST, SIGNATURE};
use crate::update::{Folder, Outcome, System};
use anyhow::{bail, Result};
use ed25519_dalek::SigningKey;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

/// A PC on which every step can fail.
struct Pc {
    root: PathBuf,
    settings: PathBuf,
    calls: Vec<String>,
    outcome: Outcome,
    runs: bool,
    closes: bool,
}

impl Pc {
    fn version(&self) -> String {
        fs::read_to_string(self.root.join("app/freergbd.exe")).unwrap_or("none".into())
    }
}

impl System for Pc {
    fn runs(&mut self, _: &Path) -> Result<()> {
        if !self.runs {
            bail!("does not run");
        }
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        self.calls.push("close".into());
        if !self.closes {
            bail!("still running");
        }
        Ok(())
    }
    fn try_start(&mut self) -> Outcome {
        self.calls.push(format!("try {}", self.version()));
        // The new version changes the settings before anything goes wrong.
        fs::write(self.settings.join("state.json"), "changed").unwrap();
        self.outcome
    }
    fn start(&mut self) -> Result<()> {
        self.calls.push(format!("start {}", self.version()));
        Ok(())
    }
    fn say(&mut self, text: &str) {
        self.calls.push(format!("say {text}"));
    }
}

fn fill(folder: &Path, build: u32, extra: Option<&str>) {
    let files = [
        "freeRGB.exe",
        "start.ps1",
        "app/freergbd.exe",
        "app/freergb-gui.exe",
        "app/freergb.exe",
    ];
    for file in files.into_iter().chain(extra) {
        let path = folder.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("v{build}")).unwrap();
    }
    let manifest = Manifest::of_folder(folder, build, &format!("version {build}")).unwrap();
    let bytes = serde_json::to_vec(&manifest).unwrap();
    fs::write(folder.join(SIGNATURE), sign(&bytes, &key())).unwrap();
    fs::write(folder.join(MANIFEST), bytes).unwrap();
}

fn zip(folder: &Path, to: &Path) {
    fn add(writer: &mut zip::ZipWriter<fs::File>, at: &Path, name: &str) {
        if at.is_dir() {
            for child in fs::read_dir(at).unwrap().flatten() {
                let child_name = child.file_name().into_string().unwrap();
                add(writer, &child.path(), &format!("{name}/{child_name}"));
            }
        } else {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&fs::read(at).unwrap()).unwrap();
        }
    }
    let mut writer = zip::ZipWriter::new(fs::File::create(to).unwrap());
    add(&mut writer, folder, "freeRGB-tryout");
    writer.finish().unwrap();
}

struct Test {
    base: PathBuf,
    folder: Folder,
    pc: Pc,
}

impl Test {
    /// Version 1 in a folder, with settings, a log and a file of the user.
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let base =
            std::env::temp_dir().join(format!("freergb-portable-{}-{count}", std::process::id()));
        let (root, settings) = (base.join("apps/freeRGB"), base.join("settings"));
        fs::create_dir_all(settings.join("layouts")).unwrap();
        fs::write(settings.join("state.json"), "mine").unwrap();
        fs::write(settings.join("layouts/fans.json"), "fans").unwrap();
        fill(&root, 1, Some("modules/old-driver.zip"));
        fs::write(root.join("log.txt"), "log").unwrap();
        fs::create_dir(root.join("backup")).unwrap();
        Self {
            pc: Pc {
                root: root.clone(),
                settings: settings.clone(),
                calls: Vec::new(),
                outcome: Outcome::Started,
                runs: true,
                closes: true,
            },
            folder: Folder { root, settings },
            base,
        }
    }

    fn package(&self, build: u32, change: impl Fn(&Path)) -> PathBuf {
        let folder = self.base.join(format!("make-{build}"));
        fill(&folder, build, Some("ram/ram-service.exe"));
        change(&folder);
        let to = self.folder.root.join(format!("freeRGB-tryout-{build}.zip"));
        zip(&folder, &to);
        to
    }

    fn run(&mut self) -> Vec<String> {
        self.folder
            .run(&mut self.pc, &key().verifying_key())
            .unwrap();
        std::mem::take(&mut self.pc.calls)
    }

    fn setting(&self) -> String {
        fs::read_to_string(self.folder.settings.join("state.json")).unwrap()
    }

    fn assert_first_version(&self) {
        let root = &self.folder.root;
        assert_eq!(installed(root).unwrap().build, 1);
        for file in ["freeRGB.exe", "start.ps1", "app/freergb.exe"] {
            assert_eq!(fs::read_to_string(root.join(file)).unwrap(), "v1");
        }
        assert!(root.join("modules/old-driver.zip").exists());
        assert!(!root.join("ram").exists());
        assert!(!root.join("update/state.json").exists());
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn without_a_package_it_only_starts() {
    let mut test = Test::new();
    assert_eq!(test.run(), ["start v1"]);
    test.assert_first_version();
}

#[test]
fn a_newer_package_takes_over_and_leaves_everything_else_alone() {
    let mut test = Test::new();
    test.package(2, |_| {});
    test.package(3, |_| {});
    assert_eq!(test.run(), ["close", "try v3"]);
    let root = &test.folder.root;
    assert_eq!(installed(root).unwrap().name, "version 3");
    assert!(root.join("ram/ram-service.exe").exists());
    assert!(!root.join("modules").exists(), "no old drivers stay behind");
    assert!(root.join("log.txt").exists() && root.join("backup").exists());
    assert!(!root.join("update/old").exists());
    // Neither this package nor the older one is installed again.
    assert_eq!(test.run(), ["start v3"]);
}

#[test]
fn a_package_beside_the_folder_counts_too() {
    let mut test = Test::new();
    let zip = test.package(2, |_| {});
    fs::rename(&zip, test.base.join("apps/freeRGB-tryout-2 (1).zip")).unwrap();
    assert_eq!(test.run(), ["close", "try v2"]);
}

#[test]
fn a_changed_or_unfinished_package_is_refused_once_before_anything_closes() {
    let changes: [fn(&Path); 4] = [
        |folder| fs::write(folder.join("app/freergbd.exe"), "xx").unwrap(),
        |folder| fs::write(folder.join("app/freergbd.exe"), "longer than listed").unwrap(),
        |folder| fs::remove_file(folder.join("app/freergb.exe")).unwrap(),
        |folder| {
            let list = fs::read_to_string(folder.join(MANIFEST)).unwrap();
            fs::write(folder.join(MANIFEST), list.replace(":2,", ":9,")).unwrap();
        },
    ];
    for change in changes {
        let mut test = Test::new();
        test.package(2, change);
        let calls = test.run();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[0], "start v1");
        assert!(calls[1].contains("was not installed"), "{calls:?}");
        test.assert_first_version();
        assert_eq!(test.run(), ["start v1"], "said only once");
    }
}

#[test]
fn half_a_zip_is_refused_and_a_complete_copy_still_works() {
    let mut test = Test::new();
    let zip = test.package(2, |_| {});
    let whole = fs::read(&zip).unwrap();
    fs::write(&zip, &whole[..whole.len() / 2]).unwrap();
    assert!(test.run()[1].contains("damaged or incomplete"));
    fs::write(&zip, whole).unwrap();
    assert_eq!(test.run(), ["close", "try v2"]);
}

#[test]
fn a_package_with_another_key_or_without_a_list_is_not_installed() {
    let mut test = Test::new();
    let zip = test.package(2, |_| {});
    let other = SigningKey::from_bytes(&[8; 32]).verifying_key();
    assert!(Package::open(&zip, &other).is_err());
    fs::remove_file(zip).unwrap();
    test.package(3, |folder| fs::remove_file(folder.join(MANIFEST)).unwrap());
    assert_eq!(test.run(), ["start v1"]);
}

#[test]
fn a_package_only_brings_files_of_a_version() {
    let test = Test::new();
    let folder = test.base.join("make");
    fill(&folder, 2, None);
    for path in [
        "../outside",
        "app/../../x",
        "/x",
        "app\\x",
        "backup/x",
        "app/c:x",
        "app//x",
        "app/x.",
    ] {
        let mut manifest = installed(&folder).unwrap();
        manifest.files[0].path = path.into();
        let bytes = serde_json::to_vec(&manifest).unwrap();
        fs::write(folder.join(SIGNATURE), sign(&bytes, &key())).unwrap();
        fs::write(folder.join(MANIFEST), bytes).unwrap();
        let to = test.base.join("x.zip");
        zip(&folder, &to);
        assert!(
            Package::open(&to, &key().verifying_key()).is_err(),
            "{path}"
        );
        fs::remove_dir_all(&folder).unwrap();
        fill(&folder, 2, None);
    }
}

#[test]
fn a_version_that_does_not_run_here_changes_nothing() {
    let mut test = Test::new();
    test.package(2, |_| {});
    test.pc.runs = false;
    let calls = test.run();
    assert_eq!(calls[0], "start v1");
    assert!(calls[1].contains("does not run"));
    test.assert_first_version();
}

#[test]
fn when_freergb_does_not_close_the_update_waits_for_the_next_start() {
    let mut test = Test::new();
    test.package(2, |_| {});
    test.pc.closes = false;
    assert_eq!(test.run()[..2], ["close", "start v1"]);
    test.assert_first_version();
    test.pc.closes = true;
    assert_eq!(test.run(), ["close", "try v2"]);
}

#[test]
fn a_version_that_does_not_start_is_taken_back_with_the_settings() {
    let mut test = Test::new();
    test.package(2, |_| {});
    test.pc.outcome = Outcome::Failed;
    let calls = test.run();
    assert_eq!(calls[..4], ["close", "try v2", "close", "start v1"]);
    assert!(calls[4].contains("version 1 is back"), "{calls:?}");
    assert_eq!(test.setting(), "mine");
    test.assert_first_version();
    assert_eq!(test.run(), ["start v1"], "not tried again");
}

#[test]
fn an_undecided_start_is_decided_the_next_time() {
    let mut test = Test::new();
    test.package(2, |_| {});
    test.pc.outcome = Outcome::Unknown;
    assert_eq!(test.run(), ["close", "try v2"]);
    test.pc.outcome = Outcome::Failed;
    assert_eq!(test.run()[..3], ["try v2", "close", "start v1"]);
    assert_eq!(test.setting(), "mine");
    test.assert_first_version();
}

/// The power goes off after every single move, on the way there and back.
#[test]
fn an_update_that_is_cut_off_anywhere_goes_back_and_is_done_again() {
    for forward in 0..=18 {
        for back in [0, 1, 3, 40] {
            let mut test = Test::new();
            test.package(2, |_| {});
            let key = key().verifying_key();
            test.folder.run_until(&mut test.pc, &key, forward);
            test.folder.run_until(&mut test.pc, &key, back);
            test.pc.calls.clear();
            let calls = test.run();
            assert!(
                calls.last().unwrap().ends_with("v2"),
                "{forward} {back}: {calls:?}"
            );
            assert_eq!(installed(&test.folder.root).unwrap().build, 2);
            assert!(!test.folder.root.join("modules").exists());
            assert_eq!(
                fs::read_to_string(test.folder.root.join("freeRGB.exe")).unwrap(),
                "v2"
            );
        }
    }
}
