@echo off
setlocal EnableExtensions DisableDelayedExpansion

set "AURORA_WSL_EXE=%SystemRoot%\System32\wsl.exe"
set "WSLENV=%WSLENV%:AURORA_WSL_EXE/p"
"%AURORA_WSL_EXE%" --distribution Ubuntu-24.04 --cd "%~dp0." --exec bash ./scripts/wsl-build-iso.sh %*
set "build_status=%errorlevel%"

echo.
if "%build_status%"=="0" (
    echo ISO folder: "%~dp0out\iso"
) else (
    echo ISO build failed with exit code %build_status%. See the output above.
)
pause
exit /b %build_status%
