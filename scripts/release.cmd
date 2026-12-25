@echo off
setlocal
rem Let Windows PowerShell initialize its own module path when launched from pwsh.
set "PSModulePath="
rem Pass positional arguments through the environment so release notes starting
rem with "-" are not parsed as PowerShell parameters, matching release.sh.
set "SUPER_TODO_RELEASE_VERSION=%~1"
set "SUPER_TODO_RELEASE_NOTES=%~2"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0release.ps1"
set "RELEASE_EXIT=%errorlevel%"
exit /b %RELEASE_EXIT%
