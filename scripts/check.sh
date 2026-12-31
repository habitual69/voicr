#!/usr/bin/env bash
# The lint checks CI runs, in the same order. Test code is compiled by Clippy
# but no test is run.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --no-default-features -- -D warnings
