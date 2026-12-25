#!/usr/bin/env bash
# Richtet die projektlokale Werkzeugumgebung (.venv) und die Git-Hooks ein.
# Kann gefahrlos erneut ausgeführt werden. Benötigt python3, rustup und für den
# Windows-Check das Paket gcc-mingw-w64-x86-64.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

[[ -d .venv ]] || python3 -m venv .venv
source ./activate.sh
pip install --quiet --requirement scripts/requirements.txt
rustup toolchain install stable --profile minimal --no-self-update \
    --component clippy --component rustfmt --target x86_64-pc-windows-gnu
command -v .venv/bin/cargo-audit >/dev/null || cargo install --root .venv --locked cargo-audit
pre-commit install
