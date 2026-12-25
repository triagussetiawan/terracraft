# TerraCraft × Gemini Production Workflow Handoff

Dokumen ini berisi spesifikasi teknis yang dibutuhkan Gemini untuk:
1. Menghasilkan paket `.zip` siap-edit untuk TerraCraft desktop (`project.json` + aset + audio).
2. Merender MP4 final yang 100% identik dengan preview TerraCraft memakai binary CLI Linux `terracraft-render` (Rust, tanpa GPU).

---

## 1. Struktur Paket `.zip`

Bungkus semua file dengan **path relatif forward-slash (`/`)** dari root `.zip`:

```text
episode_01.zip
├── project.json          # Skema TerraCraft (lihat sample_project.json)
├── assets/               # Ikon PNG, gambar callout/overlay, background, watermark
│   ├── icon_ship.png
│   ├── card_thumb.png
│   └── logo.png
├── cache/
│   └── flags/            # Bendera ISO alpha-2 huruf kecil (opsional, auto-fetch jika online)
│       └── id.png
└── audio/                # File audio VO, BGM, SFX (WAJIB wav / mp3 / ogg)
    ├── vo_main.wav
    ├── bgm_loop.mp3
    └── sfx_whoosh.wav
```

> **Penting:** Saat pengguna mengekstrak `.zip` dan membuka `project.json` di TerraCraft desktop, semua path relatif (`audio/...`, `assets/...`) otomatis di-resolve terhadap folder `project.json` sehingga VO dan gambar langsung tampil & berbunyi saat dicek sinkronisasinya.

---

## 2. Format `audio_tracks` di `project.json`

TerraCraft menyimpan audio di root field `audio_tracks` (array). Format audio yang didukung engine `tc-audio` (`symphonia` + `hound`) adalah **`wav`, `mp3`, dan `ogg`** (jangan pakai `m4a`/`aac`).

```json
"audio_tracks": [
  {
    "id": "vo-1",
    "name": "Voiceover Utama",
    "role": "voiceover",
    "path": "audio/vo_main.wav",
    "start_s": 0.0,
    "volume": 1.0,
    "fade_in_s": 0.0,
    "fade_out_s": 0.0
  },
  {
    "id": "bgm-1",
    "name": "BGM Cinematic",
    "role": "bgm",
    "path": "audio/bgm_loop.mp3",
    "start_s": 0.0,
    "volume": 0.18,
    "fade_in_s": 0.8,
    "fade_out_s": 1.5
  },
  {
    "id": "sfx-1",
    "name": "Whoosh Transisi",
    "role": "sfx",
    "path": "audio/sfx_whoosh.wav",
    "start_s": 2.5,
    "volume": 0.75,
    "fade_in_s": 0.0,
    "fade_out_s": 0.0
  }
]
```

| Field | Tipe | Keterangan |
|---|---|---|
| `id` | `string` | ID unik track |
| `name` | `string` | Nama tampil di timeline TerraCraft |
| `role` | `"voiceover" \| "bgm" \| "sfx"` | Kategori track |
| `path` | `string` | Path relatif dengan `/` (mis. `"audio/vo_main.wav"`) |
| `start_s` | `number` | Waktu mulai global dalam detik (`>= 0.0`) |
| `volume` | `number` | Gain linear (`0.0` – `2.0`, default `1.0`) |
| `fade_in_s` | `number` | Durasi fade-in dalam detik (opsional, default `0.0`) |
| `fade_out_s` | `number` | Durasi fade-out dalam detik (opsional, default `0.0`) |

---

## 3. Skema Lengkap & 19 Tools MCP

Dua file pendamping di folder ini menjadi sumber kebenaran penuh:
- [`sample_project.json`](./sample_project.json) — contoh lengkap `project.json` (9:16 portrait, `camera_keyframes`, `route`, `image` dengan `path_layer_id`, `callout`, `overlay2d`, `audio_tracks`, `subtitles`).
- [`mcp_tools_schema.json`](./mcp_tools_schema.json) — dump resmi `tools/list` dari 19 tools MCP TerraCraft beserta seluruh parameter, enum, preset, animasi, dan skema JSON-nya.

---

## 4. Render MP4 Final dengan Binary Linux `terracraft-render`

Binary Linux x86_64 di-build otomatis lewat GitHub Actions (`.github/workflows/release-render.yml`) sebagai asset `terracraft-render-linux-x86_64`.

### Persyaratan runtime Linux
- `ffmpeg` tersedia di `PATH` (untuk encoding H.264 + muxing audio mix).
- Font untuk teks/callout/subtitle (`sans`, `serif`, `condensed`, `mono`) sudah **dibundel langsung di dalam binary** (tidak butuh font OS, kecuali aset SVG kustom berisi elemen `<text>`).
- Akses internet untuk unduh tile peta (kecuali semua tile sudah dibundel di `cache/tiles/` dan dijalankan dengan `--offline`).
- Catatan preview desktop offline: pada TerraCraft desktop, `flag_code` mengambil cache bendera dari `<working_dir>/cache/flags/` (saat online bendera otomatis diunduh); sedangkan saat render CLI dengan `terracraft-render --cache-dir /tmp/tc_work/cache`, folder `cache/flags/` di dalam `.zip` langsung dipakai.

### Perintah Render
```bash
chmod +x ./terracraft-render-linux-x86_64

# Ekstrak bundle revisi dari pengguna
unzip -o revised_bundle.zip -d /tmp/tc_work

# Render MP4 final (video + audio mix VO/BGM/SFX + subtitle)
./terracraft-render-linux-x86_64 \
  --project /tmp/tc_work/project.json \
  --output /tmp/tc_work/final.mp4 \
  --crf 18 \
  --cache-dir /tmp/tc_work/cache
```

Flag yang didukung:
- `--project <path>` (wajib): path ke `project.json`
- `--output <path>` (wajib): path output `.mp4`
- `--crf <0..51>` (opsional, default `18`): kualitas H.264 (lebih kecil = lebih tajam)
- `--cache-dir <path>` (opsional, default `<folder_project>/cache`): folder cache `tiles/` dan `flags/`
- `--offline` (opsional): hanya pakai tile dari cache lokal tanpa request internet
- `--version`: tampilkan versi binary
