@echo off
rem panel ^<user^>@^<server^>, see panel.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0panel.ps1" %*
