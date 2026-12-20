@echo off
REM SYNWAVE-BROADCAST - written by SYNWAVE-DOCS/tools/sync_ci_tools.py
REM Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
cd /d "%~dp0"
python tools/synwave_ci_validate.py
if errorlevel 1 exit /b 1
cargo fmt --check
if errorlevel 1 exit /b 1
cargo clippy --all-targets -- -D warnings
if errorlevel 1 exit /b 1
cargo build
if errorlevel 1 exit /b 1
cargo test
if errorlevel 1 exit /b 1
