#!/usr/bin/env python3
"""Generates prepared DVD-Video template graphics, buttons, SPU overlays,
subtitle bitmaps (.bmp) + Scenarist .sst / DVDMaestro .son scripts, and CellTimes.txt.
Pure Python stdlib (no external packages required)."""

import math
import os
import struct
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(ROOT, "assets")

# Compact 5x7 uppercase/digit/symbol bitmap font
FONT_5X7 = {
    " ": [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    "A": [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
    "B": [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
    "C": [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
    "D": [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
    "E": [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
    "F": [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
    "G": [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
    "H": [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
    "I": [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
    "J": [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
    "K": [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
    "L": [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
    "M": [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
    "N": [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
    "O": [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
    "P": [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
    "Q": [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
    "R": [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
    "S": [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
    "T": [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
    "U": [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
    "V": [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
    "W": [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
    "X": [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
    "Y": [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
    "Z": [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
    "0": [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
    "1": [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
    "2": [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
    "3": [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
    "4": [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
    "5": [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
    "6": [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
    "7": [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    "8": [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
    "9": [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
    ":": [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
    ".": [0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x06],
    "-": [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
    "/": [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
    "&": [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
    "!": [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
    ">": [0x10, 0x08, 0x04, 0x02, 0x04, 0x08, 0x10],
    "<": [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
    "(": [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
    ")": [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
}


def write_png_rgba(path, w, h, rgba):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        start = y * w * 4
        raw.extend(rgba[start : start + w * 4])

    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def write_bmp_indexed8(path, w, h, indices, palette_rgb):
    """Writes an 8-bit indexed uncompressed BMP (bottom-up) compatible with quark_es::spu::encode_image_to_spu."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    row_stride = ((w + 3) // 4) * 4
    pixel_bytes = row_stride * h
    palette_bytes = 256 * 4
    pixel_offset = 14 + 40 + palette_bytes
    file_size = pixel_offset + pixel_bytes

    buf = bytearray(file_size)
    buf[0:2] = b"BM"
    struct.pack_into("<I", buf, 2, file_size)
    struct.pack_into("<I", buf, 10, pixel_offset)
    struct.pack_into("<I", buf, 14, 40)
    struct.pack_into("<i", buf, 18, w)
    struct.pack_into("<i", buf, 22, h)  # positive = bottom-up
    struct.pack_into("<H", buf, 26, 1)
    struct.pack_into("<H", buf, 28, 8)  # 8-bit indexed
    struct.pack_into("<I", buf, 34, pixel_bytes)
    struct.pack_into("<I", buf, 46, 256)

    for idx, (r, g, b) in enumerate(palette_rgb[:256]):
        off = 54 + idx * 4
        buf[off] = b
        buf[off + 1] = g
        buf[off + 2] = r
        buf[off + 3] = 0

    for y in range(h):
        src_y = h - 1 - y
        dst_off = pixel_offset + y * row_stride
        src_off = src_y * w
        buf[dst_off : dst_off + w] = indices[src_off : src_off + w]

    with open(path, "wb") as f:
        f.write(buf)


def draw_text_rgba(buf, w, h, text, x0, y0, scale, color):
    x = x0
    for ch in text.upper():
        glyph = FONT_5X7.get(ch, FONT_5X7[" "])
        for gy, row in enumerate(glyph):
            for gx in range(5):
                if (row >> (4 - gx)) & 1:
                    for sy in range(scale):
                        for sx in range(scale):
                            px = x + gx * scale + sx
                            py = y0 + gy * scale + sy
                            if 0 <= px < w and 0 <= py < h:
                                off = (py * w + px) * 4
                                buf[off : off + 4] = bytes(color)
        x += 6 * scale


def draw_text_idx(buf, w, h, text, x0, y0, scale, fg_idx, outline_idx=None):
    if outline_idx is not None:
        for oy in (-1, 0, 1):
            for ox in (-1, 0, 1):
                if ox != 0 or oy != 0:
                    draw_text_idx(buf, w, h, text, x0 + ox, y0 + oy, scale, outline_idx, None)
    x = x0
    for ch in text.upper():
        glyph = FONT_5X7.get(ch, FONT_5X7[" "])
        for gy, row in enumerate(glyph):
            for gx in range(5):
                if (row >> (4 - gx)) & 1:
                    for sy in range(scale):
                        for sx in range(scale):
                            px = x + gx * scale + sx
                            py = y0 + gy * scale + sy
                            if 0 <= px < w and 0 <= py < h:
                                buf[py * w + px] = fg_idx
        x += 6 * scale


def fill_rounded_rect(buf, w, h, x1, y1, x2, y2, radius, fill_rgba, border_rgba=None, border_w=2):
    for y in range(max(0, y1), min(h, y2)):
        for x in range(max(0, x1), min(w, x2)):
            dx = 0
            dy = 0
            if x < x1 + radius:
                dx = x1 + radius - x
            elif x >= x2 - radius:
                dx = x - (x2 - radius - 1)
            if y < y1 + radius:
                dy = y1 + radius - y
            elif y >= y2 - radius:
                dy = y - (y2 - radius - 1)
            dist = math.hypot(dx, dy)
            if dist <= radius:
                is_border = border_rgba is not None and (
                    dist > radius - border_w
                    or x < x1 + border_w
                    or x >= x2 - border_w
                    or y < y1 + border_w
                    or y >= y2 - border_w
                )
                col = border_rgba if is_border else fill_rgba
                off = (y * w + x) * 4
                buf[off : off + 4] = bytes(col)


def generate_buttons():
    btn_dir = os.path.join(ASSETS, "graphics", "buttons")
    specs = [
        ("btn_play.png", "> PLAY MOVIE", (28, 48, 86, 235), (94, 174, 255, 255)),
        ("btn_chapters.png", "SCENE SELECTION", (26, 36, 56, 230), (140, 170, 220, 255)),
        ("btn_setup.png", "AUDIO & SUBTITLES", (26, 36, 56, 230), (140, 170, 220, 255)),
        ("btn_bonus.png", "BONUS FEATURES", (26, 36, 56, 230), (140, 170, 220, 255)),
        ("btn_play_all.png", "> PLAY ALL EPISODES", (34, 54, 92, 235), (250, 204, 21, 255)),
        ("btn_ep1.png", "EPISODE 01", (28, 36, 54, 230), (94, 174, 255, 255)),
        ("btn_ep2.png", "EPISODE 02", (28, 36, 54, 230), (94, 174, 255, 255)),
        ("btn_ep3.png", "EPISODE 03", (28, 36, 54, 230), (94, 174, 255, 255)),
        ("btn_back.png", "< MAIN MENU", (36, 32, 46, 230), (192, 132, 252, 255)),
        ("btn_next.png", "NEXT >", (28, 42, 64, 230), (52, 211, 153, 255)),
        ("btn_prev.png", "< PREV", (28, 42, 64, 230), (52, 211, 153, 255)),
    ]
    w, h = 260, 52
    for name, label, bg, border in specs:
        buf = bytearray(w * h * 4)
        fill_rounded_rect(buf, w, h, 2, 2, w - 2, h - 2, 10, bg, border, 2)
        text_w = len(label) * 6 * 2
        tx = max(12, (w - text_w) // 2)
        ty = (h - 14) // 2
        draw_text_rgba(buf, w, h, label, tx, ty, 2, (240, 246, 255, 255))
        write_png_rgba(os.path.join(btn_dir, name), w, h, buf)

    # Pill outline & arrow indicator icons
    pill = bytearray(240 * 48 * 4)
    fill_rounded_rect(pill, 240, 48, 2, 2, 238, 46, 12, (0, 0, 0, 0), (250, 204, 21, 255), 4)
    write_png_rgba(os.path.join(btn_dir, "pill_outline.png"), 240, 48, pill)

    arrow = bytearray(48 * 48 * 4)
    for y in range(8, 40):
        half = 16 - abs(y - 24)
        for x in range(10, 10 + half * 2):
            off = (y * 48 + x) * 4
            arrow[off : off + 4] = bytes((250, 204, 21, 255))
    write_png_rgba(os.path.join(btn_dir, "arrow_indicator.png"), 48, 48, arrow)


def generate_backgrounds():
    bg_dir = os.path.join(ASSETS, "graphics", "backgrounds")
    themes = [
        ("bg_cinema_ntsc_720x480.png", 720, 480, "QUARK CINEMA EDITION", "NTSC 16:9 MASTER TEMPLATE", (14, 24, 46), (42, 78, 128)),
        ("bg_cinema_pal_720x576.png", 720, 576, "QUARK EUROPEAN RELEASE", "PAL 720X576 25FPS TEMPLATE", (22, 18, 44), (88, 56, 132)),
        ("bg_series_ntsc_720x480.png", 720, 480, "CHRONICLES: SEASON ONE", "DISC 1 - EPISODES 01-03", (16, 34, 38), (32, 110, 118)),
        ("bg_minimal_ntsc_720x480.png", 720, 480, "STUDIO ARCHIVE DISC", "CLEAN MINIMAL TEMPLATE", (18, 20, 26), (52, 58, 72)),
    ]
    for name, w, h, title, subtitle, c0, c1 in themes:
        buf = bytearray(w * h * 4)
        for y in range(h):
            fy = y / max(1, h - 1)
            for x in range(w):
                fx = x / max(1, w - 1)
                dist = math.hypot((fx - 0.65) * 1.3, (fy - 0.38))
                t = max(0.0, 1.0 - dist * 1.15)
                r = int(c0[0] + (c1[0] - c0[0]) * t)
                g = int(c0[1] + (c1[1] - c0[1]) * t)
                b = int(c0[2] + (c1[2] - c0[2]) * t)
                off = (y * w + x) * 4
                buf[off] = r
                buf[off + 1] = g
                buf[off + 2] = b
                buf[off + 3] = 255
        # Subtle divider bar
        fill_rounded_rect(buf, w, h, 72, 108, w - 72, 112, 2, (94, 174, 255, 180))
        draw_text_rgba(buf, w, h, title, 76, 56, 3, (242, 247, 255, 255))
        draw_text_rgba(buf, w, h, subtitle, 76, 86, 2, (168, 194, 228, 255))
        write_png_rgba(os.path.join(bg_dir, name), w, h, buf)


def generate_spu_overlays():
    ov_dir = os.path.join(ASSETS, "graphics", "overlays")
    # 720x480 transparent PNG with crisp highlight boxes matching our template button rects
    def make_overlay(filename, w, h, rects):
        buf = bytearray(w * h * 4)
        for (x1, y1, x2, y2) in rects:
            # Left selection arrow + crisp border (solid white = pixel index 1/2 in SPU encoder)
            fill_rounded_rect(buf, w, h, x1, y1, x2, y2, 6, (0, 0, 0, 0), (255, 255, 255, 255), 4)
        write_png_rgba(os.path.join(ov_dir, filename), w, h, buf)

    make_overlay("overlay_main_menu_ntsc.png", 720, 480, [
        (80, 150, 350, 202),
        (80, 214, 350, 266),
        (80, 278, 350, 330),
        (80, 342, 350, 394),
    ])
    make_overlay("overlay_chapters_ntsc.png", 720, 480, [
        (80, 150, 330, 210),
        (390, 150, 640, 210),
        (80, 240, 330, 300),
        (390, 240, 640, 300),
        (80, 360, 290, 408),
    ])
    make_overlay("overlay_setup_ntsc.png", 720, 480, [
        (80, 150, 340, 198),
        (80, 210, 340, 258),
        (80, 270, 340, 318),
        (380, 150, 640, 198),
        (380, 210, 640, 258),
        (380, 270, 640, 318),
        (80, 360, 290, 408),
    ])


def generate_subtitles_and_chapters():
    sub_dir = os.path.join(ASSETS, "subtitles")
    os.makedirs(sub_dir, exist_ok=True)
    # 8-bit indexed palette: 0=black(bg), 1=white(text), 2=dark outline, 3=yellow
    pal = [(0, 0, 0), (255, 255, 255), (24, 24, 24), (250, 204, 21)] + [(0, 0, 0)] * 252

    en_lines = [
        ("sub_en_01.bmp", "CHAPTER 1: QUARK DVD TEMPLATE"),
        ("sub_en_02.bmp", "CUSTOM PGC CLUT SUBTITLES"),
        ("sub_en_03.bmp", "MULTI-TRACK AUDIO & SPU DEMO"),
    ]
    es_lines = [
        ("sub_es_01.bmp", "CAPITULO 1: PLANTILLA QUARK DVD"),
        ("sub_es_02.bmp", "SUBTITULOS CON PALETA CLUT"),
        ("sub_es_03.bmp", "DEMO MULTIPUESTA DE AUDIO Y SPU"),
    ]

    w, h = 720, 480
    for fname, text in en_lines + es_lines:
        idx_buf = bytearray(w * h)
        scale = 3
        tw = len(text) * 6 * scale
        tx = max(36, (w - tw) // 2)
        ty = 392
        draw_text_idx(idx_buf, w, h, text, tx, ty, scale, fg_idx=1, outline_idx=2)
        write_bmp_indexed8(os.path.join(sub_dir, fname), w, h, idx_buf, pal)

    # Scenarist .sst script (English)
    sst = """st_format\t2
Display_Start\tnon_forced
TV_Type\tNTSC
Tape_Type\tNON_DROP
Pixel_Area\t(0 479)
Directory\t.
Display_Area\t(0 0 719 479)
Color\t(3 2 1 0)
Contrast\t(15 15 15 0)

0001\t00:00:01:00\t00:00:03:15\tsub_en_01.bmp
0002\t00:00:04:15\t00:00:07:15\tsub_en_02.bmp
0003\t00:00:08:15\t00:00:11:10\tsub_en_03.bmp
"""
    with open(os.path.join(sub_dir, "english_subs.sst"), "w") as f:
        f.write(sst)

    # DVDMaestro .son script (Spanish)
    son = """st_format\t2
Display_Start\tnon_forced
TV_Type\tNTSC
Pixel_Area\t(0 479)
Directory\t.
Display_Area\t(0 0 719 479)
Color\t(3 2 1 0)
Contrast\t(15 15 15 0)

0001\t00:00:01:00\t00:00:03:15\tsub_es_01.bmp
0002\t00:00:04:15\t00:00:07:15\tsub_es_02.bmp
0003\t00:00:08:15\t00:00:11:10\tsub_es_03.bmp
"""
    with open(os.path.join(sub_dir, "spanish_subs.son"), "w") as f:
        f.write(son)

    # Chapter CellTimes.txt files (4 chapters across 12-second features)
    ch_dir = os.path.join(ASSETS, "chapters")
    os.makedirs(ch_dir, exist_ok=True)
    with open(os.path.join(ch_dir, "feature_ntsc_celltimes.txt"), "w") as f:
        f.write("0\n90\n180\n270\n")
    with open(os.path.join(ch_dir, "feature_pal_celltimes.txt"), "w") as f:
        f.write("0\n75\n150\n225\n")


if __name__ == "__main__":
    generate_buttons()
    generate_backgrounds()
    generate_spu_overlays()
    generate_subtitles_and_chapters()
    print("Generated all template buttons, backgrounds, SPU overlays, subtitles, and CellTimes.txt!")
