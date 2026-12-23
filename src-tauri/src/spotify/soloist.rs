//! Spotify Soloist itself: where it lives, how it is installed and started.
//!
//! Soloist is Spotify's own headless player. Its licence forbids shipping it,
//! so dsone downloads it from Spotify, on the user's request, for that user
//! only. Everything stays under `services/spotify/` in dsone's folder.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use crate::proxy_http::ProxiedHttp;

/// Soloist refuses to start once its build is 90 days old.
pub const EXIT_EXPIRED: i32 = 10;
const MAX_ARCHIVE: u64 = 200 * 1024 * 1024;

/// Archive published by Spotify for this machine, if there is one.
fn archive_url() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => {
            Some("https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz")
        }
        ("linux", "aarch64") => {
            Some("https://soloist-builds.spotifycdn.com/soloist_release_arm64.tar.gz")
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(config_dir: &Path) -> Self {
        Self {
            root: config_dir.join("services").join("spotify"),
        }
    }
    pub fn binary(&self) -> PathBuf {
        self.root.join("bin").join("soloist")
    }
    pub fn data(&self) -> PathBuf {
        self.root.join("soloist")
    }
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn config(&self) -> PathBuf {
        self.root.join("config.json")
    }

    /// Creates the folders, readable by this user only: the data folder holds
    /// the API key and the Spotify session.
    pub fn prepare(&self) -> std::io::Result<()> {
        for dir in [
            self.root.clone(),
            self.root.join("bin"),
            self.data(),
            self.cache(),
        ] {
            std::fs::create_dir_all(&dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }
}

/// `soloist --version`, or `None` when it is missing or does not run.
pub async fn version(binary: &Path) -> Option<String> {
    let run = Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .ok()?
        .ok()?;
    let line = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    (out.status.success() && !line.is_empty()).then_some(line)
}

/// Downloads the current build from Spotify and puts it in place once it has
/// proved it runs. The previous build is kept beside it. Returns the version.
pub async fn install(paths: &Paths, http: &ProxiedHttp) -> Result<String, String> {
    let url = archive_url().ok_or("Spotify does not publish Soloist for this computer")?;
    paths.prepare().map_err(|e| e.to_string())?;
    let client = http.client().map_err(|b| b.cause.to_string())?;
    let answer = client
        .get(url)
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Download failed: {e}"))?;
    if answer.content_length().is_some_and(|n| n > MAX_ARCHIVE) {
        return Err("Download refused: unexpected size".into());
    }
    let bytes = answer
        .bytes()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;

    let work = paths
        .root
        .join(format!(".install-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&work).map_err(|e| e.to_string())?;
    let result = unpack(paths, &work, &bytes).await;
    // Our own temporary folder, created just above.
    let _ = std::fs::remove_dir_all(&work);
    result
}

async fn unpack(paths: &Paths, work: &Path, archive: &[u8]) -> Result<String, String> {
    let file = work.join("soloist.tar.gz");
    tokio::fs::write(&file, archive)
        .await
        .map_err(|e| e.to_string())?;
    // Only the program is taken out of the archive.
    let tar = Command::new("tar")
        .args(["--no-same-owner", "-xzf"])
        .arg(&file)
        .arg("-C")
        .arg(work)
        .arg("soloist")
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("tar: {e}"))?;
    if !tar.status.success() {
        return Err("The downloaded archive could not be read".into());
    }
    let fresh = work.join("soloist");
    let version = version(&fresh)
        .await
        .ok_or("The downloaded player does not start on this computer")?;
    let target = paths.binary();
    if target.exists() {
        std::fs::rename(&target, target.with_extension("previous")).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&fresh, &target).map_err(|e| e.to_string())?;
    Ok(version)
}

/// What Soloist accepts as a key, so a bad paste is refused here with a clear
/// message instead of later with an obscure one.
pub fn clean_key(key: &str) -> Result<&str, &'static str> {
    let key = key.trim();
    if key.is_empty() {
        return Err("The key is empty");
    }
    if key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("This does not look like a Soloist key: it must be one word, without spaces");
    }
    Ok(key)
}

/// Hands the key to Soloist through its standard input: an argument would show
/// in the process list.
pub async fn save_key(paths: &Paths, key: &str) -> Result<(), String> {
    let key = clean_key(key)?;
    paths.prepare().map_err(|e| e.to_string())?;
    let mut child = Command::new(paths.binary())
        .arg("setup-api-key")
        .arg("--data-dir")
        .arg(paths.data())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Soloist does not start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(format!("{key}\n").as_bytes()).await;
    }
    let status = tokio::time::timeout(Duration::from_secs(15), child.wait())
        .await
        .map_err(|_| "Soloist did not answer".to_string())?
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Soloist refused the key".into())
    }
}

/// Command line for playing into dsone's own PipeWire node.
fn arguments(paths: &Paths, device_name: &str, node: &str) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    for (flag, value) in [
        ("--device-name", device_name.into()),
        ("--data-dir", paths.data().into_os_string()),
        ("--cache-dir", paths.cache().into_os_string()),
        ("--cache-size", "1024".into()),
        // Loopback only: this socket has no authentication.
        ("--ws", "127.0.0.1:0".into()),
        ("--audio-device", node.into()),
        ("--initial-volume", "100".into()),
        // dsone owns normalization and volume: Soloist must not touch samples.
        ("--volume-normalization", "off".into()),
    ] {
        args.push(flag.into());
        args.push(value);
    }
    args.push("--volume-passthrough".into());
    args
}

/// A Soloist left behind by a dsone that was killed would keep the data folder
/// locked. Only a process running on *our* folder is stopped.
#[cfg(target_os = "linux")]
async fn stop_leftover(paths: &Paths) {
    let Ok(pid) = std::fs::read_to_string(paths.data().join("soloist.pid")) else {
        return;
    };
    let Ok(pid) = pid.trim().parse::<i32>() else {
        return;
    };
    let ours = |pid: i32| {
        std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| {
            let data = paths.data();
            c.split(|b| *b == 0)
                .any(|a| a == data.as_os_str().as_encoded_bytes())
        })
    };
    if pid <= 1 || !ours(pid) {
        return;
    }
    log::warn!("[spotify] stopping a Soloist left running (pid {pid})");
    // SAFETY: plain kill(2) on a process just checked to be ours.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    for _ in 0..30 {
        if !ours(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What is kept of Soloist's log.
#[derive(Default)]
struct Kept {
    last: String,
    days_left: Option<u32>,
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Kept>>);

impl Log {
    fn read(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn follow(self, stream: impl tokio::io::AsyncRead + Unpin) {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            log::debug!("[soloist] {line}");
            let text = message_of(&line);
            if text.is_empty() {
                continue;
            }
            let mut kept = self.read();
            if let Some(days) = days_left(text) {
                kept.days_left = Some(days);
            }
            kept.last = text.to_string();
        }
    }
}

/// A log line without its `2026-12-23 19:22:47.453: ` stamp.
fn message_of(line: &str) -> &str {
    let line = line.trim();
    match line.split_once(": ") {
        Some((stamp, text))
            if stamp.len() >= 19 && stamp.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            text.trim()
        }
        _ => line,
    }
}

/// `client expires in 89 days`
fn days_left(text: &str) -> Option<u32> {
    text.strip_prefix("client expires in ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

pub struct Started {
    pub child: Child,
    pub port: u16,
    /// Days before Spotify retires this build, when Soloist says so.
    pub days_left: Option<u32>,
}

/// Starts Soloist and waits for its local WebSocket.
pub async fn spawn(paths: &Paths, device_name: &str, node: &str) -> Result<Started, Failure> {
    paths.prepare().map_err(|e| Failure::Start(e.to_string()))?;
    #[cfg(target_os = "linux")]
    stop_leftover(paths).await;
    let port_file = paths.data().join("ws.port");
    // A stale port would send us to whatever listens there now.
    let _ = std::fs::remove_file(&port_file);

    let mut child = Command::new(paths.binary())
        .args(arguments(paths, device_name, node))
        .stdin(Stdio::null())
        // It logs to standard output; both are read, and never left to fill.
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Failure::Start(e.to_string()))?;
    let log = Log::default();
    if let Some(out) = child.stdout.take() {
        tokio::spawn(log.clone().follow(out));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(log.clone().follow(err));
    }
    for _ in 0..100 {
        if let Ok(Some(status)) = child.try_wait() {
            if status.code() == Some(EXIT_EXPIRED) {
                return Err(Failure::Expired);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            return Err(Failure::Start(log.read().last.clone()));
        }
        if let Some(port) = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|p| p.trim().parse::<u16>().ok())
            .filter(|p| *p != 0)
        {
            return Ok(Started {
                child,
                port,
                days_left: log.read().days_left,
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = child.kill().await;
    Err(Failure::Start("no answer after 10 seconds".into()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The build is older than 90 days: download the current one.
    Expired,
    Start(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Expired => write!(f, "This Soloist version has expired: update it"),
            Self::Start(why) if why.is_empty() => write!(f, "Soloist stopped"),
            Self::Start(why) => write!(f, "Soloist stopped: {why}"),
        }
    }
}

/// Ends Soloist cleanly, so it gives up its Spotify session and removes its
/// runtime files; by force if it does not listen.
pub async fn stop(mut child: Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: our own child, not reaped yet.
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
    if tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake(script: &str) -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        paths.prepare().unwrap();
        std::fs::write(paths.binary(), format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(paths.binary(), std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, paths)
    }

    #[test]
    fn folders_are_private() {
        let (_d, paths) = fake("");
        for p in [paths.data(), paths.cache(), paths.root.clone()] {
            let mode = std::fs::metadata(p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn soloist_is_told_to_leave_the_samples_alone() {
        let paths = Paths::new(Path::new("/x"));
        let args: Vec<String> = arguments(&paths, "dsone", "node")
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let line = args.join(" ");
        assert!(line.contains("--ws 127.0.0.1:0"));
        assert!(line.contains("--volume-normalization off"));
        assert!(line.contains("--volume-passthrough"));
        assert!(line.contains("--audio-device node"));
        assert!(!line.contains("api-key"));
    }

    #[test]
    fn a_bad_key_is_refused_before_it_reaches_soloist() {
        assert_eq!(clean_key("  abc-123\n"), Ok("abc-123"));
        assert!(clean_key("  ").is_err());
        assert!(clean_key("two words").is_err());
        assert!(clean_key("clé").is_err());
        assert!(clean_key(&"a".repeat(4097)).is_err());
    }

    #[tokio::test]
    async fn the_key_goes_through_standard_input_only() {
        let (_d, paths) = fake(r#"echo "$@" > "$3/args"; cat > "$3/got""#);
        save_key(&paths, " s3cret ").await.unwrap();
        let read = |n: &str| std::fs::read_to_string(paths.data().join(n)).unwrap();
        assert_eq!(read("got"), "s3cret\n");
        assert!(!read("args").contains("s3cret"));
    }

    #[tokio::test]
    async fn an_expired_build_is_told_apart_from_a_crash() {
        let (_d, paths) = fake("exit 10");
        assert_eq!(
            spawn(&paths, "n", "x").await.err().unwrap(),
            Failure::Expired
        );
        let (_d, paths) = fake("echo 'bad key' >&2; exit 1");
        assert_eq!(
            spawn(&paths, "n", "x").await.err().unwrap(),
            Failure::Start("bad key".into())
        );
    }

    #[tokio::test]
    async fn the_reason_and_the_expiry_come_from_standard_output() {
        // As the real program writes them.
        let (_d, paths) = fake(
            "echo '2026-12-23 19:22:47.453: client expires in 89 days'\n\
             echo '2026-12-23 19:22:47.500: another process uses the data directory'; exit 1",
        );
        assert_eq!(
            spawn(&paths, "n", "x").await.err().unwrap(),
            Failure::Start("another process uses the data directory".into())
        );
        let (_d, paths) = fake(
            "echo '2026-12-23 19:22:47.453: client expires in 89 days'; sleep 0.2\n\
             echo 4242 > \"$4/ws.port\"; exec sleep 30",
        );
        let s = spawn(&paths, "n", "x").await.unwrap();
        assert_eq!(s.days_left, Some(89));
        stop(s.child).await;
    }

    #[tokio::test]
    async fn a_stale_port_is_never_used() {
        let (_d, paths) = fake(r#"sleep 0.3; echo 4242 > "$4/ws.port"; exec sleep 30"#);
        std::fs::write(paths.data().join("ws.port"), "1111").unwrap();
        let s = spawn(&paths, "n", "x").await.unwrap();
        assert_eq!((s.port, s.days_left), (4242, None));
        stop(s.child).await;
    }

    #[tokio::test]
    async fn version_needs_a_program_that_runs() {
        let (_d, paths) = fake("echo soloist 2.1.1");
        assert_eq!(
            version(&paths.binary()).await.as_deref(),
            Some("soloist 2.1.1")
        );
        let (_d, paths) = fake("exit 1");
        assert_eq!(version(&paths.binary()).await, None);
        assert_eq!(version(Path::new("/nonexistent")).await, None);
    }
}
