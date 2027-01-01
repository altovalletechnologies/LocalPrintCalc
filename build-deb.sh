#!/bin/sh
set -eu
umask 022

cd "$(dirname "$0")"
cargo build --locked --release
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
chmod 755 "$stage"

app_id=ar.taller3d.Presupuestos
arch=$(dpkg --print-architecture)
install -d "$stage/DEBIAN"
sed "s/^Architecture: .*/Architecture: $arch/" packaging/control > "$stage/DEBIAN/control"
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/localprintcalc" "$stage/usr/bin/localprintcalc"
ln -s localprintcalc "$stage/usr/bin/taller-3d"
install -Dm644 "packaging/$app_id.desktop" "$stage/usr/share/applications/$app_id.desktop"
install -Dm644 "packaging/$app_id.png" "$stage/usr/share/icons/hicolor/128x128/apps/$app_id.png"

version=$(sed -n 's/^Version: //p' packaging/control)
mkdir -p dist
dpkg-deb -Zxz --root-owner-group --build "$stage" "dist/localprintcalc_${version}_${arch}.deb"
