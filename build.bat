@echo off
chcp 65001 >nul
cd /d "%~dp0"

rem --- MSVC environment (VS 2022 Build Tools / Community / Professional) ---
if exist "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\VsDevCmd.bat" (
    call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\VsDevCmd.bat" -arch=x64 -no_logo
) else if exist "C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\Tools\VsDevCmd.bat" (
    call "C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\Tools\VsDevCmd.bat" -arch=x64 -no_logo
) else if exist "C:\Program Files\Microsoft Visual Studio\2022\Professional\Common7\Tools\VsDevCmd.bat" (
    call "C:\Program Files\Microsoft Visual Studio\2022\Professional\Common7\Tools\VsDevCmd.bat" -arch=x64 -no_logo
) else (
    echo [LOI] Khong tim thay VsDevCmd.bat - cai Visual Studio 2022 Build Tools.
    exit /b 1
)

rem --- TEMP trong thu muc du an de tranh bi chan quyen ---
if not exist "%~dp0.tmp" mkdir "%~dp0.tmp"
set "TEMP=%~dp0.tmp"
set "TMP=%~dp0.tmp"

cargo build --release
if errorlevel 1 (
    echo [LOI] Build that bai.
    exit /b 1
)

copy /y "target\release\z-reader.exe" "ZReader.exe" >nul
if errorlevel 1 (
    echo [LOI] Khong copy duoc exe.
    exit /b 1
)
echo.
echo [OK] ZReader.exe
