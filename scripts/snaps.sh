#!/usr/bin/env bash
# Renders every state of the window to target/snaps/: each scene in both themes, and the
# busiest ones once more at the smallest window size. No model, engine or GPU reading is used.
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/snaps
mkdir -p "$out"
cargo build --quiet
bin=target/debug/ember
for scene in empty idle notice fetching loading running picker options options-running options-add finding-drafter other-running failed overflow switch \
    close missing drop remove find download-loading versions versions-drafter versions-busy downloading download-stopped download-done download-error download-close; do
    for theme in dark light; do
        "$bin" gui --snap "$out/$scene-$theme.png" --scene "$scene" --theme "$theme" --size 900x620 --scale 2
    done
done
for scene in empty running downloading; do
    "$bin" gui --snap "$out/$scene-small-dark.png" --scene "$scene" --theme dark --size 720x520 --scale 2
done
ls "$out"/*.png | wc -l
