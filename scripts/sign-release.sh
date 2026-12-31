#!/usr/bin/env bash
# Signs a release that GitHub built and left as a draft, checks the signature the way ember does, and publishes it.
# Run it in your own terminal: minisign asks for the password of the key.
#   scripts/sign-release.sh 0.2.0-alpha.21
# EMBER_KEY is the key, ~/.minisign/ember.key when it is not set. Made once with:
#   minisign -G -s ~/.minisign/ember.key -p minisign.pub
set -euo pipefail
version=${1:?usage: scripts/sign-release.sh VERSION, for example 0.2.0-alpha.21}
version=${version#v}
tag=v$version
repo=youssefKadaouiAbbassi/ember
key=${EMBER_KEY:-$HOME/.minisign/ember.key}
list=checksums.txt
die() {
    echo "sign-release: $*" >&2
    exit 1
}

for tool in gh minisign; do command -v "$tool" >/dev/null || die "$tool is not installed"; done
[[ -f $key ]] || die "there is no key at $key"
draft=$(gh release view "$tag" -R "$repo" --json isDraft --jq .isDraft) || die "there is no release $tag"
[[ $draft == true ]] || die "$tag is published already"

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
# the key that is inside the ember people have, not a file that may have changed here
git -C "$(dirname "$0")" show "$tag:minisign.pub" >"$dir/minisign.pub" || die "fetch the tag $tag first: git fetch --tags"
mkdir "$dir/files"
gh release download "$tag" -R "$repo" -D "$dir/files"
cd "$dir/files"
for file in ember-setup.exe ember-macos.dmg ember-linux.AppImage; do
    grep -q "^[0-9a-f]\{64\}  $file$" "$list" || die "$list does not name $file"
done
sha256sum --check --quiet "$list" || die "the files are not the ones in $list"

cat "$list"
minisign -S -s "$key" -m "$list" -x "$list.minisig" -t "ember $version $list"
said=$(minisign -V -Q -p "$dir/minisign.pub" -m "$list" -x "$list.minisig") || die "this key is not the one in ember"
[[ $said == "ember $version $list" ]] || die "the signature is for \"$said\""
gh release upload "$tag" -R "$repo" --clobber "$list.minisig"
gh release edit "$tag" -R "$repo" --draft=false --latest
