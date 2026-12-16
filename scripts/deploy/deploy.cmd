@echo off
# [TEMPLATE] cmd shim 模板：自动优选引擎（Git Bash 优先=全象限；pwsh 次选=ps1 本机降级）。
# [TEMPLATE] 硬性规则：文件保持纯 ASCII（cmd.exe 按 OEM 代码页解析，非 ASCII 注释会被当命令执行）。
# [TEMPLATE] 定制点：被调脚本名与路径约定；环境变量名 WB_DEPLOY_ENGINE。
rem ============================================================================
rem deploy.cmd - unified deploy/ops entry for wecom-bot (Windows cmd shim)
rem
rem Same actions & args as deploy.ps1 / deploy.sh (GNU-style long options,
rem action word position-independent):
rem   (default)deploy | uninstall|undeploy | start | stop | restart | status | logs | health
rem   e.g.  deploy.cmd status
rem         deploy.cmd logs --follow
rem         deploy.cmd health --via https://data.sanway.tech/wecom-bot/api
rem         deploy.cmd --deploy-mode docker undeploy --yes
rem
rem Engine dispatch (override with env WB_DEPLOY_ENGINE=powershell / bash):
rem   1) Git Bash -> deploy.sh   full matrix incl. remote ssh / docker   [preferred]
rem   2) pwsh 7+  -> deploy.ps1  local host quadrant fallback
rem   3) neither  -> error with install hints
rem
rem NOTE: keep this file ASCII-only; cmd.exe parses batch files in the OEM
rem code page and non-ASCII comments corrupt execution.
rem ============================================================================
setlocal EnableDelayedExpansion

set "SCRIPT_DIR=%~dp0"

set "BASH_EXE="
if exist "%ProgramFiles%\Git\bin\bash.exe" set "BASH_EXE=%ProgramFiles%\Git\bin\bash.exe"
if not defined BASH_EXE if exist "%ProgramFiles(x86)%\Git\bin\bash.exe" set "BASH_EXE=%ProgramFiles(x86)%\Git\bin\bash.exe"
if not defined BASH_EXE (
    for /f "delims=" %%i in ('where bash 2^>nul') do if not defined BASH_EXE set "BASH_EXE=%%i"
)

set "PWSH_OK=0"
where pwsh >nul 2>nul && set "PWSH_OK=1"

set "ENGINE=%WB_DEPLOY_ENGINE%"
if not defined ENGINE (
    if defined BASH_EXE (
        set "ENGINE=bash"
    ) else if "!PWSH_OK!"=="1" (
        set "ENGINE=powershell"
    ) else (
        set "ENGINE=none"
    )
)

if /i "!ENGINE!"=="bash" goto :run_bash
if /i "!ENGINE!"=="powershell" goto :run_ps1
echo [ERROR] Neither Git Bash nor pwsh 7+ found. Install one:
echo         https://git-scm.com/downloads   or   https://aka.ms/powershell
exit /b 127

:run_bash
if not exist "%SCRIPT_DIR%deploy.sh" (
    echo [ERROR] missing %SCRIPT_DIR%deploy.sh
    exit /b 2
)
"!BASH_EXE!" "%SCRIPT_DIR%deploy.sh" %*
exit /b !errorlevel!

:run_ps1
if not exist "%SCRIPT_DIR%deploy.ps1" (
    echo [ERROR] missing %SCRIPT_DIR%deploy.ps1
    exit /b 2
)
pwsh -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT_DIR%deploy.ps1" %*
exit /b !errorlevel!
