//! The launcher's window: a frameless tao window with the page
//! (`ui/index.html`) in WebView2, and the messages between them. The page
//! posts `{cmd: ...}` objects; the answers go back through `window.host(...)`.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

use crate::auto::{self, Specs, VENDOR_NVIDIA};
use crate::config::{self, Config};
use crate::update::{self, BuildInfo, Commit, LauncherRelease, Report};
use crate::{launch, specs, win};

const PAGE: &str = include_str!("../ui/index.html");
const LOGO: &[u8] = include_bytes!("../../../docs/assets/moonshine-logo.webp");
/// Pages the launcher may open in the browser (nothing the page names itself).
const LINKS: [(&str, &str); 3] = [
    ("repo", "https://github.com/jackzggcars/Moonshine-Build"),
    ("rustup", "https://rustup.rs/"),
    (
        "buildtools",
        "https://visualstudio.microsoft.com/visual-cpp-build-tools/",
    ),
];

enum UserEvent {
    /// A message from the page.
    Ipc(String),
    /// The game ended (its exit code).
    Exited(Option<i32>),
    /// The game's latest log line.
    Tail(String),
    /// Text for the page's notice line (from a helper thread).
    Notice(String, bool),
    /// The update check's answers.
    Checked(
        Result<Commit, String>,
        Result<Option<LauncherRelease>, String>,
    ),
    /// A long job's new step (`false`) or output line (`true`).
    TaskReport(String, bool),
    /// A long job ended: its message, or its error; a new launcher to start.
    TaskDone(Result<String, String>, Option<PathBuf>),
}

struct App {
    cfg: Config,
    cfg_path: PathBuf,
    here: PathBuf,
    specs: Specs,
    game: Option<Arc<Mutex<Child>>>,
    log: Option<PathBuf>,
    shown: bool,
    /// The long job running (installing, updating), and what it is.
    task: Option<(String, update::Task)>,
    task_step: String,
    checking: bool,
    latest_commit: Option<Commit>,
    latest_launcher: Option<LauncherRelease>,
    check_error: Option<String>,
}

pub fn run() {
    let here = launch::launcher_dir();
    let cfg_path = here.join(config::FILE_NAME);
    let mut cfg = Config::load(&cfg_path);
    // A first start beside a `.bat` setup takes its game folder.
    if cfg.game_dir.is_empty() {
        let root = launch::install_root(&cfg, &here);
        if let Some(dir) =
            config::read_game_dir_txt(&root).or_else(|| config::read_game_dir_txt(&here))
        {
            if cfg.game_exe.is_empty()
                && let Some(exe) = config::find_game_exe(Path::new(&dir))
            {
                cfg.game_exe = exe.display().to_string();
            }
            cfg.game_dir = dir;
        }
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = match WindowBuilder::new()
        .with_title("Moonshine Launcher")
        .with_inner_size(LogicalSize::new(1180.0, 720.0))
        .with_min_inner_size(LogicalSize::new(1180.0, 720.0))
        .with_resizable(false)
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_visible(false)
        .with_window_icon(Some(icon()))
        .with_taskbar_icon(Some(icon()))
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            win::error_box(&format!("Could not open the launcher's window: {e}"));
            return;
        }
    };
    let screen = window
        .primary_monitor()
        .or_else(|| window.current_monitor())
        .map(|m| {
            let s = m.size();
            (s.width, s.height)
        });
    let specs = specs::read(screen);

    let data = std::env::var_os("LOCALAPPDATA").map_or_else(
        || here.join("webview"),
        |d| PathBuf::from(d).join("MoonshineLauncher"),
    );
    let mut context = WebContext::new(Some(data));
    let page = PAGE.replace(
        "{{LOGO}}",
        &format!("data:image/webp;base64,{}", base64(LOGO)),
    );
    let ipc_proxy = proxy.clone();
    let webview = match WebViewBuilder::new_with_web_context(&mut context)
        .with_html(page)
        .with_background_color((0x2A, 0x2A, 0x9E, 255))
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().clone()));
        })
        .build(&window)
    {
        Ok(w) => w,
        Err(e) => {
            win::error_box(&format!(
                "Could not show the launcher's page: {e}\n\nIt needs Microsoft Edge WebView2, which comes with Windows 11 and current Windows 10. Install the WebView2 Runtime from Microsoft and start the launcher again."
            ));
            return;
        }
    };

    let mut app = App {
        cfg,
        cfg_path,
        here,
        specs,
        game: None,
        log: None,
        shown: false,
        task: None,
        task_step: String::new(),
        checking: false,
        latest_commit: None,
        latest_launcher: None,
        check_error: None,
    };
    update::clean_old_launcher();
    if app.cfg.check_updates {
        app.check(&proxy);
    }
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::Ipc(text)) => {
                app.message(&text, &window, &webview, &proxy, flow)
            }
            Event::UserEvent(UserEvent::Exited(code)) => {
                app.game = None;
                if window.is_minimized() {
                    window.set_minimized(false);
                    window.set_focus();
                }
                send(
                    &webview,
                    json!({ "type": "exited", "code": code, "log": app.log }),
                );
                app.send_state(&webview);
            }
            Event::UserEvent(UserEvent::Tail(line)) => {
                send(&webview, json!({ "type": "tail", "line": line }))
            }
            Event::UserEvent(UserEvent::Notice(text, error)) => send(
                &webview,
                json!({ "type": "notice", "text": text, "error": error }),
            ),
            Event::UserEvent(UserEvent::Checked(commit, launcher)) => {
                app.checking = false;
                app.check_error = None;
                match commit {
                    Ok(c) => app.latest_commit = Some(c),
                    Err(e) => app.check_error = Some(e),
                }
                match launcher {
                    Ok(l) => app.latest_launcher = l,
                    Err(e) => app.check_error = app.check_error.take().or(Some(e)),
                }
                app.send_state(&webview);
            }
            Event::UserEvent(UserEvent::TaskReport(text, line)) => {
                if !line {
                    app.task_step = text.clone();
                }
                send(
                    &webview,
                    json!({ "type": "task", "text": text, "line": line }),
                );
            }
            Event::UserEvent(UserEvent::TaskDone(result, restart)) => {
                app.task = None;
                app.task_step.clear();
                if let Some(exe) = restart {
                    // The new launcher takes over.
                    if std::process::Command::new(&exe)
                        .current_dir(&app.here)
                        .spawn()
                        .is_ok()
                    {
                        *flow = ControlFlow::Exit;
                        return;
                    }
                }
                let (text, error) = match result {
                    Ok(t) => (t, false),
                    Err(t) => (t, true),
                };
                send(
                    &webview,
                    json!({ "type": "task_done", "text": text, "error": error }),
                );
                app.send_state(&webview);
            }
            _ => {}
        }
    });
}

impl App {
    fn message(
        &mut self,
        text: &str,
        window: &Window,
        webview: &WebView,
        proxy: &EventLoopProxy<UserEvent>,
        flow: &mut ControlFlow,
    ) {
        let Ok(msg) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let notice = |text: &str, error: bool| {
            send(
                webview,
                json!({ "type": "notice", "text": text, "error": error }),
            )
        };
        match msg["cmd"].as_str().unwrap_or("") {
            "init" => {
                self.send_state(webview);
                if !self.shown {
                    self.shown = true;
                    window.set_visible(true);
                    window.set_focus();
                }
            }
            "drag" => {
                let _ = window.drag_window();
            }
            "minimize" => window.set_minimized(true),
            "close" => *flow = ControlFlow::Exit,
            "save" => {
                if let Ok(cfg) = serde_json::from_value::<Config>(msg["config"].clone()) {
                    // The last check was of the old source: ask again.
                    let source_changed = cfg.source_repo != self.cfg.source_repo
                        || cfg.source_branch != self.cfg.source_branch;
                    self.cfg = cfg;
                    if source_changed {
                        self.latest_commit = None;
                        if !self.checking {
                            self.check(proxy);
                        }
                    }
                    self.save(webview);
                }
            }
            "browse" => {
                let what = msg["what"].as_str().unwrap_or("");
                let owner = window.hwnd();
                let start = |p: &str| {
                    let p = Path::new(p.trim());
                    if p.is_dir() {
                        Some(p.to_path_buf())
                    } else {
                        p.parent().map(Path::to_path_buf)
                    }
                };
                match what {
                    "game_dir" => {
                        if let Some(dir) = win::pick(
                            owner,
                            "Choose the folder with the game's files",
                            start(&self.cfg.game_dir).as_deref(),
                            None,
                        ) {
                            self.cfg.game_dir = dir.display().to_string();
                            let inside = Path::new(&self.cfg.game_exe)
                                .parent()
                                .is_some_and(|p| p == dir);
                            if !inside {
                                match config::find_game_exe(&dir) {
                                    Some(exe) => self.cfg.game_exe = exe.display().to_string(),
                                    None => {
                                        self.cfg.game_exe.clear();
                                        notice(
                                            "Now pick the game's executable (.exe) below.",
                                            false,
                                        );
                                    }
                                }
                            }
                            self.save(webview);
                        }
                    }
                    "game_exe" => {
                        let from = if self.cfg.game_exe.is_empty() {
                            &self.cfg.game_dir
                        } else {
                            &self.cfg.game_exe
                        };
                        if let Some(exe) = win::pick(
                            owner,
                            "Choose the game's executable",
                            start(from).as_deref(),
                            Some(("Programs", "*.exe")),
                        ) {
                            if self.cfg.game_dir.is_empty()
                                && let Some(dir) = exe.parent()
                            {
                                self.cfg.game_dir = dir.display().to_string();
                            }
                            self.cfg.game_exe = exe.display().to_string();
                            self.save(webview);
                        }
                    }
                    "moonshine_dir" => {
                        let from = launch::install_root(&self.cfg, &self.here);
                        let from = if from.is_dir() {
                            from
                        } else {
                            self.here.clone()
                        };
                        if let Some(dir) = win::pick(
                            owner,
                            "Choose the Moonshine folder (an existing one, or an empty folder to install into)",
                            Some(&from),
                            None,
                        ) {
                            self.cfg.moonshine_dir = dir.display().to_string();
                            self.save(webview);
                        }
                    }
                    "import" => {
                        if self.task.is_some() {
                            return;
                        }
                        let Some(from) = win::pick(
                            owner,
                            "Choose a Moonshine folder that has bin\\dlss (a Moonshine release)",
                            Some(&self.here),
                            None,
                        ) else {
                            return;
                        };
                        let root = launch::install_root(&self.cfg, &self.here);
                        self.start_task(
                            "Copying the upscaler files",
                            proxy,
                            webview,
                            move |_, _| {
                                update::import_runtime_files(&from, &root)
                                    .map(|c| {
                                        format!("Copied {} into {}.", c.join(", "), root.display())
                                    })
                                    .map(|t| (t, None))
                            },
                        );
                    }
                    "moonshine_exe" => {
                        let from = if self.cfg.moonshine_exe.is_empty() {
                            self.here.display().to_string()
                        } else {
                            self.cfg.moonshine_exe.clone()
                        };
                        if let Some(exe) = win::pick(
                            owner,
                            "Choose moonshine.exe",
                            start(&from).as_deref(),
                            Some(("moonshine.exe", "*.exe")),
                        ) {
                            self.cfg.moonshine_exe = exe.display().to_string();
                            self.save(webview);
                        }
                    }
                    _ => {}
                }
            }
            "auto" => {
                let rec = auto::recommend(&self.specs, &self.cfg);
                send(webview, json!({ "type": "auto", "rec": rec }));
            }
            "play" => self.play(window, webview, proxy, flow),
            "stop" => {
                if let Some(game) = &self.game
                    && let Ok(mut child) = game.lock()
                {
                    let _ = child.kill();
                }
            }
            "zip_logs" => {
                notice("Bundling the logs...", false);
                let (cfg, here, proxy) = (self.cfg.clone(), self.here.clone(), proxy.clone());
                std::thread::spawn(move || {
                    let (text, error) = match launch::zip_logs(&cfg, &here) {
                        Ok(t) => (t, false),
                        Err(t) => (t, true),
                    };
                    let _ = proxy.send_event(UserEvent::Notice(text, error));
                });
            }
            "nv_heap" => {
                let Some(exe) = launch::moonshine_exe(&self.cfg, &self.here) else {
                    notice(
                        "Moonshine is not installed yet: install it on the Updates tab first.",
                        true,
                    );
                    return;
                };
                let mb = if self.specs.gpu.as_ref().is_some_and(|g| g.vram_mb >= 11_000) {
                    2048
                } else {
                    1024
                };
                let params = format!(
                    "/c \"\"{}\" nv-profile --mb {mb} & echo. & pause\"",
                    exe.display()
                );
                if win::run_as_admin("cmd.exe", &params, &launch::runtime_root(&exe)) {
                    notice(
                        &format!(
                            "Setting NVIDIA's shader heap to {mb} MiB in the window that opened."
                        ),
                        false,
                    );
                } else {
                    notice(
                        "The shader heap fix needs Administrator; it was not started.",
                        true,
                    );
                }
            }
            "check_updates" => {
                if !self.checking {
                    self.check(proxy);
                    self.send_state(webview);
                }
            }
            "install_moonshine" => {
                if self.game.is_some() {
                    notice("Close the game before updating Moonshine.", true);
                    return;
                }
                let root = launch::install_root(&self.cfg, &self.here);
                let (repo, branch) = (
                    self.cfg.source_repo.trim().to_string(),
                    self.cfg.source_branch.trim().to_string(),
                );
                let known = self.latest_commit.clone();
                let stamp = win::stamp();
                self.start_task(
                    "Installing Moonshine",
                    proxy,
                    webview,
                    move |task, report| {
                        let commit = match known {
                            Some(c) => c,
                            None => {
                                report(Report::Step("Asking GitHub for the latest source".into()));
                                update::latest_commit(&repo, &branch)?
                            }
                        };
                        let info = update::install_moonshine(
                            &root, &repo, &branch, &commit, &stamp, task, report,
                        )?;
                        Ok((
                            format!(
                                "Moonshine {} is installed in {}.",
                                &info.commit[..12],
                                root.display()
                            ),
                            None,
                        ))
                    },
                );
            }
            "fetch_agility" => {
                if self.game.is_some() {
                    notice("Close the game first.", true);
                    return;
                }
                let root = launch::install_root(&self.cfg, &self.here);
                self.start_task(
                    "Installing the Agility SDK",
                    proxy,
                    webview,
                    move |task, report| {
                        update::fetch_agility(&root, task, report).map(|()| {
                            (
                                format!("Agility SDK {} installed.", update::AGILITY_VERSION),
                                None,
                            )
                        })
                    },
                );
            }
            "update_launcher" => {
                if self.game.is_some() {
                    notice("Close the game before updating the launcher.", true);
                    return;
                }
                let Some(rel) = self.latest_launcher.clone() else {
                    return;
                };
                self.start_task(
                    "Updating the launcher",
                    proxy,
                    webview,
                    move |task, report| {
                        let exe = update::update_launcher(&rel, task, report)?;
                        Ok((
                            format!("Launcher {} installed; restarting.", rel.version),
                            Some(exe),
                        ))
                    },
                );
            }
            "cancel_task" => {
                if let Some((_, task)) = &self.task {
                    task.cancel();
                }
            }
            "open_url" => {
                let what = msg["what"].as_str().unwrap_or("");
                if let Some((_, url)) = LINKS.iter().find(|(k, _)| *k == what) {
                    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
                }
            }
            "open" => {
                let root = launch::moonshine_exe(&self.cfg, &self.here).map_or_else(
                    || launch::install_root(&self.cfg, &self.here),
                    |e| launch::runtime_root(&e),
                );
                let target = match msg["what"].as_str().unwrap_or("") {
                    "logs" => {
                        let logs = root.join("logs");
                        if logs.is_dir() { logs } else { root }
                    }
                    "game" => PathBuf::from(&self.cfg.game_dir),
                    "log" => match &self.log {
                        Some(l) => l.clone(),
                        None => root.join("logs"),
                    },
                    "repo" => PathBuf::from(LINKS[0].1),
                    _ => {
                        if root.is_dir() {
                            root
                        } else {
                            self.here.clone()
                        }
                    }
                };
                let mut cmd = std::process::Command::new("explorer.exe");
                if target.is_file() {
                    cmd.arg(format!("/select,{}", target.display()));
                } else {
                    cmd.arg(&target);
                }
                let _ = cmd.spawn();
            }
            _ => {}
        }
    }

    fn save(&mut self, webview: &WebView) {
        if let Err(e) = self.cfg.save(&self.cfg_path) {
            send(
                webview,
                json!({ "type": "notice", "text": format!("Could not save {}: {e}", self.cfg_path.display()), "error": true }),
            );
        }
        self.send_state(webview);
    }

    /// Asks GitHub for the latest Moonshine commit and launcher release, in the background.
    fn check(&mut self, proxy: &EventLoopProxy<UserEvent>) {
        self.checking = true;
        let (repo, branch, proxy) = (
            self.cfg.source_repo.trim().to_string(),
            self.cfg.source_branch.trim().to_string(),
            proxy.clone(),
        );
        std::thread::spawn(move || {
            let commit = update::latest_commit(&repo, &branch);
            let launcher = update::latest_launcher(config::DEFAULT_REPO);
            let _ = proxy.send_event(UserEvent::Checked(commit, launcher));
        });
    }

    /// Runs `job` on its own thread as the one long job; its steps and
    /// output lines go to the page, and its end comes back as `TaskDone`.
    fn start_task<F>(
        &mut self,
        title: &str,
        proxy: &EventLoopProxy<UserEvent>,
        webview: &WebView,
        job: F,
    ) where
        F: FnOnce(&update::Task, &dyn Fn(Report)) -> Result<(String, Option<PathBuf>), String>
            + Send
            + 'static,
    {
        if self.task.is_some() {
            return;
        }
        let task = update::Task::default();
        self.task = Some((title.to_string(), task.clone()));
        self.task_step = title.to_string();
        send(webview, json!({ "type": "task_start", "title": title }));
        self.send_state(webview);
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let say = |r: Report| {
                let _ = match r {
                    Report::Step(s) => proxy.send_event(UserEvent::TaskReport(s, false)),
                    Report::Line(s) => proxy.send_event(UserEvent::TaskReport(s, true)),
                };
            };
            let (result, restart) = match job(&task, &say) {
                Ok((text, restart)) => (Ok(text), restart),
                Err(e) => (Err(e), None),
            };
            let _ = proxy.send_event(UserEvent::TaskDone(result, restart));
        });
    }

    fn send_state(&self, webview: &WebView) {
        let exe = launch::moonshine_exe(&self.cfg, &self.here);
        let install = launch::install_root(&self.cfg, &self.here);
        let root = exe.as_deref().map(launch::runtime_root);
        let runtime = root.clone().unwrap_or_else(|| install.clone());
        let installed = BuildInfo::load(&runtime);
        let moonshine_update = match (&self.latest_commit, &installed, &exe) {
            (Some(latest), Some(info), _) => latest.sha != info.commit,
            (Some(_), None, None) => true,
            _ => false,
        };
        let launcher_update = self
            .latest_launcher
            .as_ref()
            .is_some_and(|l| update::newer(&l.version, env!("CARGO_PKG_VERSION")));
        let files = |p: &[&str]| p.iter().any(|d| runtime.join("bin").join(d).is_dir());
        let problem = launch::check(&self.cfg, &self.here).err();
        let nvidia = self
            .specs
            .gpu
            .as_ref()
            .is_some_and(|g| g.vendor == VENDOR_NVIDIA);
        send(
            webview,
            json!({
                "type": "state",
                "config": self.cfg,
                "specs": self.specs,
                "nvidia": nvidia,
                "moonshine": exe,
                "root": root,
                "problem": problem,
                "running": self.game.is_some(),
                "log": self.log,
                "version": env!("CARGO_PKG_VERSION"),
                "install_root": install,
                "installed": installed,
                "latest_commit": self.latest_commit,
                "latest_launcher": self.latest_launcher,
                "moonshine_update": moonshine_update,
                "launcher_update": launcher_update,
                "checking": self.checking,
                "check_error": self.check_error,
                "task": self.task.as_ref().map(|(t, _)| t),
                "task_step": self.task_step,
                "cargo": update::find_cargo(),
                "agility": runtime.join("bin").join("D3D12").join("D3D12Core.dll").is_file(),
                "upscalers": files(&["dlss", "fsr"]),
            }),
        );
    }

    fn play(
        &mut self,
        window: &Window,
        webview: &WebView,
        proxy: &EventLoopProxy<UserEvent>,
        flow: &mut ControlFlow,
    ) {
        if self.game.is_some() {
            return;
        }
        if self.task.is_some() {
            send(
                webview,
                json!({ "type": "notice", "text": "Wait for the update to finish first.", "error": true }),
            );
            return;
        }
        let started = match launch::start(&self.cfg, &self.here, &win::stamp()) {
            Ok(s) => s,
            Err(e) => {
                send(
                    webview,
                    json!({ "type": "notice", "text": e, "error": true }),
                );
                return;
            }
        };
        let game = Arc::new(Mutex::new(started.child));
        self.game = Some(game.clone());
        self.log = Some(started.log.clone());
        send(webview, json!({ "type": "started", "log": started.log }));
        self.send_state(webview);
        let (log, proxy) = (started.log, proxy.clone());
        std::thread::spawn(move || {
            let mut last = String::new();
            loop {
                std::thread::sleep(Duration::from_millis(750));
                let status = match game.lock() {
                    Ok(mut child) => child.try_wait(),
                    Err(_) => return,
                };
                match status {
                    Ok(Some(status)) => {
                        let _ = proxy.send_event(UserEvent::Exited(status.code()));
                        return;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        let _ = proxy.send_event(UserEvent::Exited(None));
                        return;
                    }
                }
                if let Some(line) = launch::last_line(&log)
                    && line != last
                {
                    last = line.clone();
                    if proxy.send_event(UserEvent::Tail(line)).is_err() {
                        return;
                    }
                }
            }
        });
        match self.cfg.after_launch.as_str() {
            "minimize" => window.set_minimized(true),
            "close" => *flow = ControlFlow::Exit,
            _ => {}
        }
    }
}

fn send(webview: &WebView, msg: Value) {
    let _ = webview.evaluate_script(&format!("window.host && window.host({msg})"));
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The window's icon: the jug in white on the logo's gradient, drawn here
/// (no picture file to ship).
fn icon() -> Icon {
    let rgba = crate::icon::rgba(64);
    Icon::from_rgba(rgba, 64, 64).expect("a 64 x 64 RGBA picture")
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xFF, 0xEE]), "/+4=");
    }
}
