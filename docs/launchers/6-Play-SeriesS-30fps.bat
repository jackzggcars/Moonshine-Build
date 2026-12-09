@echo off
setlocal
title LarpCity - Series S, locked 30 fps (8 GB GPU, 16 GB RAM)
set "LARP_ROOT=%~dp0"
if "%LARP_ROOT:~-1%"=="\" set "LARP_ROOT=%LARP_ROOT:~0,-1%"

if not exist "%LARP_ROOT%\game-dir.txt" (
    echo ERROR: game-dir.txt not found!
    echo Please run 1-Select-Game-Folder.bat first to choose your game folder.
    pause
    exit /b 1
)

rem game-dir.txt is UTF-8 (written by 1-Select-Game-Folder.bat): read it with code page 65001, then restore.
set "LARP_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "LARP_OLD_CP=%%c"
chcp 65001 >nul
set /p "LARP_GAME_DIR="<"%LARP_ROOT%\game-dir.txt"
if defined LARP_OLD_CP chcp %LARP_OLD_CP% >nul
set "LARP_GAME_DIR=%LARP_GAME_DIR:"=%"
if "%LARP_GAME_DIR:~-1%"=="\" set "LARP_GAME_DIR=%LARP_GAME_DIR:~0,-1%"
set "LARP_GAME_EXE=%LARP_GAME_DIR%\game_scarlett_master.exe"

if not exist "%LARP_GAME_EXE%" (
    echo ERROR: game_scarlett_master.exe not found at:
    echo   %LARP_GAME_EXE%
    echo Please re-run 1-Select-Game-Folder.bat and pick the correct folder.
    pause
    exit /b 1
)

if not exist "%LARP_ROOT%\cache" mkdir "%LARP_ROOT%\cache"
if not exist "%LARP_ROOT%\data" mkdir "%LARP_ROOT%\data"
if not exist "%LARP_ROOT%\logs" mkdir "%LARP_ROOT%\logs"
if not exist "%LARP_ROOT%\mods" mkdir "%LARP_ROOT%\mods"

set "LARP_CACHE_DIR=%LARP_ROOT%\cache"
set "LARP_DATA_DIR=%LARP_ROOT%\data"
set "LARP_DLSS_PATH=%LARP_ROOT%\bin\dlss"
set "LARP_FSR_PATH=%LARP_ROOT%\bin\fsr"
set "LARP_SHADER_REPLACE=%LARP_ROOT%\bin\shader-replace"
set "LARP_CONTROLS_INI=%LARP_ROOT%\controls.ini"

rem ---- Locked 30 fps on an 8 GB GPU / 16 GB RAM / 6-core PC (e.g. RTX 3070 Ti, i5-12400F) ----
rem The title's own frame-rate cap: it asks for a 33.3 ms frame and steps its game clock by it.
set "LARP_FRAME_RATE=30"
rem Render at half size on each side and let DLSS upscale: the largest single cut in GPU time.
set "LARP_UPSCALER=dlss"
set "LARP_UPSCALER_SCALE=performance"
rem No generated frames: they cost GPU time the 30 fps frames need on a 30-series card.
set "LARP_FRAME_GENERATION=off"
rem Reflex starts each game tick as late as the card can take it: fewer queued frames, steadier pacing.
set "LARP_REFLEX=on"
rem Small frame-time panel, so a dip below 30 shows at once (F9 toggles it).
set "LARP_PERF_OVERLAY=mini"
rem More compile threads only while the menu holds for the first shader compile;
rem in play larp drops back to 4 on a 16 GB PC so the game's own threads keep the CPU.
set "LARP_PRELOAD_THREADS=high"
rem Borderless window covering the screen.
set "LARP_DISPLAY_MODE=borderless"

rem ---- If it still dips below 30, uncomment ONE line at a time, from the top ----
rem Output at 1080p (DLSS then renders 960x540):
rem set "LARP_RESOLUTION=1080p"
rem Render at a third of each side instead of half:
rem set "LARP_UPSCALER_SCALE=ultra performance"
rem Cap the GPU memory larp aims for at 7,000 MB, if F9 shows the card's memory near its budget:
rem set "LARP_CARD_MB=7000"
rem Also: F10 > Picture > Texture detail 1 lowers streamed textures one step and saves VRAM.

echo Starting Larp (Series S, locked 30 fps)...
echo Game:     %LARP_GAME_DIR%
echo Profile:  Series S, 30 fps cap, DLSS performance, Reflex on
echo Data:     %LARP_DATA_DIR%
echo Cache:    %LARP_CACHE_DIR%
echo In-game:  F10 = Settings, F9 = Overlay, Alt+Enter = Fullscreen
echo Wait for the shader counter at the top to reach 100%% before playing: input is held until then.
echo.

pushd "%LARP_ROOT%"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$log = Join-Path (Join-Path $env:LARP_ROOT 'logs') ('larp-seriess-30fps-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date)); Write-Host ('Log: ' + $log); $extra = @(); if ($env:LARP_CARD_MB) { $extra = @('--card-budget', $env:LARP_CARD_MB) }; & (Join-Path $env:LARP_ROOT 'bin\larp.exe') run $env:LARP_GAME_EXE --console series-s --execute @extra 2>&1 | Tee-Object -LiteralPath $log; exit $LASTEXITCODE"
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" (
    echo.
    echo Larp ended with code %RC%. Bundling the logs for a bug report:
    "%LARP_ROOT%\bin\larp.exe" zip-logs
    echo Attach the zip named above to your report. Review it for personal information first.
    pause
)
exit /b %RC%
