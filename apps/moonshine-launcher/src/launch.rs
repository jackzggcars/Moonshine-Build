//! Starting the game: where `moonshine.exe` and its runtime folder are, the
//! folders and variables the `.bat` launchers set, and the log every start
//! writes under `logs\`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::config::Config;

/// The launcher's own folder.
pub fn launcher_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The Moonshine folder the launcher installs and updates (`bin\`, `cache\`,
/// `data\`, `logs\`, and the `source\` and `build\` of its builds): the one
/// picked in the settings; else the Moonshine folder the launcher sits in
/// (a `bin\moonshine.exe` beside it, or the launcher put in `bin\`); else
/// `Moonshine\` beside the launcher, so it can live in any folder.
pub fn install_root(cfg: &Config, here: &Path) -> PathBuf {
    if !cfg.moonshine_dir.trim().is_empty() {
        return PathBuf::from(cfg.moonshine_dir.trim());
    }
    [
        here.join("bin").join("moonshine.exe"),
        here.join("moonshine.exe"),
        here.join("..").join("bin").join("moonshine.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .map(|p| runtime_root(&clean(&p)))
    .unwrap_or_else(|| here.join("Moonshine"))
}

/// `moonshine.exe`: the one picked in the settings, else `bin\moonshine.exe`
/// in the Moonshine folder ([`install_root`]), else `moonshine.exe` in it.
pub fn moonshine_exe(cfg: &Config, here: &Path) -> Option<PathBuf> {
    if !cfg.moonshine_exe.trim().is_empty() {
        let p = PathBuf::from(cfg.moonshine_exe.trim());
        return p.is_file().then_some(p);
    }
    let root = install_root(cfg, here);
    [
        root.join("bin").join("moonshine.exe"),
        root.join("moonshine.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// The runtime folder of `exe` (the one holding `bin\`, `cache\`, `data\`,
/// `logs\`): the folder above `bin\`, else the exe's own folder.
pub fn runtime_root(exe: &Path) -> PathBuf {
    let dir = exe.parent().unwrap_or(Path::new("."));
    if dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
    {
        dir.parent().unwrap_or(dir).to_path_buf()
    } else {
        dir.to_path_buf()
    }
}

/// `a\..\b` without asking the file system (keeps the path readable on the page).
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in p.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// What is missing before Play can start, in the words the page shows.
pub fn check(cfg: &Config, here: &Path) -> Result<(PathBuf, PathBuf), String> {
    let exe = moonshine_exe(cfg, here).ok_or_else(|| {
        if cfg.moonshine_exe.trim().is_empty() {
            "Moonshine is not installed yet. Press Install Moonshine on the Updates tab to download and build it, or pick an existing Moonshine folder in Settings.".to_string()
        } else {
            format!("moonshine.exe was not found at {}. Pick it again in Settings.", cfg.moonshine_exe)
        }
    })?;
    if cfg.game_dir.trim().is_empty() {
        return Err("Pick your game folder in Settings first.".into());
    }
    if !Path::new(cfg.game_dir.trim()).is_dir() {
        return Err(format!(
            "The game folder {} does not exist. Pick it again in Settings.",
            cfg.game_dir
        ));
    }
    if cfg.game_exe.trim().is_empty() {
        return Err("Pick the game's executable in Settings first.".into());
    }
    let game = PathBuf::from(cfg.game_exe.trim());
    if !game.is_file() {
        return Err(format!(
            "The game executable {} does not exist. Pick it again in Settings.",
            game.display()
        ));
    }
    Ok((exe, game))
}

/// The variables of a start: the runtime folders first (as the `.bat`
/// launchers set them), then the settings' (which may override them).
pub fn environment(cfg: &Config, root: &Path) -> Vec<(String, String)> {
    let mut env = vec![
        (
            "MOONSHINE_CACHE_DIR".to_string(),
            root.join("cache").display().to_string(),
        ),
        (
            "MOONSHINE_DATA_DIR".to_string(),
            root.join("data").display().to_string(),
        ),
    ];
    let optional = [
        ("MOONSHINE_DLSS_PATH", root.join("bin").join("dlss")),
        ("MOONSHINE_FSR_PATH", root.join("bin").join("fsr")),
        (
            "MOONSHINE_SHADER_REPLACE",
            root.join("bin").join("shader-replace"),
        ),
        ("MOONSHINE_CONTROLS_INI", root.join("controls.ini")),
    ];
    for (name, path) in optional {
        if path.exists() {
            env.push((name.to_string(), path.display().to_string()));
        }
    }
    for (name, value) in cfg.env() {
        env.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
        env.push((name, value));
    }
    env
}

/// A started game.
pub struct Started {
    pub child: Child,
    pub log: PathBuf,
}

/// Starts `moonshine.exe run <game> ...` in its runtime folder, its output
/// going to a new log in `logs\`.
pub fn start(cfg: &Config, here: &Path, stamp: &str) -> Result<Started, String> {
    let (exe, game) = check(cfg, here)?;
    let root = runtime_root(&exe);
    for dir in ["cache", "data", "logs", "mods"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|e| format!("Could not create {}: {e}", root.join(dir).display()))?;
    }
    // Keep the .bat launchers pointing at the same game.
    let _ = crate::config::write_game_dir_txt(&root, cfg.game_dir.trim());
    let log = root
        .join("logs")
        .join(format!("moonshine-launcher-{stamp}.log"));
    let out = std::fs::File::create(&log)
        .map_err(|e| format!("Could not create the log {}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&exe);
    cmd.arg("run")
        .arg(&game)
        .args(cfg.run_args())
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    for (name, value) in environment(cfg, &root) {
        cmd.env(name, value);
    }
    hide_console(&mut cmd);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
    Ok(Started { child, log })
}

/// Runs `moonshine.exe zip-logs` and gives what it printed.
pub fn zip_logs(cfg: &Config, here: &Path) -> Result<String, String> {
    let exe = moonshine_exe(cfg, here).ok_or("moonshine.exe was not found.")?;
    let root = runtime_root(&exe);
    let mut cmd = Command::new(&exe);
    cmd.arg("zip-logs").current_dir(&root).stdin(Stdio::null());
    for (name, value) in environment(cfg, &root) {
        cmd.env(name, value);
    }
    hide_console(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("Could not run zip-logs: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(strip_ansi(text.trim()))
}

/// The last line of `log` worth showing (escape codes taken off), read from its end.
pub fn last_line(log: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(log).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(4096))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    text.lines()
        .rev()
        .map(|l| strip_ansi(l).trim().to_string())
        .find(|l| !l.is_empty())
}

/// `text` without terminal colour codes (`ESC [ ... letter`).
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(windows)]
pub(crate) fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn hide_console(_: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("moonshine-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("bin").join("dlss")).unwrap();
        std::fs::write(root.join("bin").join("moonshine.exe"), b"").unwrap();
        root
    }

    #[test]
    fn a_launcher_outside_moonshine_uses_its_own_moonshine_folder() {
        // The launcher in the folder above the game, with no Moonshine beside it.
        let games =
            std::env::temp_dir().join(format!("moonshine-launcher-games-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&games);
        std::fs::create_dir_all(&games).unwrap();
        let cfg = Config::default();
        assert_eq!(install_root(&cfg, &games), games.join("Moonshine"));
        assert_eq!(moonshine_exe(&cfg, &games), None);
        // Installed there, it is found.
        std::fs::create_dir_all(games.join("Moonshine").join("bin")).unwrap();
        std::fs::write(
            games.join("Moonshine").join("bin").join("moonshine.exe"),
            b"",
        )
        .unwrap();
        assert_eq!(
            moonshine_exe(&cfg, &games),
            Some(games.join("Moonshine").join("bin").join("moonshine.exe"))
        );
        // A picked Moonshine folder wins.
        let picked = Config {
            moonshine_dir: games.join("Other").display().to_string(),
            ..Config::default()
        };
        assert_eq!(install_root(&picked, &games), games.join("Other"));
        assert_eq!(moonshine_exe(&picked, &games), None);
        std::fs::remove_dir_all(&games).ok();
    }

    #[test]
    fn finds_moonshine_beside_bin_or_inside_it() {
        let root = tree("find");
        let cfg = Config::default();
        assert_eq!(
            moonshine_exe(&cfg, &root),
            Some(root.join("bin").join("moonshine.exe"))
        );
        assert_eq!(
            moonshine_exe(&cfg, &root.join("bin")),
            Some(root.join("bin").join("moonshine.exe"))
        );
        let exe = moonshine_exe(&cfg, &root).unwrap();
        assert_eq!(runtime_root(&exe), root);
        assert_eq!(
            runtime_root(Path::new(r"C:\build\target\release\moonshine.exe")),
            PathBuf::from(r"C:\build\target\release")
        );
        let picked = Config {
            moonshine_exe: root.join("nope.exe").display().to_string(),
            ..Config::default()
        };
        assert_eq!(moonshine_exe(&picked, &root), None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn check_names_what_is_missing_in_order() {
        let root = tree("check");
        let mut cfg = Config::default();
        // A folder with no moonshine.exe beside, in or above it.
        assert!(
            check(&cfg, &root.join("bin").join("dlss"))
                .unwrap_err()
                .contains("not installed")
        );
        assert!(check(&cfg, &root).unwrap_err().contains("game folder"));
        cfg.game_dir = root.join("game").display().to_string();
        assert!(check(&cfg, &root).unwrap_err().contains("does not exist"));
        std::fs::create_dir_all(root.join("game")).unwrap();
        assert!(check(&cfg, &root).unwrap_err().contains("executable"));
        cfg.game_exe = root.join("game").join("title.exe").display().to_string();
        assert!(check(&cfg, &root).unwrap_err().contains("does not exist"));
        std::fs::write(root.join("game").join("title.exe"), b"").unwrap();
        let (exe, game) = check(&cfg, &root).unwrap();
        assert_eq!(exe, root.join("bin").join("moonshine.exe"));
        assert_eq!(game, root.join("game").join("title.exe"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn environment_has_the_runtime_folders_and_settings_override_them() {
        let root = tree("env");
        let cfg = Config {
            frame_rate: "30".into(),
            extra_env: format!("MOONSHINE_CACHE_DIR={}", r"D:\cache"),
            ..Config::default()
        };
        let env = environment(&cfg, &root);
        let get = |n: &str| env.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        assert_eq!(get("MOONSHINE_CACHE_DIR").as_deref(), Some(r"D:\cache"));
        assert_eq!(
            get("MOONSHINE_DATA_DIR"),
            Some(root.join("data").display().to_string())
        );
        assert_eq!(
            get("MOONSHINE_DLSS_PATH"),
            Some(root.join("bin").join("dlss").display().to_string())
        );
        assert_eq!(get("MOONSHINE_FSR_PATH"), None);
        assert_eq!(get("MOONSHINE_FRAME_RATE").as_deref(), Some("30"));
        assert_eq!(
            env.iter()
                .filter(|(k, _)| k == "MOONSHINE_CACHE_DIR")
                .count(),
            1
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn last_line_skips_blank_lines_and_colour_codes() {
        let dir =
            std::env::temp_dir().join(format!("moonshine-launcher-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("a.log");
        std::fs::write(&log, "first\n\u{1b}[32m INFO\u{1b}[0m 30 fps\r\n\n  \n").unwrap();
        assert_eq!(last_line(&log).as_deref(), Some("INFO 30 fps"));
        assert_eq!(last_line(&dir.join("none.log")), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
