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
}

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
  };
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
    return { ...newCue(ticks(range[0])), endTicks: ticks(range[1]), text: lines.join("\n") };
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
  if (cue.image) return cue;
  if (!cue.text.trim()) throw Error("Enter subtitle text or choose a bitmap");
  const canvas = document.createElement("canvas");
  const lines = cue.text.split(/\r?\n/);
  if (!Number.isInteger(cue.fontSize) || cue.fontSize < 8 || cue.fontSize > 96)
    throw Error("Font size must be 8–96 pixels");
  const lineHeight = Math.ceil(cue.fontSize * 1.2);
  if (!Number.isInteger(cue.x) || cue.x < 0 || cue.x >= 360 || lineHeight * lines.length + 4 > 576)
    throw Error("Text exceeds the DVD raster");
  canvas.width = 720 - 2 * cue.x;
  canvas.height = lineHeight * lines.length + 4;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw Error("Cannot rasterize subtitle text");
  ctx.font = "bold " + cue.fontSize + "px sans-serif";
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  ctx.lineJoin = "round";
  ctx.lineWidth = 3;
  lines.forEach((line, i) => {
    if (ctx.measureText(line).width + 4 > canvas.width)
      throw Error("Text exceeds the available width. Insert a line break or reduce the font size.");
    const x = canvas.width / 2,
      y = i * lineHeight + 2;
    ctx.strokeStyle = "black";
    ctx.strokeText(line, x, y);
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
