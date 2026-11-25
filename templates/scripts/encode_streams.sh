#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VID="$ROOT/assets/video"
AUD="$ROOT/assets/audio"
BG="$ROOT/assets/graphics/backgrounds"
SUB="$ROOT/assets/subtitles"
mkdir -p "$VID" "$AUD"

NTSC_M2V="-c:v mpeg2video -pix_fmt yuv420p -s 720x480 -r 30000/1001 -aspect 16:9 -g 12 -bf 2 -sc_threshold 1000000000 -flags +cgop -b:v 4200k -maxrate 7200k -bufsize 1835008 -f mpeg2video"
PAL_M2V="-c:v mpeg2video -pix_fmt yuv420p -s 720x576 -r 25 -aspect 16:9 -g 12 -bf 2 -sc_threshold 1000000000 -flags +cgop -b:v 4200k -maxrate 7200k -bufsize 1835008 -f mpeg2video"

echo "1/4 Encoding motion menu loops (NTSC & PAL)..."
# NTSC Main Motion Menu (5s): animated gradient blended over prepared cinema background
ffmpeg -y -loglevel error \
  -loop 1 -t 5 -i "$BG/bg_cinema_ntsc_720x480.png" \
  -f lavfi -t 5 -i "gradients=s=720x480:r=30000/1001:speed=0.04:c0=#0c1930:c1=#1e3a6d:c2=#0e223d:c3=#2a528a" \
  -filter_complex "[0:v][1:v]blend=all_mode=screen:all_opacity=0.28[v]" -map "[v]" \
  $NTSC_M2V "$VID/menu_loop_ntsc_16x9.m2v"

# PAL Main Motion Menu (5s)
ffmpeg -y -loglevel error \
  -loop 1 -t 5 -i "$BG/bg_cinema_pal_720x576.png" \
  -f lavfi -t 5 -i "gradients=s=720x576:r=25:speed=0.04:c0=#18122e:c1=#3b2466:c2=#1d1638:c3=#523488" \
  -filter_complex "[0:v][1:v]blend=all_mode=screen:all_opacity=0.28[v]" -map "[v]" \
  $PAL_M2V "$VID/menu_loop_pal_16x9.m2v"

# NTSC Chapters & Setup Sub-Menus (4s each)
ffmpeg -y -loglevel error \
  -loop 1 -t 4 -i "$BG/bg_minimal_ntsc_720x480.png" \
  -f lavfi -t 4 -i "gradients=s=720x480:r=30000/1001:speed=0.05:c0=#0e1624:c1=#1b304f" \
  -filter_complex "[0:v][1:v]blend=all_mode=screen:all_opacity=0.25[v]" -map "[v]" \
  $NTSC_M2V "$VID/menu_chapters_ntsc_16x9.m2v"

ffmpeg -y -loglevel error \
  -loop 1 -t 4 -i "$BG/bg_series_ntsc_720x480.png" \
  -f lavfi -t 4 -i "gradients=s=720x480:r=30000/1001:speed=0.05:c0=#0c1f24:c1=#184c56" \
  -filter_complex "[0:v][1:v]blend=all_mode=screen:all_opacity=0.25[v]" -map "[v]" \
  $NTSC_M2V "$VID/menu_series_ntsc_16x9.m2v"

echo "2/4 Encoding short features, bonus clip, episodes, and dual-angle streams..."
# 12s NTSC Feature (4 visually distinct 3-second chapters: mandelbrot -> life -> gradients -> testsrc2)
ffmpeg -y -loglevel error \
  -f lavfi -t 3 -i "mandelbrot=s=720x480:r=30000/1001" \
  -f lavfi -t 3 -i "life=s=720x480:r=30000/1001:mold=10:death_color=#142038:life_color=#5eaaff" \
  -f lavfi -t 3 -i "gradients=s=720x480:r=30000/1001:speed=0.12:c0=#102a43:c1=#334e68:c2=#d97706:c3=#0f766e" \
  -f lavfi -t 3 -i "testsrc2=s=720x480:r=30000/1001" \
  -filter_complex "[0:v][1:v][2:v][3:v]concat=n=4:v=1:a=0[v]" -map "[v]" \
  $NTSC_M2V "$VID/feature_short_ntsc_16x9.m2v"

# 12s PAL Feature (4 visually distinct 3-second chapters)
ffmpeg -y -loglevel error \
  -f lavfi -t 3 -i "mandelbrot=s=720x576:r=25" \
  -f lavfi -t 3 -i "life=s=720x576:r=25:mold=10:death_color=#1b1433:life_color=#c084fc" \
  -f lavfi -t 3 -i "gradients=s=720x576:r=25:speed=0.12:c0=#1e1b4b:c1=#4338ca:c2=#0d9488:c3=#eab308" \
  -f lavfi -t 3 -i "testsrc2=s=720x576:r=25" \
  -filter_complex "[0:v][1:v][2:v][3:v]concat=n=4:v=1:a=0[v]" -map "[v]" \
  $PAL_M2V "$VID/feature_short_pal_16x9.m2v"

# 6s Bonus Featurette
ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "smptehdbars=s=720x480:r=30000/1001" \
  $NTSC_M2V "$VID/bonus_featurette_ntsc_16x9.m2v"

# 3 TV Series Episodes (6s each, distinct palettes)
ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "gradients=s=720x480:r=30000/1001:speed=0.08:c0=#0f172a:c1=#1d4ed8:c2=#0ea5e9" \
  $NTSC_M2V "$VID/episode_01_ntsc.m2v"

ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "gradients=s=720x480:r=30000/1001:speed=0.08:c0=#064e3b:c1=#10b981:c2=#14b8a6" \
  $NTSC_M2V "$VID/episode_02_ntsc.m2v"

ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "gradients=s=720x480:r=30000/1001:speed=0.08:c0=#3b0764:c1=#9333ea:c2=#ec4899" \
  $NTSC_M2V "$VID/episode_03_ntsc.m2v"

# Synchronized Dual-Angle Streams (6s, exact 12-frame closed GOPs, <= 4.5 Mbps for ILVU)
ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "testsrc2=s=720x480:r=30000/1001" \
  $NTSC_M2V "$VID/angle_1_ntsc.m2v"

ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "testsrc2=s=720x480:r=30000/1001" \
  -vf "hue=h=120:s=1.25" \
  $NTSC_M2V "$VID/angle_2_ntsc.m2v"

echo "3/4 Encoding 48 kHz DVD-Video AC-3 audio streams..."
# 5s Menu ambient chord (C4 + E4 + G4)
ffmpeg -y -loglevel error \
  -f lavfi -t 5 -i "sine=f=261.63:r=48000" \
  -f lavfi -t 5 -i "sine=f=329.63:r=48000" \
  -f lavfi -t 5 -i "sine=f=392.00:r=48000" \
  -filter_complex "[0:a][1:a][2:a]amix=inputs=3:weights=0.25 0.2 0.2,afade=t=in:d=0.4,afade=t=out:st=4.4:d=0.6[a]" \
  -map "[a]" -c:a ac3 -ar 48000 -ac 2 -b:a 192k "$AUD/menu_ambient_48k.ac3"

# 12s Feature English 5.1 Surround (448 kbps AC-3)
ffmpeg -y -loglevel error \
  -f lavfi -t 12 -i "sine=f=220:r=48000" \
  -f lavfi -t 12 -i "sine=f=277.18:r=48000" \
  -f lavfi -t 12 -i "sine=f=329.63:r=48000" \
  -filter_complex "[0:a][1:a][2:a]amix=inputs=3:weights=0.25 0.2 0.2,pan=5.1|FL=c0|FR=c0|FC=0.7*c0|LFE=0.3*c0|BL=0.5*c0|BR=0.5*c0[a]" \
  -map "[a]" -c:a ac3 -ar 48000 -b:a 448k "$AUD/feature_en_51_48k.ac3"

# 12s Feature Spanish 2.0 Stereo (192 kbps AC-3)
ffmpeg -y -loglevel error \
  -f lavfi -t 12 -i "sine=f=293.66:r=48000" \
  -f lavfi -t 12 -i "sine=f=369.99:r=48000" \
  -filter_complex "[0:a][1:a]amix=inputs=2:weights=0.22 0.22[a]" \
  -map "[a]" -c:a ac3 -ar 48000 -ac 2 -b:a 192k "$AUD/feature_es_20_48k.ac3"

# 12s Director's Commentary 2.0 Stereo (192 kbps AC-3)
ffmpeg -y -loglevel error \
  -f lavfi -t 12 -i "sine=f=196.00:r=48000" \
  -af "volume=0.18" -c:a ac3 -ar 48000 -ac 2 -b:a 192k "$AUD/feature_commentary_48k.ac3"

# 6s Bonus & Episode Stereo AC-3 (192 kbps)
ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "sine=f=349.23:r=48000" \
  -af "volume=0.22" -c:a ac3 -ar 48000 -ac 2 -b:a 192k "$AUD/bonus_stereo_48k.ac3"

ffmpeg -y -loglevel error \
  -f lavfi -t 6 -i "sine=f=440.00:r=48000" \
  -af "volume=0.22" -c:a ac3 -ar 48000 -ac 2 -b:a 192k "$AUD/episode_stereo_48k.ac3"

echo "4/4 Compiling .sst & .son subtitles to .sup via quark encode-spu..."
cargo run -q -p quark-cli -- encode-spu "$SUB/english_subs.sst" -o "$SUB/english_subs.sup" --standard ntsc
cargo run -q -p quark-cli -- encode-spu "$SUB/spanish_subs.son" -o "$SUB/spanish_subs.sup" --standard ntsc

echo "Done! All DVD-compliant video, audio, and subtitle streams encoded."
