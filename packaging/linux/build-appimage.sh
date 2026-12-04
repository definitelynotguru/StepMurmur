#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "${ROOT_DIR}/Cargo.toml" | head -n 1)}"
ARCH="${ARCH:-$(uname -m)}"
BINARY_PATH="${1:-}"

if [[ -z "${BINARY_PATH}" ]]; then
  echo "Building stepmurmur release binary..."
  (cd "${ROOT_DIR}" && cargo build --release --bin stepmurmur)
  BINARY_PATH="${ROOT_DIR}/target/release/stepmurmur"
fi

if [[ ! -x "${BINARY_PATH}" ]]; then
  echo "error: binary not found or not executable: ${BINARY_PATH}" >&2
  exit 1
fi

APPDIR="${ROOT_DIR}/AppDir"
DIST_DIR="${ROOT_DIR}/dist"
rm -rf "${APPDIR}"
mkdir -p \
  "${APPDIR}/usr/bin" \
  "${APPDIR}/usr/share/applications" \
  "${APPDIR}/usr/share/icons/hicolor/512x512/apps" \
  "${APPDIR}/usr/share/icons/hicolor/scalable/apps" \
  "${APPDIR}/usr/share/stepmurmur/sounds" \
  "${DIST_DIR}"

install -m 0755 "${BINARY_PATH}" "${APPDIR}/usr/bin/stepmurmur"
install -m 0755 "${ROOT_DIR}/packaging/linux/AppRun" "${APPDIR}/AppRun"
install -m 0644 "${ROOT_DIR}/packaging/linux/ai.stepmurmur.app.desktop" "${APPDIR}/ai.stepmurmur.app.desktop"
install -m 0644 "${ROOT_DIR}/packaging/linux/ai.stepmurmur.app.desktop" "${APPDIR}/usr/share/applications/ai.stepmurmur.app.desktop"
install -m 0644 "${ROOT_DIR}/assets/brand/stepmurmur-icon.png" "${APPDIR}/ai.stepmurmur.app.png"
install -m 0644 "${ROOT_DIR}/assets/brand/stepmurmur-icon.png" "${APPDIR}/.DirIcon"
install -m 0644 "${ROOT_DIR}/assets/brand/stepmurmur-icon.png" "${APPDIR}/usr/share/icons/hicolor/512x512/apps/ai.stepmurmur.app.png"
install -m 0644 "${ROOT_DIR}/assets/brand/stepmurmur-icon.svg" "${APPDIR}/usr/share/icons/hicolor/scalable/apps/ai.stepmurmur.app.svg"
cp -a "${ROOT_DIR}/assets/sounds/." "${APPDIR}/usr/share/stepmurmur/sounds/"

if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "${APPDIR}/ai.stepmurmur.app.desktop"
fi

APPIMAGETOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [[ -z "${APPIMAGETOOL}" ]]; then
  echo "error: appimagetool not found in PATH. Install appimagetool or set APPIMAGETOOL=/path/to/appimagetool." >&2
  exit 1
fi

OUT_FILE="${DIST_DIR}/StepMurmur-${VERSION}-${ARCH}.AppImage"
ARCH="${ARCH}" APPIMAGE_EXTRACT_AND_RUN=1 "${APPIMAGETOOL}" --no-appstream "${APPDIR}" "${OUT_FILE}"
chmod +x "${OUT_FILE}"

(cd "${DIST_DIR}" && sha256sum "$(basename "${OUT_FILE}")" > "$(basename "${OUT_FILE}").sha256")

echo "Built ${OUT_FILE}"
ls -lh "${OUT_FILE}" "${OUT_FILE}.sha256"
