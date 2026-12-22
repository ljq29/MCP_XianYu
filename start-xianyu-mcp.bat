@echo off
setlocal EnableExtensions
title xianyu-mcp

set "ROTATE="
if /I "%~1"=="--new-token" set "ROTATE=1"
if /I "%~1"=="--rotate" set "ROTATE=1"
if not "%~1"=="" if not defined ROTATE goto :usage

cd /d "%~dp0"

rem ---- toolchain ---------------------------------------------------------
where node.exe >nul 2>&1
if errorlevel 1 goto :no_node
where npm.cmd >nul 2>&1
if errorlevel 1 goto :no_npm

set "NODE_EXE="
for /f "delims=" %%N in ('where node.exe') do if not defined NODE_EXE set "NODE_EXE=%%N"
if not defined NODE_EXE goto :no_node
echo Using node: %NODE_EXE%
node -v
call npm -v

if exist "node_modules" goto :deps_ready
echo Installing dependencies with npm ci ...
call npm ci
if errorlevel 1 goto :npm_failed
:deps_ready

echo Building dist with npm run build ...
call npm run build
if errorlevel 1 goto :build_failed
if not exist "dist\index.js" goto :build_failed

rem ---- listen address ----------------------------------------------------
if defined XIANYU_MCP_LISTEN goto :listen_ready
call :env_file_value XIANYU_MCP_LISTEN
:listen_ready
set "XY_LISTEN=%XIANYU_MCP_LISTEN%"
if not defined XY_LISTEN set "XY_LISTEN=0.0.0.0:8788"
set "XIANYU_MCP_LISTEN=%XY_LISTEN%"

set "XY_HOST="
set "XY_PORT="
for /f "usebackq tokens=1,2 delims=|" %%A in (`powershell -NoProfile -Command "$l=$env:XY_LISTEN; if ($l -match '^\[(.+)\]:(\d+)$') { $h=$Matches[1]; $p=$Matches[2] } elseif ($l -match '^(.*):(\d+)$') { $h=$Matches[1]; $p=$Matches[2] } else { exit 1 }; $h + '|' + $p"`) do (
  set "XY_HOST=%%A"
  set "XY_PORT=%%B"
)
if not defined XY_PORT goto :bad_listen
if not defined XY_HOST goto :bad_listen

set "XY_BASE=http://%XY_HOST%:%XY_PORT%"
if /I "%XY_HOST%"=="0.0.0.0" set "XY_BASE=http://127.0.0.1:%XY_PORT%"
if /I "%XY_HOST%"=="::" set "XY_BASE=http://[::1]:%XY_PORT%"
if /I "%XY_HOST%"=="::1" set "XY_BASE=http://[::1]:%XY_PORT%"
set "XY_HEALTH=%XY_BASE%/healthz"
set "XY_MCP_URL=%XY_BASE%/mcp"

rem ---- ego-bridge --------------------------------------------------------
if defined EGO_MCP_TOKEN goto :ego_token_ready
call :env_file_value EGO_MCP_TOKEN
:ego_token_ready
if not defined EGO_MCP_TOKEN goto :no_ego_token

if defined EGO_MCP_URL goto :ego_url_ready
call :env_file_value EGO_MCP_URL
:ego_url_ready
set "EGO_BASE=%EGO_MCP_URL%"
if not defined EGO_BASE set "EGO_BASE=http://127.0.0.1:8787/mcp"
if "%EGO_BASE:~-1%"=="/" set "EGO_BASE=%EGO_BASE:~0,-1%"
if /I "%EGO_BASE:~-4%"=="/mcp" set "EGO_BASE=%EGO_BASE:~0,-4%"
set "EGO_HEALTH=%EGO_BASE%/healthz"

echo Checking ego-bridge at %EGO_HEALTH% ...
set "EGO_STATUS="
for /f "usebackq delims=" %%S in (`powershell -NoProfile -Command "try { (Invoke-WebRequest -UseBasicParsing -Uri $env:EGO_HEALTH -TimeoutSec 3).StatusCode } catch { exit 1 }"`) do set "EGO_STATUS=%%S"
if not "%EGO_STATUS%"=="200" goto :ego_down

rem ---- existing instance -------------------------------------------------
set "XY_EXISTING="
for /f "usebackq delims=" %%B in (`powershell -NoProfile -Command "try { (Invoke-WebRequest -UseBasicParsing -Uri $env:XY_HEALTH -TimeoutSec 1).Content } catch { exit 1 }"`) do set "XY_EXISTING=%%B"
if not defined XY_EXISTING goto :port_check
echo %XY_EXISTING% | findstr /C:"xianyu" >nul
if not errorlevel 1 goto :already_running
goto :port_busy

:port_check
set "PORT_BUSY="
for /f "delims=" %%L in ('netstat -ano ^| findstr /C:"LISTENING" ^| findstr /C:":%XY_PORT% "') do set "PORT_BUSY=1"
if defined PORT_BUSY goto :port_busy

rem ---- XIANYU_MCP_TOKEN --------------------------------------------------
set "XY_CONFIG_DIR=%USERPROFILE%\.config\xianyu-mcp"
set "XY_TOKEN_FILE=%XY_CONFIG_DIR%\server.token.dpapi"
set "XY_TOKEN="
set "XY_TOKEN_SOURCE="

if defined ROTATE goto :rotate_token
if defined XIANYU_MCP_TOKEN goto :use_env_token
call :load_saved_token
if defined XY_TOKEN goto :saved_token
call :create_token
if not defined XY_TOKEN goto :token_failed
set "XY_TOKEN_SOURCE=new"
goto :token_ready

:use_env_token
set "XY_TOKEN=%XIANYU_MCP_TOKEN%"
set "XY_TOKEN_SOURCE=environment"
goto :token_ready

:saved_token
set "XY_TOKEN_SOURCE=saved"
goto :token_ready

:rotate_token
if defined XIANYU_MCP_TOKEN echo WARNING: --new-token replaces the saved token; XIANYU_MCP_TOKEN from the environment is ignored for this run.
del /q "%XY_TOKEN_FILE%" >nul 2>&1
call :create_token
if not defined XY_TOKEN goto :token_failed
set "XY_TOKEN_SOURCE=rotated"

:token_ready
set "XIANYU_MCP_TOKEN=%XY_TOKEN%"

rem ---- start -------------------------------------------------------------
echo Starting xianyu-mcp on %XY_LISTEN% ...
set "XY_CWD=%~dp0"
set "XY_PID_FILE=%TEMP%\xianyu-mcp-pid-%RANDOM%%RANDOM%.txt"
powershell -NoProfile -Command "$ErrorActionPreference='Stop'; $p = Start-Process -FilePath $env:NODE_EXE -ArgumentList @('--env-file-if-exists=.env','dist/index.js') -WorkingDirectory $env:XY_CWD -NoNewWindow -PassThru; Set-Content -LiteralPath $env:XY_PID_FILE -Value $p.Id -Encoding ascii"
if errorlevel 1 goto :start_failed
set "XY_PID="
set /p XY_PID=<"%XY_PID_FILE%"
del /q "%XY_PID_FILE%" >nul 2>&1
if not defined XY_PID goto :start_failed

echo Waiting for %XY_HEALTH% ...
powershell -NoProfile -Command "$u=$env:XY_HEALTH; for($i=0;$i -lt 80;$i++){ if (-not (Get-Process -Id $env:XY_PID -ErrorAction SilentlyContinue)) { exit 2 }; try { $r=Invoke-WebRequest -UseBasicParsing -Uri $u -TimeoutSec 2; if($r.StatusCode -eq 200){ exit 0 } } catch {}; Start-Sleep -Milliseconds 250 }; exit 1"
if errorlevel 2 goto :early_exit
if errorlevel 1 goto :health_failed

echo.
echo xianyu-mcp is running.
echo   Listen:  %XY_LISTEN%
echo   MCP:     %XY_MCP_URL%
echo   Health:  %XY_HEALTH%
if "%XY_TOKEN_SOURCE%"=="new" echo   Token:   new token stored with Windows DPAPI for this user.
if "%XY_TOKEN_SOURCE%"=="saved" echo   Token:   loaded from %XY_TOKEN_FILE%
if "%XY_TOKEN_SOURCE%"=="environment" echo   Token:   from XIANYU_MCP_TOKEN in the environment.
if "%XY_TOKEN_SOURCE%"=="rotated" echo   Token:   rotated and stored with Windows DPAPI for this user.
echo.
echo MCP token ^(Bearer^):
echo   %XY_TOKEN%
echo.
echo Kimi Code / generic MCP HTTP config ^(add under "mcpServers"^):
echo {
echo   "xianyu": {
echo     "type": "http",
echo     "url": "%XY_MCP_URL%",
echo     "headers": { "Authorization": "Bearer %XY_TOKEN%" }
echo   }
echo }
echo.
echo Kimi Code reads its global MCP config from %USERPROFILE%\.kimi-code\mcp.json.
echo Keep this console private: anyone who can read the token can search Xianyu as you.
echo This window stays in the foreground. Press Ctrl+C or close it to stop the server.
echo.

:running
tasklist /FI "PID eq %XY_PID%" 2>nul | findstr /C:"%XY_PID%" >nul
if errorlevel 1 goto :stopped
"%SystemRoot%\System32\ping.exe" -n 3 127.0.0.1 >nul
goto :running

:stopped
echo.
echo xianyu-mcp stopped. The token stays valid for saved MCP configs.
endlocal
exit /b 0

rem ---- helpers -----------------------------------------------------------
:env_file_value
if not exist ".env" goto :eof
for /f "usebackq tokens=1,* delims==" %%A in (".env") do if /I "%%A"=="%~1" if not "%%B"=="" set "%~1=%%B"
goto :eof

:load_saved_token
set "XY_TOKEN="
if not exist "%XY_TOKEN_FILE%" goto :eof
for /f "usebackq delims=" %%T in (`powershell -NoProfile -Command "$env:PSModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'; $ErrorActionPreference='Stop'; try { $c = Get-Content -Raw -LiteralPath $env:XY_TOKEN_FILE; $s = ConvertTo-SecureString -String $c.Trim(); $b = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($s); try { [Runtime.InteropServices.Marshal]::PtrToStringBSTR($b) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($b) } } catch { exit 1 }"`) do set "XY_TOKEN=%%T"
if not defined XY_TOKEN goto :eof
if not "%XY_TOKEN:~0,3%"=="xy_" set "XY_TOKEN="
goto :eof

:create_token
set "XY_TOKEN="
for /f "usebackq delims=" %%T in (`powershell -NoProfile -Command "$rng=[Security.Cryptography.RandomNumberGenerator]::Create(); $b=New-Object byte[] 24; $rng.GetBytes($b); 'xy_' + [Convert]::ToBase64String($b).TrimEnd('=').Replace('+','-').Replace('/','_')"`) do set "XY_TOKEN=%%T"
if not defined XY_TOKEN goto :eof
if not "%XY_TOKEN:~0,3%"=="xy_" goto :create_token_empty
if not exist "%XY_CONFIG_DIR%" mkdir "%XY_CONFIG_DIR%" >nul 2>&1
if not exist "%XY_CONFIG_DIR%" goto :create_token_empty
set "XY_TOKEN_TEXT=%XY_TOKEN%"
powershell -NoProfile -Command "$env:PSModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'; $ErrorActionPreference='Stop'; try { $s = ConvertTo-SecureString -AsPlainText -Force -String $env:XY_TOKEN_TEXT; ConvertFrom-SecureString -SecureString $s | Set-Content -LiteralPath $env:XY_TOKEN_FILE -Encoding ascii } catch { exit 1 }"
if errorlevel 1 goto :create_token_failed
set "XY_TOKEN_TEXT="
goto :eof

:create_token_failed
set "XY_TOKEN_TEXT="
:create_token_empty
set "XY_TOKEN="
goto :eof

rem ---- errors ------------------------------------------------------------
:usage
echo Usage: start-xianyu-mcp.bat [--new-token^|--rotate]
echo   --new-token  replace the saved XIANYU_MCP_TOKEN with a new one
pause
endlocal
exit 1

:no_node
echo ERROR: node.exe was not found on PATH.
echo Install Node.js 22 or newer and run this script again.
pause
endlocal
exit 1

:no_npm
echo ERROR: npm.cmd was not found on PATH.
echo Install Node.js 22 or newer (npm is bundled) and run this script again.
pause
endlocal
exit 1

:npm_failed
echo ERROR: npm ci failed. Fix the dependency error and retry.
pause
endlocal
exit 1

:build_failed
echo ERROR: npm run build failed, so dist\index.js is missing or stale.
echo Fix the TypeScript error above and retry.
pause
endlocal
exit 1

:bad_listen
echo ERROR: XIANYU_MCP_LISTEN=%XY_LISTEN% is not a valid host:port value.
echo Use for example 127.0.0.1:8788.
pause
endlocal
exit 1

:no_ego_token
echo ERROR: EGO_MCP_TOKEN is not set in the environment or in .env.
echo Run start-ego-bridge.bat, then copy the token into .env:
echo   EGO_MCP_TOKEN=the-token-printed-by-start-ego-bridge
pause
endlocal
exit 1

:ego_down
echo ERROR: ego-bridge is not answering %EGO_HEALTH%.
echo Start it first with start-ego-bridge.bat, or set EGO_MCP_URL to a running bridge.
pause
endlocal
exit 1

:already_running
echo ERROR: xianyu-mcp already answers %XY_HEALTH%.
echo Stop that instance, or set XIANYU_MCP_LISTEN to another port, then retry.
pause
endlocal
exit 1

:port_busy
echo ERROR: port %XY_PORT% is already in use by another process.
echo Stop that process, or set XIANYU_MCP_LISTEN to another port, then retry.
pause
endlocal
exit 1

:token_failed
echo ERROR: could not create the XIANYU_MCP_TOKEN.
echo Check that %XY_CONFIG_DIR% is writable and PowerShell DPAPI is available.
pause
endlocal
exit 1

:start_failed
echo ERROR: could not start node --env-file-if-exists=.env dist/index.js.
echo Check the Node.js installation and try running that command manually.
pause
endlocal
exit 1

:early_exit
echo ERROR: the server exited before answering %XY_HEALTH%.
echo See the server output above for the reason.
pause
endlocal
exit 1

:health_failed
echo ERROR: the server did not answer %XY_HEALTH% within 20 seconds.
if defined XY_PID taskkill /PID %XY_PID% /T /F >nul 2>&1
echo See the server output above for the reason.
pause
endlocal
exit 1
