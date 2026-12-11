//! Updates: the latest Moonshine source on GitHub, downloaded and built
//! into the Moonshine folder (`launch::install_root`); Microsoft's Agility
//! SDK runtime for `bin\D3D12\`; the upscaler files copied from another
//! Moonshine folder; and the launcher replacing itself with its latest
//! release.
//!
//! The network goes through Windows' own `curl.exe` and archives through
//! its `tar.exe` (both in System32 since Windows 10 1803), so the launcher
//! carries no HTTP or ZIP code. Every download is over HTTPS; the
//! launcher's own update is checked against the SHA-256 its release lists.
//!
//! A Moonshine folder the launcher builds holds:
//! `bin\moonshine.exe`, `bin\D3D12\`, `source\` (the source of the last
//! build), `build\` (cargo's target folder, kept so updates reuse the compiled
//! dependencies), `cache\`, `data\`, `logs\`, `mods\` and `moonshine-build.json`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::launch::hide_console;

/// The Agility SDK `moonshine.exe` asks for (`apps/moonshine/src/agility.rs`).
pub const AGILITY_VERSION: &str = "1.620.2";
/// What the launcher's own release ships.
pub const LAUNCHER_ASSET: &str = "MoonshineLauncher.exe";
const BUILD_INFO: &str = "moonshine-build.json";

/// The build in a Moonshine folder, as the launcher made it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildInfo {
    pub repo: String,
    pub branch: String,
    pub commit: String,
    pub message: String,
    /// The local time of the build (`yyyyMMdd-HHmmss`).
    pub built: String,
}

impl BuildInfo {
    pub fn load(root: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(root.join(BUILD_INFO)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn save(&self, root: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(root.join(BUILD_INFO), text)
    }
}

/// A commit at the tip of the branch.
#[derive(Clone, Debug, Serialize)]
pub struct Commit {
    pub sha: String,
    pub message: String,
    pub date: String,
}

/// The newest launcher release.
#[derive(Clone, Debug, Serialize)]
pub struct LauncherRelease {
    pub version: String,
    pub tag: String,
    pub url: String,
    pub sha256: Option<String>,
    pub page: String,
}

/// What a long job reports: a new step, or a line of a tool's output.
pub enum Report {
    Step(String),
    Line(String),
}

/// A long job that can be cancelled: the flag, and the program it runs now.
#[derive(Clone, Default)]
pub struct Task {
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl Task {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.kill();
        }
    }

    fn cancelled(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::SeqCst) {
            Err("Cancelled.".into())
        } else {
            Ok(())
        }
    }

    /// Runs `cmd` to its end, killed when the task is cancelled; `line`
    /// gets each line it writes to standard error.
    fn run(&self, mut cmd: Command, what: &str, line: &dyn Fn(String)) -> Result<(), String> {
        self.cancelled()?;
        hide_console(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Could not start {what}: {e}"))?;
        let err = child.stderr.take();
        *self.child.lock().map_err(|_| "lock")? = Some(child);
        if let Some(err) = err {
            for text in BufReader::new(err).lines().map_while(Result::ok) {
                let text = crate::launch::strip_ansi(&text);
                if !text.trim().is_empty() {
                    line(text.trim_end().to_string());
                }
            }
        }
        let status = self
            .child
            .lock()
            .map_err(|_| "lock")?
            .take()
            .map(|mut c| c.wait());
        self.cancelled()?;
        match status {
            Some(Ok(s)) if s.success() => Ok(()),
            Some(Ok(s)) => Err(format!("{what} failed ({s}).")),
            Some(Err(e)) => Err(format!("{what} failed: {e}")),
            None => Err(format!("{what} did not run.")),
        }
    }

    /// Downloads `url` to `dest`, saying how much has arrived.
    fn download(
        &self,
        url: &str,
        dest: &Path,
        what: &str,
        report: &dyn Fn(Report),
    ) -> Result<(), String> {
        self.cancelled()?;
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        let _ = std::fs::remove_file(dest);
        let mut cmd = Command::new(system_tool("curl.exe"));
        cmd.args([
            "-fsSL",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "-A",
            "MoonshineLauncher",
            "-o",
        ])
        .arg(dest)
        .arg(url);
        hide_console(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let child = cmd
            .spawn()
            .map_err(|e| format!("Could not start curl.exe: {e}"))?;
        *self.child.lock().map_err(|_| "lock")? = Some(child);
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let done = {
                let mut guard = self.child.lock().map_err(|_| "lock")?;
                match guard.as_mut().map(|c| c.try_wait()) {
                    Some(Ok(Some(status))) => Some(Ok((status, guard.take()))),
                    Some(Ok(None)) => None,
                    Some(Err(e)) => Some(Err(e.to_string())),
                    None => Some(Err("cancelled".into())),
                }
            };
            let size = std::fs::metadata(dest).map_or(0, |m| m.len());
            match done {
                None => report(Report::Step(format!(
                    "{what}: {:.1} MB",
                    size as f64 / 1_048_576.0
                ))),
                Some(Ok((status, child))) => {
                    self.cancelled()?;
                    if status.success() {
                        return Ok(());
                    }
                    let mut msg = String::new();
                    if let Some(mut child) = child
                        && let Some(mut err) = child.stderr.take()
                    {
                        use std::io::Read;
                        let _ = err.read_to_string(&mut msg);
                    }
                    return Err(format!(
                        "{what} failed: {}",
                        first_line(&msg, "the download did not finish")
                    ));
                }
                Some(Err(e)) => {
                    self.cancelled()?;
                    return Err(format!("{what} failed: {e}"));
                }
            }
        }
    }
}

fn first_line(text: &str, fallback: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

/// A program of Windows' own (`System32`), not one a folder on the path might shadow.
fn system_tool(name: &str) -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let path = root.join("System32").join(name);
    if path.is_file() {
        path
    } else {
        PathBuf::from(name)
    }
}

/// `owner/name` as GitHub allows it (nothing else reaches a URL).
pub fn valid_repo(repo: &str) -> bool {
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    matches!(repo.split_once('/'), Some((owner, name)) if ok(owner) && ok(name) && !name.contains('/'))
}

/// A branch name safe in a URL path.
pub fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && !branch.starts_with('/')
        && !branch.contains("..")
        && branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
}

/// GitHub's answer to `GET url` (the public API, no account needed).
fn get_json(url: &str) -> Result<Value, String> {
    let mut cmd = Command::new(system_tool("curl.exe"));
    cmd.args([
        "-fsSL",
        "--max-time",
        "30",
        "-A",
        "MoonshineLauncher",
        "-H",
        "Accept: application/vnd.github+json",
    ])
    .arg(url)
    .stdin(Stdio::null());
    hide_console(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("Could not start curl.exe: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "Could not reach GitHub: {}",
            first_line(&err, "no answer")
        ));
    }
    serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("GitHub's answer could not be read: {e}"))
}

/// The commit at the tip of `branch` in `repo`.
pub fn latest_commit(repo: &str, branch: &str) -> Result<Commit, String> {
    if !valid_repo(repo) {
        return Err(format!(
            "\"{repo}\" is not a GitHub repository (owner/name)."
        ));
    }
    if !valid_branch(branch) {
        return Err(format!("\"{branch}\" is not a branch name."));
    }
    let v = get_json(&format!(
        "https://api.github.com/repos/{repo}/commits/{branch}"
    ))?;
    let sha = v["sha"]
        .as_str()
        .filter(|s| s.len() >= 12)
        .ok_or("GitHub sent no commit.")?;
    Ok(Commit {
        sha: sha.to_string(),
        message: v["commit"]["message"]
            .as_str()
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
        date: v["commit"]["committer"]["date"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    })
}

/// The newest `launcher-vX.Y.Z` release of `repo` (drafts and pre-releases left out).
pub fn latest_launcher(repo: &str) -> Result<Option<LauncherRelease>, String> {
    let v = get_json(&format!(
        "https://api.github.com/repos/{repo}/releases?per_page=30"
    ))?;
    Ok(newest_launcher_release(&v))
}

fn newest_launcher_release(releases: &Value) -> Option<LauncherRelease> {
    let mut best: Option<LauncherRelease> = None;
    for r in releases.as_array()? {
        if r["draft"].as_bool() == Some(true) || r["prerelease"].as_bool() == Some(true) {
            continue;
        }
        let Some(tag) = r["tag_name"].as_str() else {
            continue;
        };
        let Some(version) = tag.strip_prefix("launcher-v") else {
            continue;
        };
        let Some(asset) = r["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|a| a["name"] == LAUNCHER_ASSET))
        else {
            continue;
        };
        let Some(url) = asset["browser_download_url"]
            .as_str()
            .filter(|u| u.starts_with("https://"))
        else {
            continue;
        };
        let sha256 = asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(str::to_ascii_lowercase)
            .or_else(|| sha_in_notes(r["body"].as_str().unwrap_or(""), LAUNCHER_ASSET));
        if best.as_ref().is_none_or(|b| newer(version, &b.version)) {
            best = Some(LauncherRelease {
                version: version.to_string(),
                tag: tag.to_string(),
                url: url.to_string(),
                sha256,
                page: r["html_url"].as_str().unwrap_or("").to_string(),
            });
        }
    }
    best
}

/// Whether version `a` (`1.2.3`) is newer than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches('v')
            .split(['.', '-'])
            .map_while(|p| p.parse().ok())
            .collect()
    };
    let (a, b) = (parse(a), parse(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// The SHA-256 a release's notes give for `file` (its row in the table).
pub fn sha_in_notes(body: &str, file: &str) -> Option<String> {
    body.lines()
        .filter(|l| l.contains(&format!("`{file}`")))
        .find_map(|l| {
            l.split(|c: char| !c.is_ascii_hexdigit())
                .find(|w| w.len() == 64)
                .map(str::to_ascii_lowercase)
        })
}

/// `cargo.exe`: on the path, else rustup's usual place.
pub fn find_cargo() -> Option<PathBuf> {
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join("cargo.exe"))
            .find(|p| p.is_file())
    });
    on_path.or_else(|| {
        let home = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".cargo")))?;
        let cargo = home.join("bin").join("cargo.exe");
        cargo.is_file().then_some(cargo)
    })
}

/// Downloads `commit` of `repo`, builds `moonshine.exe` from it into `root`
/// and records the build. The Agility SDK runtime is fetched too when
/// `bin\D3D12\` has none.
pub fn install_moonshine(
    root: &Path,
    repo: &str,
    branch: &str,
    commit: &Commit,
    stamp: &str,
    task: &Task,
    report: &dyn Fn(Report),
) -> Result<BuildInfo, String> {
    let cargo = find_cargo().ok_or(
        "Rust is not installed. Install it from rustup.rs (and Visual Studio Build Tools with \"Desktop development with C++\"), then press Install again.",
    )?;
    let short = &commit.sha[..12];
    std::fs::create_dir_all(root)
        .map_err(|e| format!("Could not create {}: {e}", root.display()))?;

    // 1. The source of the commit.
    let downloads = root.join("downloads");
    let zip = downloads.join(format!("source-{short}.zip"));
    report(Report::Step("Downloading the source".into()));
    task.download(
        &format!("https://codeload.github.com/{repo}/zip/{}", commit.sha),
        &zip,
        "Downloading the source",
        report,
    )?;
    report(Report::Step("Unpacking the source".into()));
    let unpacked = root.join("source.new");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
    let mut tar = Command::new(system_tool("tar.exe"));
    tar.arg("-xf").arg(&zip).arg("-C").arg(&unpacked);
    task.run(tar, "Unpacking", &|l| report(Report::Line(l)))?;
    let top = single_folder(&unpacked).ok_or("The source archive was not as expected.")?;
    let source = root.join("source");
    if source.exists() {
        // The last build's own output (its compiled replacement shaders) goes
        // on into the new source, so they are rebuilt only where they changed.
        let built = source.join("target");
        if built.is_dir() {
            let _ = std::fs::rename(&built, top.join("target"));
        }
        std::fs::remove_dir_all(&source)
            .map_err(|e| format!("Could not replace {}: {e}", source.display()))?;
    }
    std::fs::rename(&top, &source)
        .map_err(|e| format!("Could not move the source into place: {e}"))?;
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_file(&zip);

    // 2. The build (cargo's own toolchain file picks and installs the Rust version).
    report(Report::Step(
        "Building Moonshine (the first build takes several minutes)".into(),
    ));
    let target = root.join("build");
    let mut build = Command::new(&cargo);
    build
        .args(["build", "--release", "-p", "moonshine", "--color", "never"])
        .current_dir(&source)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_TERM_PROGRESS_WHEN", "never")
        .env("MOONSHINE_COMMIT", short);
    task.run(build, "The build", &|l| report(Report::Line(l)))?;

    // 3. Into bin\.
    report(Report::Step("Installing moonshine.exe".into()));
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    std::fs::copy(target.join("release").join("moonshine.exe"), bin.join("moonshine.exe")).map_err(|e| {
        format!("Could not put moonshine.exe in {}: {e}. Close the game if it is running and try again.", bin.display())
    })?;
    // The replacement shaders the build compiled (`build.rs` writes them to
    // the source's `target\shader-replace`); `moonshine.exe` looks beside itself first.
    let shaders = source.join("target").join("shader-replace");
    if shaders.is_dir() {
        let dest = bin.join("shader-replace");
        let _ = std::fs::remove_dir_all(&dest);
        copy_dir(&shaders, &dest).map_err(|e| {
            format!(
                "Could not copy the replacement shaders into {}: {e}",
                dest.display()
            )
        })?;
    } else {
        report(Report::Line(format!(
            "The build left no {}.",
            shaders.display()
        )));
    }
    for dir in ["cache", "data", "logs", "mods"] {
        let _ = std::fs::create_dir_all(root.join(dir));
    }
    if !bin.join("D3D12").join("D3D12Core.dll").is_file()
        && let Err(e) = fetch_agility(root, task, report)
    {
        report(Report::Line(format!(
            "Agility SDK not installed ({e}); Moonshine will use Windows' own D3D12."
        )));
    }
    let info = BuildInfo {
        repo: repo.to_string(),
        branch: branch.to_string(),
        commit: commit.sha.clone(),
        message: commit.message.clone(),
        built: stamp.to_string(),
    };
    info.save(root)
        .map_err(|e| format!("Could not record the build: {e}"))?;
    Ok(info)
}

/// The one folder inside `dir` (a GitHub archive's `<name>-<sha>\`).
fn single_folder(dir: &Path) -> Option<PathBuf> {
    let mut entries = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()));
    let first = entries.next()?;
    (entries.next().is_none() && first.is_dir()).then_some(first)
}

/// Microsoft's Agility SDK runtime (`D3D12Core.dll`, `d3d12SDKLayers.dll`,
/// redistributable) from its nuget.org package into `bin\D3D12\`.
pub fn fetch_agility(root: &Path, task: &Task, report: &dyn Fn(Report)) -> Result<(), String> {
    report(Report::Step(format!(
        "Downloading the Agility SDK {AGILITY_VERSION}"
    )));
    let pkg = root.join("downloads").join("agility.nupkg");
    let url = format!(
        "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/{v}/microsoft.direct3d.d3d12.{v}.nupkg",
        v = AGILITY_VERSION
    );
    task.download(&url, &pkg, "Downloading the Agility SDK", report)?;
    let tmp = root.join("downloads").join("agility");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let files = ["D3D12Core.dll", "d3d12SDKLayers.dll"];
    let mut tar = Command::new(system_tool("tar.exe"));
    tar.arg("-xf").arg(&pkg).arg("-C").arg(&tmp);
    for f in files {
        tar.arg(format!("build/native/bin/x64/{f}"));
    }
    task.run(tar, "Unpacking the Agility SDK", &|l| {
        report(Report::Line(l))
    })?;
    let dest = root.join("bin").join("D3D12");
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    for f in files {
        std::fs::copy(
            tmp.join("build")
                .join("native")
                .join("bin")
                .join("x64")
                .join(f),
            dest.join(f),
        )
        .map_err(|e| format!("Could not install {f}: {e}"))?;
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_file(&pkg);
    report(Report::Line(format!(
        "Agility SDK {AGILITY_VERSION} installed in {}",
        dest.display()
    )));
    Ok(())
}

/// The folders of `bin\` that come with a Moonshine release and not from its
/// source (NVIDIA's and AMD's upscaler files, Streamline, the Agility SDK).
pub const RUNTIME_FOLDERS: [&str; 6] = [
    "dlss",
    "fsr",
    "dittosr",
    "streamline",
    "D3D12",
    "shader-replace",
];

/// Copies [`RUNTIME_FOLDERS`] (and `controls.ini`, where `root` has none)
/// from another Moonshine folder (or its `bin\`) into `root`. The names copied.
pub fn import_runtime_files(from: &Path, root: &Path) -> Result<Vec<String>, String> {
    let from_bin = if from.join("bin").is_dir() {
        from.join("bin")
    } else {
        from.to_path_buf()
    };
    let from_root = if from_bin == from {
        from.parent().unwrap_or(from).to_path_buf()
    } else {
        from.to_path_buf()
    };
    let same = |a: &Path, b: &Path| {
        a.canonicalize()
            .ok()
            .zip(b.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
    };
    if same(&from_root, root) {
        return Err("That is this launcher's own Moonshine folder.".into());
    }
    let mut copied = Vec::new();
    for dir in RUNTIME_FOLDERS {
        let src = from_bin.join(dir);
        if src.is_dir() {
            copy_dir(&src, &root.join("bin").join(dir))
                .map_err(|e| format!("Could not copy {dir}: {e}"))?;
            copied.push(format!("bin\\{dir}"));
        }
    }
    let controls = from_root.join("controls.ini");
    if controls.is_file() && !root.join("controls.ini").exists() {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        std::fs::copy(&controls, root.join("controls.ini")).map_err(|e| e.to_string())?;
        copied.push("controls.ini".into());
    }
    if copied.is_empty() {
        return Err(format!(
            "No dlss\\, fsr\\ or D3D12\\ folder was found in {}.",
            from_bin.display()
        ));
    }
    Ok(copied)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

/// Downloads `rel`, checks it against its SHA-256 and puts it in place of
/// the running launcher (which is renamed to `.old`; Windows lets a running
/// program be renamed). The caller starts the new one and ends.
pub fn update_launcher(
    rel: &LauncherRelease,
    task: &Task,
    report: &dyn Fn(Report),
) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("exe.new");
    download_checked(rel, &new, task, report)?;
    let old = exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)
        .map_err(|e| format!("Could not move the running launcher aside: {e}"))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Could not put the new launcher in place: {e}"));
    }
    Ok(exe)
}

/// Downloads `rel`'s launcher to `dest` and checks it against the SHA-256
/// its release lists; a download that does not match is deleted.
fn download_checked(
    rel: &LauncherRelease,
    dest: &Path,
    task: &Task,
    report: &dyn Fn(Report),
) -> Result<(), String> {
    let want = rel
        .sha256
        .clone()
        .ok_or("The release lists no SHA-256 for the launcher; not installing it.")?;
    task.download(
        &rel.url,
        dest,
        &format!("Downloading the launcher {}", rel.version),
        report,
    )?;
    let got = crate::win::sha256_file(dest)?;
    if !got.eq_ignore_ascii_case(&want) {
        let _ = std::fs::remove_file(dest);
        return Err(format!(
            "The download's SHA-256 ({got}) is not the release's ({want}); not installing it."
        ));
    }
    Ok(())
}

/// Deletes the launcher a previous update left as `.old` (after it has ended).
pub fn clean_old_launcher() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("exe.old");
        std::thread::spawn(move || {
            for _ in 0..20 {
                if !old.exists() || std::fs::remove_file(&old).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("1.1.0", "1.0.1"));
        assert!(newer("1.0.10", "1.0.9"));
        assert!(newer("v2.0", "1.9.9"));
        assert!(!newer("1.0.1", "1.0.1"));
        assert!(!newer("1.0.0", "1.0.1"));
        assert!(!newer("1.0", "1.0.0"));
    }

    #[test]
    fn repo_and_branch_names_are_checked_before_any_url() {
        assert!(valid_repo("jackzggcars/Moonshine-Build"));
        assert!(!valid_repo("jackzggcars"));
        assert!(!valid_repo("a/b/c"));
        assert!(!valid_repo("a b/c"));
        assert!(!valid_repo("a/b?x=1"));
        assert!(valid_branch("main"));
        assert!(valid_branch("feature/launcher-1.1"));
        assert!(!valid_branch("../x"));
        assert!(!valid_branch("a b"));
        assert!(!valid_branch(""));
    }

    #[test]
    fn the_newest_launcher_release_and_its_checksum_are_picked() {
        let sha_a = "a".repeat(64);
        let sha_b = "B".repeat(64);
        let releases = json!([
            { "tag_name": "launcher-v1.0.1", "draft": false, "prerelease": false, "html_url": "p1", "body": "",
              "assets": [{ "name": "MoonshineLauncher.exe", "browser_download_url": "https://x/1", "digest": format!("sha256:{sha_a}") }] },
            { "tag_name": "launcher-v1.2.0", "draft": false, "prerelease": true, "assets": [] },
            { "tag_name": "v9.9.9", "draft": false, "prerelease": false, "assets": [] },
            { "tag_name": "launcher-v1.1.0", "draft": false, "prerelease": false, "html_url": "p2",
              "body": format!("| `MoonshineLauncher-v1.1.0.zip` | `{}` |\n| `MoonshineLauncher.exe` | `{sha_b}` |", "c".repeat(64)),
              "assets": [{ "name": "MoonshineLauncher.exe", "browser_download_url": "https://x/2" }] },
        ]);
        let r = newest_launcher_release(&releases).unwrap();
        assert_eq!(r.version, "1.1.0");
        assert_eq!(r.url, "https://x/2");
        assert_eq!(r.sha256.as_deref(), Some("b".repeat(64).as_str()));
        assert!(newest_launcher_release(&json!([])).is_none());
    }

    #[test]
    fn runtime_files_are_copied_from_another_moonshine_folder() {
        let base =
            std::env::temp_dir().join(format!("moonshine-launcher-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let old = base.join("OldMoonshine");
        std::fs::create_dir_all(old.join("bin").join("dlss")).unwrap();
        std::fs::write(old.join("bin").join("dlss").join("nvngx_dlss.dll"), b"x").unwrap();
        std::fs::create_dir_all(old.join("bin").join("D3D12")).unwrap();
        std::fs::write(old.join("bin").join("D3D12").join("D3D12Core.dll"), b"y").unwrap();
        std::fs::write(old.join("controls.ini"), b"[keys]").unwrap();
        let root = base.join("Moonshine");
        let copied = import_runtime_files(&old, &root).unwrap();
        assert_eq!(copied, ["bin\\dlss", "bin\\D3D12", "controls.ini"]);
        assert!(
            root.join("bin")
                .join("dlss")
                .join("nvngx_dlss.dll")
                .is_file()
        );
        // Its bin\ works as well; controls.ini is not overwritten.
        std::fs::write(root.join("controls.ini"), b"mine").unwrap();
        let copied = import_runtime_files(&old.join("bin"), &root).unwrap();
        assert_eq!(copied, ["bin\\dlss", "bin\\D3D12"]);
        assert_eq!(std::fs::read(root.join("controls.ini")).unwrap(), b"mine");
        assert!(import_runtime_files(&root, &root).is_err());
        assert!(import_runtime_files(&base.join("Empty"), &root).is_err());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn build_info_round_trips() {
        let dir =
            std::env::temp_dir().join(format!("moonshine-launcher-info-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(BuildInfo::load(&dir), None);
        let info = BuildInfo {
            commit: "abc".into(),
            built: "20261210-120000".into(),
            ..BuildInfo::default()
        };
        info.save(&dir).unwrap();
        assert_eq!(BuildInfo::load(&dir), Some(info));
        std::fs::remove_dir_all(&dir).ok();
    }

    fn print(r: Report) {
        match r {
            Report::Step(s) => eprintln!("== {s}"),
            Report::Line(s) => eprintln!("   {s}"),
        }
    }

    /// The real GitHub and nuget.org: `cargo test -p moonshine-launcher -- --ignored github`.
    #[test]
    #[ignore = "network"]
    fn github_checks_launcher_download_and_agility() {
        let c = latest_commit(crate::config::DEFAULT_REPO, "main").unwrap();
        assert_eq!(c.sha.len(), 40);
        assert!(latest_commit(crate::config::DEFAULT_REPO, "no-such-branch-here").is_err());
        let l = latest_launcher(crate::config::DEFAULT_REPO)
            .unwrap()
            .unwrap();
        assert!(l.sha256.is_some(), "{l:?}");
        let dir =
            std::env::temp_dir().join(format!("moonshine-launcher-net-{}", std::process::id()));
        let task = Task::default();
        download_checked(&l, &dir.join("MoonshineLauncher.exe"), &task, &print).unwrap();
        // A wrong checksum is refused and the download removed.
        let bad = LauncherRelease {
            sha256: Some("0".repeat(64)),
            ..l.clone()
        };
        assert!(download_checked(&bad, &dir.join("bad.exe"), &task, &print).is_err());
        assert!(!dir.join("bad.exe").exists());
        fetch_agility(&dir, &task, &print).unwrap();
        assert!(
            dir.join("bin")
                .join("D3D12")
                .join("D3D12Core.dll")
                .is_file()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Downloads and builds Moonshine into `MOONSHINE_LAUNCHER_TEST_ROOT` (minutes).
    #[test]
    #[ignore = "network and a full build"]
    fn installs_moonshine_from_source() {
        let root = PathBuf::from(
            std::env::var("MOONSHINE_LAUNCHER_TEST_ROOT").expect("MOONSHINE_LAUNCHER_TEST_ROOT"),
        );
        let repo = crate::config::DEFAULT_REPO;
        let c = latest_commit(repo, "main").unwrap();
        let info = install_moonshine(
            &root,
            repo,
            "main",
            &c,
            "20261210-000000",
            &Task::default(),
            &print,
        )
        .unwrap();
        assert_eq!(info.commit, c.sha);
        assert!(root.join("bin").join("moonshine.exe").is_file());
        assert!(root.join("bin").join("shader-replace").is_dir());
        assert_eq!(BuildInfo::load(&root), Some(info));
    }
}
