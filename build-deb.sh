#!/bin/sh
set -eu
umask 022

cd "$(dirname "$0")"
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
chmod 755 "$stage"

app_id=ar.taller3d.Presupuestos
install -Dm644 packaging/control "$stage/DEBIAN/control"
install -Dm755 packaging/taller-3d "$stage/usr/bin/taller-3d"
install -Dm644 "packaging/$app_id.desktop" "$stage/usr/share/applications/$app_id.desktop"
install -Dm644 "packaging/$app_id.png" "$stage/usr/share/icons/hicolor/128x128/apps/$app_id.png"
install -d "$stage/usr/lib/taller-3d"
install -m 644 src/app.py src/core.py src/quote_pdf.py src/style.css "$stage/usr/lib/taller-3d/"

version=$(sed -n 's/^Version: //p' packaging/control)
mkdir -p dist
dpkg-deb --root-owner-group --build "$stage" "dist/localprintcalc_${version}_all.deb"
