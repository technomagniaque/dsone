//! Where the settings, the sessions and the queues are kept.
//!
//! Two layouts. The one every version so far uses keeps the settings of all
//! services in `settings.json`. The other gives each service its own folder:
//!
//! ```text
//! settings.json                 what no service owns
//! services/layout.json          written last: only it makes this layout count
//! services/player.json          the service on the player
//! services/tidal/               session.bin, settings.json, queue.json
//! services/deezer/              session.bin, settings.json, queue.json
//! services/spotify/             Soloist's, never touched from here
//! ```
//!
//! The rest of dsone does not see the difference: it reads and writes one
//! `Settings`. A damaged file only costs the service it belongs to.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::crypto::{self, Crypto};
use crate::settings_file::{self, read_part, read_plain, replace, set_aside, write_private};
use crate::{Settings, SoneError};

/// What an older dsone finds when it is started after the migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // One of them is picked by `SEPARATE_STORAGE`.
pub enum OldVersions {
    /// Sessions, settings and queues are also written where it looks for them.
    KeepSignedIn,
    /// They are not: it asks to sign in again.
    SignInAgain,
}

/// `None` keeps the single `settings.json`, and never migrates.
///
/// Once released, `KeepSignedIn` may become `SignInAgain`, never the reverse:
/// `SignInAgain` lets the old places go stale, and `KeepSignedIn` trusts them
/// over the new ones. It would put back an old Deezer session, or sign out of
/// Deezer if there is none, and bring back an old queue.
pub const SEPARATE_STORAGE: Option<OldVersions> = None;

/// Some of the settings, in a file of their own.
struct Part {
    service: &'static str,
    file: &'static str,
    keys: &'static [&'static str],
}

const PARTS: [Part; 3] = [
    Part {
        service: "tidal",
        file: "session.bin",
        keys: &["auth_tokens", "auth_method", "client_id", "client_secret"],
    },
    Part {
        service: "tidal",
        file: "settings.json",
        keys: &[
            "last_track_id",
            "max_quality",
            "report_plays",
            "legacy_auth_notice_count",
        ],
    },
    Part {
        service: "deezer",
        file: "settings.json",
        keys: &["deezer_quality"],
    },
];

/// The services whose folder is made here.
const SERVICES: [&str; 2] = ["tidal", "deezer"];

type Fields = Map<String, Value>;

impl Part {
    fn path(&self, root: &Path) -> PathBuf {
        service_dir(root, self.service).join(self.file)
    }

    fn of(&self, all: &Fields) -> Fields {
        self.keys
            .iter()
            .filter_map(|k| Some((k.to_string(), all.get(*k)?.clone())))
            .collect()
    }
}

fn service_dir(root: &Path, service: &str) -> PathBuf {
    root.join("services").join(service)
}

fn fields(settings: &Settings) -> Result<Fields, SoneError> {
    match serde_json::to_value(settings)? {
        Value::Object(map) => Ok(map),
        _ => unreachable!("a struct is written as an object"),
    }
}

/// What no service owns.
fn common(all: &Fields) -> Fields {
    all.iter()
        .filter(|(k, _)| !PARTS.iter().any(|p| p.keys.contains(&k.as_str())))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Where the Deezer client keeps its session.
#[derive(Debug, Clone)]
pub struct SessionFile {
    pub path: PathBuf,
    /// Where older versions look for it. Signing out always clears it.
    pub old: Option<PathBuf>,
    /// Whether signing in writes it too.
    pub write_old: bool,
}

pub struct Storage {
    root: PathBuf,
    crypto: Arc<Crypto>,
    /// `None` for the single `settings.json`.
    separate: Option<OldVersions>,
}

impl Storage {
    /// Migrates if `wanted` asks for one folder per service. When that fails,
    /// dsone works from the old files, which are untouched, until the next
    /// start tries again.
    pub fn open(root: &Path, crypto: Arc<Crypto>, wanted: Option<OldVersions>) -> Self {
        let mut storage = Self {
            root: root.to_path_buf(),
            crypto,
            separate: None,
        };
        let Some(mode) = wanted else {
            return storage;
        };
        if let Err(e) = migrate(root, &storage.crypto, &mut |_| Ok(())) {
            log::error!("The services were not given their own folders, will try again: {e}");
            return storage;
        }
        storage.separate = Some(mode);
        if mode == OldVersions::KeepSignedIn {
            if let Err(e) = storage.take_over_from_old_version() {
                log::warn!("Could not take over what an older version changed: {e}");
            }
        }
        storage
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    fn old_queue_path(&self) -> PathBuf {
        self.root.join("cache").join("queue.json")
    }

    // ---- Settings --------------------------------------------------------

    /// `Ok(None)` when nothing was ever saved. With one folder per service, a
    /// file that cannot be read only leaves its own settings at their default.
    pub fn read_settings(&self) -> Result<Option<Settings>, SoneError> {
        if self.separate.is_none() {
            return settings_file::read(&self.settings_path(), &self.crypto);
        }
        let read = |path: &Path| {
            read_part(path, &self.crypto).unwrap_or_else(|e| {
                log::error!("Could not read {}: {e}", path.display());
                None
            })
        };
        let shared = read(&self.settings_path());
        let mut found = shared.is_some();
        let mut all = common(&shared.unwrap_or_default());
        for part in &PARTS {
            if let Some(own) = read(&part.path(&self.root)) {
                found = true;
                all.extend(part.of(&own));
            }
        }
        if !found {
            return Ok(None);
        }
        Ok(Some(serde_json::from_value(Value::Object(all))?))
    }

    pub fn write_settings(&self, settings: &Settings) -> Result<(), SoneError> {
        let _guard = settings_file::lock();
        self.write_settings_locked(settings)
    }

    /// Changes some settings and leaves the others as they are now. Reading
    /// and writing apart would put back a TIDAL session renewed in between.
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), SoneError> {
        let _guard = settings_file::lock();
        let mut settings = self.read_settings().ok().flatten().unwrap_or_default();
        change(&mut settings);
        self.write_settings_locked(&settings)
    }

    /// The same, but leaves settings that cannot be read alone: for a change
    /// the user did not ask to have saved.
    pub fn update_readable_settings(
        &self,
        change: impl FnOnce(&mut Settings),
    ) -> Result<(), SoneError> {
        let _guard = settings_file::lock();
        // With one folder per service, `read_settings` makes up for this one.
        read_part(&self.settings_path(), &self.crypto)?;
        let Some(mut settings) = self.read_settings()? else {
            return Ok(());
        };
        change(&mut settings);
        self.write_settings_locked(&settings)
    }

    fn write_settings_locked(&self, settings: &Settings) -> Result<(), SoneError> {
        let path = self.settings_path();
        let Some(mode) = self.separate else {
            return settings_file::write_locked(&path, &self.crypto, settings);
        };
        let all = fields(settings)?;
        // The old place first: after a crash in between, the two differ, and
        // the old place holds what is newest (`take_over_from_old_version`).
        let shared = match mode {
            OldVersions::KeepSignedIn => all.clone(),
            OldVersions::SignInAgain => common(&all),
        };
        self.write_part(&path, &shared, None)?;
        let defaults = fields(&Settings::default())?;
        for part in &PARTS {
            self.write_part(
                &part.path(&self.root),
                &part.of(&all),
                Some(&part.of(&defaults)),
            )?;
        }
        Ok(())
    }

    /// Writes only what changed. A file that is missing or cannot be read is
    /// left alone as long as there is nothing but `defaults` to put in it:
    /// changing the volume must not push a damaged session aside.
    fn write_part(
        &self,
        path: &Path,
        wanted: &Fields,
        defaults: Option<&Fields>,
    ) -> Result<(), SoneError> {
        match read_part(path, &self.crypto) {
            Ok(Some(there)) if there == *wanted && is_encrypted_file(path) => return Ok(()),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) if defaults == Some(wanted) => return Ok(()),
            Ok(None) | Err(_) => {}
        }
        if let Some(dir) = path.parent() {
            create_private_dir(dir)?;
        }
        let encrypted = self.crypto.encrypt(&serde_json::to_vec_pretty(wanted)?)?;
        replace(path, &encrypted, || {
            read_part(path, &self.crypto).map(|_| ())
        })
    }

    /// Versions before encryption left `settings.json` in clear.
    pub fn encrypt_settings(&self) {
        let path = self.settings_path();
        if !path.exists() || is_encrypted_file(&path) {
            return;
        }
        match self.update_readable_settings(|_| ()) {
            Ok(()) => log::info!("Migrated settings.json to encrypted format"),
            Err(e) => log::warn!("Failed to migrate settings to encrypted: {e}"),
        }
    }

    // ---- Deezer session --------------------------------------------------

    pub fn deezer_session(&self) -> SessionFile {
        let old = self.root.join("deezer_session.bin");
        match self.separate {
            None => SessionFile {
                path: old,
                old: None,
                write_old: false,
            },
            Some(mode) => SessionFile {
                path: service_dir(&self.root, "deezer").join("session.bin"),
                old: Some(old),
                write_old: mode == OldVersions::KeepSignedIn,
            },
        }
    }

    // ---- Queues ----------------------------------------------------------

    /// The snapshot of the player: the queue of the service on it, flat, and
    /// those of the others under `waiting`.
    pub fn write_queue(&self, snapshot: &str) -> Result<(), SoneError> {
        let _guard = settings_file::lock();
        if self.separate != Some(OldVersions::SignInAgain) {
            self.write_queue_file(&self.old_queue_path(), snapshot.as_bytes())?;
        }
        if self.separate.is_none() {
            return Ok(());
        }
        let mut player: Fields = serde_json::from_str(snapshot)?;
        let waiting = match player.remove("waiting") {
            Some(Value::Object(waiting)) => waiting,
            _ => Fields::new(),
        };
        let on_player = player
            .remove("service")
            .and_then(|s| s.as_str().map(String::from))
            .filter(|s| SERVICES.contains(&s.as_str()))
            .ok_or_else(|| SoneError::Parse("the queue does not name its service".into()))?;
        for service in SERVICES {
            let queue = if service == on_player {
                Value::Object(player.clone())
            } else {
                waiting.get(service).cloned().unwrap_or(json!({}))
            };
            self.write_queue_file(
                &service_dir(&self.root, service).join("queue.json"),
                &serde_json::to_vec(&queue)?,
            )?;
        }
        self.write_queue_file(
            &self.root.join("services").join("player.json"),
            &serde_json::to_vec(&json!({ "service": on_player }))?,
        )
    }

    fn write_queue_file(&self, path: &Path, plain: &[u8]) -> Result<(), SoneError> {
        let there = read_plain(path, &self.crypto);
        if matches!(&there, Ok(Some(there)) if there == plain) {
            return Ok(());
        }
        if let Some(dir) = path.parent() {
            create_private_dir(dir)?;
        }
        replace(path, &self.crypto.encrypt(plain)?, || there.map(|_| ()))
    }

    /// Queues saved before the migration are given as they are: the player
    /// shares them out between services, then saves them.
    pub fn read_queue(&self) -> Option<String> {
        let old = || {
            self.read_queue_file(&self.old_queue_path())
                .and_then(|plain| String::from_utf8(plain).ok())
        };
        match self.separate {
            None => return old(),
            // An older version may have run since: what it left is newest.
            Some(OldVersions::KeepSignedIn) => {
                if let Some(queue) = old() {
                    return Some(queue);
                }
            }
            Some(OldVersions::SignInAgain) => {}
        }
        let read = |path: PathBuf| -> Option<Fields> {
            serde_json::from_slice(&self.read_queue_file(&path)?).ok()
        };
        let Some(player) = read(self.root.join("services").join("player.json")) else {
            return old();
        };
        let on_player = player.get("service")?.as_str()?.to_string();
        let mut snapshot = Fields::new();
        let mut waiting = Fields::new();
        for service in SERVICES {
            let queue = read(service_dir(&self.root, service).join("queue.json"));
            if service == on_player {
                snapshot = queue.unwrap_or_default();
            } else if let Some(queue) = queue.filter(|q| !q.is_empty()) {
                waiting.insert(service.to_string(), Value::Object(queue));
            }
        }
        snapshot.insert("service".into(), on_player.into());
        snapshot.insert("waiting".into(), waiting.into());
        serde_json::to_string(&snapshot).ok()
    }

    fn read_queue_file(&self, path: &Path) -> Option<Vec<u8>> {
        read_plain(path, &self.crypto).unwrap_or_else(|e| {
            log::warn!("Could not read {}: {e}", path.display());
            None
        })
    }

    // ---- Older versions --------------------------------------------------

    /// Everything is written to the old place first. When a service's own file
    /// says something else, an older version ran since then, and what it left
    /// is what counts: a renewed token, another account, a sign-out.
    fn take_over_from_old_version(&self) -> Result<(), SoneError> {
        let _guard = settings_file::lock();
        if let Some(old) = read_part(&self.settings_path(), &self.crypto)? {
            for part in &PARTS {
                let theirs = part.of(&old);
                // Not all there: a version that does not know this service.
                if theirs.len() == part.keys.len() {
                    let path = part.path(&self.root);
                    self.write_part(&path, &theirs, None)?;
                }
            }
        }

        let session = self.deezer_session();
        let old_path = self.root.join("deezer_session.bin");
        match (read_file(&old_path)?, read_file(&session.path)?) {
            (Some(old), own) if own.as_ref() != Some(&old) => {
                // One that this key does not open is of no use to us either.
                if self.crypto.decrypt(&old).is_ok() {
                    create_private_dir(&service_dir(&self.root, "deezer"))?;
                    replace(&session.path, &old, || {
                        read_plain(&session.path, &self.crypto).map(|_| ())
                    })?;
                }
            }
            (None, Some(_)) => fs::remove_file(&session.path)?,
            _ => {}
        }
        Ok(())
    }
}

fn read_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn is_encrypted_file(path: &Path) -> bool {
    fs::read(path).is_ok_and(|raw| crypto::is_encrypted(&raw))
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Makes the renames done in a folder last through a power cut.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

// ---------------------------------------------------------------------------
// Migration
// ---------------------------------------------------------------------------

/// The steps of the migration, for the tests to stop after each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    BackedUp,
    LeftoversMoved,
    Prepared,
    /// The folder of the first service is in place, not the others'.
    PartlyInstalled,
    Installed,
}

/// What an older version keeps, besides the cache, which fills again.
const OLD_FILES: [&str; 3] = ["settings.json", "deezer_session.bin", "cache/queue.json"];

/// Gives each service its folder. Does nothing when that was done already.
/// Until `layout.json` is written, the old files are what counts; they are
/// copied, never moved nor changed.
fn migrate(
    root: &Path,
    crypto: &Crypto,
    reached: &mut dyn FnMut(Step) -> Result<(), SoneError>,
) -> Result<(), SoneError> {
    let _guard = settings_file::lock();
    let services = root.join("services");
    let layout = services.join("layout.json");
    if layout.try_exists()? {
        return Ok(());
    }

    // Settings that cannot be read may only be waiting for the keyring: moving
    // on without them would sign TIDAL out for good.
    let settings = settings_file::read(&root.join("settings.json"), crypto)?;
    let deezer_session = read_file(&root.join("deezer_session.bin"))?;

    back_up(root)?;
    reached(Step::BackedUp)?;

    create_private_dir(&services)?;
    for service in SERVICES {
        for name in [service.to_string(), format!("{service}.new")] {
            let leftover = services.join(name);
            if leftover.try_exists()? {
                let aside = set_aside(&leftover, "unfinished")?;
                log::warn!(
                    "An unfinished migration was kept as {}",
                    aside.display()
                );
            }
        }
    }
    reached(Step::LeftoversMoved)?;

    let mut files: Vec<(&str, &str, Vec<u8>)> = Vec::new();
    if let Some(settings) = &settings {
        let all = fields(settings)?;
        for part in &PARTS {
            let plain = serde_json::to_vec_pretty(&part.of(&all))?;
            files.push((part.service, part.file, crypto.encrypt(&plain)?));
        }
    }
    if let Some(session) = deezer_session {
        // As it is, readable or not.
        files.push(("deezer", "session.bin", session));
    }
    for (service, file, content) in &files {
        let dir = services.join(format!("{service}.new"));
        create_private_dir(&dir)?;
        write_checked(&dir.join(file), content)?;
    }
    reached(Step::Prepared)?;

    for (i, service) in SERVICES.iter().enumerate() {
        let ready = services.join(format!("{service}.new"));
        if ready.try_exists()? {
            sync_dir(&ready)?;
            fs::rename(&ready, services.join(service))?;
        }
        if i == 0 {
            reached(Step::PartlyInstalled)?;
        }
    }
    sync_dir(&services)?;
    reached(Step::Installed)?;

    replace(&layout, br#"{"version":1}"#, || Ok(()))?;
    sync_dir(&services)?;
    log::info!("Each service now has its own folder");
    Ok(())
}

fn write_checked(path: &Path, content: &[u8]) -> Result<(), SoneError> {
    write_private(path, content)?;
    if fs::read(path)? != content {
        return Err(SoneError::Io(format!(
            "{} does not hold what was written",
            path.display()
        )));
    }
    Ok(())
}

/// Copies the old files to `backup-<UTC date>`, unless an earlier attempt
/// already made the same copy.
fn back_up(root: &Path) -> Result<(), SoneError> {
    let mut files: Vec<(&str, Vec<u8>)> = Vec::new();
    for name in OLD_FILES {
        if let Some(content) = read_file(&root.join(name))? {
            files.push((name.rsplit('/').next().unwrap_or(name), content));
        }
    }
    if files.is_empty() {
        return Ok(());
    }

    for entry in fs::read_dir(root)?.flatten() {
        let is_backup = entry.file_name().to_string_lossy().starts_with("backup-");
        let holds = |(name, content): &(&str, Vec<u8>)| {
            fs::read(entry.path().join(name)).is_ok_and(|c| c == *content)
        };
        if is_backup && files.iter().all(holds) {
            return Ok(());
        }
    }

    let stamp = settings_file::utc_stamp(crate::now_secs());
    let dir = (0..)
        .map(|n| match n {
            0 => root.join(format!("backup-{stamp}")),
            n => root.join(format!("backup-{stamp}-{n}")),
        })
        .find(|p| fs::symlink_metadata(p).is_err())
        .expect("an unbounded range always finds a free name");
    create_private_dir(&dir)?;
    let copied = files
        .iter()
        .try_for_each(|(name, content)| write_checked(&dir.join(name), content));
    if let Err(e) = copied {
        // Made just now, and of no use half full: on a full disk, every start
        // would leave one more.
        fs::remove_dir_all(&dir).ok();
        return Err(e);
    }
    sync_dir(&dir)?;
    sync_dir(root)?;
    Ok(())
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
