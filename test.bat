@echo off
REM SYNWAVE-BROADCAST - written by SYNWAVE-DOCS/tools/sync_ci_tools.py
cd /d "%~dp0"
cargo test
if errorlevel 1 exit /b 1
