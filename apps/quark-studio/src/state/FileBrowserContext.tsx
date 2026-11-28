/**
 * Cross-platform file/folder/save picker context.
 *
 * Uses native OS dialogs (`@tauri-apps/plugin-dialog`: Windows Explorer, macOS Finder,
 * Linux XDG Portal) when running in Tauri desktop mode, and falls back to the HTML
 * `FileBrowserModal` in browser preview mode.
 */

import { open as tauriOpen, save as tauriSave, type DialogFilter } from "@tauri-apps/plugin-dialog";
import { createContext, type ReactNode, useCallback, useContext, useRef, useState } from "react";
import { isTauri } from "../api/client";
import { FileBrowserModal } from "../components/FileBrowserModal";

export interface PickPathOptions {
  title: string;
  mode: "any" | "dir" | "file" | "save";
  initialPath?: string;
  filters?: DialogFilter[];
}

export interface FileBrowserContextValue {
  pick: (opts: PickPathOptions) => Promise<string | null>;
}

/** Infers helpful OS file dialog extension filters from the picker title when not explicitly provided. */
function inferFilters(title: string): DialogFilter[] | undefined {
  const t = title.toLowerCase();
  if (t.includes("prepared asset") || t.includes("import asset")) {
    return [
      {
        name: "All Prepared DVD Assets",
        extensions: [
          "m2v",
          "m1v",
          "mpv",
          "ac3",
          "dts",
          "mp2",
          "mpa",
          "wav",
          "lpcm",
          "sup",
          "png",
          "jpg",
          "jpeg",
          "bmp",
          "webp",
          "svg",
        ],
      },
      { name: "DVD Video Streams", extensions: ["m2v", "m1v", "mpv"] },
      { name: "DVD Audio Streams", extensions: ["ac3", "dts", "mp2", "mpa", "wav", "lpcm"] },
      { name: "DVD Subtitles", extensions: ["sup"] },
      { name: "Menu Artwork & Images", extensions: ["png", "jpg", "jpeg", "bmp", "webp", "svg"] },
      { name: "All Files", extensions: ["*"] },
    ];
  }
  if (t.includes("project") || t.includes(".quark.json")) {
    return [{ name: "Quark DVD Project", extensions: ["json"] }];
  }
  if (t.includes(".iso") || t.includes("iso image")) {
    return [{ name: "DVD-Video Disc Image", extensions: ["iso", "img"] }];
  }
  if (t.includes(".scc") || t.includes("caption") || t.includes("line-21")) {
    return [{ name: "Scenarist Closed Captions", extensions: ["scc"] }];
  }
  if (t.includes("audio") || t.includes(".ac3") || t.includes(".dts") || t.includes(".wav")) {
    return [
      { name: "DVD Audio Streams", extensions: ["ac3", "dts", "mp2", "mpa", "wav", "lpcm"] },
      { name: "All Files", extensions: ["*"] },
    ];
  }
  if (t.includes("subtitle") || t.includes(".sup") || t.includes(".sst") || t.includes(".son")) {
    return [
      {
        name: "DVD Subtitles",
        extensions: ["srt", "ass", "ssa", "sup", "sst", "son", "json", "png", "bmp"],
      },
      { name: "All Files", extensions: ["*"] },
    ];
  }
  if (
    t.includes("image") ||
    t.includes("background") ||
    t.includes("overlay") ||
    t.includes("button")
  ) {
    return [
      {
        name: "Images & SPU Overlays",
        extensions: ["png", "jpg", "jpeg", "bmp", "webp", "svg", "sup"],
      },
      { name: "All Files", extensions: ["*"] },
    ];
  }
  if (t.includes("m2v") || t.includes("mpeg-2") || t.includes("encoded")) {
    return [
      { name: "MPEG-2 Video Stream", extensions: ["m2v", "m1v", "mpv", "vob"] },
      { name: "All Files", extensions: ["*"] },
    ];
  }
  if (t.includes("source") || t.includes("video") || t.includes("y4m") || t.includes("vpy")) {
    return [
      {
        name: "Video / Script Sources",
        extensions: [
          "mp4",
          "mkv",
          "mov",
          "avi",
          "m2ts",
          "ts",
          "y4m",
          "vpy",
          "avs",
          "m2v",
          "mpg",
          "mpeg",
          "vob",
        ],
      },
      { name: "All Files", extensions: ["*"] },
    ];
  }
  return undefined;
}

/** Avoids passing non-existent relative `./...` paths to native Windows dialogs (which can reject them). */
function sanitizeDefaultPath(initialPath?: string): string | undefined {
  const trimmed = initialPath?.trim();
  if (!trimmed || trimmed.startsWith("./") || trimmed.startsWith(".\\") || trimmed === ".") {
    return undefined;
  }
  return trimmed;
}

const FileBrowserContext = createContext<FileBrowserContextValue | null>(null);

export function FileBrowserProvider({ children }: { children: ReactNode }) {
  const [active, setActive] = useState<PickPathOptions | null>(null);
  const resolverRef = useRef<((path: string | null) => void) | null>(null);

  const pick = useCallback(async (opts: PickPathOptions): Promise<string | null> => {
    if (isTauri()) {
      const defaultPath = sanitizeDefaultPath(opts.initialPath);
      const filters = opts.mode === "dir" ? undefined : (opts.filters ?? inferFilters(opts.title));
      try {
        if (opts.mode === "save") {
          const picked = await tauriSave({
            title: opts.title,
            defaultPath,
            filters,
          });
          return typeof picked === "string" ? picked : null;
        }
        const picked = await tauriOpen({
          title: opts.title,
          defaultPath,
          directory: opts.mode === "dir",
          multiple: false,
          filters,
        });
        return typeof picked === "string" ? picked : null;
      } catch (err) {
        console.warn("Native OS file dialog failed, falling back to built-in browser:", err);
      }
    }

    if (resolverRef.current) {
      resolverRef.current(null);
    }
    setActive(opts);
    return new Promise((resolve) => {
      resolverRef.current = resolve;
    });
  }, []);

  const finish = useCallback((result: string | null) => {
    const res = resolverRef.current;
    resolverRef.current = null;
    setActive(null);
    res?.(result);
  }, []);

  return (
    <FileBrowserContext.Provider value={{ pick }}>
      {children}
      {active && (
        <FileBrowserModal
          title={active.title}
          mode={active.mode === "save" ? "file" : active.mode}
          initialPath={active.initialPath ?? ""}
          onSelect={(path) => finish(path)}
          onClose={() => finish(null)}
        />
      )}
    </FileBrowserContext.Provider>
  );
}

export function useFileBrowser(): FileBrowserContextValue {
  const ctx = useContext(FileBrowserContext);
  if (!ctx) throw new Error("useFileBrowser must be used within a FileBrowserProvider");
  return ctx;
}
