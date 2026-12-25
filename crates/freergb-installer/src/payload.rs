//! Self-extracting payload: files appended to the installer executable.
//!
//! Layout: `<exe bytes><entries...><u64 payload offset LE><MAGIC>`.
//! Entry: `u32 path len, path (UTF-8, '/' separated), u32 mode, u64 len, data`,
//! where `data` is one XZ stream of `len` bytes. Every file is compressed on its
//! own, so single files can be extracted. XZ checks a CRC, so damaged data is an
//! error and never written out as a finished file. No archive crate on purpose.

use lzma_rust2::{filter::FilterType, XzOptions, XzReader, XzWriter};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"FRGBPAY2";

pub struct Entry {
    pub path: String,
    #[cfg_attr(windows, allow(dead_code))]
    pub mode: u32,
    pub offset: u64,
    pub len: u64,
}

/// Packs every file below `dir` behind a copy of `stub`, writing `out`.
pub fn pack(stub: &Path, dir: &Path, out: &Path) -> io::Result<usize> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let mut writer = io::BufWriter::new(File::create(out)?);
    let offset = io::copy(&mut File::open(stub)?, &mut writer)?;
    for rel in &files {
        let full = dir.join(rel);
        let meta = fs::metadata(&full)?;
        let name = rel.to_string_lossy().replace('\\', "/");
        writer.write_all(&(name.len() as u32).to_le_bytes())?;
        writer.write_all(name.as_bytes())?;
        writer.write_all(&mode_of(&meta).to_le_bytes())?;
        let data = compress(&full)?;
        writer.write_all(&(data.len() as u64).to_le_bytes())?;
        writer.write_all(&data)?;
    }
    writer.write_all(&offset.to_le_bytes())?;
    writer.write_all(MAGIC)?;
    writer.flush()?;
    drop(writer);
    set_executable(out)?;
    Ok(files.len())
}

fn compress(file: &Path) -> io::Result<Vec<u8>> {
    let mut options = XzOptions::with_preset(9);
    // Programs (`.exe`, or no extension on Linux) shrink further when the x86
    // jump targets are rewritten first. The decoder undoes it on any CPU.
    if file.extension().is_none_or(|e| e == "exe") {
        options.prepend_pre_filter(FilterType::BcjX86, 0);
    }
    let mut encoder = XzWriter::new(Vec::new(), options)?;
    io::copy(&mut File::open(file)?, &mut encoder)?;
    encoder.finish()
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_path_buf());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}
#[cfg(not(unix))]
fn mode_of(_meta: &fs::Metadata) -> u32 {
    0o755
}

#[cfg(unix)]
pub fn set_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}
#[cfg(not(unix))]
pub fn set_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Reads the entry table of `exe`; `Ok(None)` when no payload is attached.
pub fn read_index(exe: &Path) -> io::Result<Option<Vec<Entry>>> {
    let mut file = File::open(exe)?;
    let size = file.metadata()?.len();
    if size < 16 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(size - 16))?;
    let mut trailer = [0u8; 16];
    file.read_exact(&mut trailer)?;
    if &trailer[8..] != MAGIC {
        return Ok(None);
    }
    let mut pos = u64::from_le_bytes(trailer[..8].try_into().unwrap_or([0; 8]));
    let end = size - 16;
    let mut entries = Vec::new();
    let bad = || io::Error::new(io::ErrorKind::InvalidData, crate::i18n::t("error.damaged"));
    while pos < end {
        file.seek(SeekFrom::Start(pos))?;
        let mut u32b = [0u8; 4];
        file.read_exact(&mut u32b)?;
        let name_len = u32::from_le_bytes(u32b) as usize;
        if name_len > 4096 {
            return Err(bad());
        }
        let mut name = vec![0u8; name_len];
        file.read_exact(&mut name)?;
        file.read_exact(&mut u32b)?;
        let mode = u32::from_le_bytes(u32b);
        let mut u64b = [0u8; 8];
        file.read_exact(&mut u64b)?;
        let len = u64::from_le_bytes(u64b);
        let path = String::from_utf8(name).map_err(|_| bad())?;
        if path.split('/').any(|part| part == ".." || part.is_empty())
            || path.starts_with('/')
            || path.contains(':')
        {
            return Err(bad());
        }
        let offset = pos + 4 + name_len as u64 + 4 + 8;
        pos = offset.checked_add(len).ok_or_else(bad)?;
        if pos > end {
            return Err(bad());
        }
        entries.push(Entry {
            path,
            mode,
            offset,
            len,
        });
    }
    Ok(Some(entries))
}

/// Extracts one entry from `exe` to `dest`.
pub fn extract(exe: &Path, entry: &Entry, dest: &Path) -> io::Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = File::open(exe)?;
    file.seek(SeekFrom::Start(entry.offset))?;
    let mut out = File::create(dest)?;
    let data = io::BufReader::new(file.take(entry.len));
    io::copy(&mut XzReader::new(data, false), &mut out)?;
    out.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dest, fs::Permissions::from_mode(entry.mode & 0o777))?;
    }
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Replaces a set of files together: all are written next to their targets
/// first, then swapped in. If one swap fails, the previous files come back.
#[derive(Default)]
pub struct Swap {
    targets: Vec<PathBuf>,
    /// Swapped so far, with "had a previous file".
    swapped: Vec<(PathBuf, bool)>,
}

impl Swap {
    pub fn stage(&mut self, exe: &Path, entry: &Entry, dest: &Path) -> io::Result<()> {
        self.targets.push(dest.to_path_buf());
        extract(exe, entry, &with_suffix(dest, ".frgb-new"))
    }

    pub fn commit(mut self) -> io::Result<()> {
        for dest in self.targets.clone() {
            let old = with_suffix(&dest, ".frgb-old");
            let _ = fs::remove_file(&old);
            let existed = dest.symlink_metadata().is_ok();
            if existed {
                // Renaming also works for a program that is still running.
                fs::rename(&dest, &old)?;
            }
            self.swapped.push((dest.clone(), existed));
            fs::rename(with_suffix(&dest, ".frgb-new"), &dest)?;
        }
        for (dest, _) in self.swapped.drain(..) {
            let _ = fs::remove_file(with_suffix(&dest, ".frgb-old"));
        }
        self.targets.clear();
        Ok(())
    }
}

impl Drop for Swap {
    /// Anything still listed here was not committed: undo it.
    fn drop(&mut self) {
        for (dest, existed) in self.swapped.drain(..).rev() {
            let _ = fs::remove_file(&dest);
            if existed {
                let _ = fs::rename(with_suffix(&dest, ".frgb-old"), &dest);
            }
        }
        for dest in self.targets.drain(..) {
            let _ = fs::remove_file(with_suffix(&dest, ".frgb-new"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str) -> (PathBuf, Vec<Entry>) {
        let root = std::env::temp_dir().join(format!("frgb-swap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("in/sub")).unwrap();
        fs::write(root.join("stub"), "stub").unwrap();
        fs::write(root.join("in/a.exe"), "new a").unwrap();
        fs::write(root.join("in/a.json"), "new json").unwrap();
        fs::write(root.join("in/sub/b"), "new b").unwrap();
        pack(&root.join("stub"), &root.join("in"), &root.join("setup")).unwrap();
        let entries = read_index(&root.join("setup")).unwrap().unwrap();
        assert_eq!(entries.len(), 3);
        (root, entries)
    }

    #[test]
    fn replaces_all_files_and_leaves_nothing_behind() {
        let (root, entries) = package("ok");
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("a.exe"), "old a").unwrap();
        let mut swap = Swap::default();
        for e in &entries {
            swap.stage(&root.join("setup"), e, &app.join(&e.path))
                .unwrap();
        }
        assert_eq!(fs::read_to_string(app.join("a.exe")).unwrap(), "old a");
        swap.commit().unwrap();
        assert_eq!(fs::read_to_string(app.join("a.exe")).unwrap(), "new a");
        assert_eq!(fs::read_to_string(app.join("a.json")).unwrap(), "new json");
        assert_eq!(fs::read_to_string(app.join("sub/b")).unwrap(), "new b");
        assert_eq!(fs::read_dir(&app).unwrap().count(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_swap_restores_the_previous_version() {
        let (root, entries) = package("undo");
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("a.exe"), "old a").unwrap();
        let mut swap = Swap::default();
        for e in &entries {
            swap.stage(&root.join("setup"), e, &app.join(&e.path))
                .unwrap();
        }
        // The last staged file vanishes, e.g. quarantined by a virus scanner.
        fs::remove_file(app.join("sub/b.frgb-new")).unwrap();
        assert!(swap.commit().is_err());
        assert_eq!(fs::read_to_string(app.join("a.exe")).unwrap(), "old a");
        assert!(!app.join("a.json").exists());
        assert_eq!(fs::read_dir(&app).unwrap().count(), 2); // a.exe and sub/
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn packs_compressed_and_extracts_the_same_bytes() {
        let root = std::env::temp_dir().join(format!("frgb-xz-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("in")).unwrap();
        let program: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(root.join("stub"), "stub").unwrap();
        fs::write(root.join("in/a.exe"), &program).unwrap();
        let setup = root.join("setup");
        pack(&root.join("stub"), &root.join("in"), &setup).unwrap();
        let entries = read_index(&setup).unwrap().unwrap();
        assert!(entries[0].len < program.len() as u64 / 10);
        extract(&setup, &entries[0], &root.join("out")).unwrap();
        assert_eq!(fs::read(root.join("out")).unwrap(), program);

        // One flipped byte in the compressed data must not pass as a good file.
        let mut bytes = fs::read(&setup).unwrap();
        bytes[(entries[0].offset + entries[0].len / 2) as usize] ^= 0xff;
        fs::write(&setup, bytes).unwrap();
        assert!(extract(&setup, &entries[0], &root.join("out")).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn truncated_setup_is_no_package() {
        let (root, _) = package("cut");
        let bytes = fs::read(root.join("setup")).unwrap();
        fs::write(root.join("setup"), &bytes[..bytes.len() - 5]).unwrap();
        assert!(read_index(&root.join("setup")).unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
