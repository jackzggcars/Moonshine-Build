//! What the launcher keeps between starts (`launcher.json` beside it) and
//! what those choices become when the game is started: the `MOONSHINE_*`
//! variables and `moonshine.exe run` arguments the `.bat` launchers in
//! `docs/launchers` set by hand.
//!
//! Every performance and control choice has a `default` value that sets
//! nothing, so the game's own F10 menu (`settings.ini`) decides it: the
//! variables win over the F10 menu, and the launcher only takes a choice
//! away from it when the player picks something here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file the settings are kept in, beside the launcher.
pub const FILE_NAME: &str = "launcher.json";

/// The title executable the folder picker looks for first.
pub const DEFAULT_GAME_EXE: &str = "game_scarlett_master.exe";

/// Leaves a choice to the game's F10 menu (sets nothing).
pub const DEFAULT: &str = "default";

/// Where Moonshine and the launcher come from.
pub const DEFAULT_REPO: &str = "jackzggcars/Moonshine-Build";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    // ---- folders
    /// The folder holding the game's files.
    pub game_dir: String,
    /// The game's executable (full path).
    pub game_exe: String,
    /// The Moonshine folder the launcher installs, updates and runs
    /// (`launch::install_root`); empty: the one the launcher sits in, else
    /// `Moonshine\` beside the launcher.
    pub moonshine_dir: String,
    /// `moonshine.exe` to run instead of the Moonshine folder's (a build of your own).
    pub moonshine_exe: String,

    // ---- performance
    /// `series-s` or `series-x` (`--console`), or `default` (the F10 menu's).
    pub console: String,
    /// `MOONSHINE_FRAME_RATE`: `30`, `40`, `60`, or `default`.
    pub frame_rate: String,
    /// `MOONSHINE_UPSCALER`: `dlss`, `fsr`, `dittosr`, `off`, or `default`.
    pub upscaler: String,
    /// `MOONSHINE_UPSCALER_SCALE`: `native` .. `ultra performance`, or `default`.
    pub upscaler_scale: String,
    /// `MOONSHINE_FRAME_GENERATION`: `off`, `2x`, `3x`, `4x`, or `default`.
    pub frame_generation: String,
    /// `MOONSHINE_REFLEX`: `on`, `off`, `boost`, or `default`.
    pub reflex: String,
    /// `MOONSHINE_RESOLUTION`: `720p`, `936p`, `1080p`, `1440p`, `4k`, or `default`.
    pub resolution: String,
    /// `MOONSHINE_DISPLAY_MODE`: `borderless`, `windowed`, or `default`.
    pub display_mode: String,
    /// `MOONSHINE_HDR`: `on`, `off`, or `default`.
    pub hdr: String,
    /// `MOONSHINE_ASYNC_SUBMIT`: `on`, `off`, or `default` (on in play).
    pub async_submit: String,
    /// `MOONSHINE_PRELOAD_THREADS`: `low`, `medium`, `high`, `max`, or `default`.
    pub preload_threads: String,
    /// `--card-budget` in MB; 0 leaves the card's own.
    pub card_budget_mb: u32,
    /// `MOONSHINE_PERF_OVERLAY`: `mini`, `medium`, `off`, or `default`.
    pub perf_overlay: String,

    // ---- controls
    /// `MOONSHINE_CONTROLS`: `auto`, `mnk`, `pad`, or `default`.
    pub controls: String,
    /// `MOONSHINE_PROMPTS`: `auto`, `keys`, `xbox`, `playstation`, or `default`.
    pub prompts: String,
    /// `MOONSHINE_MOUSE_CAMERA`: `direct`, `stick`, or `default`.
    pub mouse_camera: String,
    /// `MOONSHINE_KEYBOARD_DRIVING`: `on`, `off`, or `default`.
    pub keyboard_driving: String,
    /// `MOONSHINE_VEHICLE_AUTO_CENTER`: `on`, `auto`, `off`, or `default`.
    pub vehicle_auto_center: String,
    /// `MOONSHINE_LANGUAGE`: a language code, or `default`.
    pub language: String,

    // ---- launcher
    /// After the game starts: `keep`, `minimize` or `close` the launcher.
    pub after_launch: String,
    /// More variables, one `NAME=value` a line (`#` starts a comment).
    pub extra_env: String,
    /// The GitHub repository (`owner/name`) Moonshine is built from.
    pub source_repo: String,
    /// Its branch.
    pub source_branch: String,
    /// Look for Moonshine and launcher updates when the launcher starts.
    pub check_updates: bool,
    /// Auto settings have been applied once (the first start offers them).
    pub auto_applied: bool,
}

impl Default for Config {
    fn default() -> Self {
        let d = || DEFAULT.to_string();
        Self {
            game_dir: String::new(),
            game_exe: String::new(),
            moonshine_dir: String::new(),
            moonshine_exe: String::new(),
            console: "series-s".into(),
            frame_rate: d(),
            upscaler: d(),
            upscaler_scale: d(),
            frame_generation: d(),
            reflex: d(),
            resolution: d(),
            display_mode: "borderless".into(),
            hdr: d(),
            async_submit: d(),
            preload_threads: d(),
            card_budget_mb: 0,
            perf_overlay: d(),
            controls: d(),
            prompts: d(),
            mouse_camera: d(),
            keyboard_driving: d(),
            vehicle_auto_center: d(),
            language: d(),
            after_launch: "minimize".into(),
            extra_env: String::new(),
            source_repo: DEFAULT_REPO.into(),
            source_branch: "main".into(),
            check_updates: true,
            auto_applied: false,
        }
    }
}

impl Config {
    /// Reads `path`; a missing or unreadable file gives the defaults, and
    /// fields the file lacks keep theirs.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    /// Writes `path` (through a temporary file, so a crash never leaves half a file).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    /// The `MOONSHINE_*` variables the choices set, in a fixed order. The
    /// folder variables (cache, data, ...) are the launch's own (`launch.rs`).
    pub fn env(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut set = |name: &str, value: &str| {
            if value != DEFAULT && !value.is_empty() {
                out.push((name.to_string(), value.to_string()));
            }
        };
        fn on_off(v: &str) -> &str {
            match v {
                "on" => "1",
                "off" => "0",
                other => other,
            }
        }
        set("MOONSHINE_FRAME_RATE", &self.frame_rate);
        set("MOONSHINE_UPSCALER", &self.upscaler);
        set("MOONSHINE_UPSCALER_SCALE", &self.upscaler_scale);
        set("MOONSHINE_FRAME_GENERATION", &self.frame_generation);
        set("MOONSHINE_REFLEX", &self.reflex);
        set("MOONSHINE_RESOLUTION", &self.resolution);
        set("MOONSHINE_DISPLAY_MODE", &self.display_mode);
        set("MOONSHINE_HDR", on_off(&self.hdr));
        set("MOONSHINE_ASYNC_SUBMIT", on_off(&self.async_submit));
        set("MOONSHINE_PRELOAD_THREADS", &self.preload_threads);
        set("MOONSHINE_PERF_OVERLAY", &self.perf_overlay);
        set("MOONSHINE_CONTROLS", &self.controls);
        set("MOONSHINE_PROMPTS", &self.prompts);
        set("MOONSHINE_MOUSE_CAMERA", &self.mouse_camera);
        set("MOONSHINE_KEYBOARD_DRIVING", on_off(&self.keyboard_driving));
        set(
            "MOONSHINE_VEHICLE_AUTO_CENTER",
            on_off(&self.vehicle_auto_center),
        );
        set("MOONSHINE_LANGUAGE", &self.language);
        for (name, value) in extra_env(&self.extra_env) {
            // A later line wins over an earlier one and over the choices above.
            out.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
            out.push((name, value));
        }
        out
    }

    /// The arguments of `moonshine.exe` after `run <game exe>`.
    pub fn run_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.console == "series-s" || self.console == "series-x" {
            args.push("--console".to_string());
            args.push(self.console.clone());
        }
        args.push("--execute".to_string());
        if self.card_budget_mb > 0 {
            args.push("--card-budget".to_string());
            args.push(self.card_budget_mb.to_string());
        }
        args
    }
}

/// The `NAME=value` lines of `text`: blank lines and `#` comments skipped, a
/// leading `set ` (as in a `.bat`) and quotes around the value taken off.
pub fn extra_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with("rem ")
                || line.starts_with("::")
            {
                return None;
            }
            let line = line
                .strip_prefix("set ")
                .map(str::trim)
                .unwrap_or(line)
                .trim_matches('"');
            let (name, value) = line.split_once('=')?;
            let name = name.trim();
            if name.is_empty() || name.contains(char::is_whitespace) {
                return None;
            }
            Some((name.to_string(), value.trim().trim_matches('"').to_string()))
        })
        .collect()
}

/// The folder `game-dir.txt` names (what the `.bat` launchers read), if any.
pub fn read_game_dir_txt(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("game-dir.txt")).ok()?;
    let line = text
        .trim_start_matches('\u{feff}')
        .lines()
        .next()?
        .trim()
        .trim_matches('"');
    let line = line.trim_end_matches(['\\', '/']);
    (!line.is_empty()).then(|| line.to_string())
}

/// Writes `game-dir.txt` as the `.bat` launchers want it: UTF-8, no BOM, CRLF.
pub fn write_game_dir_txt(root: &Path, dir: &str) -> std::io::Result<()> {
    std::fs::write(
        root.join("game-dir.txt"),
        format!("{}\r\n", dir.trim_end_matches(['\\', '/'])),
    )
}

/// The game executable in `dir`: the usual name if it is there, else the
/// only `.exe` in the folder, else none.
pub fn find_game_exe(dir: &Path) -> Option<PathBuf> {
    let usual = dir.join(DEFAULT_GAME_EXE);
    if usual.is_file() {
        return Some(usual);
    }
    let mut exes = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")));
    let first = exes.next()?;
    exes.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_set_only_the_display_mode() {
        let c = Config::default();
        assert_eq!(
            c.env(),
            vec![(
                "MOONSHINE_DISPLAY_MODE".to_string(),
                "borderless".to_string()
            )]
        );
        assert_eq!(c.run_args(), ["--console", "series-s", "--execute"]);
    }

    #[test]
    fn the_thirty_fps_launcher_s_choices_come_out_as_its_variables() {
        let c = Config {
            frame_rate: "30".into(),
            upscaler: "dlss".into(),
            upscaler_scale: "performance".into(),
            frame_generation: "off".into(),
            reflex: "on".into(),
            perf_overlay: "mini".into(),
            preload_threads: "high".into(),
            keyboard_driving: "on".into(),
            hdr: "off".into(),
            card_budget_mb: 7000,
            ..Config::default()
        };
        let env = c.env();
        let get = |n: &str| env.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        assert_eq!(get("MOONSHINE_FRAME_RATE"), Some("30"));
        assert_eq!(get("MOONSHINE_UPSCALER"), Some("dlss"));
        assert_eq!(get("MOONSHINE_UPSCALER_SCALE"), Some("performance"));
        assert_eq!(get("MOONSHINE_FRAME_GENERATION"), Some("off"));
        assert_eq!(get("MOONSHINE_REFLEX"), Some("on"));
        assert_eq!(get("MOONSHINE_KEYBOARD_DRIVING"), Some("1"));
        assert_eq!(get("MOONSHINE_HDR"), Some("0"));
        assert_eq!(get("MOONSHINE_CONTROLS"), None);
        assert_eq!(
            c.run_args(),
            [
                "--console",
                "series-s",
                "--execute",
                "--card-budget",
                "7000"
            ]
        );
    }

    #[test]
    fn extra_lines_win_and_take_bat_syntax() {
        let c = Config {
            frame_rate: "30".into(),
            extra_env: "# comment\n\nset \"MOONSHINE_FRAME_RATE=40\"\nMOONSHINE_ASYNC_SUBMIT = 0\nnot a var\n=x\n".into(),
            ..Config::default()
        };
        let env = c.env();
        assert_eq!(
            env.iter()
                .filter(|(k, _)| k == "MOONSHINE_FRAME_RATE")
                .count(),
            1
        );
        assert!(env.contains(&("MOONSHINE_FRAME_RATE".into(), "40".into())));
        assert!(env.contains(&("MOONSHINE_ASYNC_SUBMIT".into(), "0".into())));
        assert_eq!(env.len(), 3);
    }

    #[test]
    fn default_console_leaves_the_flag_off() {
        let c = Config {
            console: DEFAULT.into(),
            ..Config::default()
        };
        assert_eq!(c.run_args(), ["--execute"]);
    }

    #[test]
    fn a_file_missing_fields_keeps_their_defaults_and_round_trips() {
        let dir =
            std::env::temp_dir().join(format!("moonshine-launcher-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, "\u{feff}{\"frame_rate\": \"30\", \"unknown\": 1}").unwrap();
        let c = Config::load(&path);
        assert_eq!(c.frame_rate, "30");
        assert_eq!(c.after_launch, "minimize");
        let changed = Config {
            game_dir: r"D:\Games\Title".into(),
            ..c
        };
        changed.save(&path).unwrap();
        assert_eq!(Config::load(&path), changed);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Config::load(&path), Config::default());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn game_dir_txt_round_trips_like_the_bat_launchers() {
        let dir =
            std::env::temp_dir().join(format!("moonshine-launcher-gd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_game_dir_txt(&dir), None);
        write_game_dir_txt(&dir, r"E:\Игры\Title\").unwrap();
        assert_eq!(
            std::fs::read(dir.join("game-dir.txt")).unwrap().last(),
            Some(&b'\n')
        );
        assert_eq!(read_game_dir_txt(&dir).as_deref(), Some(r"E:\Игры\Title"));
        std::fs::write(dir.join("game-dir.txt"), "\u{feff}\"C:\\G\"\r\n").unwrap();
        assert_eq!(read_game_dir_txt(&dir).as_deref(), Some(r"C:\G"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn game_exe_is_the_usual_name_or_the_only_exe() {
        let dir =
            std::env::temp_dir().join(format!("moonshine-launcher-exe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(find_game_exe(&dir), None);
        std::fs::write(dir.join("a.exe"), b"").unwrap();
        assert_eq!(find_game_exe(&dir), Some(dir.join("a.exe")));
        std::fs::write(dir.join("b.exe"), b"").unwrap();
        assert_eq!(find_game_exe(&dir), None);
        std::fs::write(dir.join(DEFAULT_GAME_EXE), b"").unwrap();
        assert_eq!(find_game_exe(&dir), Some(dir.join(DEFAULT_GAME_EXE)));
        std::fs::remove_dir_all(&dir).ok();
    }
}
