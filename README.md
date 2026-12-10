<p align="center">
  <img src="docs/assets/moonshine-logo.webp" alt="Moonshine Build logo: a glowing moonshine jug marked xXx over a blue-to-pink gradient with palm fronds" width="220">
</p>

<h1 align="center">Moonshine Build</h1>

<p align="center"><code>moonshine</code> &middot; a locked 30 fps on mid-range PCs</p>


[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-ff4fa0.svg)](LICENSE)

**Moonshine Build** is a fork of [LarpCity](https://github.com/larpcity/larp) (itself a modified
version of [VIctory](https://github.com/Marvisak/VIctory)), a compatibility layer that runs an
Xbox Series title natively on Windows from files the user supplies. Moonshine Build is tuned for
a steady, locked 30 fps on mid-range PCs (8 GB GPU, 16 GB RAM, 6-core CPU) with the Series S
profile: precise frame pacing, fewer background compile threads during play, and upscaler files
found in its own folder so launchers that build from source get DLSS. Some changes are ported
from [VODKA](https://git.gtahub.st/skuza/vodka) by skuza (GPL-3.0): the streaming pager with
refusal backoff, threaded texture detiling, AVX2 code generation and the power-throttling
and wake-boost opt-outs.

A build shows `Moonshine Build vX.Y.Z` after the game's title in the window's title bar (a build
you compile yourself shows `Moonshine Build dev`). The program is `moonshine.exe`; its settings
are the `MOONSHINE_*` variables (the old `LARP_*` names are still read), and its files live in
`%LOCALAPPDATA%\moonshine` (an existing `%LOCALAPPDATA%\larp` folder is moved there on the first
start, saves and caches included).

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

---

## Documentation Hub

| Guide | What It Covers |
|---|---|
| **[Releases — Which One Do I Download?](docs/releases.md)** | Stable vs AMD channels, FULL vs UPDATE zips, updating without recompiling shaders, verifying SHA-256 |
| **[Setup, Quick Start & Save Migration](docs/setup-and-quickstart.md)** | Required `Moonshine\` folder structure, `nv-profile`, VRAM presets (`series-s` vs `series-x`), laptop iGPU fix, save transfers, AmericasLauncher |
| **[Troubleshooting, Exit Codes & Crash Offsets](docs/troubleshooting-and-crashes.md)** | Common exit codes and crash offsets |
| **[Controls, Mouse & Keyboard, DualSense & Mods](docs/controls-and-input.md)** | Raw Input mouse capture, default keys, custom [`controls.example.ini`](docs/controls.example.ini), native DualSense, `mods\` loader |
| **[Community FAQ (Q&A)](docs/faq.md)** | RAM/FPS, ray tracing and resolution defaults, 8 GB crash fix, building from source |
| **[CLI & Environment Variables Reference](docs/environment-variables.md)** | Every `moonshine.exe` command and `MOONSHINE_*` environment switch |
| **[Moonshine Launcher](docs/launcher.md)** | `MoonshineLauncher.exe`: a launcher window with Play, performance and control settings, and auto settings for your PC |
| **[Launchers](docs/launchers/README.md)** | Ready-made `.bat` launchers, including `6-Play-SeriesS-30fps.bat` |

---

## 5-Step Quick Start

> **Easiest:** Download the **FULL** zip from [**Releases**](https://github.com/larpcity/larp/releases/latest) (e.g. `moonshine-v1.1.11-windows-nvidia-FULL.zip`, or `-linux-proton-FULL.zip`; AMD Radeon users use the latest **`-amd`** pre-release such as `v1.1.11-amd`) — it is the complete ready-to-run `Moonshine\` folder (`configure.cmd`, `series-s.cmd`, `series-x.cmd`, `bin\moonshine.exe`, `bin\dlss\`, `bin\fsr\`, `bin\D3D12\`, `bin\shader-replace\`). This is Moonshine Build's complete package: no CNF base package or files from another fork are needed. Extract it, run `configure.cmd` once (point it at your own game folder), then `series-x.cmd` / `series-s.cmd`. The smaller **UPDATE** zip (`~15.7 MB`) is only for people who already have a working `Moonshine\` folder (it replaces `bin\moonshine.exe` and keeps saves, settings, and shader cache intact).

1. **Extract the FULL release zip** (or, if updating, extract the UPDATE zip over your existing `Moonshine\` folder).
2. **Run `configure.cmd`** and select your unpacked game folder (containing `game_scarlett_master.exe` and `.rpf` files).
3. **NVIDIA GPUs — Set Shader Heap once.** In File Explorer, Shift-right-click the extracted folder containing `configure.cmd` and select **Copy as path**. Open **Windows PowerShell as Administrator**, type `cd -LiteralPath ` (including the space), paste the quoted folder path, and press Enter. From that folder run:
   ```powershell
   .\bin\moonshine.exe nv-profile --mb 2048
   ```
   Use `--mb 1024` for 8–10 GB VRAM cards. Run `.\bin\moonshine.exe nv-profile` from the same folder to check the setting.
4. **Laptops / CPUs with Integrated Graphics:** Go to **Windows Settings > System > Display > Graphics**, add `Moonshine\bin\moonshine.exe`, and set it to **High Performance** (your dedicated GPU).
5. **Launch via `series-s.cmd`** (recommended for 8–12 GB VRAM) or **`series-x.cmd`** (16 GB+ VRAM). **Wait for the shader compilation counter at the top of the window to reach 100%** — keyboard, mouse, and controller input are intentionally held until compilation finishes!

---

## Fast Self-Diagnosis (Most Common Issues)

*(Full details and register/offset tables in **[docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md)**.)*

| Symptom / Error | Cause & Fix |
|---|---|
| **`exit -2005270523`** (`0x887A0005` after loading screen) | **GPU Device Removed.** On NVIDIA, run `& "C:\path\to\Moonshine\bin\moonshine.exe" nv-profile --mb 2048` (or `1024`) from **Admin PowerShell**. On 8–12 GB cards, use `series-s.cmd` and set `stream_budget = 2500` in `options.ini`. |
| **`exit -1073741819`** (`0xC0000005` on **AMD RX 9060 XT / 9070 / 9070 XT**) | If the fault is in **`amdxc64.dll`** during shader compilation, update to the newest **Windows AMD** package from the **AMD Radeon [Test]** pre-release and clear `Moonshine\cache` before relaunching. See [release channels](docs/releases.md#channels). |
| **`exit -1073740791`** (`WaterTarget: no host copy`) | **Wrong GPU or out of VRAM.** Force `Moonshine\bin\moonshine.exe` to **High Performance** in Windows Graphics Settings (fixes laptops/iGPUs), launch `series-s.cmd`, and set `stream_budget = 2000` in `options.ini`. |
| **`exit -2147483645`** (`+0x3e42541` in `crashes.log` after title screen) | **Missing texture DB file.** Verify `<game_dir>\data\ttdb\graphics\ttdb_graphics.ttpf` (`34,411,776` bytes) exists — incomplete game dumps sometimes omit the `graphics\` subfolder. |
| **`exit -2147483645`** (`+0x247af2d` at `System Init`, Frame 0) | **Custom output resolution assert.** **Fixed in [v4+](https://github.com/larpcity/larp/releases/latest)** (`2560x1440`, `1920x1080`, `1664x936`, `1280x720` now launch cleanly via legacy UI layout + 2 MiB-aligned UI pool sizing). On older builds, delete `resolution = ...` from `settings.ini`. |
| **`Error: no replacement shaders: none of these folders exists`** | You ran `moonshine.exe` outside the full Moonshine package. Place `moonshine.exe` inside **`Moonshine\bin\`** next to `shader-replace\`, `dlss\`, and `fsr\`, and launch via `series-s.cmd` / `series-x.cmd`. |
| **Keyboard / Mouse / Controller doesn't respond at startup** | Wait for the pipeline compilation bar at the top of the screen to finish! For DualSense/controllers, also **close Steam and DS4Windows** so they don't hijack the controller. |
| **Where is `controls.ini`? / How to transfer Darner saves?** | `controls.ini` is optional — copy [`docs/controls.example.ini`](docs/controls.example.ini) to `Moonshine\controls.ini` to customize keys. For saves, copy **both** `saves\` and `storage\` into `Moonshine\data\7952987A\` ([guide](docs/setup-and-quickstart.md#4-migrating-game-saves-darner--victory--foxhound--moonshine)). |
| **Missing voice audio on phone calls** | **Fixed in [`v2026.12.05-enhanced-v5`](https://github.com/larpcity/larp/releases/latest) and later releases** — ported `DECODE_CONVERT_OPUS` + `CONVERT_PCM` sample-rate conversion (`xapu.dll`) and XMA2 overlap carry/resume (`acphal.dll`). Update `Moonshine\bin\moonshine.exe` to the latest release. |

---

## Reporting Bugs (`moonshine zip-logs`)

If you hit an issue not covered above, generate a log archive. Before sharing, check file names and contents for personal information. The tool masks common Windows and Linux profile paths in text.

```powershell
& "C:\path\to\Moonshine\bin\moonshine.exe" zip-logs
```

Attach the generated `Moonshine\logs\moonshine-logs-*.zip` along with your GPU, driver version, CPU, RAM, and launcher (`series-s` / `series-x`) in **[GitHub Issues](https://github.com/larpcity/larp/issues)** or our **[Fluxer Community Channel](https://fluxer.gg/AIsq2bg7)**.

---

## What's Added in Moonshine Build (Up to v1.1.11 / v1.1.11-amd)

### Recent Release Highlights
- **v1.1.11 (Current Stable — Windows NVIDIA + Linux/Proton, Cache: NONE from `v1.1.7`–`v1.1.10`):**
  - **Hot Drawn-Pipeline Residency (`drawn-pipelines.txt`):** Records only the graphics pipelines actual draws use (zero hot-path lock contention, saved every 20 s and on exit) and keeps that hot subset resident from your 2nd launch onward — eliminating first-use driving hitches on 16–32 GB PCs without needing 64 GB RAM. Includes a built-in 4 GiB Windows commit-headroom OOM guard, `MOONSHINE_PRELOAD=1` skip, and `MOONSHINE_KEEP_DRAWN_PIPELINES=0` opt-out.
- **v1.1.11-amd (AMD Radeon [Pre-release Test]):**
  - Includes everything from `v1.1.9` + `v1.1.10` + `v1.1.11` (`#819` float null UAV, `drawn-pipelines.txt`, +12% FPS speedups, direct mouse camera, Series S 4K UI cap, auto TAA bypass with FSR, since reverted) **plus**:
  - **Pixel-shader `WaveReadLaneFirst` heap-index scalarization (#906, `MOONSHINE_HEAP_FIRST_LANE=1` on Windows AMD):** targets remaining `0x887A0006` low-VA view-heap page faults on RDNA 2/3/4 (`#151`, `#636`, `#430`) without touching compute shaders.
  - **AMD `amdxc64.dll` compiler-crash survival (#669, `MOONSHINE_COMPILER_GUARD=1`):** catches parallel compiler access violations (`#208`) on worker threads, records bad keys to `warm-bad.txt`, replaces the worker, and caps default AMD workers at 8.
  - **Opt-in AMD Radeon Anti-Lag 2 (#671, `F10 -> antilag2` or `MOONSHINE_ANTILAG2=1`)** and **Windows-only `MOONSHINE_NO_LIVE_QUADS` gate (#1039)** fixing `#1087` rainbow glass/glow on RDNA 4 under Linux/Proton.
- **v1.1.10 (Cache: NONE):**
  - **Direct 1:1 mouse camera ON by default** for KBM (`MOONSHINE_MOUSE_CAMERA=stick` or `0`/`off` to restore right-stick emulation).
  - **Series S 4K UI overlay swapchain cap (#1071)**, **Series X shorthand sub-4K presets & virtual-HUD UI pool fix (#1024)**, **automatic game TAA bypass with DLSS/FSR/DittoSR (#518, `MOONSHINE_KEEP_GAME_TAA=1` opt-out)** (since reverted: under DLSS/FSR/DittoSR the title runs its FidelityFX path instead of TAA2, so there is no second temporal pass to bypass; `taa` at `default` now keeps the title's own value and `MOONSHINE_KEEP_GAME_TAA` is gone), **Series S mode 7→6 TAA2 fallback & auto-detected `dlss\`/`fsr\` folders (#444)**, **built-in RTX 40/50 MFG Unlocker `2x`–`6x` (#640)**, **F10 Streamline/moonshine FG pacing switch (#503)**, **opt-in warmed graphics pipeline residency (#915, `MOONSHINE_KEEP_GRAPHICS_PIPELINES=1`, 64 GB+ RAM)**, **bounded parallel DXC builds (#531)**, and 14 maintainer-merged CPU/memory/stability fixes (`#768`, `#778`, `#805`, `#809`, `#911`, `#914`, `#934`, `#939`, `#940`, `#1095`, `#1096`, `#1106`, `#1111`, `#1127`).
- **v1.1.9 (Cache: NONE):**
  - **Measured RTX 3070 Ti A/B speedup:** **+12% median FPS** (`20.9 → 23.4`), **-20% p95** (`60.3 → 48.0 ms`), **-21% p99** (`66.6 → 52.7 ms`), **-41% longest spike** (`714.5 → 420.6 ms`) via once-per-submission buffer uploads, AVX2 shadow diffing, lock-free `RangeSet`, and DirectStorage scratch reuse (`#926`, `#899`, `#820`, `#811`, `#827`, `#868`, `#866`).
  - **RTX 5090 / Blackwell world-entry crash fix (#819)** (typed null UAVs match float channel formats), **8–12 GB VRAM pressure relief (#887, #641 `MOONSHINE_KEPT_MIPS_MB=512`)**, stale DLSS history reset (`#590`), and opt-in `MOONSHINE_REFLEX_SLEEP=0` (`#871`, `#770`).
- **v1.1.8 (Cache: NONE):**
  - Progressive host RAM leak fixed (`#795`, `#826`), 5-second periodic stutters removed (`#464`, `#497`), audio stutter/crackle fixed (`#515`, `#860` `MOONSHINE_AUDIO_LOCK=1`), hybrid-GPU laptop auto-selection (`#852`), DualSense R2 stuck-trigger fix (`#875`), 240Hz+ DSC borderless fix (`#804`), native `5120×1440` (`#508`), reversible F10 performance preset (`#824`), Linux/SteamOS/Proton `#755`/`#738`/`#720`/`#498`, and `v1.1.8-amd` live-quads breakthrough (`#353`/`#430`).
- **v1.1.7:** driver/adapter/PIX-scoped Windows PSO blobs (`#376`), NVIDIA 616.x 40–139 GB `ptxas` OOM leak fix (`#249`/`#452`), RAM-aware 9/12 pipeline workers (~8% faster cold compile) + blob-writer exit flush, configurable `MOONSHINE_PIPELINE_CACHE_DIR` / `pipeline_cache_dir` (`#512`), MFG Unlocker auto-Streamline backend (`#492`/`#438`/`#473`), per-minute `memory:` diagnostics (`#468`), Agility SDK loader (`#139`), crash stack-dump/watchdog switches (`#140`), full mouse button mapping, and optional Defender cache exclusion `.bat`.
- **v1.1.3 – v1.1.6:** `#335` BRDF/LUT drop fix, `#240` d16 integer view fix, `#227` dual-heap (1M + 2M) replacement shaders across all channels, `#153` vehicle auto-center & handbrake, `#296` live ultrawide HUD placement/scale, `#247` AMD loop register reduction, `#320`/`#301`/`#306` cross-page shader/readback/hot-path perf, `#309` `MOONSHINE_SKIP_INTRO`/`MOONSHINE_SKIP_BINK`, `#211` frame-82 audio lock fix, BC7 texture decode fix, native `3440×1440`, tabbed `F10` menu + live Controls editor, black ground tiles & save safety fixes.
- **v1.0.6 – v1.1.2:** FULL ready-to-run zips, FG UI/HUD exclusion, MVFG any-GPU frame gen, Streamline FG, DittoSR, direct 1:1 mouse camera & world-map mouse, first-person view (`F7`), wave64 stall-guard retry, Wine/Proton fixes, phone-call Opus/XMA2 audio fix, custom resolutions (`1440p`/`1080p`/`936p`/`720p`), water mosaic fix, aspect-ratio pillarbox, and 9-language UI localisation.

### Core Built-in Features
- **11-Language UI Localisation (`--lang` / `MOONSHINE_LANGUAGE` / `F10` Language Menu):** English, Deutsch, Français, Español, Italiano, Polski, Português (Brasil), Русский, Türkçe, 简体中文, and 繁體中文.
- **Full Mouse & Keyboard + Live `F10 → Controls` Editor (`MOONSHINE_CONTROLS=auto|mnk|pad`):** Raw Input mouse look, direct 1:1 camera, world-map mouse, full mouse-button bindings, keyboard driving toggle, and custom `controls.ini`.
- **Native DualSense / DualSense Edge / DualShock 4 HID** (USB & Bluetooth) with rumble, lightbar (`MOONSHINE_DS_LIGHTBAR`), adaptive triggers (`MOONSHINE_DS_TRIGGERS=1`), and PlayStation / PC keycap prompts (`MOONSHINE_PROMPTS=auto|playstation|keys|xbox`).
- **Upscalers & Frame Gen:** DLSS, FSR, DittoSR, MVFG, NVIDIA Streamline FG (`MOONSHINE_FG_BACKEND=streamline`, or picked automatically when `MOONSHINE_MFG_UNLOCKER=1` and the Streamline files are present), Reflex, HDR10 (`MOONSHINE_HDR=1`), live Exposure slider, and `MOONSHINE_MFG_UNLOCKER=1`. The multiplier is chosen in the MFG Unlocker menu (Backspace by default), not only in `F10`. Setup: [docs/setup-and-quickstart.md](docs/setup-and-quickstart.md#6-mfg-unlocker-and-streamline-dlss-frame-generation).
- **Built-in Tools:** `moonshine nv-profile` (auto NVIDIA shader heap without Profile Inspector), `moonshine zip-logs` (sanitized log packager), startup hardware/driver advisor, `mods\` DLL/ASI loader, and `MOONSHINE_TRAINER=1`.

---

## Building from Source

Requirements: Windows 10/11 x64, Rust (`stable`), Visual Studio 2022 C++ Build Tools, and Windows 10/11 SDK (`dxc.exe`).

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'
cargo test --workspace
cargo build --release -p moonshine
# Then copy target\release\moonshine.exe into your Moonshine\bin\ folder!
```

### Running a source build in place

`cargo build --release -p moonshine` makes `target\release\moonshine.exe` and compiles the replacement shaders into `target\shader-replace\`, which `target\release\moonshine.exe` finds on its own. The other runtime files are redistributable SDK files that are not in this repository; they come with the **FULL** release package. Copying `moonshine.exe` into a FULL package's `Moonshine\bin\` (above) gives it all of them. To run `target\release\moonshine.exe` where it was built, give it each piece:

| Runtime piece | Where `moonshine.exe` looks | For `target\release\moonshine.exe` |
|---|---|---|
| Replacement shaders | `MOONSHINE_SHADER_REPLACE`, else `shader-replace\` beside `moonshine.exe`, else the build tree's `target\shader-replace` | Nothing to do: `target\release\moonshine.exe` finds `target\shader-replace` on its own (#1897). With a custom `CARGO_TARGET_DIR`, set `MOONSHINE_SHADER_REPLACE` to that folder's `shader-replace`. Do not point it at `shaders\replace\`: those are the HLSL sources, and every file there is refused. |
| Agility SDK (D3D12 runtime) | `D3D12\D3D12Core.dll` beside `moonshine.exe` | Copy the package's `bin\D3D12\` folder to `target\release\D3D12\`, or take `D3D12Core.dll` and `d3d12SDKLayers.dll` from `build\native\bin\x64\` of the NuGet package [`Microsoft.Direct3D.D3D12` 1.620.2](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2) (the version `apps/moonshine/src/agility.rs` asks for). Without it, moonshine runs on Windows' own D3D12 runtime, logs `D3D12 runtime: asking Windows for SDK version ... (no D3D12\D3D12Core.dll beside moonshine.exe)`, and byte-offset buffer views are off. |
| DLSS | `MOONSHINE_DLSS_PATH`, else `dlss\` beside `moonshine.exe` | Copy the package's `bin\dlss\` to `target\release\dlss\`, or set `MOONSHINE_DLSS_PATH` to it. |
| FSR | `MOONSHINE_FSR_PATH`, else `fsr\` beside `moonshine.exe` | Copy the package's `bin\fsr\` to `target\release\fsr\`, or set `MOONSHINE_FSR_PATH` to it. With neither, FSR is unavailable. |
| SDL3 (pads, optional) | `MOONSHINE_SDL_PATH`'s folder, else `SDL3.dll` beside `moonshine.exe` | Not in the release package. If you want it (Switch Pro, 8BitDo and generic pads), take `SDL3.dll` from an official SDL 3.4.x or newer Windows x64 release, as in [controls-and-input.md §3](docs/controls-and-input.md#3-other-controllers-via-sdl3-switch-pro-8bitdo-generic-bluetoothusb-pads). Put it in `target\release\`, or set `MOONSHINE_SDL_PATH` to its folder. A DualSense read through SDL gets no adaptive triggers or light bar effects. Without it, moonshine's own backend reads XInput pads and DualSense / DualShock 4 pads over HID. By default it reads the PlayStation pads only while no XInput pad is connected. `MOONSHINE_DUALSENSE=1` reads both kinds, and `MOONSHINE_DUALSENSE=0` reads no PlayStation pad. |

`moonshine.exe` links the Visual C++ runtime dynamically (it imports `MSVCP140.dll` and `VCRUNTIME140.dll`). Copied to a PC without the [Visual C++ 2015-2022 x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe), it will not start, so install that there first.

With no DLSS or FSR folder, nothing answers the title's upscaler and its own path runs; on NVIDIA with `series-s` that path can leave the 3D scene black (#81). Give moonshine the `dlss\` folder (or `MOONSHINE_UPSCALER=dlss` with `MOONSHINE_DLSS_PATH`) before reporting a black picture from a source build.

A launch from the repository root, in PowerShell:

```powershell
$env:MOONSHINE_DLSS_PATH = 'C:\path\to\dlss'      # folder with nvngx_dlss.dll
$env:MOONSHINE_UPSCALER  = 'dlss'
& .\target\release\moonshine.exe run "C:\path\to\game_scarlett_master.exe" --execute --console series-s
```

See **[CONTRIBUTING.md](CONTRIBUTING.md)** for PR rules, CI checks, and how to join our triage/reviewer team.

---

## Credits, Contributors & License

### Upstream Foundations
- **[LarpCity](https://github.com/larpcity/larp)** and its contributors (`GPL-3.0-or-later`): the project Moonshine Build is forked from, at its commit `4febb14` here.
- **CNF (`larp` commit `1c2a608`, `GPL-3.0-or-later`)** — original `larp` base preserved untouched on the [`stock-original`](https://github.com/larpcity/larp/tree/stock-original) branch.
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and contributors (`GPL-3.0-or-later`).
- **[Darner](https://github.com/tyr0nsur/Darner)** and contributors (`GPL-3.0-or-later`) for DualSense HID, button prompts, `nv-profile`, HDR10, exposure, AMD `amdxc64` fixes, phone audio, direct mouse camera, and Z-ROX controller hold.
- **[XCL](https://github.com/ivall/xcl)** by ivall and contributors (`GPL-2.0-only`) as behavioral reference.

### Community Contributors & Maintainers
Huge thanks to everyone whose PRs, debugging, DRED/RGD captures, and hardware testing made LarpCity, and so Moonshine Build, possible:
- **Core Reviewers, GPU, Shaders, Memory & Stability:** `@vanya890`, `@ZerefDragnee1l`, `@Kal0s-design`, `@weidana678-star`, `@snakeed`, `@erdtreefaithful`, `@yyc160`, `@kadiratesdev`, `@ambrosia-works`, `@Lakanya`, `@smacket-dev`, `@prikhi`, `@SteamEngineAmur`, `@ExzoTikStyle`, `@unluckiestly`, `@mikakod`, `@az1111mb`, `@HolyRoses`, `@DriifterSelf`, `@Logan1h`, `@iws322112`, `@rtho782`, `@kirksw`, `@talfour`, `@Sans0001010`, `@owsware`, `@Bud-Open`, **Mitto** (`drawn-pipelines.txt` hot-PSO residency design).
- **AMD RDNA Debugging, Live-Quads Breakthrough & Community Forks:** `@Dyll-Dot`, `@Skilletz-ttv`, `@Spo7ty`, `@iceboerg00` (`larp-amd`), `@Bov3rs` (`larp-amd`), `@Zelbrad` (`VIda-LARP`), `@StormicK` (`larp-amd-linux`), `@MrStuffnStuff` ([`MrStuffnStuff/larp-amd-linux`](https://github.com/MrStuffnStuff/larp-amd-linux)).
- **Linux / SteamOS / Proton:** `@cadae`, `@r32601366`.
- **Controls, Input, Ultrawide, UI & Localisation:** `@greedtv92`, `@IndianStalker`, `@Kassadd`, `@860776819`, `@Logard0`, `@Lynat1k`, `@Wraithstalker90`, `@H-Bole`, `@Magn-coder`, `@SheppardX`, `@Omnicrash`, `@compl3xity1337`.
- **Fluxer Community Moderators:** **Xinsys** (`Xinsys#6772`) and **NotPecunia** (`9soqko#7988`).

Licensed under **GPL-3.0-or-later**. See [LICENSE](LICENSE).

