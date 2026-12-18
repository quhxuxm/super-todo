@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build-android-release.ps1" %*
