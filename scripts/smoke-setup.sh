#!/usr/bin/env bash
# Installs ember on Windows as its setup does after "Install" is pressed, checks what came of it, and
# uninstalls it again. Usage: scripts/smoke-setup.sh PATH_TO_EMBER_SETUP
set -euo pipefail
setup=$1
root=$(cygpath "$LOCALAPPDATA")/Programs/ember

"$setup" setup-window --install &
for _ in {1..60}; do
    if tasklist | grep -qi '^ember\.exe'; then break; fi
    sleep 1
done
tasklist | grep -i '^ember\.exe' || { echo "the installed ember did not open"; exit 1; }
cmp "$setup" "$root/ember.exe"
"$root/ember.exe" --version
taskkill //f //im ember.exe
"$root/ember.exe" --uninstall --quiet
for _ in {1..30}; do
    if [[ ! -e $root/ember.exe ]]; then break; fi
    sleep 1
done
[[ ! -e $root/ember.exe ]] || { echo "the uninstaller left ember behind"; exit 1; }
echo "setup test passed"
