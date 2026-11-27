import type { ProjectMenu } from "../api/types";
import { decodeMpeg2Preview, readImageDataUrl } from "../api/quark";

const hex = Array.from({ length: 256 }, (_, i) =>
  i.toString(16).padStart(2, "0"),
);

export function canvasRgb(ctx: CanvasRenderingContext2D) {
  const { width, height } = ctx.canvas;
  const pixels = ctx.getImageData(0, 0, width, height).data;
  const rows: string[] = [];
  for (let y = 0; y < height; y++) {
    let row = "";
    for (let i = y * width * 4; i < (y + 1) * width * 4; i += 4)
      row += hex[pixels[i]] + hex[pixels[i + 1]] + hex[pixels[i + 2]];
    rows.push(row);
  }
  return rows.join("");
}

async function image(url: string) {
  const bitmap = new Image();
  bitmap.src = url;
  await bitmap.decode();
  return bitmap;
}

export async function stillMenuPixels(
  menu: ProjectMenu,
  height: number,
  sourceVideo: string,
) {
  const canvas = document.createElement("canvas");
  canvas.width = 720;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw Error("Could not create the menu raster.");
  ctx.fillStyle = "black";
  ctx.fillRect(0, 0, 720, height);
  if (menu.backgroundImagePath || sourceVideo) {
    const bitmap = await image(
      menu.backgroundImagePath
        ? await readImageDataUrl(menu.backgroundImagePath)
        : await decodeMpeg2Preview(sourceVideo, 0),
    );
    const scale = Math.max(720 / bitmap.width, height / bitmap.height);
    ctx.drawImage(
      bitmap,
      (720 - bitmap.width * scale) / 2,
      (height - bitmap.height * scale) / 2,
      bitmap.width * scale,
      bitmap.height * scale,
    );
  }
  for (const b of menu.buttons) {
    if (!b.imagePath) continue;
    const bitmap = await image(await readImageDataUrl(b.imagePath));
    const w = b.x2 - b.x1,
      h = b.y2 - b.y1;
    const scale = Math.min(w / bitmap.width, h / bitmap.height);
    ctx.drawImage(
      bitmap,
      b.x1 + (w - bitmap.width * scale) / 2,
      b.y1 + (h - bitmap.height * scale) / 2,
      bitmap.width * scale,
      bitmap.height * scale,
    );
  }
  return canvasRgb(ctx);
}

export function freeButtonPosition(
  buttons: ProjectMenu["buttons"],
  height: number,
) {
  // A free rectangle can slide left and up until it meets an obstacle or the raster edge.
  const xs = new Set([buttons[0]?.x1 ?? 120, 0, ...buttons.map(b => b.x2 + 1)]);
  const ys = new Set([80, 0, ...buttons.map(b => b.y2 + 1)]);
  for (const x1 of xs) {
    if (x1 < 0 || x1 + 240 >= 720) continue;
    for (const y of ys) {
      if (y < 0 || y + 52 >= height) continue;
      if (
        !buttons.some(
          (b) => x1 <= b.x2 && x1 + 240 >= b.x1 && y <= b.y2 && y + 52 >= b.y1,
        )
      )
        return { x1, y1: y, x2: x1 + 240, y2: y + 52 };
    }
  }
  return { x1: 120, y1: 80, x2: 360, y2: 132 };
}
