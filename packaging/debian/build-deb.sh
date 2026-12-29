#!/usr/bin/env bash
set -euo pipefail

PKG_DIR="target/deb-pkg"
rm -rf "$PKG_DIR"
mkdir -p "$PKG_DIR/DEBIAN"
mkdir -p "$PKG_DIR/usr/bin"
mkdir -p "$PKG_DIR/usr/share/applications"
mkdir -p "$PKG_DIR/usr/share/icons/hicolor/scalable/apps"
mkdir -p "$PKG_DIR/usr/share/metainfo"

cargo build --release --jobs 2
cp target/release/nova-files "$PKG_DIR/usr/bin/"
cp data/io.github.novafiles.NovaFiles.desktop "$PKG_DIR/usr/share/applications/"
cp data/io.github.novafiles.NovaFiles.svg "$PKG_DIR/usr/share/icons/hicolor/scalable/apps/"
cp data/io.github.novafiles.NovaFiles.metainfo.xml "$PKG_DIR/usr/share/metainfo/"
cp packaging/debian/control "$PKG_DIR/DEBIAN/control"

dpkg-deb --build "$PKG_DIR" target/nova-files_0.1.0_amd64.deb
echo "Built target/nova-files_0.1.0_amd64.deb"
