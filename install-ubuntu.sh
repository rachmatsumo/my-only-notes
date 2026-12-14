#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_BASE="${HOME}/.local/share/icons/hicolor"

echo "=== Memasang My Only Notes secara native di Ubuntu ==="

if [[ ! -x "${SCRIPT_DIR}/target/release/catatan" ]]; then
    echo "Membangun aplikasi Rust (mode release)..."
    (cd "${SCRIPT_DIR}" && cargo build --release)
fi

mkdir -p "${BIN_DIR}" "${APP_DIR}" \
    "${ICON_BASE}/scalable/apps" \
    "${ICON_BASE}/64x64/apps" \
    "${ICON_BASE}/128x128/apps" \
    "${ICON_BASE}/256x256/apps" \
    "${ICON_BASE}/512x512/apps"

install -m 755 "${SCRIPT_DIR}/target/release/catatan" "${BIN_DIR}/catatan"
install -m 644 "${SCRIPT_DIR}/assets/catatan.svg" "${ICON_BASE}/scalable/apps/catatan.svg"
install -m 644 "${SCRIPT_DIR}/assets/icon-64.png" "${ICON_BASE}/64x64/apps/catatan.png"
install -m 644 "${SCRIPT_DIR}/assets/icon-128.png" "${ICON_BASE}/128x128/apps/catatan.png"
install -m 644 "${SCRIPT_DIR}/assets/icon-256.png" "${ICON_BASE}/256x256/apps/catatan.png"
install -m 644 "${SCRIPT_DIR}/assets/icon-512.png" "${ICON_BASE}/512x512/apps/catatan.png"

sed "s|^Exec=.*|Exec=${BIN_DIR}/catatan|" "${SCRIPT_DIR}/catatan.desktop" > "${APP_DIR}/catatan.desktop"
chmod 644 "${APP_DIR}/catatan.desktop"

command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "${APP_DIR}" || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "${ICON_BASE}" || true

echo "Selesai! 'My Only Notes' sekarang muncul di menu aplikasi Ubuntu Anda."
