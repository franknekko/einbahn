#!/bin/bash
# Packs dist/Einbahn.app into dist/Einbahn-<version>.dmg. Run build.sh first.
set -euo pipefail
cd "$(dirname "$0")/../dist"
V=$(plutil -extract CFBundleShortVersionString raw Einbahn.app/Contents/Info.plist)
T=$(mktemp -d); cp -R Einbahn.app "$T/"; ln -s /Applications "$T/Applications"
hdiutil create -volname Einbahn -srcfolder "$T" -fs HFS+ -format UDZO -ov "Einbahn-$V.dmg"
rm -rf "$T"; echo "Done: $PWD/Einbahn-$V.dmg"
