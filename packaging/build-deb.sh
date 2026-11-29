#!/bin/sh
# Build a sysmon .deb that compiles the Rust source at install time.
# Output: pkg/sysmon_<version>_<arch>.deb
set -e

cd "$(dirname "$0")/.."   # repository root

VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
ARCH=$(dpkg --print-architecture 2>/dev/null || echo amd64)
PKG="sysmon_${VERSION}_${ARCH}"
STAGE="pkg/${PKG}"

echo "==> vendoring dependencies (for offline install build)"
cargo vendor vendor >/dev/null

echo "==> writing vendored cargo config"
mkdir -p .cargo
cat > .cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
EOF

echo "==> staging source into ${STAGE}"
rm -rf pkg
mkdir -p "${STAGE}/DEBIAN" "${STAGE}/usr/src/sysmon"
cp -a src Cargo.toml Cargo.lock README.md "${STAGE}/usr/src/sysmon/"
cp -a .cargo "${STAGE}/usr/src/sysmon/"
cp -a vendor "${STAGE}/usr/src/sysmon/"

echo "==> writing control + maintainer scripts"
sed "s/^Version: .*/Version: ${VERSION}/" packaging/control > "${STAGE}/DEBIAN/control"
cp packaging/postinst packaging/postrm "${STAGE}/DEBIAN/"
chmod 0755 "${STAGE}/DEBIAN/postinst" "${STAGE}/DEBIAN/postrm"

echo "==> building deb"
dpkg-deb --build --root-owner-group -Zxz "${STAGE}" "pkg/${PKG}.deb"

echo "==> done: pkg/${PKG}.deb"
ls -lh "pkg/${PKG}.deb"
