#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
python tools/synwave_ci_validate.py
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build
cargo test
