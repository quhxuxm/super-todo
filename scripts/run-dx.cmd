@echo off
setlocal
set "ROOT=%~dp0.."
if not defined DX_HOME set "DX_HOME=%ROOT%\frontend\target\dx-tools"
cd /d "%ROOT%\frontend"
dx %*
