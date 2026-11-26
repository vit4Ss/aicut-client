#!/bin/bash
# Run the Linux build headless (Xvfb + Mesa lavapipe) and save a screenshot: ./run_xvfb.sh [out.png] [seconds] [args...]
OUT=${1:-/tmp/aicut_shot.png}; WAIT=${2:-8}; shift 2 2>/dev/null
pkill -x Xvfb 2>/dev/null; sleep 0.5
Xvfb :99 -screen 0 1440x900x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
XV=$!; sleep 1.5
DISPLAY=:99 VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json RUST_LOG=warn ./target/debug/aicut "$@" >/tmp/aicut_run.log 2>&1 &
APP=$!; sleep "$WAIT"
DISPLAY=:99 import -window root "$OUT" 2>>/tmp/aicut_run.log
kill $APP 2>/dev/null; sleep 0.5; kill $XV 2>/dev/null
echo "screenshot: $OUT"; tail -5 /tmp/aicut_run.log
