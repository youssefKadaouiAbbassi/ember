#!/usr/bin/env bash
# Builds dist/ember.exe and dist/ember-setup.exe for Windows. Rune's own packaging tool, from the
# revision Cargo.toml pins, turns the exe into the setup.
set -euo pipefail
cd "$(dirname "$0")/.."
rev=$(sed -n 's/^rune = .*rev = "\([0-9a-f]*\)".*/\1/p' Cargo.toml)
target=x86_64-pc-windows-msvc
exe=target/$target/release/ember.exe
cargo xwin build --release --target "$target"
cargo install --quiet --locked --git https://github.com/anomalyco/rune --rev "$rev" --root target/tools rune-cli
target/tools/bin/rune bundle --format win-setup --target "$target" --bin-path "$exe" --out-dir target/bundle \
    --name ember --id dev.ember.app --publisher CN=ember --icon assets/logo.ico
mkdir -p dist
cp "$exe" dist/ember.exe
cp target/bundle/*-setup.exe dist/ember-setup.exe
sha256sum dist/*.exe
