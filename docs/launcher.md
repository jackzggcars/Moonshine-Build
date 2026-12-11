# Moonshine Launcher

`MoonshineLauncher.exe` is a desktop launcher for Moonshine Build, in the look of the F10 menu. It replaces the `.bat` files in [`docs/launchers`](launchers/README.md) with one window:

- **Play** starts the game through `moonshine.exe`. Each start writes a log to `logs\moonshine-launcher-<date>-<time>.log`, and the last line of the log is shown while the game runs. **Stop** ends the game.
- **Performance** holds the console profile, frame-rate cap, upscaler and render size, output resolution, frame generation, window mode, HDR, Reflex, the submission thread, shader compile threads, the video memory budget and the performance panel.
- **Controls** holds the input device, button prompts, mouse camera, keyboard driving, vehicle camera and menu language. **Controller setup** sets all of them the way the keyboard + mouse, Xbox and PlayStation `.bat` launchers do.
- **Settings** holds the game folder, the game executable, the **Moonshine folder** (where Moonshine is installed; the launcher does not have to be in it), an optional `moonshine.exe` override, what the launcher does once the game starts, and extra `MOONSHINE_*` variables for testing switches.
- **Updates** downloads the latest Moonshine source from GitHub and builds `moonshine.exe` from it into the Moonshine folder, shows the build as it runs, and updates the launcher itself when a new launcher release is out. See [Updates](#updates).
- **Auto settings** reads the PC (processor, memory, graphics card, screen) and suggests performance settings for it. It shows every change and the reason for it before you apply them. An 8 GB card on a 6-core, 16 GB PC gets the setup from `6-Play-SeriesS-30fps.bat`: Series S, 30 fps cap, DLSS performance, Reflex on, frame generation off. Bigger cards step up to Series X and a larger render size. Smaller cards render smaller and output at 1080p. Controls are never changed.
- **Your PC** (on the Play tab) also has buttons to open the logs, run `zip-logs` for a bug report, and set NVIDIA's shader heap. The shader heap fix runs `moonshine.exe nv-profile` as Administrator, once.

## Install

1. Download `MoonshineLauncher-vX.Y.Z.zip` from the [Releases page](https://github.com/jackzggcars/Moonshine-Build/releases). Its SHA-256 is in the release notes.
2. Put `MoonshineLauncher.exe` wherever you like: next to your game folder, in your `Moonshine\` folder, on the desktop.
3. Start it and pick your game folder in **Settings**.
4. Moonshine: if you already have a Moonshine package, point **Settings > Moonshine folder** at it (its shader cache and DLSS / FSR files are kept). Otherwise press **Install** on the Play tab: the launcher downloads and builds Moonshine into a `Moonshine\` folder beside itself (see [Updates](#updates) for what that needs).
5. Press **Auto settings** on the Play tab, then **Play**.

It needs Microsoft Edge WebView2, which comes with Windows 11 and current Windows 10.

## Updates

The **Updates** tab checks GitHub for the newest Moonshine commit and the newest launcher release (at every start, unless **Check for updates at start** is off; nothing is downloaded until you press an update).

**Download and build Moonshine** builds Moonshine from source into the Moonshine folder:

1. It downloads the source of the newest commit of the source branch (`main` of `jackzggcars/Moonshine-Build` unless you change it) into `source\`.
2. It runs `cargo build --release -p moonshine` with its target folder in `build\`, which is kept, so later updates reuse the compiled dependencies and take about a minute. The build's output is shown on the right.
3. It copies `moonshine.exe` and the replacement shaders the build compiled (`source\target\shader-replace`) into `bin\` and records the build in `moonshine-build.json`. Your `cache\`, `data\`, `logs\` and settings are kept.
4. If `bin\D3D12\` has no Agility SDK runtime, it downloads Microsoft's `Microsoft.Direct3D.D3D12` `1.620.2` package from nuget.org and puts `D3D12Core.dll` and `d3d12SDKLayers.dll` there.

Building needs [Rust](https://rustup.rs/) and [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++** (which brings the Windows SDK). The repository's `rust-toolchain.toml` picks the Rust version; rustup installs it the first time. The first build takes several minutes (about 2 on a 6-core PC, plus the toolchain download the first time).

NVIDIA's DLSS and AMD's FSR files are not in the source, so a build has none. **Import DLSS / FSR files** copies `bin\dlss`, `fsr`, `streamline`, `dittosr`, `D3D12` and `shader-replace` (and `controls.ini`) from a Moonshine release folder you already have.

**Update the launcher** downloads `MoonshineLauncher.exe` from the newest `launcher-v*` release, checks it against the SHA-256 the release lists (and refuses it if they differ or none is listed), puts it in place of the running launcher and restarts. `launcher.json` is kept.

The launcher uses Windows' own `curl.exe` and `tar.exe` for downloads and archives.

## What it sets

The launcher starts `moonshine.exe run <game exe> [--console series-s|series-x] --execute [--card-budget MB]` in the runtime folder: the folder above `bin\`, or the folder of `moonshine.exe` if that is not in `bin\`. Without a Moonshine folder or override set, the launcher looks for `bin\moonshine.exe` beside it, in the folder it is in, and one folder up, then uses `Moonshine\` beside it. It sets the same variables as the `.bat` launchers:

- `MOONSHINE_CACHE_DIR` and `MOONSHINE_DATA_DIR` point to `cache\` and `data\` in that folder.
- `MOONSHINE_DLSS_PATH`, `MOONSHINE_FSR_PATH`, `MOONSHINE_SHADER_REPLACE` and `MOONSHINE_CONTROLS_INI` are set when those files and folders exist.
- Then come the choices from the tabs: `MOONSHINE_FRAME_RATE`, `MOONSHINE_UPSCALER`, `MOONSHINE_UPSCALER_SCALE` and the others listed in [environment-variables.md](environment-variables.md).

A row left on its default value sets nothing, so the F10 menu (`settings.ini`) keeps deciding it. A value picked in the launcher wins over the F10 menu, as the variables always do. Lines under **Extra variables** win over everything else.

The settings are kept in `launcher.json` next to the launcher. The game folder is also written to `game-dir.txt`, so the `.bat` launchers keep working with the same folder.

## Building it

```powershell
cargo build --release -p moonshine-launcher
```

The program is `target\release\MoonshineLauncher.exe`. The page is `apps/moonshine-launcher/ui/index.html`. The icon is drawn in code (`src/icon.rs`) and attached to the program by `build.rs`, so no picture file is shipped.

Releases are built by the **Launcher release** workflow (`.github/workflows/launcher-release.yml`) when a `launcher-v*` tag is pushed.
