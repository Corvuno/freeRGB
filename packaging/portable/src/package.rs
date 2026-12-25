//! An update package: the zip of a whole portable folder with a signed list of
//! its files.

use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path};
use zip::ZipArchive;

pub const MANIFEST: &str = "package.json";
pub const SIGNATURE: &str = "package.sig";
/// Everything of a version. Nothing else in the folder is ever touched.
/// `freeRGB.exe` comes last, so that there is always one to start.
pub const PARTS: [&str; 9] = [
    "app",
    "modules",
    "ram",
    "Start.cmd",
    "Stop.cmd",
    "start.ps1",
    SIGNATURE,
    MANIFEST,
    "freeRGB.exe",
];
/// Signed along with the list, so that the signature fits nothing else.
const PURPOSE: &[u8] = b"freeRGB-portable-v1\n";
const MAX_MANIFEST: u64 = 1 << 20;
const MAX_TOTAL: u64 = 2 << 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Counts up with every package. Only a higher one is an update.
    pub build: u32,
    pub name: String,
    pub files: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Relative, with `/`.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl Manifest {
    /// Lists the files of a folder that is about to be packed.
    pub fn of_folder(folder: &Path, build: u32, name: &str) -> Result<Self> {
        let mut files = Vec::new();
        for part in PARTS.iter().filter(|p| ![MANIFEST, SIGNATURE].contains(p)) {
            collect(&folder.join(part), part, &mut files)?;
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let manifest = Self {
            build,
            name: name.into(),
            files,
        };
        manifest.check()?;
        Ok(manifest)
    }

    fn check(&self) -> Result<()> {
        ensure!(self.build > 0 && !self.name.is_empty(), "no version");
        let mut seen = std::collections::HashSet::new();
        let mut total = 0u64;
        for file in &self.files {
            ensure!(allowed(&file.path), "{} does not belong here", file.path);
            ensure!(
                seen.insert(file.path.to_lowercase()),
                "{} is listed twice",
                file.path
            );
            total = total.saturating_add(file.size);
        }
        ensure!(total <= MAX_TOTAL, "too large");
        for needed in [
            "freeRGB.exe",
            "start.ps1",
            "app/freergbd.exe",
            "app/freergb-gui.exe",
            "app/freergb.exe",
        ] {
            ensure!(seen.contains(&needed.to_lowercase()), "{needed} is missing");
        }
        Ok(())
    }
}

fn allowed(path: &str) -> bool {
    let plain = Path::new(path)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    let first = path.split('/').next().unwrap_or_default();
    plain
        && PARTS.contains(&first)
        && path
            .split('/')
            .all(|p| !p.is_empty() && !p.ends_with(['.', ' ']) && !p.contains(['\\', ':']))
}

fn collect(at: &Path, path: &str, files: &mut Vec<Entry>) -> Result<()> {
    if at.is_dir() {
        for child in std::fs::read_dir(at)? {
            let name = child?.file_name();
            let name = name.to_str().context("unreadable file name")?;
            collect(&at.join(name), &format!("{path}/{name}"), files)?;
        }
    } else if at.is_file() {
        let (size, sha256) = copy(&mut File::open(at)?, &mut std::io::sink(), MAX_TOTAL)?;
        files.push(Entry {
            path: path.into(),
            size,
            sha256,
        });
    }
    Ok(())
}

/// Copies at most `limit` bytes and returns how many there were and their hash.
fn copy(from: &mut impl Read, to: &mut impl Write, limit: u64) -> Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = from.read(&mut buffer)?;
        if read == 0 {
            return Ok((size, hex::encode(hash.finalize())));
        }
        size += read as u64;
        ensure!(size <= limit, "larger than listed");
        hash.update(&buffer[..read]);
        to.write_all(&buffer[..read])?;
    }
}

fn signed(manifest: &[u8]) -> Vec<u8> {
    [PURPOSE, manifest].concat()
}

pub fn sign(manifest: &[u8], key: &SigningKey) -> [u8; 64] {
    key.sign(&signed(manifest)).to_bytes()
}

fn verify(manifest: &[u8], signature: &[u8], key: &VerifyingKey) -> Result<Manifest> {
    let signature = Signature::from_slice(signature).context("no valid signature")?;
    key.verify_strict(&signed(manifest), &signature)
        .context("not signed by the maker of this version")?;
    let manifest: Manifest = serde_json::from_slice(manifest)?;
    manifest.check()?;
    Ok(manifest)
}

/// The version in a portable folder; `None` for one from before there were packages.
pub fn installed(folder: &Path) -> Option<Manifest> {
    serde_json::from_slice(&std::fs::read(folder.join(MANIFEST)).ok()?).ok()
}

pub struct Package {
    archive: ZipArchive<File>,
    /// The folder inside the zip, with its `/`.
    prefix: String,
    pub manifest: Manifest,
    manifest_bytes: Vec<u8>,
    signature: Vec<u8>,
}

impl Package {
    /// `Ok(None)` is a zip that is no update package at all.
    pub fn open(zip: &Path, key: &VerifyingKey) -> Result<Option<Self>> {
        let mut archive =
            ZipArchive::new(File::open(zip)?).context("the zip is damaged or incomplete")?;
        let Some(prefix) = archive
            .file_names()
            .flatten()
            .filter_map(|name| Some(name.strip_suffix(MANIFEST)?.to_owned()))
            .find(|prefix| {
                prefix.is_empty() || (prefix.ends_with('/') && prefix.matches('/').count() == 1)
            })
        else {
            return Ok(None);
        };
        let mut read = |name: &str| -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            archive
                .by_name(&format!("{prefix}{name}"))
                .with_context(|| format!("{name} is missing"))?
                .take(MAX_MANIFEST + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= MAX_MANIFEST, "{name} is too large");
            Ok(bytes)
        };
        let manifest_bytes = read(MANIFEST)?;
        let signature = read(SIGNATURE)?;
        let manifest = verify(&manifest_bytes, &signature, key)?;
        Ok(Some(Self {
            archive,
            prefix,
            manifest,
            manifest_bytes,
            signature,
        }))
    }

    /// Unpacks the listed files, and only those, into an empty folder. Each one
    /// has to be exactly what was signed.
    pub fn unpack(&mut self, folder: &Path) -> Result<()> {
        for file in &self.manifest.files {
            let mut from = self
                .archive
                .by_name(&format!("{}{}", self.prefix, file.path))
                .with_context(|| format!("{} is missing", file.path))?;
            let target = folder.join(&file.path);
            std::fs::create_dir_all(target.parent().context("no folder")?)?;
            let mut to = File::create_new(&target)?;
            let (size, sha256) =
                copy(&mut from, &mut to, file.size).with_context(|| file.path.clone())?;
            if size != file.size || sha256 != file.sha256 {
                bail!("{} is damaged", file.path);
            }
            to.sync_all()?;
        }
        std::fs::write(folder.join(MANIFEST), &self.manifest_bytes)?;
        std::fs::write(folder.join(SIGNATURE), &self.signature)?;
        Ok(())
    }
}
