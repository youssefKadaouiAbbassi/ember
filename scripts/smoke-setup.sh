#!/usr/bin/env bash
# Updates ember on Windows: installs the published release, opens it, and lets the given setup replace it the
# way an update does. Checks what came of it, and uninstalls it. Usage: scripts/smoke-setup.sh PATH_TO_EMBER_SETUP
set -euo pipefail
setup=$1
root=$(cygpath "$LOCALAPPDATA")/Programs/ember

# the process number of the ember that is open
open_ember() { tasklist //nh //fi "imagename eq ember.exe" | awk 'tolower($1) == "ember.exe" { print $2; exit }'; }

# installs with a setup, and waits until another ember than the one before is open
install_with() {
    local before now
    before=$(open_ember)
    "$1" setup-window --install &
    for _ in {1..60}; do
        now=$(open_ember)
        if [[ -n $now && $now != "$before" ]] && cmp -s "$2" "$root/ember.exe"; then return; fi
        sleep 1
    done
    echo "$1 did not install and open ember (open before: ${before:-none}, now: ${now:-none})"
    exit 1
}

published=$(mktemp -d)
gh release download --repo youssefKadaouiAbbassi/ember --dir "$published" \
    --pattern ember-setup.exe --pattern ember.exe
install_with "$published/ember-setup.exe" "$published/ember.exe"
echo "installed: $("$root/ember.exe" --version)"
install_with "$setup" "$setup"
echo "updated to: $("$root/ember.exe" --version)"

taskkill //f //im ember.exe
"$root/ember.exe" --uninstall --quiet
for _ in {1..30}; do
    if [[ ! -e $root/ember.exe ]]; then break; fi
    sleep 1
done
[[ ! -e $root/ember.exe ]] || { echo "the uninstaller left ember behind"; exit 1; }
echo "setup test passed"
