# Quark DVD Studio — Prepared Test Assets & Full DVD Templates

This directory contains ready-to-use, 100% copyright-free prepared elementary streams, graphics, subtitle scripts, and **4 full DVD-Video template projects** (`.quark.json`) built and verified with `quark-dvd`.

## Prepared Asset Library (`templates/assets/`)
- **`video/`**: `ffmpeg`-encoded DVD-Video compliant MPEG-2 elementary streams (`.m2v`, closed 12-frame GOPs, `yuv420p`, 16:9):
  - Motion menu loops (`menu_loop_ntsc_16x9.m2v`, `menu_loop_pal_16x9.m2v`, `menu_chapters_ntsc_16x9.m2v`, `menu_series_ntsc_16x9.m2v`)
  - 12s 4-chapter feature clips (`feature_short_ntsc_16x9.m2v`, `feature_short_pal_16x9.m2v`)
  - 6s bonus clip (`bonus_featurette_ntsc_16x9.m2v`), 3 TV series episodes (`episode_01..03_ntsc.m2v`), and synchronized 2-angle ILVU streams (`angle_1_ntsc.m2v`, `angle_2_ntsc.m2v`)
- **`audio/`**: 48 kHz DVD-compliant AC-3 elementary streams (`menu_ambient_48k.ac3`, `feature_en_51_48k.ac3` 5.1 448k, `feature_es_20_48k.ac3` 2.0 192k, `feature_commentary_48k.ac3`, `bonus_stereo_48k.ac3`, `episode_stereo_48k.ac3`)
- **`graphics/`**:
  - `buttons/`: 13 prepared PNG buttons & highlight indicators (`btn_play.png`, `btn_chapters.png`, `btn_setup.png`, `btn_bonus.png`, `btn_play_all.png`, `btn_ep1..3.png`, `btn_back/next/prev.png`, `pill_outline.png`, `arrow_indicator.png`)
  - `backgrounds/`: NTSC (`720x480`) and PAL (`720x576`) cinema/series/minimal menu backgrounds
  - `overlays/`: Transparent SPU highlight overlay PNGs aligned to template button rectangles
- **`subtitles/`**: Scenarist `.sst` (`english_subs.sst`), DVDMaestro `.son` (`spanish_subs.son`), 8-bit indexed subtitle `.bmp` bitmaps, and compiled `.sup` streams (`english_subs.sup`, `spanish_subs.sup`)
- **`chapters/`**: `feature_ntsc_celltimes.txt` and `feature_pal_celltimes.txt`

## Full Template DVDs
1. **`01_feature_film_ntsc/project.quark.json`** — Classic NTSC 16:9 Feature Film: Motion Root Menu, 4-Chapter Scene Selection Menu, Audio & Subtitle Setup Menu, 3 AC-3 audio tracks, 2 `.sup` subtitle tracks, Bonus Featurette.
2. **`02_feature_film_pal/project.quark.json`** — European PAL (720×576 25fps 16:9) Cinema Release with Cinema Yellow Title `PGC_CLUT`.
3. **`03_tv_series_boxset_ntsc/project.quark.json`** — 3-Episode TV Series Disc with GPRM[0] **Play All** automatic chaining vs. individual Episode Selection.
4. **`04_advanced_showcase_ntsc/project.quark.json`** — Archive Showcase + advanced mastering outputs (`multi_angle_ilvu.vob`, `bov_title.vob`, DDP 2.00 replication master, and `.mds` layer-break descriptor).

## Regenerating Everything
```bash
python3 templates/scripts/generate_assets.py
bash templates/scripts/encode_streams.sh
```
