#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
EXEC_PATH="${1:-${HOME}/.local/bin/stepmurmur}"

DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}"
mkdir -p \
  "${DATA_DIR}/applications" \
  "${DATA_DIR}/icons/hicolor/512x512/apps" \
  "${DATA_DIR}/icons/hicolor/scalable/apps" \
  "${DATA_DIR}/stepmurmur/sounds"

install -m 0644 "${ROOT_DIR}/assets/brand/stepmurmur-icon.png" "${DATA_DIR}/icons/hicolor/512x512/apps/ai.stepmurmur.app.png"
install -m 0644 "${ROOT_DIR}/assets/brand/stepmurmur-icon.svg" "${DATA_DIR}/icons/hicolor/scalable/apps/ai.stepmurmur.app.svg"
cp -a "${ROOT_DIR}/assets/sounds/." "${DATA_DIR}/stepmurmur/sounds/"

sed "s|^Exec=stepmurmur %u$|Exec=${EXEC_PATH} %u|" \
  "${ROOT_DIR}/packaging/linux/ai.stepmurmur.app.desktop" \
  > "${DATA_DIR}/applications/ai.stepmurmur.app.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${DATA_DIR}/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${DATA_DIR}/icons/hicolor" || true
fi

echo "Installed desktop launcher and StepFun icon for ${EXEC_PATH}"
