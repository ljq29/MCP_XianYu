@echo off
setlocal EnableExtensions
title xianyu-mcp

cd /d "%~dp0"

set "EXE=%~dp0xianyu-mcp.exe"
if exist "%EXE%" goto :have_exe
set "EXE=%~dp0release\xianyu-mcp.exe"
if exist "%EXE%" goto :have_exe
set "EXE=%~dp0target\release\xianyu-mcp.exe"
if exist "%EXE%" goto :have_exe

set "EXE="
for /f "delims=" %%I in ('where xianyu-mcp.exe 2^>nul') do if not defined EXE set "EXE=%%I"
if defined EXE goto :have_exe

where cargo.exe >nul 2>&1
if errorlevel 1 if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo.exe >nul 2>&1
if errorlevel 1 goto :no_exe

echo Building target\release\xianyu-mcp.exe with cargo build --release ...
call cargo build --release
if errorlevel 1 goto :build_failed
set "EXE=%~dp0target\release\xianyu-mcp.exe"
if not exist "%EXE%" goto :build_failed

:have_exe
"%EXE%" %*
if errorlevel 1 goto :run_failed
endlocal
exit /b 0

:no_exe
echo ERROR: xianyu-mcp.exe was not found and cargo.exe is not available.
echo Download a release zip from https://github.com/ljq29/MCP_XianYu/releases
echo and extract it next to this script, or install Rust (rustup) and retry.
pause
endlocal
exit /b 1

:build_failed
echo ERROR: building target\release\xianyu-mcp.exe failed. Fix the build error above and retry.
pause
endlocal
exit /b 1

:run_failed
echo ERROR: xianyu-mcp exited with an error. See the messages above.
pause
endlocal
exit /b 1
