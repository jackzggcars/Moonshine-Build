@echo off
setlocal
title Moonshine Build - Series S, locked 30 fps (8 GB GPU, 16 GB RAM)
set "MOONSHINE_ROOT=%~dp0"
if "%MOONSHINE_ROOT:~-1%"=="\" set "MOONSHINE_ROOT=%MOONSHINE_ROOT:~0,-1%"

if not exist "%MOONSHINE_ROOT%\game-dir.txt" (
    echo ERROR: game-dir.txt not found!
    echo Please run 1-Select-Game-Folder.bat first to choose your game folder.
    pause
    exit /b 1
)

rem game-dir.txt is UTF-8 (written by 1-Select-Game-Folder.bat): read it with code page 65001, then restore.
set "MOONSHINE_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "MOONSHINE_OLD_CP=%%c"
chcp 65001 >nul
set /p "MOONSHINE_GAME_DIR="<"%MOONSHINE_ROOT%\game-dir.txt"
if defined MOONSHINE_OLD_CP chcp %MOONSHINE_OLD_CP% >nul
set "MOONSHINE_GAME_DIR=%MOONSHINE_GAME_DIR:"=%"
if "%MOONSHINE_GAME_DIR:~-1%"=="\" set "MOONSHINE_GAME_DIR=%MOONSHINE_GAME_DIR:~0,-1%"
set "MOONSHINE_GAME_EXE=%MOONSHINE_GAME_DIR%\game_scarlett_master.exe"

if not exist "%MOONSHINE_GAME_EXE%" (
    echo ERROR: game_scarlett_master.exe not found at:
    echo   %MOONSHINE_GAME_EXE%
    echo Please re-run 1-Select-Game-Folder.bat and pick the correct folder.
    pause
    exit /b 1
)

if not exist "%MOONSHINE_ROOT%\cache" mkdir "%MOONSHINE_ROOT%\cache"
if not exist "%MOONSHINE_ROOT%\data" mkdir "%MOONSHINE_ROOT%\data"
if not exist "%MOONSHINE_ROOT%\logs" mkdir "%MOONSHINE_ROOT%\logs"
if not exist "%MOONSHINE_ROOT%\mods" mkdir "%MOONSHINE_ROOT%\mods"

set "MOONSHINE_CACHE_DIR=%MOONSHINE_ROOT%\cache"
set "MOONSHINE_DATA_DIR=%MOONSHINE_ROOT%\data"
set "MOONSHINE_DLSS_PATH=%MOONSHINE_ROOT%\bin\dlss"
set "MOONSHINE_FSR_PATH=%MOONSHINE_ROOT%\bin\fsr"
set "MOONSHINE_SHADER_REPLACE=%MOONSHINE_ROOT%\bin\shader-replace"
set "MOONSHINE_CONTROLS_INI=%MOONSHINE_ROOT%\controls.ini"

rem ---- Locked 30 fps on an 8 GB GPU / 16 GB RAM / 6-core PC (e.g. RTX 3070 Ti, i5-12400F) ----
rem The title's own frame-rate cap: it asks for a 33.3 ms frame and steps its game clock by it.
set "MOONSHINE_FRAME_RATE=30"
rem Render at half size on each side and let DLSS upscale: the largest single cut in GPU time.
set "MOONSHINE_UPSCALER=dlss"
set "MOONSHINE_UPSCALER_SCALE=performance"
rem No generated frames: they cost GPU time the 30 fps frames need on a 30-series card.
set "MOONSHINE_FRAME_GENERATION=off"
rem Reflex starts each game tick as late as the card can take it: fewer queued frames, steadier pacing.
set "MOONSHINE_REFLEX=on"
rem Small frame-time panel, so a dip below 30 shows at once (F9 toggles it).
set "MOONSHINE_PERF_OVERLAY=mini"
rem More compile threads only while the menu holds for the first shader compile;
rem in play moonshine drops back to 4 on a 16 GB PC so the game's own threads keep the CPU.
set "MOONSHINE_PRELOAD_THREADS=high"
rem Borderless window covering the screen.
set "MOONSHINE_DISPLAY_MODE=borderless"

rem ---- If it still dips below 30, uncomment ONE line at a time, from the top ----
rem Output at 1080p (DLSS then renders 960x540):
rem set "MOONSHINE_RESOLUTION=1080p"
rem Render at a third of each side instead of half:
rem set "MOONSHINE_UPSCALER_SCALE=ultra performance"
rem Cap the GPU memory moonshine aims for at 7,000 MB, if F9 shows the card's memory near its budget:
rem set "MOONSHINE_CARD_MB=7000"
rem Also: F10 > Picture > Texture detail 1 lowers streamed textures one step and saves VRAM.

echo Starting Moonshine (Series S, locked 30 fps)...
echo Game:     %MOONSHINE_GAME_DIR%
echo Profile:  Series S, 30 fps cap, DLSS performance, Reflex on
echo Data:     %MOONSHINE_DATA_DIR%
echo Cache:    %MOONSHINE_CACHE_DIR%
echo In-game:  F10 = Settings, F9 = Overlay, Alt+Enter = Fullscreen
echo Wait for the shader counter at the top to reach 100%% before playing: input is held until then.
echo.

pushd "%MOONSHINE_ROOT%"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$log = Join-Path (Join-Path $env:MOONSHINE_ROOT 'logs') ('moonshine-seriess-30fps-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date)); Write-Host ('Log: ' + $log); $extra = @(); if ($env:MOONSHINE_CARD_MB) { $extra = @('--card-budget', $env:MOONSHINE_CARD_MB) }; & (Join-Path $env:MOONSHINE_ROOT 'bin\moonshine.exe') run $env:MOONSHINE_GAME_EXE --console series-s --execute @extra 2>&1 | Tee-Object -LiteralPath $log; exit $LASTEXITCODE"
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" (
    echo.
    echo Moonshine ended with code %RC%. Bundling the logs for a bug report:
    "%MOONSHINE_ROOT%\bin\moonshine.exe" zip-logs
    echo Attach the zip named above to your report. Review it for personal information first.
    pause
)
exit /b %RC%
