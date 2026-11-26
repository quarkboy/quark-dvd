/** Pure path & byte formatting helpers shared across Studio views. */

const IMAGE_EXT_RE = /\.(png|jpe?g|webp|gif|bmp|svg)$/i;

export function isImagePath(path: string): boolean {
  return IMAGE_EXT_RE.test(path.trim());
}

export function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function replaceExt(path: string, newExt: string): string {
  const dot = path.lastIndexOf(".");
  const slash = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const cleanExt = newExt.startsWith(".") ? newExt : `.${newExt}`;
  if (dot > slash) {
    return `${path.slice(0, dot)}${cleanExt}`;
  }
  return `${path}${cleanExt}`;
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}
