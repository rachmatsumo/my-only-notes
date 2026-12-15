#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PKG_NAME="my-only-notes"
BIN_NAME="catatan"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "${SCRIPT_DIR}/Cargo.toml" | head -n1)"
ARCH="$(dpkg --print-architecture)"

OUT_DIR="${SCRIPT_DIR}/dist"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGE_DIR}"' EXIT

echo "=== Membangun paket .deb untuk ${PKG_NAME} v${VERSION} (${ARCH}) ==="

# Pastikan binary release terbaru sudah dibangun
if [[ ! -x "${SCRIPT_DIR}/target/release/${BIN_NAME}" ]] || \
   [[ -n "$(find "${SCRIPT_DIR}/src" "${SCRIPT_DIR}/Cargo.toml" -newer "${SCRIPT_DIR}/target/release/${BIN_NAME}" 2>/dev/null)" ]]; then
    echo "Membangun aplikasi Rust (mode release)..."
    (cd "${SCRIPT_DIR}" && cargo build --release)
fi

# Buat struktur direktori paket Debian
install -d \
    "${STAGE_DIR}/DEBIAN" \
    "${STAGE_DIR}/usr/bin" \
    "${STAGE_DIR}/usr/share/applications" \
    "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps" \
    "${STAGE_DIR}/usr/share/icons/hicolor/64x64/apps" \
    "${STAGE_DIR}/usr/share/icons/hicolor/128x128/apps" \
    "${STAGE_DIR}/usr/share/icons/hicolor/256x256/apps" \
    "${STAGE_DIR}/usr/share/icons/hicolor/512x512/apps" \
    "${STAGE_DIR}/usr/share/doc/${PKG_NAME}"

# Salin binary & strip debug symbols agar ukuran paket ringkas
install -m 755 "${SCRIPT_DIR}/target/release/${BIN_NAME}" "${STAGE_DIR}/usr/bin/${BIN_NAME}"
if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "${STAGE_DIR}/usr/bin/${BIN_NAME}" || true
fi
ln -s "${BIN_NAME}" "${STAGE_DIR}/usr/bin/${PKG_NAME}"

# Salin ikon aplikasi
install -m 644 "${SCRIPT_DIR}/assets/catatan.svg" "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps/catatan.svg"
install -m 644 "${SCRIPT_DIR}/assets/icon-64.png" "${STAGE_DIR}/usr/share/icons/hicolor/64x64/apps/catatan.png"
install -m 644 "${SCRIPT_DIR}/assets/icon-128.png" "${STAGE_DIR}/usr/share/icons/hicolor/128x128/apps/catatan.png"
install -m 644 "${SCRIPT_DIR}/assets/icon-256.png" "${STAGE_DIR}/usr/share/icons/hicolor/256x256/apps/catatan.png"
install -m 644 "${SCRIPT_DIR}/assets/icon-512.png" "${STAGE_DIR}/usr/share/icons/hicolor/512x512/apps/catatan.png"

# Salin desktop entry
sed "s|^Exec=.*|Exec=/usr/bin/${BIN_NAME}|" "${SCRIPT_DIR}/catatan.desktop" \
    > "${STAGE_DIR}/usr/share/applications/catatan.desktop"
chmod 644 "${STAGE_DIR}/usr/share/applications/catatan.desktop"

# Salin dokumentasi singkat
install -m 644 "${SCRIPT_DIR}/README.md" "${STAGE_DIR}/usr/share/doc/${PKG_NAME}/README.md"

# Hitung Installed-Size (dalam KiB)
INSTALLED_SIZE="$(du -sk "${STAGE_DIR}/usr" | awk '{print $1}')"

# Buat DEBIAN/control
cat > "${STAGE_DIR}/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: editors
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Depends: libc6, libgcc-s1, libgl1
Recommends: libnotify-bin, xdg-utils
Maintainer: Abdul Rachmat <abdul-rachmat@users.noreply.github.com>
Homepage: https://github.com/rachmatsumo/my-only-notes
Description: My Only Notes — Aplikasi catatan desktop modern ala OneNote
 Aplikasi catatan desktop native berbasis Rust untuk Ubuntu / Linux dengan
 tata letak Buku > Bagian > Halaman, mode gelap & terang, enkripsi halaman
 AES-256-GCM dengan kata sandi, sortir impor otomatis 100% offline, editor
 kaya format dengan mode Split, sisipkan & tempel gambar, pengingat waktu,
 serta integrasi opsional Claude AI.
EOF
chmod 644 "${STAGE_DIR}/DEBIAN/control"

# Buat DEBIAN/postinst
cat > "${STAGE_DIR}/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
EOF
chmod 755 "${STAGE_DIR}/DEBIAN/postinst"

# Buat DEBIAN/postrm
cat > "${STAGE_DIR}/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
EOF
chmod 755 "${STAGE_DIR}/DEBIAN/postrm"

mkdir -p "${OUT_DIR}"
find "${STAGE_DIR}" -type d -exec chmod 755 {} +
DEB_PATH="${OUT_DIR}/${PKG_NAME}_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "${STAGE_DIR}" "${DEB_PATH}"

echo ""
echo "Selesai! Paket .deb berhasil dibuat:"
echo "  ${DEB_PATH}"
echo ""
echo "Cara memasang:"
echo "  sudo apt install ./dist/${PKG_NAME}_${VERSION}_${ARCH}.deb"
