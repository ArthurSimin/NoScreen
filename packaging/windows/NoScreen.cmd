@echo off
setlocal

if not exist "%~dp0noscreen.exe" (
    echo Extract the NoScreen ZIP before starting the app. 1>&2
    goto missing
)

for %%D in ("%GSTREAMER_1_0_ROOT_MSVC_X86_64%" "%LOCALAPPDATA%\Programs\gstreamer\1.0\msvc_x86_64" "%ProgramFiles%\gstreamer\1.0\msvc_x86_64" "%SystemDrive%\gstreamer\1.0\msvc_x86_64") do (
    if not "%%~D"=="" if exist "%%~D\bin\gstreamer-1.0-0.dll" (
        set "PATH=%%~D\bin;%PATH%"
        goto launch
    )
)

where.exe /Q "$PATH:gstreamer-1.0-0.dll"
if not errorlevel 1 goto launch

echo Install the GStreamer MSVC x86_64 runtime and run NoScreen again. See WINDOWS.md. 1>&2
:missing
if "%~1"=="" pause
exit /b 1

:launch
"%~dp0noscreen.exe" %*
exit /b %ERRORLEVEL%
