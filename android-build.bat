@echo off
setlocal
cd /d "%~dp0"

set "SO=target\debug\aarch64-linux-android\release\libAgnesPlugin.so"
set "DEST=/storage/emulated/0/Download/libAgnesPlugin.so"
set "ADB=adb"
where adb >nul 2>nul || set "ADB=%LOCALAPPDATA%\Android\Sdk\platform-tools\adb.exe"
if not "%ADB%"=="adb" if not exist "%ADB%" (
    echo adb not found: add Android SDK platform-tools to PATH.
    goto :fail
)

powershell -NoProfile -ExecutionPolicy Bypass -File tools\android\build.ps1
if errorlevel 1 (
    echo Android build failed, nothing was pushed.
    goto :fail
)

"%ADB%" get-state >nul 2>nul
if errorlevel 1 (
    echo No Android device ready: connect the phone and allow USB debugging.
    goto :fail
)

"%ADB%" push "%SO%" %DEST%
if errorlevel 1 (
    echo adb push failed.
    goto :fail
)

set "LOCAL_HASH="
set "PHONE_HASH="
for /f "delims=" %%h in ('certutil -hashfile "%SO%" SHA256 ^| findstr /v ":"') do set "LOCAL_HASH=%%h"
for /f "tokens=1" %%h in ('""%ADB%" shell sha256sum %DEST%"') do set "PHONE_HASH=%%h"
if not defined LOCAL_HASH goto :mismatch
if /i not "%LOCAL_HASH: =%"=="%PHONE_HASH%" goto :mismatch

echo Pushed to %DEST% (SHA-256 %PHONE_HASH%)
echo UmaPatcher Edge: Settings ^> turn off "Use latest version", then select Download/libAgnesPlugin.so on the Home screen.
exit /b 0

:mismatch
echo The file on the phone does not match the build.
:fail
pause
exit /b 1
