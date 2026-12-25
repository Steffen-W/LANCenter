#!/usr/bin/env bash
# Baut eine Version zum Verteilen nach dist/:
#   - je Plattform ein Archiv mit Spiel und signiertem Update-Paket
#   - lancenter.update, das alle Plattformen enthält
#
# Vorher die Version in Cargo.toml erhöhen, sonst nimmt niemand das Update an.
#
# macOS lässt sich nur auf einem Mac bauen. Dort fertig gebaute Programme so angeben:
#   scripts/release.sh macos-aarch64=PFAD macos-x86_64=PFAD
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source ./activate.sh

# Beide Plattformen gleichzeitig, jede mit der Hälfte der Kerne und eigenem Ordner.
export CARGO_BUILD_JOBS=$(( ($(nproc) + 1) / 2 ))
# Feste, alte glibc: läuft dadurch auch auf Linux-Systemen ab etwa 2014.
cargo zigbuild --release --locked --package lancenter --target x86_64-unknown-linux-gnu.2.17 &
linux_build=$!
cargo build --release --locked --package lancenter --target x86_64-pc-windows-gnu \
    --target-dir target/windows &
windows_build=$!
wait "$linux_build"
wait "$windows_build"
cargo build --release --locked --package lancenter-release

linux=target/x86_64-unknown-linux-gnu/release/lancenter
windows=target/windows/x86_64-pc-windows-gnu/release/lancenter.exe
version=$("$linux" --version)

mkdir -p dist
target/release/lancenter-release pack dist/lancenter.update \
    "linux-x86_64=$linux" "windows-x86_64=$windows" "$@"

# Packt ein Programm mit Update-Paket und Lizenz. Aufruf: archive PLATTFORM PROGRAMM
archive() {
    local platform=$1 program=$2 name="lancenter-$version-$1" stage
    stage=$(mktemp -d)
    mkdir "$stage/LANCenter"
    cp "$program" dist/lancenter.update "$stage/LANCenter/"
    cp crates/client/assets/DejaVuSans-LICENSE.txt "$stage/LANCenter/"
    if [[ $platform == windows-* ]]; then
        python -m zipfile -c "dist/$name.zip" "$stage/LANCenter"
    else
        tar -czf "dist/$name.tar.gz" -C "$stage" LANCenter
    fi
    rm -r "$stage"
}

archive linux-x86_64 "$linux"
archive windows-x86_64 "$windows"
for argument in "$@"; do
    archive "${argument%%=*}" "${argument#*=}"
done
ls -lh dist
