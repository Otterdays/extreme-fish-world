@echo off
setlocal
cd /d "%~dp0"
title EXTREME FISH WORLD - dev

rem One supervisor per checkout: a stale one would race the new watcher.
taskkill /im orr-dev.exe /f >nul 2>&1

echo [efw] building host, supervisor and gameplay...
cargo build -p orr-host -p orr-dev -p efw-game
if errorlevel 1 goto fail

start "EFW supervisor" /min target\debug\orr-dev.exe
target\debug\efw.exe --hot %*
goto end

:fail
echo [efw] build failed - see the errors above.
pause

:end
endlocal
