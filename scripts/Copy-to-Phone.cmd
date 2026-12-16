@echo off
rem Double-click to copy your TrackMania game files to the OpenTMF app on your Android phone.
rem Looks for opentmf.apk in this folder and in your Downloads folder.
title OpenTMF - copy game files to phone
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Copy-to-Phone.ps1" %*
echo.
pause
