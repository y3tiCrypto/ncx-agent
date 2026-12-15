#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-0.2.0}"
BINARY_PATH="${2:-target/release/ncx-agent}"
ARTIFACT_BASE="${3:-ncx-agent-linux-x86_64}"

PKG_ROOT="dist/deb-stage"
rm -rf "${PKG_ROOT}"

mkdir -p \
  "${PKG_ROOT}/DEBIAN" \
  "${PKG_ROOT}/usr/bin" \
  "${PKG_ROOT}/usr/share/applications" \
  "${PKG_ROOT}/usr/share/doc/ncx-agent"

install -m 0755 "${BINARY_PATH}" "${PKG_ROOT}/usr/bin/ncx-agent"
install -m 0644 "packaging/linux/ncx-agent.desktop" "${PKG_ROOT}/usr/share/applications/ncx-agent.desktop"
install -m 0644 README.md LICENSE docs/CHANGE_LOG.md "${PKG_ROOT}/usr/share/doc/ncx-agent/"

for sz in 32 64 128 256 512; do
  icon_dir="${PKG_ROOT}/usr/share/icons/hicolor/${sz}x${sz}/apps"
  mkdir -p "${icon_dir}"
  install -m 0644 "assets/icons/ncx-agent-${sz}.png" "${icon_dir}/ncx-agent.png"
done

cat > "${PKG_ROOT}/DEBIAN/control" <<EOF
Package: ncx-agent
Version: ${VERSION}
Section: devel
Priority: optional
Architecture: amd64
Maintainer: Y3TI <https://github.com/y3tiCrypto/ncx-agent>
Description: Pure-Rust AI Agent Harness for NuCompute Exchange (NCX)
 Antigravity-inspired native desktop AI Agent Harness supporting NCX Cloud
 and On-Premises orchestrators, live model switching, Skills, MCP servers,
 and usage telemetry.
EOF

dpkg-deb --root-owner-group --build "${PKG_ROOT}" "dist/${ARTIFACT_BASE}.deb"
(cd dist && sha256sum "${ARTIFACT_BASE}.deb" > "${ARTIFACT_BASE}.deb.sha256")
rm -rf "${PKG_ROOT}"
