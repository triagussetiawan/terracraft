# PRD — Map Animation Studio Standalone (Nama Kerja: `TerraCraft`)

> **Status:** Draft v1.0 (hasil sesi *grill-me*)  
> **Target Platform:** Windows 10/11 (x64)  
> **Hardware Target Utama:** AMD Ryzen 5 5600G · 16 GB RAM · iGPU (Radeon Vega 7)  
> **Fokus Produk:** Software desktop *standalone* berbasis **Rust** yang ringan untuk membuat video animasi peta sejarah & geografi (gaya GEOlayers) tanpa Adobe After Effects.

---

## 1. Latar Belakang & Visi Produk

Membuat video animasi peta di **After Effects + GEOlayers 3** terasa sangat berat pada PC kelas menengah dengan iGPU (`Ryzen 5 5600G, 16 GB RAM`). Padahal mayoritas fitur compositing & VFX umum di After Effects tidak pernah dipakai untuk konten sejarah/geografi.

**Visi:** Membangun aplikasi desktop *native* yang **jauh lebih ringan**, **stabil**, dan **terfokus** — mempertahankan fitur inti yang membuat GEOlayers terasa enak (gerak kamera bebas, search lokasi, batas wilayah, rute animasi, anchor 3D, keyframe halus) sambil memangkas beban video editor/compositor umum yang tidak diperlukan.

**Konvensi penandaan dalam dokumen ini:**
- **(Keputusan User)** — dipilih langsung oleh user dalam sesi *grill-me*.
- **(Rekomendasi Default)** — ditentukan sebagai standar terbaik untuk item yang diserahkan/belum diketahui user.

---

## 2. Profil Pengguna, Konten & Output

| Aspek | Spesifikasi | Status |
|---|---|---|
| **Pengguna** | Pemakaian pribadi (solo creator) | Keputusan User |
| **Jenis konten** | Video sejarah & geografi (*map animation*), baik pendek maupun panjang | Keputusan User |
| **Rasio & FPS** | `9:16` (`1080×1920`), `16:9` (`1920×1080`), **`30 fps`** | Keputusan User |
| **Durasi Short** | 40 – 70 detik | Keputusan User |
| **Durasi Long** | 7 – 13 menit (disusun dari beberapa *scene*) | Keputusan User |
| **Struktur project** | Mendukung **multi-scene** dalam 1 project | Keputusan User |
| **Tema UI** | **Mode gelap** (*dark mode*), tata letak bersih & responsif | Keputusan User |
| **Format export utama** | **MP4 (H.264)**, hasil tajam | Keputusan User |
| **Otomasi / AI** | Format project **JSON terbuka** + bisa export paket render untuk **Google Colab / AI** | Keputusan User |
| **Headless CLI lokal** | Tidak menjadi prioritas di UI lokal | Keputusan User |
| **Target pengalaman** | *Lightweight*, jauh lebih enteng daripada AE + GEOlayers | Keputusan User |

---

## 3. Catatan Realitas Teknis & Peringatan Penting

Bagian ini sengaja ditulis jujur agar spesifikasi tetap realistis di atas hardware **Ryzen 5 5600G + iGPU** dan **100% open-source**:

1. **Pre-download "semua tile dunia dalam 4K" tidak realistis secara fisik.**
   - Citra satelit seluruh bumi di zoom detail (z18–z20) berukuran **puluhan hingga ratusan terabyte**, dan server tile gratis melarang *bulk scraping* massal.
   - **Solusi PRD:** **Smart Offline Tile Cache** — pengguna bisa men-download penuh satu **area pilihan / sepanjang koridor keyframe kamera** hingga level zoom target (misal z1–z14/z16) + mendukung paket tile lokal **PMTiles** (misal peta dasar dunia z0–z8 atau z0–z10 offline ~ratusan MB–beberapa GB), lalu otomatis men-stream detail lebih tajam saat online.
2. **Real-time 30 fps di iGPU Vega 7 membutuhkan mode *Draft* vs *Final Quality*.**
   - Peta 2D/3D GPU (`wgpu`), polygon, garis, label, dan audio **bisa berjalan 30 fps real-time** di 5600G.
   - Efek pasca-proses berat (*motion blur* multi-sample, *glow* besar, *depth haze*, *film grain* kualitas penuh) **di-toggle ringan saat preview** dan diaktifkan penuh saat **render akhir MP4**.
3. **Export render ke Google Colab butuh *renderer pendamping* (Colab Bundle).**
   - Google Colab berjalan di Linux + GPU/CPU headless. Karena aplikasi utama dibangun full Rust untuk Windows, ada 2 cara yang didukung:
     - **Opsi 1 (Rekomendasi):** Export **Colab Render Bundle (`.zip`)** berisi `project.json`, cache tile, GeoJSON, audio, aset gambar/SVG, + skrip/notebook Python atau binary Linux *headless* (`terracraft-render-linux`) yang langsung bisa dijalankan di Colab untuk merender `output.mp4`.
     - **Opsi 2:** Skrip build Rust Linux *headless* di Colab (`wgpu` + Vulkan/SwiftShader / `ffmpeg`).
4. **3D Globe + 3D Terrain + Full Rust dalam satu aplikasi adalah scope besar.**
   - Untuk memastikan software **benar-benar jadi dan bisa dipakai**, pengembangan wajib dibagi menjadi **3 fase (v1.0 MVP → v1.5 → v2.0)** — bukan dikerjakan sekaligus dalam satu loncatan.

---

## 4. Tujuan (Goals), Bukan Tujuan (Non-Goals) & Anti-Goals

### Goals
- Menggantikan workflow AE + GEOlayers untuk **produksi video peta sejarah & geografi (Short & Long)** di PC Ryzen 5 5600G.
- Menjaga **preview 30 fps mulus** saat mengatur kamera, keyframe, dan layer dasar (dengan toggle efek berat).
- Menyediakan **search lokasi universal** (negara, kota, pulau, laut, selat, sungai, gunung, koordinat) + **1-klik highlight batas wilayah**.
- Menyediakan **sistem anchor 3D `(lon, lat, height)`** sehingga ikon, teks, shape, dan aset lain tetap terkunci di posisi geografisnya saat peta digeser, di-zoom, atau dimiringkan.
- Mendukung **multi-scene**, **audio + subtitle dasar**, **preset gaya**, dan **export MP4 H.264 tajam** + **Colab Render Bundle**.

### Non-Goals (Fitur Video Editor yang Sengaja Dipangkas) *(Rekomendasi Default)*
Fitur berikut **TIDAK dibangun** di dalam software ini agar kode tetap ramping dan performa tetap ringan di 5600G:
- Editing video NLE umum (multi-cam, ripple/rolling trim kompleks, proxy transcoding video mentah).
- VFX / compositing umum (rotoscoping, chroma key/green screen, 3D camera tracking video nyata, node-based compositor).
- Color grading studio penuh (color wheels, scopes/vectorscope, curves HDR, LUT manager kompleks).
- 3D modeling / rigging / animasi karakter di dalam aplikasi (model `.glb/.gltf` hanya untuk *di-import & ditempel*, bukan dibuat/di-sculpt).
- Kompatibilitas plugin pihak ketiga After Effects (`.aex`, `.jsxbin`, Adobe CEP/CSXS).
- Audio DAW profesional (EQ parametrik lanjutan, mastering, VST plugins, rekaman multi-track).
- Sistem akun, login, kolaborasi cloud, atau marketplace berbayar.

### Anti-Goals (Kegagalan Produk)
- Software terasa **sama beratnya / lambatnya dengan AE + GEOlayers** di Ryzen 5 5600G.
- **Tidak bekerja semestinya** (elemen anchor meleset saat zoom/tilt, keyframe patah-patah, tile berkedip/blur saat render akhir, project corrupt, atau crash saat export video panjang 7–13 menit). *(Keputusan User #47)*

---

## 5. Sumber Data 100% Gratis & Open-Source *(Keputusan User #11)*

Tidak mewajibkan API key berbayar apa pun. Semua sumber memakai data publik/terbuka (dengan kepatuhan atribusi & rate limit wajar):

| Kebutuhan | Sumber Utama (Gratis / Open) | Catatan Teknis |
|---|---|---|
| **Citra Satelit** | Esri ArcGIS `World_Imagery` | Cache lokal wajib agar tidak membebani server; perhatikan atribusi |
| **Peta Vektor / Editorial (Dark, Light, Parchment)** | OpenFreeMap / Natural Earth / PMTiles lokal | Bisa di-style ulang warna daratan/laut & dimatikan label bawaan |
| **Elevasi / 3D Terrain** | AWS Open Data Terrarium (`elevation-tiles-prod`) | Format PNG RGB → decoding tinggi meter langsung di GPU shader |
| **Batas Modern (Offline)** | Natural Earth 10m (`admin_0`, `admin_1`, sungai, danau) | Instan & offline, file sudah terbukti dipakai di `map-animation-demo` |
| **Batas Sejarah** | `aourednik/historical-basemaps` (GeoJSON per tahun) & OpenHistoricalMap | Disertai fitur gambar/edit polygon manual untuk era/kerajaan yang tidak tersedia |
| **Search / Geocoding** | Photon (Komoot) untuk *autocomplete* + Nominatim (OSM) untuk detail/polygon | Patuhi rate limit (~1 req/detik untuk Nominatim) + *local cache* |
| **Batas Spesifik (laut, selat, sungai, pulau kecil)** | Nominatim `polygon_geojson=1` & Overpass API (OSM) | Otomatis disimpan ke cache project agar tidak query ulang |

---

## 6. Kebutuhan Fungsional

### 6.1 Basemap, Terrain, Globe & Custom Style
- **Multi-basemap switcher:** Satelit (default), Editorial Dark, Editorial Light, Parchment/Kuno, Politik polos, Street/Topo. *(Keputusan User #6)*
- **Custom Map Styling:** Ubah warna laut/daratan, kontras/saturasi/brightness satelit, tampil/sembunyikan label bawaan, tambah tekstur kertas/noise ringan. *(Keputusan User #12)*
- **Mode Proyeksi:**
  - **2D / 2.5D Flat Map** (Web Mercator dengan tilt/pitch & bearing 3D).
  - **3D Globe Mode** (bola bumi melengkung untuk zoom out benua/dunia & transisi mulus ke datar/regional). *(Keputusan User #8)*
- **3D Terrain (Elevasi):** Mesh/displacement peta menggunakan tile Terrarium dengan slider *Exaggeration* (misal 1× – 5×) dan *sun/hillshade* ringan. *(Keputusan User #7)*
- **Offline Cache & Smart Prefetch:**
  - Cache disk otomatis untuk semua tile yang pernah dilihat (bisa diatur batas GB).
  - Tombol **"Download Area / Corridor Keyframe"** untuk mengunci tile resolusi tinggi di sepanjang jalur kamera agar tajam saat offline dan anti-glitch saat render akhir. *(Keputusan User #10)*

### 6.2 Search, Data Historis & Import Geografis
- **Global Search Bar:** Cari negara, provinsi, kota, pulau, laut, samudra, selat, sungai, gunung, batas wilayah, hingga input koordinat mentah (`lat, lon`). *(Keputusan User #19)*
- **Kamera `flyTo` / `fitBounds`:** Klik hasil search → kamera langsung terbang mulus ke bounding box area tersebut.
- **1-Klik Highlight Border:** Langsung membuat layer polygon dari hasil pencarian. *(Keputusan User #20)*
- **Historical Borders Browser:** Pilih tahun/era dari dataset *historical basemaps* (misal 123000 SM – 2010 M) → tampilkan/import batas wilayah era tersebut sebagai polygon yang bisa di-fade/animasikan. *(Keputusan User #9)*
- **Import File Geografis *(Rekomendasi Default untuk #21)*:**
  - Wajib: **`.geojson` / `.json`**, **`.kml`**, **`.gpx`**, **`.csv`** (kolom `lat, lon, label, ...`).
  - Lanjutan (v1.5+): **`.kmz`** dan **`.shp` (Shapefile)**.
- **Simplifikasi Otomatis *(Rekomendasi Default untuk #23)*:** Algoritma Douglas-Peucker otomatis untuk meringankan polygon sangat besar agar tetap 30 fps di 5600G tanpa merusak siluet visual.
- **Manual Drawing Tools:** Klik-titik langsung di atas peta untuk membuat polygon wilayah custom (misal kerajaan kuno), garis rute, dan kurva lengkung (Bezier / Bezier spline). *(Keputusan User #22)*

### 6.3 Kamera, Kontrol Kanvas & Timeline
- **Kontrol Kamera Ala After Effects + Google Earth:** Drag pan, scroll zoom, middle/right drag untuk tilt/pitch & bearing/rotate, hotkey navigasi cepat (fit frame, reset north, reset pitch). *(Keputusan User #13)*
- **Parameter Kamera Keyframe-able (Semua):** `lon`, `lat`, `zoom`, `pitch/tilt`, `bearing/rotate`, `roll`, `FOV`. *(Keputusan User #14)*
- **Interpolasi & Easing:**
  - Preset: `Linear`, `Ease In`, `Ease Out`, `Ease In-Out`, `Smooth Fly-To` (otomatis sedikit zoom-out di tengah perpindahan jarak jauh agar sinematik).
  - **Graph Editor / Bezier Curve** manual untuk mengontrol kecepatan per keyframe. *(Keputusan User #15)*
- **Gerakan Kamera Otomatis:**
  - **Camera Orbit** (mengitari 1 koordinat/anchor dalam durasi tertentu).
  - **Auto-Follow Target** (kamera mengunci & mengikuti ikon kapal/pesawat/pin yang bergerak di sepanjang rute). *(Keputusan User #16)*
- **Dual Keyframe Mode:** Tombol manual **"+ Keyframe"** **dan** toggle **Auto-Keyframe** (otomatis mencatat perubahan kamera/layer di posisi playhead). *(Keputusan User #17)*
- **Multi-Scene:** Satu project berisi daftar scene (misal *Scene 1: Intro Kalimantan*, *Scene 2: Selat Malaka*) yang masing-masing punya durasi & timeline sendiri, lalu dirangkai berurutan dengan transisi sederhana (`cut`, `fade`) saat export akhir. *(Keputusan User #5)*
- **Real-Time Preview 30 fps:** Playback target 30 fps dengan indikator status cache tile + tombol kualitas preview (`Draft / Half / Full`). *(Keputusan User #18)*

### 6.4 Sistem Layer & Anchor 3D
Semua elemen peta menggunakan **1 sistem koordinat bumi terpadu** (`lon`, `lat`, `height/altitude`) sehingga **selalu terkunci akurat di tempatnya** ketika peta digeser, di-zoom, atau dimiringkan.

- **Tipe Elemen Anchored *(Keputusan User #24)*:**
  - Teks & label kota/negara/laut
  - Pin / marker / callout
  - Gambar raster (`.png`, `.jpg`, `.webp`)
  - Vektor (`.svg`)
  - Shape dasar (lingkaran, kotak, panah, ring pulse)
  - Klip video pendek (overlay anchored, misal api/asap/animasi)
  - Model 3D ringan (`.glb` / `.gltf` — dijadwalkan di Fase v2.0 agar iGPU tetap ringan)
- **4 Mode Orientasi 3D *(Rekomendasi Default untuk #25)*:**
  1. **Flat on Map** — rebah menempel di permukaan peta, ikut miring saat kamera *tilt* *(default untuk polygon, ring pulse, bayangan, label pulau)*.
  2. **Billboard** — posisi tetap terkunci di titik bumi, tetapi wajahnya selalu menghadap kamera *(default untuk pin, icon, info card, callout)*.
  3. **Standing 3D** — berdiri tegak (vertikal) di atas peta dan ikut perspektif 3D *(untuk bendera, tiang marker, teks 3D)*.
  4. **Follow Path** — otomatis berputar mengikuti arah gerak rute *(default untuk ikon kapal, pesawat, pasukan, mobil)*.
- **Elevation / Height (`z`):** Setiap elemen punya nilai ketinggian di atas permukaan peta (contoh: pesawat terbang melayang + garis vertikal / bayangan di bawahnya). *(Keputusan User #26)*
- **Highlight Wilayah (Polygon) *(Keputusan User #27)*:**
  - Fill (warna, opacity, gradient), Stroke/Outline (warna, tebal, dashed), Glow/Outer shadow, Pattern/Arsir, Animasi *Draw-on border*, Fade/Pulse, serta **Dim/gelapkan area di luar wilayah yang disorot (inverse mask)**.
- **Rute & Garis *(Keputusan User #28)*:**
  - Solid / dashed / dotted, gradient warna, panah di ujung (*arrowhead*), animasi *trim / draw-on* berdasarkan keyframe progress `0–100%`, **great-circle / curved arc** (untuk rute pesawat/sejarah antar benua), multi-stop waypoint.
- **Template Teks & Callout *(Keputusan User #29)*:**
  - Pin + label + garis penunjuk (*leader line*), info card (foto + judul + deskripsi singkat), angka tahun besar (badge era sejarah), *animated number counter*.
- **Manajemen Layer & Timeline *(Keputusan User #30)*:**
  - Group / Folder, Parenting, Hide/Show, Lock, Duplikat, Copy-Paste keyframe, `In/Out Point` trim bar di timeline, urutan z-index.

### 6.5 Overlay 2D, Audio & Subtitle
- **Overlay 2D (Screen-Space, tidak terikat peta):** Foto ilustrasi, logo/watermark, vignette, film grain, lower-third, B-roll video pendek. *(Keputusan User #33)*
- **Audio Engine Dasar–Menengah:** Track *voiceover* (multi-klip + geser posisi), BGM, SFX, tampilan *waveform*, volume & fade keyframe, serta **opsional Auto-SFX** (*whoosh* saat zoom/fly-to cepat, *pop* saat label/pin muncul). *(Keputusan User #31)*
- **Subtitle / Caption:** Import `.srt` / ketik manual, sinkron di timeline, gaya dasar (font, warna, outline/background pill, highlight kata aktif sederhana), render ikut ter-bake ke MP4. *(Keputusan User #32)*

### 6.6 Preset, Penyimpanan Project & Export
- **Style Preset & Project Template:** Simpan kombinasi warna peta, font, gaya border/glow, easing favorit, dan ukuran rasio untuk dipakai ulang lintas video. *(Keputusan User #35)*
- **Auto-Save & Undo/Redo:** Riwayat Undo/Redo multi-langkah (command stack) + auto-save periodik (misal tiap 60 detik) + backup recovery saat crash. *(Keputusan User #36)*
- **Format Project Terbuka:** `.terracraft.json` — mudah dibaca manusia, diedit script, atau di-generate otomatis oleh **AI / Gemini**. *(Keputusan User #37)*
- **Export MP4 H.264:**
  - Frame-by-frame deterministik (tidak bergantung lag preview!) dengan **auto-wait tile** agar setiap frame tajam & bebas *flicker/pop-in*. *(Keputusan User #39, #40)*
  - Pasca-proses opsional saat render final: *motion blur* (adaptive saat kamera cepat), *vignette*, *grain*, *drop shadow*, *depth haze / atmospheric horizon*. *(Keputusan User #41)*
  - Menggunakan **FFmpeg** (piping frame raw RGBA → `libx264` atau `h264_amf` hardware AMD opsional, dengan rekomendasi **`libx264` CRF 16–20** untuk ketajaman maksimal).
- **Export Google Colab Render Bundle (`.zip`):**
  - Berisi `project.json`, tile yang sudah di-cache, GeoJSON, font, audio, gambar/SVG, dan notebook `.ipynb` siap unggah/jalankan di Google Colab. *(Keputusan User #37)*

---

## 7. Arsitektur Teknis (Prioritas Full Rust)

Sesuai preferensi user (**full Rust**, desktop native, sangat ringan untuk **Ryzen 5 5600G + 16 GB RAM + iGPU**):

```mermaid
flowchart TD
    UI["UI Desktop Native (egui / wgpu, Dark Mode)"] --> CORE["Core Engine & Project State (JSON, Undo/Redo, Multi-Scene)"]
    CORE --> GEO["Geo & Search Engine (Photon, Nominatim, Overpass, Historical GeoJSON, Simplifier)"]
    CORE --> CACHE["Smart Tile Cache & PMTiles (SQLite/Disk + Async Prefetch)"]
    CORE --> TL["Timeline & Animation (Keyframes, Bezier Graph, Camera Orbit/Follow, Audio Sync)"]
    TL --> RENDER["Renderer 2D/3D GPU (wgpu: Flat Mercator, 3D Globe, Terrain Mesh, Anchors, FX)"]
    CACHE --> RENDER
    GEO --> RENDER
    RENDER --> PREVIEW["Viewport Preview (30 fps Draft/Full)"]
    RENDER --> EXPORT["Frame-Accurate Exporter -> FFmpeg Pipe (MP4 H.264)"]
    CORE --> COLAB["Colab Bundle Exporter (.zip + .json + assets + .ipynb)"]
    TL --> AUDIO["Audio Mixer (rodio/cpal + waveform + offline mix)"]
    AUDIO --> EXPORT
```

### Rencana Crate Rust (Modular)
- `tc-core`: Data model project `.terracraft.json`, skema multi-scene, undo/redo command stack, auto-save, preset.
- `tc-geo`: Proyeksi Web Mercator & Spherical/ECEF (Globe), parser `.geojson`/`.kml`/`.gpx`/`.csv`, simplifier Douglas-Peucker, client async Nominatim/Photon/Overpass, historical basemap loader.
- `tc-tiles`: Async tile fetcher (`reqwest` + `tokio`), rate limiter, SQLite/disk cache, **PMTiles** reader, Smart Corridor Prefetcher, Terrarium PNG→heightfield decoder.
- `tc-anim`: Evaluator keyframe, cubic Bezier solver (untuk Graph Editor), interpolasi kamera *fly-to* / *orbit* / *auto-follow*, path progress `0–100%`.
- `tc-render`: Renderer GPU **`wgpu`** (DX12/Vulkan di Windows — optimal untuk Radeon Vega 7!):
  - Layer tile datar & globe sphere tessellation + vertex displacement terrain.
  - Render vector polygon/route (GPU tessellation via `lyon`), dash/gradient/glow/inverse mask.
  - Text shaping & crisp rendering (`cosmic-text` / `glyphon`).
  - Anchored 2D/3D transform pipeline (`flat`, `billboard`, `standing`, `follow-path`).
  - Post-FX shaders (vignette, grain, bloom/glow, horizon haze, motion blur akumulasi saat render final).
- `tc-audio`: Decoding & playback real-time (`rodio`/`symphonia`), waveform generator, offline WAV mixdown untuk export.
- `tc-export`: Deterministic frame stepper (menunggu semua tile LOD selesai dimuat), FFmpeg subprocess pipe → `output.mp4`, generator **Colab Render Bundle** (`.zip`).
- `tc-app`: UI native dark mode berbasis **`eframe` / `egui`** (super ringan, RAM rendah, binary kecil, langsung berbagi GPU context `wgpu` dengan viewport peta).

### Catatan Alternatif (Fallback)
Jika implementasi **3D Globe + Terrain + Custom Vector Styling** murni di `wgpu` terasa terlalu lama pada tahap awal:
- **Fallback praktis:** **Tauri (Rust backend)** + **MapLibre GL JS** (GPU WebGL) untuk viewport peta/globe/terrain + **Rust** untuk cache, project JSON, timeline, audio, dan export FFmpeg. Trade-off: sedikit lebih banyak RAM (karena WebView2 ~150–300 MB), tapi **menghemat berbulan-bulan penulisan engine 3D peta/terrain dari nol**.
- *Untuk sementara PRD ini mengunci target utama **Full Rust (`egui` + `wgpu`)** sesuai pilihan user, dan keputusan fallback hanya dievaluasi setelah spike rendering v1.*

---

## 8. Skema Project JSON Terbuka (`.terracraft.json`)

Contoh ringkas struktur yang mudah di-generate manual, oleh script Python, maupun AI/Gemini:

```json
{
  "schema_version": 1,
  "meta": {
    "title": "Sejarah Perbatasan Kalimantan",
    "aspect": "9:16",
    "width": 1080,
    "height": 1920,
    "fps": 30
  },
  "settings": {
    "basemap": "esri_world_imagery",
    "projection": "mercator",
    "terrain_enabled": true,
    "terrain_exaggeration": 1.8,
    "style_preset": "editorial_dark_gold"
  },
  "scenes": [
    {
      "id": "scene_01",
      "name": "Zoom Masuk Kalimantan",
      "duration_s": 12.0,
      "transition_out": { "type": "fade", "duration_s": 0.4 },
      "camera": {
        "mode": "free",
        "keyframes": [
          { "t": 0.0, "lon": 114.5, "lat": 0.5, "zoom": 4.2, "pitch": 0, "bearing": 0, "roll": 0, "fov": 45, "ease": "smooth_fly_to" },
          { "t": 4.5, "lon": 114.7, "lat": 1.4, "zoom": 6.1, "pitch": 28, "bearing": -5, "roll": 0, "fov": 45, "ease": "bezier", "bezier": [0.25, 0.1, 0.25, 1.0] }
        ]
      },
      "layers": [
        {
          "id": "border_id",
          "type": "polygon",
          "source": "assets/kalimantan.geojson",
          "in_s": 1.0,
          "out_s": 12.0,
          "style": { "fill": "#ff768040", "stroke": "#ff7680", "width": 4, "glow": 12, "dim_outside": 0.45 },
          "draw_on": { "start_s": 1.0, "end_s": 3.0 }
        },
        {
          "id": "ship_01",
          "type": "image",
          "source": "assets/ship.png",
          "anchor": { "lon": 110.2, "lat": 2.4, "height": 12 },
          "orientation": "follow_path",
          "path_ref": "route_01"
        }
      ]
    }
  ],
  "audio_tracks": [
    { "id": "vo_01", "role": "voiceover", "source": "assets/vo.wav", "start_s": 0.0, "volume": 1.0 }
  ],
  "subtitles": [
    { "start_s": 0.2, "end_s": 3.4, "text": "Mengapa batas di Kalimantan berbentuk seperti ini?" }
  ]
}
```

---

## 9. Target Performa & Budget Hardware (`Ryzen 5 5600G · 16 GB RAM · iGPU`)

| Metrik | Target | Strategi Pencapaian |
|---|---|---|
| **RAM aplikasi (idle)** | `< 250 MB` | Native Rust + `egui`, tanpa Chromium/Electron |
| **RAM saat editing project panjang (10 mnt)** | `< 3.5 GB` | LRU tile cache, streaming audio dari disk, simplifikasi GeoJSON |
| **Preview frame rate** | **`30 fps`** (`≤ 33.3 ms/frame`) | `wgpu` batch rendering, mode *Draft FX*, LOD tile sesuai zoom |
| **Ukuran binary** | `< 50 MB` (di luar FFmpeg & cache tile) | Compile Rust release dengan LTO/strip |
| **Stabilitas export 7–13 menit** | **0 crash / 0 OOM** | Render *chunk/frame streaming* langsung ke pipe FFmpeg, tidak menyimpan seluruh frame di RAM |
| **Ketajaman render** | Pixel-sharp, 0 tile blur pop-in | Exporter menunggu tile target zoom selesai ter-download/decode sebelum encode frame |

---

## 10. Roadmap Pengembangan Bertahap

### Fase 1 — MVP Inti (`v1.0`) — *"Bisa Bikin Video Short Penuh"*
- Aplikasi desktop Windows dark mode (`eframe` + `wgpu`), project JSON + Undo/Redo + Auto-save.
- Peta 2D/2.5D datar (Esri Satellite + 1–2 style vektor), Smart Tile Disk Cache.
- Search lokasi (Photon/Nominatim) + `flyTo` + 1-klik Highlight Border.
- Import `.geojson`, `.kml`, `.gpx`, `.csv` + drawing garis & polygon dasar.
- Kontrol kamera ala AE + keyframe lengkap (`lon/lat/zoom/pitch/bearing/roll/FOV`) + preset easing.
- Anchor 3D (`flat`, `billboard`, `follow_path`) untuk teks, pin, gambar PNG/SVG, polygon, dan rute animasi (*draw-on*, *dim outside*).
- Timeline 1–N scene + audio voiceover/BGM/SFX dasar + preview 30 fps (Draft mode).
- Export **MP4 H.264** tajam lewat FFmpeg (frame-accurate + auto-wait tile).

### Fase 2 — Kreatif, Sejarah & Otomasi (`v1.5`)
- **Graph Editor / Bezier curve** manual + *Auto-Keyframe* toggle + Camera Orbit & Auto-Follow.
- **Historical Borders Browser** (`historical-basemaps` / OpenHistoricalMap).
- **Custom Map Styling** (warna laut/darat, tekstur kertas/noise, hapus label).
- Template callout lengkap (info card, leader line, badge tahun, counter angka) + Auto-SFX *whoosh/pop*.
- **Subtitle / Caption** (import `.srt` + editor & styling).
- Overlay 2D (watermark, vignette, grain, B-roll video) + efek pasca-proses lengkap (motion blur, glow, depth haze).
- **Style Preset / Project Template** + **Smart Corridor Tile Prefetch** (download area sepanjang keyframe).
- Import `.kmz` dan `.shp`.

### Fase 3 — 3D Penuh & Cloud Render (`v2.0`)
- **3D Globe Mode** dengan transisi mulus antara bola bumi dan peta regional.
- **3D Terrain (Elevasi Terrarium)** dengan hillshade & exaggeration.
- Import model 3D ringan (`.glb` / `.gltf`) anchored ke koordinat bumi + mode `standing 3D`.
- **Google Colab Render Bundle (`.zip`)** + runner headless Linux/notebook `.ipynb` siap render di Colab.
- Dukungan **PMTiles** lokal untuk pengalaman peta dunia offline instan.

---

## 11. Risiko Teknis & Mitigasi

| Risiko | Dampak | Mitigasi |
|---|---|---|
| Tile gratis (Esri / OSM / Nominatim) membatasi rate limit | Download lambat / kena blok sementara | Wajib cache disk agresif, batasi concurrency & hormati `User-Agent`, dukung PMTiles lokal |
| Kompleksitas 3D Globe + Terrain + Vector rendering di `wgpu` murni | Jadwal molor | Kunci **v1.0 pada Flat 2.5D Mercator dulu**; spike terpisah untuk globe/terrain; sediakan opsi fallback Tauri + MapLibre GL |
| Video panjang (7–13 menit, ~23.400 frame @ 30 fps) memakan waktu render lama | Workflow terhambat | Render per-scene dengan cache segmen (jika 1 scene diedit, scene lain tidak perlu di-render ulang) + opsi Colab Render Bundle |
| Batas wilayah sejarah tertentu tidak ada di dataset publik | Konten sejarah kurang akurat | Sediakan *Manual Polygon Draw* & import GeoJSON custom sebagai fitur kelas utama |

---

## 12. Kriteria Sukses v1.0 (Definition of Done)

1. Pengguna bisa membuat 1 video Short (40–70 detik, `9:16`, `30 fps`) **dari nol hingga `MP4` H.264** sepenuhnya di dalam software tanpa membuka After Effects.
2. Semua ikon/teks/pin/polygon **tetap terkunci akurat** pada koordinat geografisnya selama animasi pan, zoom, tilt, dan bearing.
3. RAM penggunaan normal jauh lebih ringan dari AE + GEOlayers (nyaman di Ryzen 5 5600G + 16 GB RAM).
4. Project `.terracraft.json` bisa disimpan, dibuka ulang tanpa kehilangan data, dan dapat diedit/di-generate oleh script eksternal.
5. Hasil render MP4 bebas *tile blur*, bebas *flicker*, dan audio tersinkronisasi tepat dengan timeline.
