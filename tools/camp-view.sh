#!/usr/bin/env bash
# camp-view.sh "shelter,kitchen,storage,built,pose,vessel[,reveal]" name [hour] [wet] [phase] [lens]
# Renders the camp on open meadow to /tmp/claude-camp/<name>.png via the
# ignored test iso::camp::tests::dump_camp. lens is "zoom,fx,fy,blur" as
# the app eases it in (build: 2.2,..; cook: 2.8,0,-0.7,1). With a lens
# the crop is wider and magnified less, so the still is close to what
# the screen shows. FISHCLI_CROP=w,h and SCALE=percent override.
cd "$(dirname "$0")/.."
mkdir -p /tmp/claude-camp
if [ -n "$6" ]; then
  crop="${FISHCLI_CROP:-420,280}"; scale="${SCALE:-200}"
else
  crop="${FISHCLI_CROP:-180,120}"; scale="${SCALE:-500}"
fi
FISHCLI_CAMP="$1" FISHCLI_NAME="${2:-camp}" FISHCLI_HOUR="${3:-13}" FISHCLI_WET="${4:-0}" FISHCLI_PHASE="${5:-7.25}" \
FISHCLI_LENS="${6:-1}" FISHCLI_CROP="$crop" \
FISHCLI_DUMP=/tmp/claude-camp nice -n 19 nix develop -c cargo test --release -q -- --ignored --exact iso::camp::tests::dump_camp 2>&1 | grep -E "^error|panicked" -A12 | head -30
magick /tmp/claude-camp/${2:-camp}.ppm -scale ${scale}% /tmp/claude-camp/${2:-camp}.png
