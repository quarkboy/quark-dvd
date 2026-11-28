import { useLayoutEffect, useRef, useState, type MutableRefObject } from "react";
import { createPortal } from "react-dom";
import {
  DEFAULT_PGC_CLUT,
  prepareSubpictures,
  readSubpictureSource,
  saveTextFile,
  type QuarkProject,
} from "../api/quark";
import { OverlayRaster, type ProofFrame } from "../components/OverlayRaster";
import { basename } from "../domain/paths";
import {
  SUBTITLE_FONT_FAMILIES,
  newCue,
  parseAss,
  parseSrt,
  rasterCue,
  readRecipe,
  resolveCueOverlaps,
  type Cue,
} from "../domain/subpictureCues";
import { Modal } from "../ui/primitives";
import "./Subpictures.css";

interface Props {
  guard: MutableRefObject<((action: () => void) => void) | null>;
  project: QuarkProject;
  onChangeProject: (p: QuarkProject) => void;
  onBrowse: (
    title: string,
    mode: "file" | "dir",
    initial: string,
    pick: (p: string) => void
  ) => void;
}

export function SubpictureView({ project, onChangeProject, onBrowse, guard }: Props) {
  const [cues, setCues] = useState<Cue[]>([newCue()]);
  const [index, setIndex] = useState(0);
  const [time, setTime] = useState(0);
  const [source, setSource] = useState("");
  const [output, setOutput] = useState("");
  const [title, setTitle] = useState("");
  const [frame, setFrame] = useState<ProofFrame>();
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(() => JSON.stringify(cues));
  const [pending, setPending] = useState<(() => void) | null>(null);

  const latest = useRef(project);
  latest.current = project;
  const deferred = useRef<(() => void) | null>(null);

  const dirty = JSON.stringify(cues) !== saved;
  const update =
    project.assets.some((a) => a.category === "subp" && a.path === output) ||
    project.titles.some((t) => t.subtitleTracks.some((s) => s.path === output && !!output));

  useLayoutEffect(() => {
    guard.current = (action) => {
      if (busy) {
        deferred.current = action;
      } else if (dirty) {
        setPending(() => action);
      } else {
        action();
      }
    };
    if (!busy && deferred.current) {
      const action = deferred.current;
      deferred.current = null;
      guard.current(action);
    }
    return () => {
      guard.current = null;
    };
  }, [guard, dirty, busy]);

  async function saveSource() {
    if (!source.toLowerCase().endsWith(".qspu.json")) {
      throw Error("Choose an editable .qspu.json filename.");
    }
    await saveTextFile(source, JSON.stringify({ version: 1, cues }, null, 2));
    setSaved(JSON.stringify(cues));
    setMessage("Saved editable subtitle source.");
  }

  const cue = cues[index];
  const standard = project.settings.standard;
  const clut = project.titles.find((t) => t.id === title)?.clut ?? DEFAULT_PGC_CLUT;

  const select = (i: number) => {
    setIndex(i);
    setTime(cues[i].startTicks / 90);
    setFrame(undefined);
    setMessage("");
  };

  function change(delta: Partial<Cue>) {
    setCues(cues.map((c, i) => (i === index ? { ...c, ...delta } : c)));
    setFrame(undefined);
    setMessage("");
  }

  async function run(fn: () => Promise<void>) {
    setBusy(true);
    setMessage("");
    try {
      await fn();
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  }

  function open(p: string) {
    void run(async () => {
      const result = await readSubpictureSource(p, standard);
      let next: Cue[];
      let adjusted = 0;
      if (result.cues) {
        next = readRecipe(result.cues);
      } else if (/\.srt$/i.test(p)) {
        const res = resolveCueOverlaps(parseSrt(result.content ?? ""));
        next = res.cues;
        adjusted = res.adjusted;
      } else if (/\.(ass|ssa)$/i.test(p)) {
        const res = resolveCueOverlaps(parseAss(result.content ?? ""));
        next = res.cues;
        adjusted = res.adjusted;
      } else {
        const doc = JSON.parse(result.content ?? "");
        if (doc.version !== 1) throw Error("Unsupported subpicture source version");
        next = readRecipe(doc.cues);
      }
      setSaved(JSON.stringify(next));
      setCues(next);
      setIndex(0);
      setTime(next[0].startTicks / 90);
      setFrame(undefined);
      const stem = p.replace(/(?:\.qspu\.json|\.[^.]+)$/i, "");
      setSource(`${stem}.qspu.json`);
      setOutput(`${stem}.sup`);
      if (adjusted > 0) {
        setMessage(
          `Imported ${next.length} cues (${adjusted} overlapping cue(s) auto-trimmed/merged for DVD SPU timing).`
        );
      }
    });
  }

  function prepare(publish: boolean) {
    void run(async () => {
      const destTitle = project.titles.find((t) => t.id === title);
      if (
        publish &&
        title &&
        !destTitle?.subtitleTracks.some((s) => s.path === output) &&
        (destTitle?.subtitleTracks.length ?? 0) >= 32
      ) {
        throw Error("This title already has 32 subtitle tracks");
      }

      const payload = {
        standard,
        cues: (publish ? cues : [cue]).map((c, i) => {
          try {
            return rasterCue(c);
          } catch (e) {
            throw new Error(`Cue ${publish ? i + 1 : index + 1}: ${String(e)}`, { cause: e });
          }
        }),
        clut,
        ticks: Math.round(time * 90),
      };

      if (!publish) {
        setFrame(await prepareSubpictures<ProofFrame>(payload));
        return;
      }

      const { bytes } = await prepareSubpictures<{ bytes: number }>({
        ...payload,
        output,
        update,
      });

      if (latest.current !== project) {
        throw Error(
          `The project changed during preparation. The subtitle track was saved to ${output}`
        );
      }

      const name = basename(output);
      const existing = project.assets.find((a) => a.path === output);
      const assets = existing
        ? project.assets.map((a) => (a === existing ? { ...a, size: bytes, probe: undefined } : a))
        : [
            ...project.assets,
            {
              id: crypto.randomUUID(),
              category: "subp" as const,
              name,
              path: output,
              size: bytes,
            },
          ];
      const titles = project.titles.map((t) =>
        t.id === title && !t.subtitleTracks.some((s) => s.path === output)
          ? {
              ...t,
              subtitleTracks: [
                ...t.subtitleTracks,
                { path: output, label: name, language: project.settings.defaultLanguage || "" },
              ],
            }
          : t
      );
      onChangeProject({ ...project, assets, titles });
      setMessage(`Prepared ${cues.length} cues and added ${name} to the Asset Library.`);
    });
  }

  return (
    <section className="card spu-workspace">
      <h2>Subtitle preparation</h2>
      {dirty && <span>Unsaved cue changes</span>}

      {pending &&
        createPortal(
          <Modal
            title="Unsaved subtitle edits"
            onClose={() => {
              if (!busy) setPending(null);
            }}
          >
            <p>Save the edited cues before continuing?</p>
            <label>
              Editable source file
              <input
                title="Path to save your editable subtitle cues as a .qspu.json file"
                value={source}
                onChange={(e) => setSource(e.target.value)}
                placeholder="subtitles.qspu.json"
              />
            </label>
            <div className="build-actions">
              <button
                type="button"
                disabled={busy || !source.toLowerCase().endsWith(".qspu.json")}
                onClick={() =>
                  void run(async () => {
                    await saveSource();
                    setPending(null);
                    pending();
                  })
                }
              >
                Save and continue
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setPending(null);
                  pending();
                }}
              >
                Discard and continue
              </button>
              <button type="button" disabled={busy} onClick={() => setPending(null)}>
                Cancel
              </button>
            </div>
            {message && <p role="status">{message}</p>}
          </Modal>,
          document.body
        )}

      <fieldset disabled={busy} className="spu-workspace">
        <div className="spu-controls">
          <button
            type="button"
            onClick={() =>
              onBrowse(
                "Open subtitle source (.sup, .srt, .ass, .ssa, .sst, .son, .qspu.json)",
                "file",
                source || ".",
                (p) => guard.current?.(() => open(p))
              )
            }
          >
            Open source…
          </button>
          <label>
            Editable source file
            <input
              title="File path for saving and reopening editable subtitle cues (.qspu.json)"
              value={source}
              placeholder="subtitles.qspu.json"
              onChange={(e) => setSource(e.target.value)}
            />
          </label>
          <button
            type="button"
            disabled={!source.toLowerCase().endsWith(".qspu.json")}
            onClick={() => void run(saveSource)}
          >
            Save source
          </button>
        </div>

        <div className="spu-editor">
          <div>
            <h3>Cues</h3>
            <div className="spu-cues">
              {cues.map((c, i) => (
                <button key={i} type="button" aria-pressed={index === i} onClick={() => select(i)}>
                  {i + 1} · {(c.startTicks / 90000).toFixed(2)} s ·{" "}
                  {c.image
                    ? basename(c.image)
                    : c.pixels
                      ? `SPU bitmap (${c.width}×${c.height})`
                      : c.text.slice(0, 32) || "Empty cue"}
                </button>
              ))}
            </div>
            <button
              type="button"
              onClick={() => {
                const c = newCue(cues[cues.length - 1].endTicks);
                setCues([...cues, c]);
                setIndex(cues.length);
                setTime(c.startTicks / 90);
                setFrame(undefined);
              }}
            >
              Add cue
            </button>
            <button
              type="button"
              disabled={cues.length <= 1}
              onClick={() => {
                const next = cues.filter((_, i) => i !== index);
                const nextIdx = Math.min(index, next.length - 1);
                setCues(next);
                setIndex(nextIdx);
                setTime(next[nextIdx].startTicks / 90);
                setFrame(undefined);
              }}
            >
              Remove cue
            </button>
          </div>

          <div className="spu-workspace">
            <div className="spu-controls">
              {(["startTicks", "endTicks"] as const).map((k) => (
                <label key={k}>
                  {k === "startTicks" ? "Start" : "End"} (ms)
                  <input
                    type="number"
                    title={
                      k === "startTicks"
                        ? "When this subtitle appears in milliseconds from the start of the title"
                        : "When this subtitle disappears in milliseconds from the start of the title"
                    }
                    min={0}
                    step="any"
                    value={cue[k] / 90}
                    onChange={(e) => {
                      const ms = Number(e.target.value);
                      if (!Number.isFinite(ms) || ms < 0) return;
                      const ticks = Math.round(ms * 90);
                      if (k === "startTicks" && ticks > cue.endTicks) {
                        change({ startTicks: ticks, endTicks: ticks + 90_000 });
                      } else if (k === "endTicks" && ticks < cue.startTicks) {
                        change({ endTicks: cue.startTicks });
                      } else {
                        change({ [k]: ticks });
                      }
                    }}
                  />
                </label>
              ))}
              <label title="Show this cue even when the viewer has subtitles turned off (used for foreign signs or dialogue)">
                <input
                  type="checkbox"
                  title="Show this cue even when the viewer has subtitles turned off (used for foreign signs or dialogue)"
                  checked={cue.forced}
                  onChange={(e) => change({ forced: e.target.checked })}
                />
                Forced display
              </label>
            </div>

            <label>
              Subtitle text{" "}
              {cue.pixels && (
                <button
                  type="button"
                  className="secondary"
                  style={{ marginLeft: 8, fontSize: 11, padding: "1px 6px" }}
                  onClick={() => change({ pixels: undefined, width: undefined, height: undefined })}
                >
                  Clear embedded SPU bitmap to type text
                </button>
              )}
              <textarea
                title="Text rendered into a DVD subpicture graphic for this cue (long lines wrap automatically)"
                value={cue.text}
                disabled={!!cue.image || !!cue.pixels}
                placeholder={
                  cue.pixels
                    ? `Embedded SPU bitmap (${cue.width}×${cue.height} px) loaded from .sup`
                    : undefined
                }
                rows={3}
                onChange={(e) => change({ text: e.target.value })}
              />
            </label>

            <div className="spu-controls">
              <label>
                Bitmap artwork
                <input
                  title="Optional pre-rendered PNG or BMP image to use instead of rasterized text for this cue"
                  placeholder="Optional PNG or BMP"
                  value={cue.image}
                  onChange={(e) => change({ image: e.target.value })}
                />
              </label>
              <button
                type="button"
                onClick={() =>
                  onBrowse("Choose cue artwork", "file", cue.image || ".", (p) =>
                    change({ image: p })
                  )
                }
              >
                Browse…
              </button>
            </div>

            <div className="spu-controls">
              {(["x", "y", "fontSize"] as const).map((k) => (
                <label key={k}>
                  {k === "fontSize" ? "Text size (px)" : `${k.toUpperCase()} (px)`}
                  <input
                    type="number"
                    title={
                      k === "x"
                        ? "Horizontal margin/position in pixels on the 720-px DVD frame"
                        : k === "y"
                          ? "Vertical position in pixels from the top of the DVD frame"
                          : "Font height in pixels for rasterized subtitle text"
                    }
                    min={0}
                    value={cue[k]}
                    onChange={(e) => {
                      const v = Number(e.target.value);
                      if (Number.isFinite(v) && v >= 0) change({ [k]: Math.round(v) });
                    }}
                  />
                </label>
              ))}
              <label>
                Outline (px)
                <input
                  type="number"
                  title="Dark border thickness around text in pixels for readability over bright video (0 = no outline)"
                  min={0}
                  max={8}
                  value={cue.outlineWidth ?? 3}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    if (Number.isFinite(v)) {
                      change({ outlineWidth: Math.max(0, Math.min(8, Math.round(v))) });
                    }
                  }}
                />
              </label>
            </div>

            <div className="spu-controls">
              <label>
                Font family
                <select
                  title="Font typeface used when rendering text cues to DVD subpicture bitmaps"
                  value={cue.fontFamily ?? "sans-serif"}
                  onChange={(e) => change({ fontFamily: e.target.value })}
                >
                  {SUBTITLE_FONT_FAMILIES.map((f) => (
                    <option key={f.value} value={f.value}>
                      {f.label}
                    </option>
                  ))}
                  {cue.fontFamily &&
                    !SUBTITLE_FONT_FAMILIES.some((f) => f.value === cue.fontFamily) && (
                      <option value={cue.fontFamily}>{cue.fontFamily}</option>
                    )}
                </select>
              </label>
              <label>
                Weight
                <select
                  title="Text thickness (Bold is easier to read on interlaced TVs)"
                  value={cue.fontWeight ?? "bold"}
                  onChange={(e) => change({ fontWeight: e.target.value as "bold" | "normal" })}
                >
                  <option value="bold">Bold</option>
                  <option value="normal">Normal</option>
                </select>
              </label>
              <label
                title="Render this cue's text in italics"
                style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}
              >
                <input
                  type="checkbox"
                  title="Render this cue's text in italics"
                  checked={Boolean(cue.italic)}
                  onChange={(e) => change({ italic: e.target.checked })}
                />
                Italic
              </label>
            </div>

            <div className="spu-controls">
              {(["colors", "alpha"] as const).map((k) => (
                <label key={k}>
                  {k === "colors" ? "Palette indices" : "Opacity"} (codes 3, 2, 1, 0)
                  <input
                    title={
                      k === "colors"
                        ? "Four hex digits (0–F) mapping SPU pixel codes 3, 2, 1, 0 to entries in the Title's 16-color palette"
                        : "Four hex digits (0=transparent to F=opaque) setting visibility for SPU pixel codes 3, 2, 1, 0"
                    }
                    maxLength={4}
                    value={cue[k]}
                    onChange={(e) => change({ [k]: e.target.value })}
                  />
                </label>
              ))}
            </div>

            {cues.length > 1 && (
              <div className="spu-controls">
                <button
                  type="button"
                  className="secondary"
                  onClick={() => {
                    setCues(
                      cues.map((c) => ({
                        ...c,
                        x: cue.x,
                        y: cue.y,
                        fontSize: cue.fontSize,
                        fontFamily: cue.fontFamily ?? "sans-serif",
                        fontWeight: cue.fontWeight ?? "bold",
                        italic: Boolean(cue.italic),
                        outlineWidth: cue.outlineWidth ?? 3,
                        colors: cue.colors,
                        alpha: cue.alpha,
                      }))
                    );
                    setFrame(undefined);
                    setMessage(
                      `Applied font, style, position, and palette to all ${cues.length} cues.`
                    );
                  }}
                >
                  Apply style &amp; position to all {cues.length} cues
                </button>
                <button
                  type="button"
                  className="secondary"
                  onClick={() => {
                    const res = resolveCueOverlaps(cues);
                    setCues(res.cues);
                    setIndex((cur) => Math.min(cur, res.cues.length - 1));
                    setFrame(undefined);
                    setMessage(
                      res.adjusted > 0
                        ? `Fixed ${res.adjusted} overlapping cue(s).`
                        : "All cues are already non-overlapping and in order."
                    );
                  }}
                >
                  Fix overlaps
                </button>
              </div>
            )}
          </div>
        </div>

        <div className="spu-controls">
          <label>
            Destination and proof palette
            <select
              title="Choose which title's color palette to preview with and optionally attach the prepared .sup track to"
              value={title}
              onChange={(e) => {
                setTitle(e.target.value);
                setFrame(undefined);
              }}
            >
              <option value="">Asset Library only · default palette</option>
              {project.titles.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Proof time (ms)
            <input
              type="number"
              title="Playback time in milliseconds to preview the encoded subtitle cue"
              step="any"
              min={0}
              value={time}
              onChange={(e) => {
                setTime(+e.target.value);
                setFrame(undefined);
              }}
            />
          </label>
          <button type="button" onClick={() => prepare(false)}>
            Proof selected cue
          </button>
        </div>

        {frame && (
          <>
            <OverlayRaster frame={frame} height={standard === "PAL" ? 576 : 480} />
            <output>
              {frame.dataUrl
                ? `${frame.width} × ${frame.height} at (${frame.x}, ${frame.y})`
                : "Cue is hidden at this time."}
            </output>
          </>
        )}

        <div className="spu-controls">
          <label style={{ flex: 1, minWidth: 320 }}>
            Prepared .sup file
            <input
              style={{ width: "100%" }}
              title="Output path for the DVD-ready binary .sup subtitle stream"
              value={output}
              onChange={(e) => setOutput(e.target.value)}
              placeholder="/project/assets/subtitles.sup"
            />
          </label>
          <button
            type="button"
            onClick={() =>
              onBrowse("Choose output directory", "dir", ".", (p) => {
                const sep = p.includes("\\") ? "\\" : "/";
                setOutput(`${p.replace(/[\\/]+$/, "")}${sep}subtitles.sup`);
              })
            }
          >
            Directory…
          </button>
          <button
            type="button"
            className="primary"
            disabled={!output.trim().toLowerCase().endsWith(".sup")}
            title={
              output.trim() && !output.trim().toLowerCase().endsWith(".sup")
                ? "Output file must end with .sup"
                : undefined
            }
            onClick={() => prepare(true)}
          >
            {update ? "Update prepared track" : "Prepare subtitle track"}
          </button>
        </div>
      </fieldset>

      {message && <p role="status">{message}</p>}
    </section>
  );
}
