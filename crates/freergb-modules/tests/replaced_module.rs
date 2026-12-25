//! A module that the signed catalog no longer lists hands its devices over to the
//! module that took them over, once the user sets the device up again.
use ed25519_dalek::SigningKey;
use freergb_module_api::{DeviceKind, InterfaceInfo};
use freergb_modules::catalog::*;
use freergb_modules::package::{self, PackageManifest};
use freergb_modules::setup::{device_key, Manager, Phase, Seen};
use freergb_modules::source::Source;
use freergb_modules::store::Store;
use freergb_modules::trust::{sign, TrustedKeys};
use sha2::Digest;
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("freergb-replaced-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn entry(repo: &Path, id: &str) -> ModuleEntry {
    let manifest = PackageManifest {
        schema: 1,
        id: id.into(),
        version: "0.1.0".into(),
        family: id.into(),
        api: vec![1],
        target: host_target().into(),
        executable: format!("module{}", std::env::consts::EXE_SUFFIX),
        license: "GPL-2.0-or-later".into(),
        devices: vec![DeviceMatch {
            name: "Mouse".into(),
            kind: DeviceKind::Mouse,
            vid: 0x1234,
            pid: 1,
            interface: Some(0),
            usage_page: Some(1),
            usage: Some(2),
        }],
        bus: None,
        cooling: None,
        probe: None,
        companions: None,
        transport: None,
        files: Default::default(),
    };
    let files = [manifest.executable.as_str(), "COPYING", "PROVENANCE.md"]
        .map(|name| (name.to_owned(), id.as_bytes().to_vec()));
    let url = format!("{id}.zip");
    package::build(manifest.clone(), &files, &repo.join(&url)).unwrap();
    let bytes = std::fs::read(repo.join(&url)).unwrap();
    ModuleEntry {
        id: id.into(),
        version: manifest.version,
        family: manifest.family,
        name: id.into(),
        api: manifest.api,
        license: manifest.license,
        origin: Origin {
            project: "OpenRGB".into(),
            url: "https://gitlab.com/CalcProgrammer1/OpenRGB".into(),
            commit: "bbc77470a7cba56af60989e54ba910d5ac66a3ac".into(),
        },
        devices: manifest.devices,
        artifacts: vec![Artifact {
            target: manifest.target,
            url,
            size: bytes.len() as u64,
            sha256: hex::encode(sha2::Sha256::digest(&bytes)),
        }],
        source: Artifact {
            target: "source".into(),
            url: "src.zip".into(),
            size: 1,
            sha256: "0".repeat(64),
        },
        requires: vec![],
    }
}

fn publish(repo: &Path, key: &SigningKey, sequence: u64, id: &str) {
    let catalog = serde_json::to_vec(&Catalog {
        schema: 1,
        sequence,
        generated: String::new(),
        modules: vec![entry(repo, id)],
        relevant_vendors: vec![],
    })
    .unwrap();
    std::fs::write(repo.join("catalog.json"), &catalog).unwrap();
    std::fs::write(repo.join("catalog.json.sig"), sign(key, &catalog)).unwrap();
}

#[test]
fn a_device_moves_to_the_module_that_took_over() {
    let repo = temp("repo");
    let key = SigningKey::from_bytes(&[3u8; 32]);
    let manager = Manager::new(
        Store::open(temp("store")).unwrap(),
        TrustedKeys::default().with_development_key(key.verifying_key()),
        Source::Directory(repo.clone()),
        temp("cfg"),
    );
    let interface = InterfaceInfo {
        vid: 0x1234,
        pid: 1,
        interface: 0,
        usage_page: 1,
        usage: 2,
        product: None,
    };
    let device = device_key(&interface);
    let seen = [Seen {
        interface,
        manufacturer: None,
        builtin: None,
    }];
    let set_up = |sequence, id: &str| {
        publish(&repo, &key, sequence, id);
        manager.refresh_catalog();
        manager.observe(&seen, &Default::default());
        manager.run(std::slice::from_ref(&device));
        assert_eq!(manager.status().cards[0].phase, Phase::Initializing);
    };
    // "a" sorts before "b", so the order of the installed modules does not decide.
    set_up(1, "a");
    assert_eq!(manager.configured()[&device], "a");
    set_up(2, "b");
    assert_eq!(manager.configured()[&device], "b");
}
