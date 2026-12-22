#!/usr/bin/env bash
# camp-view.sh "shelter,kitchen,storage,built,pose,vessel[,reveal]" name [hour] [wet] [phase]
# Renders the camp on open meadow to /tmp/claude-camp/<name>.png via the
# ignored test iso::camp::tests::dump_camp.
cd "$(dirname "$0")/.."
mkdir -p /tmp/claude-camp
FISHCLI_CAMP="$1" FISHCLI_NAME="${2:-camp}" FISHCLI_HOUR="${3:-13}" FISHCLI_WET="${4:-0}" FISHCLI_PHASE="${5:-7.25}" \
FISHCLI_DUMP=/tmp/claude-camp nice -n 19 nix develop -c cargo test --release -q -- --ignored --exact iso::camp::tests::dump_camp 2>&1 | grep -E "^error|panicked" -A12 | head -30
magick /tmp/claude-camp/${2:-camp}.ppm -scale 500% /tmp/claude-camp/${2:-camp}.png
