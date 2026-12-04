#!/usr/bin/env bash
# Builds .deb (Ubuntu/Debian/Kali) and portable .AppImage on an Ubuntu 22.04+ Linux host.
set -euo pipefail

echo "=== ThadayamDesk Linux Packaging Script (WebKitGTK 4.1) ==="
for cmd in node pnpm rustc cargo; do
  command -v "$cmd" >/dev/null 2>&1 || { echo "Missing required command: $cmd"; exit 1; }
done

pnpm install --frozen-lockfile
pnpm lint
pnpm test
pnpm build
pnpm tauri build --bundles deb,appimage

echo "=== Generated Linux Bundles ==="
ls -lh src-tauri/target/release/bundle/deb/*.deb src-tauri/target/release/bundle/appimage/*.AppImage
