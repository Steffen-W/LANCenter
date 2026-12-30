#!/usr/bin/env bash
# Erzeugt aus icon.svg die Symbole für die Windows-Datei (.ico) und das Fenster (.png).
# Nur nach einer Änderung am SVG nötig. Benötigt ImageMagick.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../crates/client/assets/icon"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
images=()
for size in 16 24 32 48 64 128 256; do
    # Groß zeichnen und verkleinern ergibt glattere Kanten.
    convert -background none -density 384 icon.svg -filter Box -resize "${size}x$size" \
        -strip -depth 8 -define png:color-type=6 "$stage/$size.png"
    images+=("$stage/$size.png")
done
convert "${images[@]}" -depth 8 icon.ico
cp "$stage"/{16,32,64}.png .
