# My Only Notes

**My Only Notes** adalah aplikasi catatan desktop native berbasis **Rust** untuk **Ubuntu / Linux** dengan tata letak modern ala OneNote (**Buku › Bagian › Halaman**), mode gelap & terang, enkripsi halaman dengan kata sandi, sortir impor otomatis 100% offline, editor kaya format dengan tampilan Split, sisipkan & tempel gambar, pengingat waktu, serta integrasi opsional **Claude AI Master Prompt**.

**Dibuat oleh Abdul Rachmat**

---

## Pratinjau Aplikasi

![Pratinjau My Only Notes](shots/now.png)

---

## Fitur Utama

- **Struktur Ala OneNote**: Kelola catatan secara rapi dalam **Buku Catatan › Bagian Berwarna › Halaman**, lengkap dengan **drag-and-drop** untuk memindahkan halaman atau bagian antar buku.
- **Tampilan Modern & Mode Gelap/Terang**: Antarmuka bersih berbasis Rust (`eframe`/`egui`) dengan dialog modern, pencarian instan (`Ctrl+F`), dan tombol ganti Mode Gelap/Terang (`Ctrl+Shift+D`).
- **Rich Editor & Mode Split**: Tulis dengan bilah format lengkap (H1–H3, Tebal, Miring, Garis Bawah, Coret, Sorotan, Kutipan, Tabel, Kode, Tautan), tombol **Split** (editor dan hasil pratinjau langsung berdampingan), serta dukungan tampilan **HTML** kaya format.
- **Ceklis Interaktif**: Klik kotak ceklis kapan saja untuk langsung mencentang dan mencoret item, tambah tugas baru dengan sekali tekan Enter, atau hapus ceklis dengan satu klik.
- **Sisipkan & Tempel Gambar (`Ctrl+V`)**: Sisipkan gambar dari komputer atau langsung tempel gambar dari clipboard ke titik kursor dalam teks. Semua gambar disalin aman ke folder data sistem.
- **Emoji Berwarna Penuh (Offline)**: Mendukung rendering emoji berwarna asli dari font sistem Ubuntu secara offline beserta pemilih emoji lengkap dengan pencarian.
- **Pengingat Waktu (Time Reminder)**: Pasang pengingat tanggal & jam di halaman mana saja lengkap dengan notifikasi desktop native Ubuntu (`notify-send`) dan banner pengingat di dalam aplikasi.
- **Enkripsi Kata Sandi (AES-256-GCM + PBKDF2)**: Kunci halaman sensitif dengan kata sandi. Catatan terenkripsi tidak pernah disimpan dalam bentuk teks biasa di disk.
- **Impor & Sortir Otomatis (100% Offline)**: Pindai berkas `.txt`, `.md`, `.html`, `.note`, atau folder catatan di Ubuntu, lalu sortir otomatis ke bagian yang sesuai atau sarankan Buku/Bagian baru — tanpa koneksi internet sama sekali.
- **Format dengan Claude AI (Opsional)**: Hubungkan ke **Claude CLI lokal** atau **Anthropic API Key** dengan pengelola **Master Prompt** (A, B, C, atau buatan sendiri). Data hanya dikirim saat Anda menekan tombol Generate.
- **Integrasi Native Ubuntu**: Dilengkapi ikon khusus (SVG & PNG) serta pemasangan satu klik ke menu aplikasi & Dock Ubuntu.

---

## Privasi & Lokasi Penyimpanan Data

Seluruh catatan, gambar lampiran, dan konfigurasi Anda **tidak pernah disimpan di dalam folder kode sumber**, sehingga aman saat mengunggah repositori ke GitHub:

- Catatan & buku: `~/.local/share/catatan-notebook/notebooks.json`
- Gambar terlampir: `~/.local/share/catatan-notebook/media/`
- Konfigurasi Master Prompt & API Key (izin `0600`): `~/.local/share/catatan-notebook/ai_config.json`

---

## Unduh & Pasang

Unduh paket siap pasang (tanpa perlu Rust/Cargo) dari halaman **[GitHub Releases](https://github.com/rachmatsumo/my-only-notes/releases)**:
- **Ubuntu / Debian**: `my-only-notes_<versi>_amd64.deb` → `sudo apt install ./my-only-notes_*.deb`
- **Windows**: `MyOnlyNotes_<versi>_windows_x86_64.exe` → langsung jalankan
- **macOS (Apple Silicon & Intel)**: `MyOnlyNotes_<versi>_macos_universal.dmg` → seret ke *Applications*

---

## Cara Membangun dari Source Code (Ubuntu)

Pastikan toolchain Rust (`cargo` & `rustc`) sudah terpasang di Ubuntu Anda:

```bash
# 1. Jalankan langsung
cargo run --release

# 2. Atau pasang secara native ke Menu Aplikasi & Dock Ubuntu
./install-ubuntu.sh

# 3. Atau bangun paket .deb siap pasang
./build-deb.sh
sudo apt install ./dist/my-only-notes_0.3.0_amd64.deb
```

Anda juga bisa memasang atau memperbarui pintasan Dock kapan saja langsung dari dalam aplikasi lewat tombol **Pasang ke Menu Ubuntu** di pojok kiri bawah.

---

## Pintasan Keyboard

| Pintasan | Fungsi |
|---|---|
| `Ctrl + N` | Buat halaman baru |
| `Ctrl + S` | Simpan catatan sekarang |
| `Ctrl + F` | Fokus ke pencarian cepat |
| `Ctrl + L` | Kunci / kunci kembali halaman aktif |
| `Ctrl + V` | Tempel teks atau gambar langsung dari clipboard |
| `Ctrl + Shift + D` | Ganti Mode Gelap / Mode Terang |

---

## Pembuat

Dibuat oleh **Abdul Rachmat**.
