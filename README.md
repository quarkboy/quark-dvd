# quark-dvd

A modern, cross-platform, open-source, pure-Rust (`unsafe_code = "forbid"`) DVD-Video authoring engine, broadcast-grade MPEG-2 encoder/decoder, verifier, DVD-VM toolchain, optical mastering engine, and desktop studio.

Licensed under **GPL-3.0-or-later**.

## Technical Reference

Binary structures, offsets, and DVD-VM semantics are implemented against public, non-NDAed DVD-Video technical documentation at <https://dvd.sourceforge.net/dvdinfo/> and ISO/IEC 13818-2.

## Workspace Architecture

### Core Rust Crates (`unsafe_code = "forbid"`)
- **`crates/quark-audio`** — Streams prepared 48 kHz integer PCM WAV into AC-3 or MP2 using the OxideAV Rust codecs (plus lossless 48/96 kHz LPCM WAV validation in `quark-es`). Studio exposes Audio Encoder alongside MPEG-2 Encoder.
- **`crates/quark-mpeg2`** — Pure-Rust ISO/IEC 13818-2 MP@ML MPEG-2 software encoder & decoder:
  - 2-pass VBR rate control, strict 224 KiB VBV compliance & optional mux-bandwidth burst shaping, Viterbi Trellis RDO + Psy-Trellis, per-picture Auto-VLC (Table B.14 / B.15), 8/9/10-bit Intra DC precision, adaptive B-frames + joint iterative bidirectional ME, variable open/closed GOPs, interlaced Field-MC + Field-DCT, 3:2 soft telecine pulldown, Full/Cropped/Half-D1/SIF resolutions, custom & preset 8×8 quantization matrices + Adaptive Matrix Scaling + Per-GOP Spectral CQM, LumGain + MB-Tree/TPL AQ, forced chapter I-frames, and VBR rate zones.
  - Constant-memory streaming ingest (native `.y4m`, VapourSynth `.vpy` via `vspipe`, and `.mp4`/`.mkv`/`.mov`/`.avi`/`.avs` via streaming `ffmpeg` pipe with zero temporary disk files).
  - Pure-Rust AviSynth-inspired streaming cleanup filters (`Stab` stabilization, `DeSpot`, `MDegrain1` motion-compensated degraining, `LSF` halo-free limited sharpening, `f3kdb`-style debanding, and BT.601 Levels/Limiter/ChromaShift).
- **`crates/quark-json`** — Zero-dependency RFC 8259 JSON parser, streaming writer, and serialization traits shared across project I/O, CLI, and Studio IPC.
- **`crates/quark-spec`** — Bit-exact binary parsers and serializers for `VIDEO_TS.IFO`, `VTS_xx_0.IFO`, `PGC`, `PTL_MAIT`, `NV_PCK`/`PCI`/`DSI`, `SPU` subpictures, and 64-bit DVD-VM instructions.
- **`crates/quark-es`** — Elementary stream analyzers, MPEG-2 frame decoding, lossless LPCM WAV prep, Line-21 `.scc` closed captions, multi-mode 16:9+4:3 menu SPU projection, and subtitle encoders (`.m2v`, `.ac3`, `.dts`, `.lpcm`/`.wav`, `.mp2`, `.sup`, `.sst`, `.son`, `.png`/`.bmp` → SPU).
- **`crates/quark-mux`** — DVD-Video Program Stream (`.VOB`) muxer, demuxer, lossless LPCM packer, multi-angle ILVU interleaver, and Button-Over-Video (BOV) injector.
- **`crates/quark-vm`** — DVD-VM assembler/compiler (`QVM` / DVD-Script), disassembler, and interactive player simulator. [QVM syntax reference](crates/quark-vm/qvm-syntax.html).
- **`crates/quark-ifo`** — Multi-VTS Disc/IFO compiler (Region Mask, Box-Set volumes/side, `PTL_MAIT` Parental Management, multi-mode menus, PGC Random/Shuffle), `CellTimes.txt` GOP chapter snapper, and `Get VTS Sectors` repair utility.
- **`crates/quark-fs`** — UDF 1.02 / ISO 9660 bridge `.iso` mastering engine (with hybrid `JACKET_P` & `DVD-ROM` support), DVD-9 ECC-aligned OTP/PTP layer-break planner, and DDP 2.00 / `.mds` exporter.
- **`crates/quark-verify`** — Standalone DVD-Video compliance verifier and P-STD hardware buffer simulator.
- **`crates/quark-project`** — `.quark.json` project schema and full disc build orchestrator.
- **`crates/quark-fixtures`** — Synthetic, copyright-free NTSC/PAL DVD-Video fixture generator for deterministic testing.
- **`crates/quark-studio-bridge`** — Rust JSON IPC bridge for the desktop frontend.
- **`crates/quark-cli`** — Cross-platform `quark` CLI (`encode-video`, `decode-video`, `build`, `inspect`, `verify`, `probe`, `mux`, `demux`, `build-iso`, `export-ddp`, `vm-sim`, etc.).

### Desktop Studio
- **`apps/quark-studio`** — Tauri v2 + React + TypeScript desktop authoring studio featuring a live Navigation Graph, folder-organized Asset Library with frame-accurate MPEG-2 playback and multi-format previews, **MPEG-2 Encoder** (interactive 8×8 custom quantization matrix editor, variable open/closed GOPs, cleanup filter pipeline, Line-21 CC tools, and runtime tool setup), **Audio Encoder** (AC-3 / MP2 / lossless LPCM), **Subpicture Preparation** (`.srt`/`.ass`/`.ssa`/`.sup`/`.sst`/`.son`/`.qspu.json` → `.sup` with CLUT proofing), Menu & SPU Designer, Titles & Chapters timeline, **Import Disc** (`.iso` / `VIDEO_TS` → editable project + demuxed assets), bundled **Templates**, Build & Test, VM Debugger, and P-STD Verifier.

## Downloads & Installation

Prebuilt binaries for **Windows** (`.exe` / `.msi`), **macOS** (Apple Silicon & Intel `.dmg`), **Linux** (x64 & ARM64 `.AppImage`, `.deb`, `.rpm`), and the standalone **`quark` CLI** are published on the [GitHub Releases](https://github.com/quarkboy/quark-dvd/releases) page whenever a new version tag is pushed.

> **Note on unsigned builds:** Release binaries are currently unsigned.
> - **Windows:** SmartScreen may show *"Windows protected your PC"* — click **More info → Run anyway** to proceed.
> - **macOS:** Gatekeeper may warn that the app cannot be verified — right-click the app and choose **Open**, or run:
>   ```bash
>   xattr -cr "/Applications/Quark DVD Studio.app"
>   ```

## Quick Start

### Build & Test (Rust CLI & Core Crates)
```bash
cargo test --workspace
cargo build --release -p quark-cli
```

### Encode a DVD-Video MPEG-2 Stream
```bash
# Native .y4m (zero external dependencies) or any .mp4/.mkv/.mov/.vpy/.avs (requires ffmpeg / vspipe on PATH)
quark encode-video input.mov -o output.m2v \
  --standard film --aspect 16:9 --bitrate 4000 --maxrate 8500

# With optional AviSynth-inspired cleanup filters
quark encode-video input.mov -o output.m2v \
  --standard film --aspect 16:9 --bitrate 4000 \
  --stab 4 --despot 18 --degrain 300 --sharpen 0.35 --deband 12 --limiter
```

### Encode a DVD soundtrack

```bash
quark encode-audio surround.wav -o feature.ac3
quark encode-audio stereo.wav -o alternate.mp2 --bitrate 256
```

Supply 48 kHz, 16-, 24-, or 32-bit integer PCM. AC-3 defaults to 96 kb/s for mono, 192 for stereo, and 448 for 5.1. A 5.1 WAV must specify its speakers in a WAVE extensible channel mask. MP2 defaults to 128 kb/s for mono and 256 for stereo. For an NTSC title with MP2, include an AC-3 or LPCM track. Choose a new output filename for each encode.

### Run Quark Studio (Desktop App)
```bash
cd apps/quark-studio
npm install
npm run tauri dev
```

### Optional Runtime Tools (for non-`.y4m` video inputs)
- **FFmpeg** (for `.mp4`, `.mkv`, `.mov`, `.avi`, `.avs`, etc. streaming pipe):
  - Linux: install `ffmpeg` via your distro package manager (e.g. `sudo dnf install ffmpeg` or `sudo apt install ffmpeg`)
  - macOS: `brew install ffmpeg`
  - Windows: `winget install Gyan.FFmpeg`
- **VapourSynth (`vspipe`)**: optional, for `.vpy` script ingest.
