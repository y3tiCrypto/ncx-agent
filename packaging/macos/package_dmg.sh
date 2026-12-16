#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-1.4.5}"
BINARY_PATH="${2:-target/release/ncx-agent}"
ARTIFACT_BASE="${3:-ncx-agent-macos-aarch64}"

STAGE_DIR="dist/dmg-stage"
APP_BUNDLE="${STAGE_DIR}/NCX-Agent.app"

rm -rf "${STAGE_DIR}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"

cp "${BINARY_PATH}" "${APP_BUNDLE}/Contents/MacOS/ncx-agent"
chmod +x "${APP_BUNDLE}/Contents/MacOS/ncx-agent"
cp "assets/icons/ncx-agent.icns" "${APP_BUNDLE}/Contents/Resources/ncx-agent.icns"
sed "s/__VERSION__/${VERSION}/g" "packaging/macos/Info.plist" > "${APP_BUNDLE}/Contents/Info.plist"

ln -s /Applications "${STAGE_DIR}/Applications"
cp README.md LICENSE docs/CHANGE_LOG.md "${STAGE_DIR}/"

hdiutil create \
  -volname "NCX-Agent v${VERSION}" \
  -srcfolder "${STAGE_DIR}" \
  -ov \
  -format UDZO \
  "dist/${ARTIFACT_BASE}.dmg"

(cd dist && shasum -a 256 "${ARTIFACT_BASE}.dmg" > "${ARTIFACT_BASE}.dmg.sha256")
rm -rf "${STAGE_DIR}"
