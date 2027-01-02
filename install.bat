@echo off
rem KoStacon Windows installer wrapper. Downloads the signed-checksum release
rem zip and installs it into %LOCALAPPDATA%\KoStacon\bin without admin rights.
rem KoStacon is TESTNET ONLY. No telemetry. Automatic updates are opt-out.
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
if errorlevel 1 (
  echo.
  echo Installation failed. See the message above.
  exit /b 1
)
endlocal
