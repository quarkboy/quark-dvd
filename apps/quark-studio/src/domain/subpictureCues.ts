export interface Cue {
  startTicks: number;
  endTicks: number;
  text: string;
  image: string;
  x: number;
  y: number;
  colors: string;
  alpha: string;
  forced: boolean;
  fontSize: number;
  fontFamily?: string;
  fontWeight?: "bold" | "normal";
  italic?: boolean;
  outlineWidth?: number;
  width?: number;
  height?: number;
  pixels?: string;
}

export const SUBTITLE_FONT_FAMILIES = [
  { label: "Sans-Serif (System Default)", value: "sans-serif" },
  { label: "Arial / Helvetica", value: "Arial, Helvetica, sans-serif" },
  { label: "Trebuchet MS", value: '"Trebuchet MS", sans-serif' },
  { label: "Verdana", value: "Verdana, Geneva, sans-serif" },
  { label: "Segoe UI", value: '"Segoe UI", Tahoma, sans-serif' },
  { label: "Georgia (Serif)", value: "Georgia, serif" },
  { label: "Times New Roman (Serif)", value: '"Times New Roman", Times, serif' },
  { label: "Monospace", value: "Consolas, monospace" },
] as const;

export function newCue(start = 0): Cue {
  return {
    startTicks: start,
    endTicks: start + 180000,
    text: "",
    image: "",
    x: 36,
    y: 380,
    colors: "0110",
    alpha: "f8f0",
    forced: false,
    fontSize: 30,
    fontFamily: "sans-serif",
    fontWeight: "bold",
    italic: false,
    outlineWidth: 3,
  };
}

/** Word-wraps subtitle lines to fit within `maxWidth` pixels using the provided text measurer. */
export function wrapSubtitleLines(
  rawLines: string[],
  maxWidth: number,
  measure: (text: string) => number
): string[] {
  const out: string[] = [];
  for (const raw of rawLines) {
    if (!raw || measure(raw) <= maxWidth) {
      out.push(raw);
      continue;
    }
    const words = raw.split(/\s+/).filter(Boolean);
    let current = "";
    for (const word of words) {
      const candidate = current ? `${current} ${word}` : word;
      if (measure(candidate) <= maxWidth) {
        current = candidate;
      } else if (current) {
        out.push(current);
        if (measure(word) <= maxWidth) {
          current = word;
        } else {
          // Break an overlong single token by character.
          let chunk = "";
          for (const ch of word) {
            if (chunk && measure(chunk + ch) > maxWidth) {
              out.push(chunk);
              chunk = ch;
            } else {
              chunk += ch;
            }
          }
          current = chunk;
        }
      } else {
        let chunk = "";
        for (const ch of word) {
          if (chunk && measure(chunk + ch) > maxWidth) {
            out.push(chunk);
            chunk = ch;
          } else {
            chunk += ch;
          }
        }
        current = chunk;
      }
    }
    if (current) out.push(current);
  }
  return out;
}

/**
 * Sorts cues chronologically and resolves timing overlaps so they satisfy the DVD-Video SPU
 * non-overlap constraint (`next.startTicks >= prev.endTicks`, minimum 1024-tick duration).
 * Simultaneous text cues starting within 1024 ticks of each other are merged onto separate lines.
 */
export function resolveCueOverlaps(input: Cue[]): { cues: Cue[]; adjusted: number } {
  if (input.length <= 1) return { cues: input.map((c) => ({ ...c })), adjusted: 0 };
  const sorted = [...input].sort((a, b) => a.startTicks - b.startTicks || a.endTicks - b.endTicks);
  const out: Cue[] = [];
  let adjusted = 0;

  for (const item of sorted) {
    const cue = { ...item };
    if (out.length === 0) {
      out.push(cue);
      continue;
    }
    const prev = out[out.length - 1];
    if (cue.startTicks < prev.endTicks) {
      if (
        !prev.image &&
        !cue.image &&
        cue.startTicks - prev.startTicks < 1024 &&
        prev.y === cue.y
      ) {
        // Simultaneous cues at the same position: combine onto separate lines.
        prev.text = `${prev.text}\n${cue.text}`;
        prev.endTicks = Math.max(prev.endTicks, cue.endTicks);
        adjusted += 1;
        continue;
      }
      if (cue.startTicks - prev.startTicks >= 1024) {
        prev.endTicks = cue.startTicks;
        adjusted += 1;
      } else {
        // Push the second cue right after the minimum valid duration of the first.
        const minEnd = prev.startTicks + 1024;
        prev.endTicks = minEnd;
        cue.startTicks = minEnd;
        if (cue.endTicks < cue.startTicks + 1024) {
          cue.endTicks = cue.startTicks + 1024;
        }
        adjusted += 1;
      }
    }
    out.push(cue);
  }
  return { cues: out, adjusted };
}

export function parseSrt(text: string): Cue[] {
  const blocks = text
    .replace(/^\uFEFF/, "")
    .trim()
    .split(/\r?\n[ \t]*\r?\n/);
  const ticks = (s: string) => {
    const match = /^(\d{2,}):([0-5]\d):([0-5]\d)[,.](\d{3})$/.exec(s);
    if (!match) throw Error("Invalid SubRip timestamp " + s);
    return ((+match[1] * 3600 + +match[2] * 60 + +match[3]) * 1000 + +match[4]) * 90;
  };
  return blocks.map((block, i) => {
    const lines = block.split(/\r?\n/);
    if (/^\d+$/.test(lines[0])) lines.shift();
    const range = lines.shift()?.split(/\s+-->\s+/);
    if (range?.length !== 2 || !lines.length) throw Error("Invalid SubRip cue " + (i + 1));
    const joined = lines.join("\n");
    const italic = /^\s*<i>[\s\S]*<\/i>\s*$/i.test(joined);
    const cleaned = joined.replace(/<\/?(?:i|b|u|font[^>]*)>/gi, "");
    return {
      ...newCue(ticks(range[0])),
      endTicks: ticks(range[1]),
      italic,
      text: cleaned,
    };
  });
}

/** Parses SubStation Alpha (.ssa) and Advanced SubStation Alpha (.ass) dialogue cues. */
export function parseAss(text: string): Cue[] {
  const lines = text.replace(/^\uFEFF/, "").split(/\r?\n/);
  const ticks = (s: string) => {
    const match = /^(\d+):([0-5]\d):([0-5]\d)[.:](\d{2,3})$/.exec(s.trim());
    if (!match) throw Error("Invalid ASS/SSA timestamp " + s);
    const frac = match[4].length === 2 ? +match[4] * 10 : +match[4];
    return ((+match[1] * 3600 + +match[2] * 60 + +match[3]) * 1000 + frac) * 90;
  };

  let inEvents = false;
  let startIdx = 1;
  let endIdx = 2;
  let textIdx = 9;
  const cues: Cue[] = [];

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line || line.startsWith(";")) continue;
    if (/^\[.+\]$/.test(line)) {
      inEvents = /^\[events\]$/i.test(line);
      continue;
    }
    if (!inEvents) continue;

    if (/^format\s*:/i.test(line)) {
      const cols = line
        .slice(line.indexOf(":") + 1)
        .split(",")
        .map((c) => c.trim().toLowerCase());
      const si = cols.indexOf("start");
      const ei = cols.indexOf("end");
      const ti = cols.indexOf("text");
      if (si >= 0) startIdx = si;
      if (ei >= 0) endIdx = ei;
      if (ti >= 0) textIdx = ti;
      continue;
    }

    if (!/^dialogue\s*:/i.test(line)) continue;
    const body = line.slice(line.indexOf(":") + 1).trimStart();
    // Split into `textIdx + 1` fields so commas inside Dialogue text are preserved.
    const fields: string[] = [];
    let rest = body;
    for (let i = 0; i < textIdx; i++) {
      const comma = rest.indexOf(",");
      if (comma < 0) break;
      fields.push(rest.slice(0, comma));
      rest = rest.slice(comma + 1);
    }
    fields.push(rest);
    if (fields.length <= Math.max(startIdx, endIdx, textIdx)) continue;

    const rawText = fields[textIdx];
    // Skip ASS vector drawing commands ({\p1}...{\p0}).
    if (/\{[^}]*\\p[1-9][^}]*\}/i.test(rawText)) continue;
    const isTopAligned = /\{[^}]*\\an[789]\b[^}]*\}/i.test(rawText);
    const isItalic = /\{[^}]*\\i1\b[^}]*\}/i.test(rawText);
    const cleaned = rawText
      .replace(/\{[^}]*\}/g, "")
      .replace(/\\[Nn]/g, "\n")
      .replace(/\\h/g, " ")
      .trim();
    if (!cleaned) continue;

    const start = ticks(fields[startIdx]);
    const end = ticks(fields[endIdx]);
    if (end <= start) continue;
    cues.push({
      ...newCue(start),
      endTicks: end,
      y: isTopAligned ? 48 : 380,
      italic: isItalic,
      text: cleaned,
    });
  }

  if (!cues.length) {
    throw Error("No dialogue cues found in ASS/SSA file");
  }
  cues.sort((a, b) => a.startTicks - b.startTicks);
  return cues;
}

export function readRecipe(input: unknown): Cue[] {
  if (!Array.isArray(input) || !input.length) throw Error("The source contains no cues");
  return input.map((v, i) => {
    if (
      !v ||
      typeof v !== "object" ||
      !Number.isSafeInteger(v.startTicks) ||
      !Number.isSafeInteger(v.endTicks) ||
      typeof v.text !== "string" ||
      typeof v.image !== "string" ||
      !Number.isInteger(v.x) ||
      !Number.isInteger(v.y) ||
      !/^[0-9a-f]{4}$/i.test(v.colors) ||
      !/^[0-9a-f]{4}$/i.test(v.alpha)
    )
      throw Error("Invalid source cue " + (i + 1));
    return { ...newCue(), ...v };
  });
}

export function rasterCue(cue: Cue) {
  if (cue.image || (cue.pixels && cue.width && cue.height)) return cue;
  if (!cue.text.trim()) throw Error("Enter subtitle text or choose a bitmap");
  const canvas = document.createElement("canvas");
  if (!Number.isInteger(cue.fontSize) || cue.fontSize < 8 || cue.fontSize > 96)
    throw Error("Font size must be 8–96 pixels");
  const outlineWidth = Math.max(0, Math.min(8, cue.outlineWidth ?? 3));
  const lineHeight = Math.ceil(cue.fontSize * 1.25);
  if (!Number.isInteger(cue.x) || cue.x < 0 || cue.x >= 360)
    throw Error("Horizontal margin X must be 0–359 pixels");

  const maxCanvasWidth = 720 - 2 * cue.x;
  canvas.width = maxCanvasWidth;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw Error("Cannot rasterize subtitle text");

  const fontSpec = `${cue.italic ? "italic " : ""}${cue.fontWeight ?? "bold"} ${cue.fontSize}px ${cue.fontFamily || "sans-serif"}`;
  ctx.font = fontSpec;
  const maxTextWidth = Math.max(32, maxCanvasWidth - outlineWidth * 2 - 6);
  const lines = wrapSubtitleLines(
    cue.text.split(/\r?\n/),
    maxTextWidth,
    (s) => ctx.measureText(s).width
  );

  const totalHeight = lineHeight * lines.length + outlineWidth * 2 + 4;
  if (totalHeight > 576) throw Error("Text exceeds the DVD raster height");
  canvas.height = totalHeight;

  // Resizing canvas resets context state; re-apply font & stroke settings.
  ctx.font = fontSpec;
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  ctx.lineJoin = "round";
  ctx.lineWidth = outlineWidth;
  lines.forEach((line, i) => {
    const x = canvas.width / 2;
    const y = i * lineHeight + outlineWidth + 2;
    if (outlineWidth > 0) {
      ctx.strokeStyle = "black";
      ctx.strokeText(line, x, y);
    }
    ctx.fillStyle = "white";
    ctx.fillText(line, x, y);
  });
  const rgba = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
  const pixels = new Array<string>(canvas.width * canvas.height);
  for (let i = 0; i < pixels.length; i++) {
    const a = rgba[i * 4 + 3],
      l = rgba[i * 4];
    pixels[i] = a < 48 ? "0" : l < 100 ? "3" : a < 200 || l < 215 ? "2" : "1";
  }
  return { ...cue, width: canvas.width, height: canvas.height, pixels: pixels.join("") };
}
