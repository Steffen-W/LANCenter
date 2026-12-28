#!/usr/bin/env bash
# Baut den aktuellen Stand, auch ohne Commit, startet ihn und kehrt in die letzte Gruppe
# zurück. Rechner der Gruppe, auf denen schon ein Entwicklungsstand läuft, holen ihn sich
# von selbst. Ein mit diesem Skript gestartetes Programm wird dabei ersetzt.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source ./activate.sh

folder=target/dev/LANCenter
pid_file=target/dev/pid
# Zeitpunkt und Quelltext des letzten Stands.
last_build=target/dev/build

fail() {
    echo "Abbruch: $*" >&2
    exit 1
}

# Kennung des Quelltexts mit allen Änderungen, ohne den echten Git-Index anzufassen.
source_state() {
    local index
    index=$(mktemp -u)
    GIT_INDEX_FILE=$index git add --all -- crates vendor Cargo.toml Cargo.lock
    GIT_INDEX_FILE=$index git write-tree
    rm -f "$index"
}

stop_previous() {
    local pid program
    pid=$(cat "$pid_file" 2>/dev/null) || return 0
    # Die Nummer könnte inzwischen einem fremden Programm gehören.
    program=$(readlink "/proc/$pid/exe" 2>/dev/null) || return 0
    [[ $program == "$PWD/$folder/"* ]] || return 0
    kill "$pid" 2>/dev/null || return 0
    for _ in {1..50}; do
        [[ -e /proc/$pid ]] || return 0
        sleep 0.1
    done
    fail "Das vorige Programm beendet sich nicht (Prozess $pid)."
}

mkdir -p "$folder" dist
exec 9>target/dev/lock
flock --nonblock 9 || fail "dev.sh baut gerade schon."

# Nur ein geänderter Quelltext bekommt eine neue Version. Sie steigt auch dann, wenn zwei
# in dieselbe Minute fallen oder die Uhr zurückgestellt wurde.
state=$(source_state)
build=0 previous=
[[ ! -e $last_build ]] || read -r build previous <"$last_build"
if [[ $state != "$previous" ]]; then
    now=$(date +%Y%m%d%H%M)
    build=$((now > build ? now : build + 1))
    echo "$build $state" >"$last_build"
fi
export LANCENTER_DEV_BUILD=$build

export CARGO_BUILD_JOBS=$(( ($(nproc) + 1) / 2 ))
cargo zigbuild --profile share --locked --package lancenter --package lancenter-release \
    --target x86_64-unknown-linux-gnu.2.17 &
linux_build=$!
cargo zigbuild --profile share --locked --package lancenter --target x86_64-pc-windows-gnu \
    --target-dir target/windows &
windows_build=$!
status=0
wait "$linux_build" || status=1
wait "$windows_build" || status=1
[[ $status == 0 ]] || fail "Der Stand lässt sich nicht bauen, siehe oben."
[[ $(source_state) == "$state" ]] ||
    fail "Der Quelltext hat sich während des Bauens geändert, bitte noch einmal starten."

linux=target/x86_64-unknown-linux-gnu/share
windows=target/windows/x86_64-pc-windows-gnu/share/lancenter.exe
python scripts/check-windows-exe.py "$windows"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/LANCenter"
"$linux/lancenter-release" pack "$stage/LANCenter/lancenter.update" \
    "linux-x86_64=$linux/lancenter" "windows-x86_64=$windows"
cp "$windows" crates/client/assets/DejaVuSans-LICENSE.txt "$stage/LANCenter/"
python -m zipfile -c dist/lancenter-dev-windows-x86_64.zip "$stage/LANCenter"

stop_previous
# Umbenennen statt überschreiben: Das geht auch, solange die alte Datei noch benutzt wird.
cp "$linux/lancenter" "$folder/lancenter.neu"
mv "$folder/lancenter.neu" "$folder/lancenter"
cp "$stage/LANCenter/lancenter.update" "$folder/lancenter.update"
rm -rf "$stage"
trap - EXIT

echo $$ >"$pid_file"
# Die Sperre gilt nur für das Bauen, nicht für das laufende Spiel.
exec 9>&-
exec "$PWD/$folder/lancenter" --resume
