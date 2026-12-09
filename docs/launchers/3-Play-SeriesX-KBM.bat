@echo off
setlocal
title Moonshine Build - Series X (Keyboard + Mouse)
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
set "MOONSHINE_CONTROLS=mnk"
set "MOONSHINE_CONTROLS_INI=%MOONSHINE_ROOT%\controls.ini"
set "MOONSHINE_PROMPTS=keys"
set "MOONSHINE_MOUSE_CAMERA=direct"
set "MOONSHINE_KEYBOARD_DRIVING=1"
set "MOONSHINE_VEHICLE_AUTO_CENTER=0"
set "MOONSHINE_DISPLAY_MODE=borderless"
set "MOONSHINE_PRELOAD_THREADS=high"

echo Starting Moonshine (Series X, Keyboard + Mouse)...
echo Game:     %MOONSHINE_GAME_DIR%
echo Mode:     Keyboard + Mouse (PC key prompts, direct 1:1 mouse, keyboard driving)
echo Data:     %MOONSHINE_DATA_DIR%
echo Cache:    %MOONSHINE_CACHE_DIR%
echo In-game:  F10 = Settings, F9 = Overlay, F7 = 1st-Person, Alt+Enter = Fullscreen
echo.

pushd "%MOONSHINE_ROOT%"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$log = Join-Path (Join-Path $env:MOONSHINE_ROOT 'logs') ('moonshine-seriesx-kbm-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date)); Write-Host ('Log: ' + $log); & (Join-Path $env:MOONSHINE_ROOT 'bin\moonshine.exe') run $env:MOONSHINE_GAME_EXE --console series-x --execute 2>&1 | Tee-Object -LiteralPath $log; exit $LASTEXITCODE"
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