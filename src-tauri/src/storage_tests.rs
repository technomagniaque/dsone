use super::*;
use crate::tidal_api::AuthTokens;
use crate::AuthMethod;
use OldVersions::{KeepSignedIn, SignInAgain};

const MODES: [OldVersions; 2] = [KeepSignedIn, SignInAgain];
const STEPS: [Step; 5] = [
    Step::BackedUp,
    Step::LeftoversMoved,
    Step::Prepared,
    Step::PartlyInstalled,
    Step::Installed,
];

/// A throwaway configuration folder, and a fixed key.
struct Home {
    dir: tempfile::TempDir,
    crypto: Arc<Crypto>,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            crypto: Arc::new(Crypto::for_test()),
        }
    }

    /// As a version with a single `settings.json` leaves it.
    fn with_both_services() -> Self {
        let home = Self::new();
        home.old_dsone().write_settings(&both()).unwrap();
        home.sign_in_to_deezer_with_old_dsone("arl-1");
        home.old_dsone().write_queue(MIXED).unwrap();
        home
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn old_dsone(&self) -> Storage {
        Storage::open(self.root(), Arc::clone(&self.crypto), None)
    }

    fn open(&self, mode: OldVersions) -> Storage {
        let storage = Storage::open(self.root(), Arc::clone(&self.crypto), Some(mode));
        assert_eq!(storage.separate, Some(mode), "the migration failed");
        storage
    }

    fn sign_in_to_deezer_with_old_dsone(&self, arl: &str) {
        let sealed = self.crypto.encrypt(arl.as_bytes()).unwrap();
        fs::write(self.root().join("deezer_session.bin"), sealed).unwrap();
    }

    fn deezer(&self, storage: &Storage) -> Option<String> {
        read_plain(&storage.deezer_session().path, &self.crypto)
            .unwrap()
            .map(|p| String::from_utf8(p).unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root().join(name)
    }

    /// Every file, with its content.
    fn files(&self) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut found = std::collections::BTreeMap::new();
        let mut todo = vec![self.root().to_path_buf()];
        while let Some(dir) = todo.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    todo.push(path);
                } else {
                    let name = path.strip_prefix(self.root()).unwrap();
                    found.insert(
                        name.to_string_lossy().into_owned(),
                        fs::read(&path).unwrap(),
                    );
                }
            }
        }
        found
    }

    fn count(&self, part: &str) -> usize {
        self.files().keys().filter(|n| n.contains(part)).count()
    }
}

fn tokens(name: &str) -> AuthTokens {
    AuthTokens {
        access_token: name.into(),
        refresh_token: format!("{name}-refresh"),
        expires_in: 3600,
        token_type: "Bearer".into(),
        user_id: Some(1),
    }
}

fn both() -> Settings {
    Settings {
        auth_tokens: Some(tokens("tidal-1")),
        auth_method: AuthMethod::Pkce,
        client_id: "my-id".into(),
        max_quality: "LOSSLESS".into(),
        report_plays: false,
        deezer_quality: "MP3_320".into(),
        volume: 0.3,
        mcp_port: 6000,
        ..Default::default()
    }
}

fn access(settings: &Settings) -> Option<&str> {
    settings
        .auth_tokens
        .as_ref()
        .map(|t| t.access_token.as_str())
}

fn same(a: &Settings, b: &Settings) -> bool {
    fields(a).unwrap() == fields(b).unwrap()
}

/// Of a version with a single queue, services mixed.
const MIXED: &str = r#"{"currentTrack":{"id":1},"queue":[{"id":2,"provider":"deezer"}]}"#;
const DEEZER_PLAYS: &str = r#"{"queue":[{"id":5,"provider":"deezer"}],"service":"deezer","waiting":{"tidal":{"queue":[{"id":6}],"shuffle":true}}}"#;

fn value(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

#[test]
fn every_setting_is_known_to_be_shared_or_owned() {
    let mut shared: Vec<String> = common(&fields(&Settings::default()).unwrap())
        .keys()
        .cloned()
        .collect();
    shared.sort();
    // A new setting belongs here, or in `PARTS` if one service owns it.
    assert_eq!(
        shared,
        [
            "audio_output",
            "bit_perfect",
            "decorations",
            "discord_rpc",
            "discord_status_text",
            "exclusive_device",
            "exclusive_mode",
            "gapless",
            "mcp_enabled",
            "mcp_port",
            "mcp_token",
            "minimize_to_tray",
            "overlay_enabled",
            "overlay_host",
            "overlay_port",
            "proxy",
            "scrobble",
            "titlebar_migration_v1",
            "volume",
            "volume_normalization",
        ]
    );
    let all = fields(&Settings::default()).unwrap();
    for part in &PARTS {
        assert_eq!(part.of(&all).len(), part.keys.len(), "{}", part.file);
    }
}

#[test]
fn nothing_is_migrated_until_it_is_asked_for() {
    let home = Home::with_both_services();
    let before = home.files();
    let storage = home.old_dsone();
    assert!(same(&storage.read_settings().unwrap().unwrap(), &both()));
    assert_eq!(home.files(), before);
}

#[test]
fn the_migration_keeps_everything_and_each_service_gets_only_its_own() {
    for mode in MODES {
        let home = Home::with_both_services();
        let old = home.files();
        let storage = home.open(mode);
        assert!(same(&storage.read_settings().unwrap().unwrap(), &both()));
        assert_eq!(home.deezer(&storage).as_deref(), Some("arl-1"));
        assert_eq!(storage.read_queue().as_deref(), Some(MIXED));

        for (name, content) in &old {
            assert_eq!(&home.files()[name], content, "{name} was changed");
            let copy = name.rsplit('/').next().unwrap();
            assert!(
                home.files()
                    .iter()
                    .any(|(n, c)| n.starts_with("backup-") && n.ends_with(copy) && c == content),
                "{name} was not backed up"
            );
        }
        let read = |name: &str| {
            let plain = read_plain(&home.path(name), &home.crypto).unwrap().unwrap();
            String::from_utf8(plain).unwrap()
        };
        for deezers in ["services/deezer/settings.json", "services/deezer/session.bin"] {
            assert!(!read(deezers).contains("tidal-1"));
        }
        for tidals in ["services/tidal/session.bin", "services/tidal/settings.json"] {
            assert!(!read(tidals).contains("arl-1") && !read(tidals).contains("deezer"));
        }
    }
}

#[cfg(unix)]
#[test]
fn sessions_are_readable_by_this_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::with_both_services();
    home.open(SignInAgain);
    for name in ["services/tidal/session.bin", "services/deezer/session.bin"] {
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home.path(name)), 0o600);
        assert_eq!(mode(home.path(name).parent().unwrap()), 0o700);
    }
}

#[test]
fn a_second_start_changes_nothing() {
    for mode in MODES {
        let home = Home::with_both_services();
        home.open(mode);
        let before = home.files();
        home.open(mode);
        assert_eq!(home.files(), before);
    }
}

#[test]
fn stopped_after_any_step_nothing_is_lost_and_the_next_start_finishes() {
    for step in STEPS {
        let home = Home::with_both_services();
        let old = home.files();
        let stopped = migrate(home.root(), &home.crypto, &mut |reached| {
            if reached == step {
                return Err(SoneError::Io("stopped here".into()));
            }
            Ok(())
        });
        assert!(stopped.is_err(), "{step:?} is never reached");

        // Not migrated: the old files are still what counts, untouched.
        for (name, content) in &old {
            assert_eq!(&home.files()[name], content, "{name} after {step:?}");
        }
        // What changes meanwhile must not be hidden by the unfinished folders.
        home.old_dsone()
            .update_settings(|s| s.auth_tokens = Some(tokens("tidal-2")))
            .unwrap();
        home.sign_in_to_deezer_with_old_dsone("arl-2");

        let storage = home.open(SignInAgain);
        let settings = storage.read_settings().unwrap().unwrap();
        assert_eq!(access(&settings), Some("tidal-2"), "after {step:?}");
        assert_eq!(home.deezer(&storage).as_deref(), Some("arl-2"));
        // Kept, not trusted nor deleted.
        let unfinished = home.count(".unfinished-") > 0;
        assert_eq!(
            unfinished,
            matches!(step, Step::Prepared | Step::PartlyInstalled | Step::Installed),
            "after {step:?}"
        );
    }
}

#[test]
fn failing_again_and_again_makes_one_backup() {
    let home = Home::with_both_services();
    for _ in 0..3 {
        let mut stop = |step| match step {
            Step::BackedUp => Err(SoneError::Io("stopped here".into())),
            _ => Ok(()),
        };
        assert!(migrate(home.root(), &home.crypto, &mut stop).is_err());
    }
    assert_eq!(home.count("backup-"), 3, "three files, copied once");
}

#[test]
fn when_it_cannot_be_written_dsone_works_from_the_old_files() {
    let home = Home::with_both_services();
    fs::write(home.path("services"), b"in the way").unwrap();
    let storage = Storage::open(home.root(), Arc::clone(&home.crypto), Some(SignInAgain));
    assert_eq!(storage.separate, None);
    assert!(same(&storage.read_settings().unwrap().unwrap(), &both()));
    assert_eq!(home.deezer(&storage).as_deref(), Some("arl-1"));
    storage.update_settings(|s| s.volume = 0.5).unwrap();
    let old = home.old_dsone().read_settings().unwrap().unwrap();
    assert_eq!(old.volume, 0.5);
}

#[test]
fn settings_that_cannot_be_read_are_not_migrated() {
    let home = Home::with_both_services();
    let damaged = b"SONE\x01 not ours at all, really";
    fs::write(home.path("settings.json"), damaged).unwrap();
    let storage = Storage::open(home.root(), Arc::clone(&home.crypto), Some(SignInAgain));
    assert_eq!(storage.separate, None);
    assert_eq!(fs::read(home.path("settings.json")).unwrap(), damaged);
    assert_eq!(home.deezer(&storage).as_deref(), Some("arl-1"));

    // The keyring is back.
    fs::remove_file(home.path("settings.json")).unwrap();
    home.old_dsone().write_settings(&both()).unwrap();
    let settings = home.open(SignInAgain).read_settings().unwrap().unwrap();
    assert_eq!(access(&settings), Some("tidal-1"));
}

#[test]
fn a_damaged_deezer_session_is_carried_over_as_it_is() {
    for mode in MODES {
        let home = Home::with_both_services();
        let damaged = b"SONE\x01 not ours at all, really";
        fs::write(home.path("deezer_session.bin"), damaged).unwrap();
        let storage = home.open(mode);
        assert_eq!(fs::read(storage.deezer_session().path).unwrap(), damaged);
        let settings = storage.read_settings().unwrap().unwrap();
        assert_eq!(access(&settings), Some("tidal-1"));
    }
}

#[test]
fn one_service_only_or_none_at_all() {
    for mode in MODES {
        let nothing = Home::new();
        let storage = nothing.open(mode);
        assert!(storage.read_settings().unwrap().is_none());
        assert_eq!(storage.read_queue(), None);
        assert_eq!(nothing.files().len(), 1, "only layout.json");

        let deezer = Home::new();
        deezer.sign_in_to_deezer_with_old_dsone("arl-1");
        let storage = deezer.open(mode);
        assert_eq!(deezer.deezer(&storage).as_deref(), Some("arl-1"));
        assert!(storage.read_settings().unwrap().is_none());

        let tidal = Home::new();
        tidal.old_dsone().write_settings(&both()).unwrap();
        let storage = tidal.open(mode);
        assert_eq!(tidal.deezer(&storage), None);
        let settings = storage.read_settings().unwrap().unwrap();
        assert_eq!(access(&settings), Some("tidal-1"));
    }
}

#[test]
fn a_first_start_saves_in_the_right_places() {
    for mode in MODES {
        let home = Home::new();
        let storage = home.open(mode);
        storage.update_settings(|s| *s = both()).unwrap();
        let again = home.open(mode);
        assert!(same(&again.read_settings().unwrap().unwrap(), &both()));
        assert!(home.path("services/tidal/session.bin").exists());
    }
}

#[test]
fn the_folder_of_spotify_is_not_touched() {
    let home = Home::with_both_services();
    fs::create_dir_all(home.path("services/spotify/soloist")).unwrap();
    fs::write(home.path("services/spotify/config.json"), b"mine").unwrap();
    let storage = home.open(SignInAgain);
    storage.update_settings(|s| s.auth_tokens = None).unwrap();
    assert_eq!(
        fs::read(home.path("services/spotify/config.json")).unwrap(),
        b"mine"
    );
    assert_eq!(home.count("spotify"), 1);
}

#[test]
fn a_shared_setting_leaves_the_files_of_the_services_alone() {
    for mode in MODES {
        let home = Home::with_both_services();
        let storage = home.open(mode);
        let before = home.files();
        storage.update_settings(|s| s.volume = 0.9).unwrap();
        for (name, content) in home.files() {
            if name.starts_with("services/") {
                assert_eq!(before[&name], content, "{name}");
            }
        }
        assert_eq!(storage.read_settings().unwrap().unwrap().volume, 0.9);
    }
}

#[test]
fn a_damaged_file_costs_only_its_service_and_is_kept() {
    let damaged = b"SONE\x01 not ours at all, really";
    for mode in MODES {
        let home = Home::with_both_services();
        let storage = home.open(mode);
        fs::write(home.path("services/tidal/session.bin"), damaged).unwrap();

        let settings = storage.read_settings().unwrap().unwrap();
        assert_eq!(access(&settings), None);
        assert_eq!(settings.max_quality, "LOSSLESS");
        assert_eq!(settings.deezer_quality, "MP3_320");
        assert_eq!(home.deezer(&storage).as_deref(), Some("arl-1"));

        // Not pushed aside by the volume, but by the next sign-in.
        storage.update_settings(|s| s.volume = 0.9).unwrap();
        assert_eq!(home.count(".unreadable-"), 0);
        storage
            .update_settings(|s| s.auth_tokens = Some(tokens("tidal-2")))
            .unwrap();
        assert_eq!(home.count("session.bin.unreadable-"), 1);
        let settings = storage.read_settings().unwrap().unwrap();
        assert_eq!(access(&settings), Some("tidal-2"));
    }
}

#[test]
fn a_value_of_the_wrong_kind_costs_only_its_service() {
    let home = Home::with_both_services();
    let storage = home.open(SignInAgain);
    let sealed = home.crypto.encrypt(br#"{"deezer_quality":12}"#).unwrap();
    fs::write(home.path("services/deezer/settings.json"), sealed).unwrap();
    let settings = storage.read_settings().unwrap().unwrap();
    assert_eq!(access(&settings), Some("tidal-1"));
    assert_eq!(settings.deezer_quality, "FLAC");
}

#[test]
fn unreadable_shared_settings_do_not_sign_anyone_out() {
    let damaged = b"SONE\x01 not ours at all, really";
    for mode in MODES {
        let home = Home::with_both_services();
        let storage = home.open(mode);
        fs::write(home.path("settings.json"), damaged).unwrap();
        // The volume slider must not push them aside.
        assert!(storage.update_readable_settings(|s| s.volume = 0.9).is_err());
        assert_eq!(fs::read(home.path("settings.json")).unwrap(), damaged);
        let settings = home.open(mode).read_settings().unwrap().unwrap();
        assert_eq!(access(&settings), Some("tidal-1"));
    }
}

#[test]
fn signing_out_leaves_no_session_but_in_the_backup() {
    for mode in MODES {
        let home = Home::with_both_services();
        let storage = home.open(mode);
        storage.update_settings(|s| s.auth_tokens = None).unwrap();
        for (name, content) in home.files() {
            if name.starts_with("backup-") {
                continue;
            }
            let plain = home.crypto.decrypt(&content).unwrap();
            assert!(
                !String::from_utf8_lossy(&plain).contains("tidal-1"),
                "{name} still holds the session"
            );
        }
        assert_eq!(home.deezer(&storage).as_deref(), Some("arl-1"));
        let session = storage.deezer_session();
        assert_eq!(session.old, Some(home.path("deezer_session.bin")));
    }
}

// ---- An older version started after the migration ------------------------

#[test]
fn kept_signed_in_an_older_version_finds_the_renewed_sessions() {
    let home = Home::with_both_services();
    let storage = home.open(KeepSignedIn);
    storage
        .update_settings(|s| s.auth_tokens = Some(tokens("tidal-2")))
        .unwrap();
    storage.write_queue(DEEZER_PLAYS).unwrap();
    let old = home.old_dsone();
    assert_eq!(
        access(&old.read_settings().unwrap().unwrap()),
        Some("tidal-2")
    );
    assert_eq!(old.read_queue().as_deref(), Some(DEEZER_PLAYS));
    assert!(storage.deezer_session().write_old);
}

#[test]
fn kept_signed_in_what_an_older_version_changed_is_taken_over() {
    let home = Home::with_both_services();
    home.open(KeepSignedIn).write_queue(DEEZER_PLAYS).unwrap();

    let old = home.old_dsone();
    old.update_settings(|s| {
        s.auth_tokens = Some(tokens("tidal-2"));
        s.deezer_quality = "MP3_128".into();
    })
    .unwrap();
    old.write_queue(MIXED).unwrap();
    home.sign_in_to_deezer_with_old_dsone("arl-2");

    let storage = home.open(KeepSignedIn);
    let settings = storage.read_settings().unwrap().unwrap();
    assert_eq!(access(&settings), Some("tidal-2"));
    assert_eq!(settings.deezer_quality, "MP3_128");
    assert_eq!(home.deezer(&storage).as_deref(), Some("arl-2"));
    assert_eq!(storage.read_queue().as_deref(), Some(MIXED));

    // Signed out there means signed out here.
    old.update_settings(|s| s.auth_tokens = None).unwrap();
    fs::remove_file(home.path("deezer_session.bin")).unwrap();
    let storage = home.open(KeepSignedIn);
    assert_eq!(access(&storage.read_settings().unwrap().unwrap()), None);
    assert_eq!(home.deezer(&storage), None);
}

#[test]
fn a_version_from_before_deezer_does_not_reset_its_settings() {
    let home = Home::with_both_services();
    home.open(KeepSignedIn);
    let mut without = fields(&both()).unwrap();
    without.remove("deezer_quality");
    let sealed = home
        .crypto
        .encrypt(&serde_json::to_vec(&without).unwrap())
        .unwrap();
    fs::write(home.path("settings.json"), sealed).unwrap();
    let settings = home.open(KeepSignedIn).read_settings().unwrap().unwrap();
    assert_eq!(settings.deezer_quality, "MP3_320");
}

#[test]
fn signing_in_again_an_older_version_finds_no_stale_session() {
    let home = Home::with_both_services();
    let storage = home.open(SignInAgain);
    storage
        .update_settings(|s| s.auth_tokens = Some(tokens("tidal-2")))
        .unwrap();
    let old = home.old_dsone();
    let settings = old.read_settings().unwrap().unwrap();
    assert_eq!((access(&settings), settings.volume), (None, 0.3));

    // Signing in there does not disturb this version.
    old.update_settings(|s| s.auth_tokens = Some(tokens("other")))
        .unwrap();
    let settings = home.open(SignInAgain).read_settings().unwrap().unwrap();
    assert_eq!(access(&settings), Some("tidal-2"));
}

// ---- Queues ---------------------------------------------------------------

#[test]
fn each_queue_goes_to_its_service_and_comes_back() {
    let home = Home::with_both_services();
    let storage = home.open(SignInAgain);
    storage.write_queue(DEEZER_PLAYS).unwrap();
    assert_eq!(
        value(&storage.read_queue().unwrap()),
        value(DEEZER_PLAYS)
    );
    let of = |service: &str| {
        let path = home.path(&format!("services/{service}/queue.json"));
        value(&String::from_utf8(read_plain(&path, &home.crypto).unwrap().unwrap()).unwrap())
    };
    assert_eq!(of("deezer")["queue"][0]["id"], 5);
    assert_eq!(of("tidal")["queue"][0]["id"], 6);
}

#[test]
fn a_damaged_queue_does_not_take_the_other_with_it() {
    let home = Home::with_both_services();
    let storage = home.open(SignInAgain);
    storage.write_queue(DEEZER_PLAYS).unwrap();
    fs::write(home.path("services/deezer/queue.json"), b"SONE\x01 no").unwrap();
    let queue = value(&storage.read_queue().unwrap());
    assert_eq!(queue["service"], "deezer");
    assert_eq!(queue["waiting"]["tidal"]["queue"][0]["id"], 6);
}

#[test]
fn a_queue_that_does_not_name_its_service_is_refused() {
    let home = Home::with_both_services();
    let storage = home.open(SignInAgain);
    storage.write_queue(DEEZER_PLAYS).unwrap();
    assert!(storage.write_queue(MIXED).is_err());
    assert_eq!(
        value(&storage.read_queue().unwrap()),
        value(DEEZER_PLAYS)
    );
}
