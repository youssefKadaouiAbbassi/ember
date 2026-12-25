#!/usr/bin/env bash
# Builds the package people download into dist/: ember-setup.exe (and ember.exe), ember-macos.dmg or
# ember-linux.AppImage. The first argument is the target; without it, this machine's own. Linux can
# also build for Windows (needs cargo-xwin). Rune's own packaging tool comes from the revision
# Cargo.toml pins.
set -euo pipefail
cd "$(dirname "$0")/.."
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
rev=$(sed -n 's/^rune = .*rev = "\([0-9a-f]*\)".*/\1/p' Cargo.toml)
built=target/$target/release
out=target/bundle
cargo=(cargo)
if [[ $target == *windows* && $(uname) == Linux ]]; then cargo=(cargo xwin); fi

rustup target add "$target"
"${cargo[@]}" build --release --locked --target "$target"
cargo install --quiet --locked --git https://github.com/anomalyco/rune --rev "$rev" --root target/tools rune-cli
rm -rf "$out"
mkdir -p dist "$out"
bundle() {
    target/tools/bin/rune bundle --target "$target" --out-dir "$out" --name ember --id dev.ember.app "$@"
}

case $target in
*windows*)
    bundle --format win-setup --bin-path "$built/ember.exe" --publisher CN=ember --icon assets/logo.ico
    cp "$built/ember.exe" dist/ember.exe
    cp "$out"/*-setup.exe dist/ember-setup.exe
    ;;
*apple*)
    # "-" signs without a certificate: an Apple chip runs nothing that is not signed at all
    # 13.3 is what the llama.cpp builds for Mac need
    bundle --format app --bin-path "$built/ember" --icon assets/logo.icns --sign-identity - \
        --min-macos 13.3 --category public.app-category.developer-tools
    disk=$out/disk
    mkdir "$disk"
    mv "$out/ember.app" "$disk/"
    ln -s /Applications "$disk/Applications"
    hdiutil create -quiet -volname ember -srcfolder "$disk" -ov -format UDZO dist/ember-macos.dmg
    ;;
*linux*)
    tool=target/tools/appimagetool
    if [[ ! -x $tool ]]; then
        curl -fsSL -o "$tool" https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
        echo "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0  $tool" | sha256sum -c -
        chmod +x "$tool"
    fi
    # unpacks itself instead of mounting: build machines have no FUSE
    APPIMAGE_EXTRACT_AND_RUN=1 bundle --format appimage --bin-path "$built/ember" --icon assets/logo.svg \
        --category Development --appimagetool "$PWD/$tool"
    cp "$out"/*.AppImage dist/ember-linux.AppImage
    chmod +x dist/ember-linux.AppImage
    ;;
esac
ls -l dist
