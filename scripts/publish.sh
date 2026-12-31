#!/usr/bin/env bash
# Publishes a version: the very files that GitHub built and tried for this commit, without building them again.
# Usage: scripts/publish.sh [COMMIT], by default the one that is checked out. It has to be on GitHub, with a
# "build" that passed (`gh workflow run build.yml --ref BRANCH`).
set -euo pipefail
commit=$(git rev-parse "${1:-HEAD}")
version=$(git show "$commit:Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p' | head -1)
run=$(gh run list --workflow build.yml --commit "$commit" --status success --limit 1 --json databaseId --jq '.[].databaseId')
[[ -n $run ]] || { echo "no build of ${commit:0:7} has passed yet"; exit 1; }

files=$(mktemp -d)
gh run download "$run" --pattern 'ember-*' --dir "$files"
git show "$commit:docs/release-notes.md" >"$files/notes.md"
for name in ember-setup.exe ember-macos.dmg ember-linux.AppImage; do
    compgen -G "$files/*/$name" >/dev/null || { echo "the build has no $name"; exit 1; }
done
gh release create "v$version" "$files"/ember-*/* --target "$commit" --title "ember $version" \
    --notes-file "$files/notes.md" --latest
