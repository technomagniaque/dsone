//! Reading and writing `settings.json`, without ever losing what it holds.
//!
//! A file that is there but cannot be read (another key, a truncated write, a
//! newer version's format) is never deleted nor written over: it is moved
//! aside under a dated name first, so it can still be recovered.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::crypto::Crypto;
use crate::{Settings, SoneError};

/// Writers share one temporary file and one "move aside" step.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// `Ok(None)` when there is no file yet, `Err` when there is one but it cannot
/// be used.
pub fn read(path: &Path, crypto: &Crypto) -> Result<Option<Settings>, SoneError> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let plain = crypto.decrypt(&data)?;
    Ok(Some(serde_json::from_slice(&plain)?))
}

/// Writes a sibling file, then renames it over the old one: a crash or a full
/// disk mid-write leaves the old settings whole.
pub fn write(path: &Path, crypto: &Crypto, settings: &Settings) -> Result<(), SoneError> {
    let _guard = lock();
    write_locked(path, crypto, settings)
}

/// Read, change, write. An unreadable file is moved aside by the write.
pub fn update(
    path: &Path,
    crypto: &Crypto,
    change: impl FnOnce(&mut Settings),
) -> Result<(), SoneError> {
    let _guard = lock();
    let mut settings = read(path, crypto).ok().flatten().unwrap_or_default();
    change(&mut settings);
    write_locked(path, crypto, &settings)
}

fn write_locked(path: &Path, crypto: &Crypto, settings: &Settings) -> Result<(), SoneError> {
    let json = serde_json::to_string_pretty(settings)?;
    let encrypted = crypto.encrypt(json.as_bytes())?;
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&encrypted)?;
        f.sync_all()?;
    }
    // Only now that the new content is safely on disk.
    if let Err(e) = read(path, crypto) {
        let aside = set_aside(path)?;
        log::error!(
            "Settings could not be read ({e}); the file was kept as {}",
            aside.display()
        );
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Moves `path` to `<name>.unreadable-<UTC date>`, never over another file.
fn set_aside(path: &Path) -> Result<PathBuf, SoneError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stamp = utc_stamp(crate::now_secs());
    let aside = (0..)
        .map(|n| match n {
            0 => path.with_file_name(format!("{name}.unreadable-{stamp}")),
            n => path.with_file_name(format!("{name}.unreadable-{stamp}-{n}")),
        })
        .find(|p| fs::symlink_metadata(p).is_err())
        .expect("an unbounded range always finds a free name");
    fs::rename(path, &aside)?;
    Ok(aside)
}

/// `YYYYMMDD-HHMMSS`, from the days-to-civil algorithm of Howard Hinnant.
pub(crate) fn utc_stamp(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asides(dir: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".unreadable-"))
            .collect();
        found.sort();
        found
    }

    #[test]
    fn a_missing_file_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(read(&path, &Crypto::for_test()).unwrap().is_none());
    }

    #[test]
    fn what_is_written_is_read_back_and_nothing_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let crypto = Crypto::for_test();
        update(&path, &crypto, |s| s.volume = 0.25).unwrap();
        update(&path, &crypto, |s| s.mcp_port = 6000).unwrap();
        let saved = read(&path, &crypto).unwrap().unwrap();
        assert_eq!((saved.volume, saved.mcp_port), (0.25, 6000));
        assert!(asides(dir.path()).is_empty());
    }

    #[test]
    fn an_unreadable_file_is_kept_under_a_dated_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let crypto = Crypto::for_test();
        for content in [&b"SONE\x01 not ours at all, really"[..], b"{ truncated"] {
            fs::write(&path, content).unwrap();
            assert!(read(&path, &crypto).is_err());
            update(&path, &crypto, |s| s.volume = 0.5).unwrap();
            assert_eq!(read(&path, &crypto).unwrap().unwrap().volume, 0.5);
        }
        let mut kept: Vec<Vec<u8>> = asides(dir.path())
            .iter()
            .map(|p| fs::read(p).unwrap())
            .collect();
        kept.sort();
        assert_eq!(
            kept,
            [
                b"SONE\x01 not ours at all, really".to_vec(),
                b"{ truncated".to_vec()
            ]
        );
    }

    #[test]
    fn a_failed_write_leaves_the_old_settings_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let crypto = Crypto::for_test();
        update(&path, &crypto, |s| s.volume = 0.25).unwrap();
        // A directory where the temporary file goes makes the write fail.
        fs::create_dir(path.with_extension("tmp")).unwrap();
        assert!(update(&path, &crypto, |s| s.volume = 0.9).is_err());
        assert_eq!(read(&path, &crypto).unwrap().unwrap().volume, 0.25);
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(1_709_210_096), "20240229-123456");
        assert_eq!(utc_stamp(1_798_761_599), "20261231-235959");
    }
}
