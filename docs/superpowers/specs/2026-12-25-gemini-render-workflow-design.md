# Desain: Workflow Integrasi TerraCraft + Gemini (Render Rust Linux)

**Tanggal:** 2026-12-25  
**Status:** Menunggu persetujuan

## 1. Tujuan & Latar Belakang

Pengguna sudah memiliki ekosistem produksi video di Gemini (generate VO, skrip, aset, thumbnail, metadata YouTube, hingga upload otomatis ke Google Drive). Sebelumnya Gemini merender video memakai skrip Python sehingga hasilnya berbeda dari preview TerraCraft (relief 3D, transisi globe ↔ mercator, glow, font, layout callout/subtitle).

Workflow target:
1. Gemini membuat paket `.zip` berisi `project.json` (sinkron dengan timestamp VO), `assets/`, `cache/flags/`, dan `audio/` (VO, BGM, SFX).
2. Pengguna mengekstrak `.zip`, membuka `project.json` di TerraCraft desktop untuk review & revisi, lalu mengekspor kembali menjadi `.zip`.
3. Gemini merender MP4 final langsung di sandbox online-nya memakai binary CLI Linux `terracraft-render` (Rust, tanpa GPU), lalu menjalankan tahap akhir (thumbnail, metadata, upload Drive).

## 2. Goals, Non-Goals, Anti-Goals

- **Goals:**
  - TerraCraft desktop bisa langsung memutar audio dan menampilkan aset dengan path relatif (`audio/...`, `assets/...`) saat membuka `project.json` hasil ekstrak `.zip` dari Gemini.
  - Binary Linux x86_64 `terracraft-render` selalu tersedia dan ter-update otomatis lewat GitHub Actions Releases setiap kali ada rilis/update kode.
  - Gemini mendapatkan paket referensi lengkap dan akurat (`project.json` template dengan `audio_tracks`, dump skema 19 tools MCP, serta panduan struktur `.zip` & perintah CLI `terracraft-render`).
- **Non-Goals:**
  - Mengubah atau memindahkan alur Google Drive / thumbnail / metadata yang sudah berjalan di Gemini.
  - Mengandalkan Google Colab sebagai langkah render.
  - Menambahkan fitur buka `.zip` langsung tanpa ekstrak di TerraCraft GUI (ekstrak manual + buka `project.json` sudah cukup untuk tahap ini).
- **Anti-Goals:**
  - Merusak portabilitas `project.json` (mengubah path relatif di file project menjadi path absolut Windows `D:\...` secara permanen saat dibuka).
  - Menyuruh pengguna memelihara dua toolchain Rust (Windows + WSL) secara manual.

## 3. Batasan Teknis

- **Format audio engine:** `tc-audio` menggunakan `symphonia` + `hound` yang mendukung `wav`, `mp3`, dan `ogg` (bukan `m4a`/`aac`). Gemini harus menyimpan VO/BGM/SFX dalam format tersebut.
- **Dependensi runtime Linux:** `terracraft-render` tidak memerlukan GPU maupun library sistem audio/OpenSSL, tetapi tetap memanggil `ffmpeg` (untuk muxing/encoding MP4) dan mengakses internet untuk tile peta (sandbox Gemini online dan sudah memiliki `ffmpeg`).
- **Kompatibilitas binary Linux:** Binary ditargetkan untuk Linux x86_64 yang portabel (prioritas static `x86_64-unknown-linux-musl`; jika ada crate seperti `wgpu` yang tidak kompatibel dengan `musl`, fallback ke build `ubuntu-22.04` glibc standar).

## 4. Pendekatan yang Dipertimbangkan

- **Pendekatan A — GitHub Actions Auto-Build + GitHub Releases (Dipilih):**  
  Workflow GitHub Actions otomatis meng-compile `terracraft-render` untuk Linux x86_64 dan mengunggahnya ke GitHub Release (`latest` / tag). Gemini cukup unduh dari URL rilis (atau pengguna unduh 1 file lalu taruh di Google Drive jika repo privat).  
  *Trade-off:* Butuh push ke GitHub dan tunggu ~3–5 menit, tetapi nol maintenance lokal dan binary selalu sinkron dengan kode TerraCraft terbaru.
- **Pendekatan B — Build Lokal via WSL → Upload Manual ke Google Drive (Ditolak):**  
  Compile binary di WSL lokal lalu upload manual ke Drive setiap ada perubahan.  
  *Trade-off:* Cepat untuk sekali pakai, tetapi merepotkan untuk jangka panjang karena harus merawat toolchain WSL dan upload manual berulang.

## 5. Rincian Deliverable

### A. Perbaikan Resolusi Path Relatif di TerraCraft GUI (`tc-app`)
- Saat `project.json` dibuka dari disk (`self.project_path` terisi), simpan direktori induknya sebagai `asset_base_dir`.
- Perbarui pemutaran audio preview (`PreviewAudio::play_from` di `crates/tc-app/src/audio_play.rs` dan titik panggilnya di `app.rs` / `timeline.rs`) agar me-resolve path relatif memakai `resolve_asset_path` sebelum membuka file audio.
- Perbarui preview visual di `tc-app` (saat merender scene/background/post_fx lewat `SceneRenderer`) agar path relatif (`assets/...`, `cache/flags/...`, dll.) di-resolve terhadap `asset_base_dir` tanpa memutasi path relatif asli di `self.project` sehingga project tetap portabel saat disimpan atau diekspor ulang.
- Tambahkan unit test untuk memastikan path relatif (`audio/vo.wav`, `assets/icon.png`) ter-resolve terhadap folder `project.json`.

### B. GitHub Actions Workflow untuk Linux `terracraft-render`
- Tambahkan `.github/workflows/release-render.yml` yang dapat dijalankan lewat `workflow_dispatch` (manual klik di GitHub) maupun saat push tag `v*`.
- Build binary `cargo build --release -p tc-export --bin terracraft-render` untuk Linux x86_64, verifikasi `--version`, dan unggah sebagai artifact + GitHub Release asset bernama `terracraft-render-linux-x86_64`.

### C. Paket Referensi Siap-Kirim untuk Gemini
- Buat folder `docs/gemini-workflow/` berisi:
  1. `sample_project.json` — contoh valid `project.json` lengkap dengan `audio_tracks` (`voiceover`, `bgm`, `sfx`), `scenes`, `layers`, `subtitles`, dan path relatif `audio/...` & `assets/...`.
  2. `mcp_tools_schema.json` — dump JSON resmi dari daftar 19 tools MCP (`tools/list`) yang diambil langsung dari definisi `tc-mcp`.
  3. `GEMINI_HANDOFF.md` — ringkasan singkat siap copy-paste untuk Gemini: struktur `.zip`, format audio yang didukung (`wav`/`mp3`/`ogg`), dan perintah CLI `terracraft-render --project ... --output ... --crf 18 --cache-dir ...`.

## 6. Yang Diserahkan ke Implementer

- Memastikan apakah target `x86_64-unknown-linux-musl` bisa compile bersih bersama `tc-render`/`wgpu`, atau menggunakan `ubuntu-22.04` (`x86_64-unknown-linux-gnu`) bila `musl` terkendala.
- Detail penempatan helper resolusi path di `tc-app` / `tc-render` agar tidak ada duplikasi logika dengan `tc-export::mp4::resolve_project_assets`.
