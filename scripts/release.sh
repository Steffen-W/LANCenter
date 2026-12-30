#!/usr/bin/env bash
# Baut eine Version zum Verteilen nach dist/:
#   - je Plattform ein Archiv mit Spiel und signiertem Update-Paket
#   - lancenter.update, das alle Plattformen enthält
#
# Die Version ist der Zeitpunkt des Commits. Damit jedes verteilte Paket wirklich neuer
# ist als das vorige, bekommt es ein Git-Tag, und das Skript bricht im Zweifel ab.
#
# macOS lässt sich nur auf einem Mac bauen. Dort fertig gebaute Programme so angeben:
#   scripts/release.sh macos-aarch64=PFAD macos-x86_64=PFAD
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source ./activate.sh
unset LANCENTER_DEV_BUILD

fail() {
    echo "Abbruch: $*" >&2
    exit 1
}

require_clean() {
    [[ -z $(git status --porcelain) ]] ||
        fail "Es gibt Änderungen ohne Commit. Das Paket ließe sich keinem Stand zuordnen."
}

# Ein späterer Commit hat die höhere Version, aber nur, wenn die Uhr stimmt. Auf einem
# anderen Branch könnten ihm außerdem Änderungen des vorigen Release fehlen.
require_newer() {
    local tag=v$1 latest
    latest=$(git tag --list 'v*' --sort=-version:refname | head -n 1)
    [[ -n $latest ]] || return 0
    if [[ $latest == "$tag" ]]; then
        [[ $(git rev-list -n 1 "$tag") == "$(git rev-parse HEAD)" ]] ||
            fail "$tag wurde schon aus einem anderen Commit gebaut, vermutlich auf einem anderen Branch."
        return 0
    fi
    [[ $(printf '%s\n' "$latest" "$tag" | sort -V | tail -n 1) == "$tag" ]] ||
        fail "$tag ist älter als das letzte Release $latest."
    [[ ${latest%.*} != "${tag%.*}" ]] || git merge-base --is-ancestor "$latest" HEAD ||
        fail "Dieser Stand baut nicht auf $latest auf. Entweder dessen Commits übernehmen" \
            "oder in Cargo.toml die zweite Stelle der Version erhöhen."
}

require_clean
cargo build --release --locked --package lancenter-release
version=$(target/release/lancenter-release version)
[[ $version != *.0 ]] || fail "Nur ein vollständiges Git-Repository ergibt eine Version, kein flacher Klon."
require_newer "$version"
commit=$(git rev-parse HEAD)

# Beide Plattformen gleichzeitig, jede mit der Hälfte der Kerne und eigenem Ordner.
export CARGO_BUILD_JOBS=$(( ($(nproc) + 1) / 2 ))
# Feste, alte glibc: läuft dadurch auch auf Linux-Systemen ab etwa 2014.
cargo zigbuild --release --locked --package lancenter --target x86_64-unknown-linux-gnu.2.17 &
linux_build=$!
# Auch hier mit Zig: Programme aus dem mingw-Linker von Ubuntu stürzen unter Windows ab,
# siehe check-windows-exe.py.
cargo zigbuild --release --locked --package lancenter --target x86_64-pc-windows-gnu \
    --target-dir target/windows &
windows_build=$!
wait "$linux_build"
wait "$windows_build"
require_clean
[[ $(git rev-parse HEAD) == "$commit" ]] || fail "Während des Bauens kam ein Commit dazu."

linux=target/x86_64-unknown-linux-gnu/release/lancenter
windows=target/windows/x86_64-pc-windows-gnu/release/lancenter.exe
python scripts/check-windows-exe.py "$windows"

mkdir -p dist
target/release/lancenter-release pack dist/lancenter.update \
    "linux-x86_64=$linux" "windows-x86_64=$windows" "$@"

# Packt ein Programm mit Update-Paket und Lizenz, für Windows auch mit Anleitung.
# Aufruf: archive PLATTFORM PROGRAMM
archive() {
    local platform=$1 program=$2 name="lancenter-$version-$1" stage
    stage=$(mktemp -d)
    mkdir "$stage/LANCenter"
    cp "$program" dist/lancenter.update "$stage/LANCenter/"
    cp crates/client/assets/DejaVuSans-LICENSE.txt "$stage/LANCenter/"
    if [[ $platform == windows-* ]]; then
        # Mit BOM und Windows-Zeilenenden, damit jeder Editor dort Umlaute und Zeilen erkennt.
        { printf '\xef\xbb\xbf'; sed 's/$/\r/' crates/client/assets/LIESMICH-windows.txt; } \
            >"$stage/LANCenter/LIESMICH.txt"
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
git tag --list "v$version" | grep -q . || git tag "v$version"
ls -lh dist
