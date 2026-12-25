//! Signs a portable folder: `pack <folder> <build> <name> <key file>`. Zip the
//! folder afterwards. The key file holds 64 hexadecimal characters.
#![forbid(unsafe_code)]

use anyhow::{Context, Result};
use freergb_portable::package::{sign, Manifest, MANIFEST, SIGNATURE};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, build, name, key] = args.as_slice() else {
        anyhow::bail!("pack <folder> <build> <name> <key file>");
    };
    let folder = Path::new(folder);
    let mut secret = [0; 32];
    hex::decode_to_slice(std::fs::read_to_string(key)?.trim(), &mut secret)
        .context("the key file is not 64 hexadecimal characters")?;
    let key = ed25519_dalek::SigningKey::from_bytes(&secret);
    let manifest = Manifest::of_folder(folder, build.parse()?, name)?;
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    std::fs::write(folder.join(SIGNATURE), sign(&bytes, &key))?;
    std::fs::write(folder.join(MANIFEST), bytes)?;
    println!(
        "{} files, public key {}",
        manifest.files.len(),
        hex::encode(key.verifying_key().to_bytes())
    );
    Ok(())
}
