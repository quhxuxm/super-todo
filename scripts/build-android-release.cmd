@echo off
setlocal
rem Let Windows PowerShell initialize its own module path when launched from pwsh.
set "PSModulePath="
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build-android-release.ps1" %*
