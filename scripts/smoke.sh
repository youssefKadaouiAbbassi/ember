#!/usr/bin/env bash
# Uses a built ember as a person would, in a folder of its own: fetch the engine for this machine
# and a small model, start it, ask it something, stop it, and check that nothing keeps running.
# Then opens the window for a few seconds. Usage: scripts/smoke.sh PATH_TO_EMBER [SCREENSHOT]
set -euo pipefail
ember=$1
shot=${2:-}
EMBER_HOME=$(mktemp -d)
export EMBER_HOME
trap '"$ember" stop >/dev/null 2>&1 || true' EXIT

"$ember" --version
"$ember" engine install
"$ember" pull bartowski/SmolLM2-135M-Instruct-GGUF Q4_K_M
"$ember" start || { "$ember" logs --lines 60; exit 1; }
"$ember" status
"$ember" ask --max-tokens 40 "Say hello in one short sentence."
"$ember" stop
[[ $("$ember" status) == *"Nothing is running"* ]]
if [[ $(uname) == MINGW* ]]; then left=$(tasklist | grep -iE 'llama-server|flyx' || true); else left=$(pgrep -f "$EMBER_HOME.*(llama-server|flyx)" || true); fi
[[ -z $left ]] || { echo "an engine is still running"; exit 1; }

if [[ -n $shot ]]; then
    "$ember" &
    window=$!
    sleep 12
    case $(uname) in
    Darwin) screencapture -x "$shot" || echo "no screenshot" ;;
    MINGW*) powershell -NoProfile -Command "Add-Type -A System.Windows.Forms,System.Drawing; \$b=[Windows.Forms.SystemInformation]::VirtualScreen; \$i=New-Object Drawing.Bitmap \$b.Width,\$b.Height; [Drawing.Graphics]::FromImage(\$i).CopyFromScreen(\$b.Location,[Drawing.Point]::Empty,\$b.Size); \$i.Save('$(cygpath -w "$shot")')" || echo "no screenshot" ;;
    esac
    kill -0 "$window" || { echo "the window closed by itself"; exit 1; }
    kill "$window"
fi
echo "smoke test passed"
