@echo off
setlocal EnableExtensions
title xianyu-mcp

cd /d "%~dp0"

set "EXE=%~dp0xianyu-mcp.exe"
if exist "%EXE%" goto :have_exe
set "EXE=%~dp0release\xianyu-mcp.exe"
if exist "%EXE%" goto :have_exe

set "EXE="
for /f "delims=" %%I in ('where xianyu-mcp.exe 2^>nul') do if not defined EXE set "EXE=%%I"
if defined EXE goto :have_exe

where node.exe >nul 2>&1
if errorlevel 1 goto :no_exe
where npm.cmd >nul 2>&1
if errorlevel 1 goto :no_exe

if not exist "node_modules" (
  echo Installing dependencies with npm ci ...
  call npm ci
  if errorlevel 1 goto :build_failed
)
echo Building release\xianyu-mcp.exe with npm run build:exe ...
call npm run build:exe
if errorlevel 1 goto :build_failed
set "EXE=%~dp0release\xianyu-mcp.exe"
if not exist "%EXE%" goto :build_failed

:have_exe
"%EXE%" %*
if errorlevel 1 goto :run_failed
endlocal
exit /b 0

:no_exe
echo ERROR: xianyu-mcp.exe was not found and node.exe/npm.cmd are not available.
echo Download a release zip from https://github.com/ljq29/MCP_XianYu/releases
echo and extract it next to this script, or install Node.js 22 or newer and retry.
pause
endlocal
exit /b 1

:build_failed
echo ERROR: building release\xianyu-mcp.exe failed. Fix the build error above and retry.
pause
endlocal
exit /b 1

:run_failed
echo ERROR: xianyu-mcp exited with an error. See the messages above.
pause
endlocal
exit /b 1
