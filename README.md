# My Only Notes

![My Only Notes](shots/preview.png)

**My Only Notes** adalah aplikasi catatan desktop native lintas-platform (**Linux, Windows, dan macOS**) berbasis **Rust** dengan tata letak modern ala OneNote (**Buku › Bagian › Halaman**), mode gelap & terang, enkripsi halaman dengan kata sandi, **Speech-to-Text (Whisper)**, **Gantt Chart & Timeline interaktif**, sortir impor otomatis 100% offline, editor kaya format dengan tampilan Split, sisipkan & tempel gambar, pengingat waktu, asisten **Coolby**, serta integrasi opsional **Claude AI Master Prompt**.

**Dibuat oleh Abdul Rachmat**

---

## Fitur Utama

- **Lintas-Platform Native (Linux, Windows, macOS)**: Dibangun dengan Rust (`eframe`/`egui`) yang ringan, cepat, dan siap jalan tanpa perlu runtime berat.
- **Struktur Ala OneNote**: Kelola catatan secara rapi dalam **Buku Catatan › Bagian Berwarna › Sub-Bagian › Halaman**, lengkap dengan **drag-and-drop** untuk memindahkan halaman atau bagian antar buku, serta dukungan multi-tab.
- **Tampilan Modern & Mode Gelap/Terang**: Antarmuka bersih dengan dialog modern, pencarian instan (`Ctrl+F`), dan tombol ganti Mode Gelap/Terang (`Ctrl+Shift+D`).
- **Rich Editor & Mode Split**: Tulis dengan bilah format lengkap (H1–H3, Tebal, Miring, Garis Bawah, Coret, Sorotan, Kutipan, Tabel, Kode, Tautan), tombol **Split** (editor dan hasil pratinjau langsung berdampingan), serta dukungan tampilan **HTML** kaya format.
- **Speech-to-Text (Offline & Live Streaming)**: Ubah suara menjadi teks catatan langsung di dalam aplikasi menggunakan **Whisper** (mendukung transkripsi offline maupun live streaming dengan pemilihan bahasa dan model).
- **Gantt Chart & Timeline Interaktif**: Visualisasikan jadwal dan progres tugas dalam **Gantt Chart** langsung di setiap halaman catatan maupun tampilan **Global Gantt** lintas buku/catatan.
- **Ceklis Interaktif**: Klik kotak ceklis kapan saja untuk langsung mencentang dan mencoret item, tambah tugas baru dengan sekali tekan Enter, atau hapus ceklis dengan satu klik.
- **Sisipkan & Tempel Gambar (`Ctrl+V`)**: Sisipkan gambar dari komputer atau langsung tempel gambar dari clipboard ke titik kursor dalam teks. Semua gambar disalin aman ke folder data lokal.
- **Emoji Berwarna Penuh (Offline)**: Mendukung rendering emoji berwarna dari font sistem secara offline beserta pemilih emoji lengkap dengan pencarian.
- **Pengingat Waktu (Time Reminder)**: Pasang pengingat tanggal & jam di halaman mana saja lengkap dengan notifikasi desktop native dan banner pengingat di dalam aplikasi.
- **Asisten Coolby**: Asisten catatan interaktif untuk catatan cepat & pengingat, tersedia di dalam aplikasi maupun mode melayang (*Always-on-Top*).
- **Enkripsi Kata Sandi (AES-256-GCM + PBKDF2)**: Kunci halaman sensitif dengan kata sandi. Catatan terenkripsi tidak pernah disimpan dalam bentuk teks biasa di disk.
- **Impor, Ekspor & Sortir Otomatis (100% Offline)**: Pindai berkas `.txt`, `.md`, `.html`, `.note`, atau folder catatan, lalu sortir otomatis ke bagian yang sesuai atau sarankan Buku/Bagian baru — tanpa koneksi internet sama sekali. Mendukung ekspor ke Markdown, HTML, TXT, PDF, dan DOCX.
- **Format dengan Claude AI (Opsional)**: Hubungkan ke **Claude CLI lokal** atau **Anthropic API Key** dengan pengelola **Master Prompt** (A, B, C, atau buatan sendiri). Data hanya dikirim saat Anda menekan tombol Generate.

---

## Tangkapan Layar

![Tampilan Editor My Only Notes](shots/now.png)

---

## Unduh & Pasang

Unduh paket siap pasang (**tanpa perlu Rust/Cargo**) dari halaman **[GitHub Releases](https://github.com/rachmatsumo/my-only-notes/releases)**:

- **Ubuntu / Debian (Linux)**: `my-only-notes_<versi>_amd64.deb`
  ```bash
  sudo apt install ./my-only-notes_*.deb
  ```
- **Windows (x86_64)**: `MyOnlyNotes_<versi>_windows_x86_64.exe` — langsung jalankan.
- **macOS (Apple Silicon & Intel Universal)**: `MyOnlyNotes_<versi>_macos_universal.dmg` — buka `.dmg` lalu seret **My Only Notes** ke folder **Applications**.

> **Catatan untuk pengguna macOS (Gatekeeper):**
> Karena aplikasi ini belum ditandatangani sertifikat berbayar *Apple Developer ID*, macOS dapat menampilkan peringatan *"Apple could not verify My Only Notes"*. Untuk membukanya pertama kali:
> 1. Klik **Done** (jangan *Move to Trash*), lalu buka **System Settings → Privacy & Security**, gulir ke bawah, dan klik **Open Anyway**; **atau**
> 2. Jalankan sekali di Terminal:
>    ```bash
>    xattr -cr "/Applications/My Only Notes.app"
>    ```

---

## Privasi & Lokasi Penyimpanan Data

Seluruh catatan, gambar lampiran, dan konfigurasi Anda **tidak pernah disimpan di dalam folder kode sumber**, sehingga aman saat mengunggah repositori ke GitHub:

- **Linux**: `~/.local/share/catatan-notebook/`
- **Windows**: `%LOCALAPPDATA%\catatan-notebook\`
- **macOS**: `~/Library/Application Support/catatan-notebook/`

Isi folder data:
- `notebooks.json` — catatan & buku
- `media/` — gambar terlampir
- `ai_config.json` — konfigurasi Master Prompt & API Key (izin `0600` di Unix)

---

## Cara Membangun dari Source Code

Pastikan toolchain Rust (`cargo` & `rustc`) sudah terpasang:

```bash
# 1. Jalankan langsung (Linux / Windows / macOS)
cargo run --release

# 2. Khusus Ubuntu/Linux — pasang native ke Menu Aplikasi & Dock
./install-ubuntu.sh

# 3. Khusus Ubuntu/Debian — bangun paket .deb siap pasang
./build-deb.sh
sudo apt install ./dist/my-only-notes_0.3.0_amd64.deb
```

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
