import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { quark, type ChapterTimeline, type VideoFrameResult } from "../api/quark";

export interface Mpeg2PlayerPosition {
  frameIndex: number;
  gopIndex: number;
  totalFrames: number;
  fps: number;
  width: number;
  height: number;
}

export interface Mpeg2PlayerProps {
  path: string;
  aspect?: "16:9" | "4:3";
  visible?: boolean;
  /** External seek request; bump `seq` to trigger a jump to `frame` or `gop`. */
  seekRequest?: { frame?: number; gop?: number; seq: number } | null;
  /** Optional pre-indexed timeline (avoids duplicate chapterTimeline call). */
  timeline?: ChapterTimeline | null;
  showSafeGuides?: boolean;
  compact?: boolean;
  emptyMessage?: string;
  overlay?: ReactNode;
  onPositionChange?: (pos: Mpeg2PlayerPosition) => void;
  onFrameReady?: (ready: boolean) => void;
}

export function formatFrameTc(frame: number, fps: number): string {
  const nominal = Math.max(1, Math.round(fps || 30));
  const safe = Math.max(0, Math.floor(frame));
  const totalSec = Math.floor(safe / nominal);
  const hh = Math.floor(totalSec / 3600);
  const mm = Math.floor((totalSec % 3600) / 60);
  const ss = totalSec % 60;
  const ff = safe % nominal;
  return [hh, mm, ss, ff].map((n) => String(n).padStart(2, "0")).join(":");
}

export function Mpeg2Player({
  path,
  aspect = "16:9",
  visible = true,
  seekRequest = null,
  timeline: externalTimeline = null,
  showSafeGuides = false,
  compact = false,
  emptyMessage = "Select an MPEG-2 (.m2v / .m1v) video stream to play and step frames",
  overlay,
  onPositionChange,
  onFrameReady,
}: Mpeg2PlayerProps) {
  const source = path.trim();
  const [internalTimeline, setInternalTimeline] = useState<{
    path: string;
    index: ChapterTimeline;
  } | null>(null);
  const [frameIndex, setFrameIndex] = useState(0);
  const [decoded, setDecoded] = useState<(VideoFrameResult & { path: string }) | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState<number>(1);

  const onPosRef = useRef(onPositionChange);
  onPosRef.current = onPositionChange;
  const onReadyRef = useRef(onFrameReady);
  onReadyRef.current = onFrameReady;

  const timeline =
    externalTimeline ?? (internalTimeline?.path === source ? internalTimeline.index : null);
  const totalFrames = decoded?.path === source ? decoded.totalFrames : (timeline?.totalFrames ?? 0);
  const maxFrame = Math.max(0, totalFrames - 1);
  const fps = decoded?.path === source ? decoded.fps : (timeline?.fps ?? 30000 / 1001);
  const currentGop = decoded?.path === source ? decoded.gopIndex : 0;
  const totalGops = timeline?.starts.length ?? 0;
  const exactFrame = decoded?.path === source && !!decoded.dataUrl;

  // Reset when source path changes
  useEffect(() => {
    setPlaying(false);
    setFrameIndex(0);
    setDecoded(null);
    setError(null);
  }, [source]);

  // Pause when hidden
  useEffect(() => {
    if (!visible) setPlaying(false);
  }, [visible]);

  // Index timeline if caller did not supply one
  useEffect(() => {
    if (externalTimeline || !visible || !source) return;
    let live = true;
    quark
      .chapterTimeline(source)
      .then((index) => {
        if (live) setInternalTimeline({ path: source, index });
      })
      .catch(() => {
        // decodeVideoFrame will still report totalFrames & fps
      });
    return () => {
      live = false;
    };
  }, [externalTimeline, visible, source]);

  // Apply external seek requests (e.g. chapter View click or subtitle PTS jump)
  const lastSeekSeq = useRef(-1);
  useEffect(() => {
    if (!seekRequest || seekRequest.seq === lastSeekSeq.current) return;
    lastSeekSeq.current = seekRequest.seq;
    setPlaying(false);
    if (seekRequest.frame !== undefined) {
      setFrameIndex(Math.max(0, Math.round(seekRequest.frame)));
    } else if (seekRequest.gop !== undefined && timeline?.starts.length) {
      const g = Math.max(0, Math.min(timeline.starts.length - 1, seekRequest.gop));
      setFrameIndex(timeline.starts[g] ?? 0);
    }
  }, [seekRequest, timeline]);

  // Notify parent when frame readiness changes
  useEffect(() => {
    onReadyRef.current?.(exactFrame);
  }, [exactFrame]);

  // Single-frame decode when paused (or initial frame)
  useEffect(() => {
    if (playing) return;
    if (!visible || !source) {
      setDecoded(null);
      setLoading(false);
      setError(null);
      return;
    }
    let live = true;
    setLoading(true);
    setError(null);
    const timer = window.setTimeout(() => {
      quark
        .decodeVideoFrame(source, frameIndex)
        .then((res) => {
          if (!live) return;
          setDecoded({ ...res, path: source });
          if (res.frameIndex !== frameIndex) setFrameIndex(res.frameIndex);
          onPosRef.current?.({
            frameIndex: res.frameIndex,
            gopIndex: res.gopIndex,
            totalFrames: res.totalFrames,
            fps: res.fps,
            width: res.width,
            height: res.height,
          });
        })
        .catch((e) => {
          if (live) setError(String(e));
        })
        .finally(() => {
          if (live) setLoading(false);
        });
    }, 25);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [visible, source, frameIndex, playing]);

  // Continuous playback loop when playing === true (non-overlapping, GOP-cached)
  const frameRef = useRef(frameIndex);
  frameRef.current = frameIndex;
  const speedRef = useRef(speed);
  speedRef.current = speed;

  useEffect(() => {
    if (!playing || !visible || !source) return;
    let live = true;
    let timerId: number | undefined;

    const tick = async () => {
      if (!live) return;
      const t0 = performance.now();
      const target = frameRef.current;
      try {
        const res = await quark.decodeVideoFrame(source, target);
        if (!live) return;
        setDecoded({ ...res, path: source });
        onPosRef.current?.({
          frameIndex: res.frameIndex,
          gopIndex: res.gopIndex,
          totalFrames: res.totalFrames,
          fps: res.fps,
          width: res.width,
          height: res.height,
        });
        const next = res.frameIndex + 1;
        if (next >= res.totalFrames) {
          setPlaying(false);
          return;
        }
        frameRef.current = next;
        setFrameIndex(next);
        const targetMs = 1000 / Math.max(1, res.fps * speedRef.current);
        const elapsed = performance.now() - t0;
        const delay = Math.max(4, Math.round(targetMs - elapsed));
        timerId = window.setTimeout(() => void tick(), delay);
      } catch (e) {
        if (live) {
          setError(String(e));
          setPlaying(false);
        }
      }
    };

    void tick();
    return () => {
      live = false;
      if (timerId !== undefined) window.clearTimeout(timerId);
    };
  }, [playing, visible, source]);

  const stepFrame = useCallback(
    (delta: number) => {
      setPlaying(false);
      setFrameIndex((f) => Math.max(0, Math.min(maxFrame || Number.MAX_SAFE_INTEGER, f + delta)));
    },
    [maxFrame]
  );

  const stepGop = useCallback(
    (delta: number) => {
      setPlaying(false);
      if (!timeline?.starts.length) {
        setFrameIndex((f) => Math.max(0, f + delta * 12));
        return;
      }
      const nextGop = Math.max(0, Math.min(timeline.starts.length - 1, currentGop + delta));
      setFrameIndex(timeline.starts[nextGop] ?? 0);
    },
    [timeline, currentGop]
  );

  const togglePlay = useCallback(() => {
    if (!source) return;
    if (!playing && totalFrames > 0 && frameIndex >= totalFrames - 1) {
      setFrameIndex(0);
    }
    setPlaying((p) => !p);
  }, [source, playing, totalFrames, frameIndex]);

  return (
    <div
      style={{ display: "grid", gap: compact ? 6 : 8, outline: "none" }}
      tabIndex={0}
      onKeyDown={(e) => {
        if (
          e.target instanceof HTMLInputElement ||
          e.target instanceof HTMLSelectElement ||
          e.target instanceof HTMLTextAreaElement
        ) {
          return;
        }
        if (e.code === "Space") {
          e.preventDefault();
          togglePlay();
        } else if (e.key === "ArrowRight") {
          e.preventDefault();
          if (e.shiftKey) stepGop(1);
          else stepFrame(1);
        } else if (e.key === "ArrowLeft") {
          e.preventDefault();
          if (e.shiftKey) stepGop(-1);
          else stepFrame(-1);
        }
      }}
    >
      {/* Viewport */}
      <div
        style={{
          position: "relative",
          width: "100%",
          aspectRatio: aspect === "16:9" ? "16 / 9" : "4 / 3",
          background: "radial-gradient(circle at 50% 40%, #1d2738 0%, #0d121b 100%)",
          borderRadius: 6,
          overflow: "hidden",
          border: "1px solid var(--border-strong)",
        }}
      >
        {exactFrame ? (
          <img
            src={decoded.dataUrl}
            alt={`MPEG-2 frame ${decoded.frameIndex}`}
            style={{
              width: "100%",
              height: "100%",
              maxHeight: "none",
              objectFit: "fill",
              display: "block",
            }}
          />
        ) : (
          <div
            style={{
              position: "absolute",
              inset: 0,
              display: "grid",
              placeItems: "center",
              textAlign: "center",
              padding: 16,
              color: "var(--muted)",
            }}
          >
            <div>
              <div style={{ fontSize: 13, color: "var(--text)", marginBottom: 4 }}>
                {loading
                  ? `Decoding frame #${frameIndex}…`
                  : source
                    ? "MPEG-2 Monitor Ready"
                    : emptyMessage}
              </div>
              {source && (
                <div style={{ fontSize: 11 }}>
                  Frame #{frameIndex} · GOP #{currentGop}
                </div>
              )}
            </div>
          </div>
        )}

        {showSafeGuides && (
          <>
            <div
              style={{
                position: "absolute",
                inset: "5%",
                border: "1px dashed rgba(255,255,255,0.14)",
                pointerEvents: "none",
              }}
            />
            <div
              style={{
                position: "absolute",
                inset: "10%",
                border: "1px dashed rgba(94,174,255,0.18)",
                pointerEvents: "none",
              }}
            />
          </>
        )}

        {overlay}
      </div>

      {/* Transport & frame-accurate controls */}
      {source && (
        <div style={{ display: "grid", gap: 6 }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 6,
            }}
          >
            <div style={{ display: "flex", gap: 4, alignItems: "center", flexWrap: "wrap" }}>
              <button
                type="button"
                className={playing ? "primary" : "secondary"}
                style={{ padding: "3px 9px", fontSize: 11.5 }}
                title="Play or pause MPEG-2 video (Space)"
                onClick={togglePlay}
              >
                {playing ? "⏸ Pause" : "▶ Play"}
              </button>
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 7px", fontSize: 11 }}
                disabled={frameIndex <= 0}
                title="Step back 1 frame (Left Arrow)"
                onClick={() => stepFrame(-1)}
              >
                ◀ 1f
              </button>
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 7px", fontSize: 11 }}
                disabled={totalFrames > 0 && frameIndex >= maxFrame}
                title="Step forward 1 frame (Right Arrow)"
                onClick={() => stepFrame(1)}
              >
                1f ▶
              </button>
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 7px", fontSize: 11 }}
                disabled={currentGop <= 0}
                title="Jump to previous GOP keyframe (Shift+Left)"
                onClick={() => stepGop(-1)}
              >
                ⏮ GOP
              </button>
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 7px", fontSize: 11 }}
                disabled={totalGops > 0 && currentGop >= totalGops - 1}
                title="Jump to next GOP keyframe (Shift+Right)"
                onClick={() => stepGop(1)}
              >
                GOP ⏭
              </button>
              <select
                aria-label="Playback speed"
                title="Playback speed multiplier"
                style={{ fontSize: 11, padding: "2px 4px", width: "auto" }}
                value={speed}
                onChange={(e) => setSpeed(Number(e.target.value))}
              >
                <option value={0.5}>0.5×</option>
                <option value={1}>1×</option>
                <option value={2}>2×</option>
              </select>
            </div>

            <div
              className="mono"
              style={{ display: "flex", gap: 6, alignItems: "center", fontSize: 11 }}
            >
              <strong>{formatFrameTc(frameIndex, fps)}</strong>
              <span style={{ color: "var(--muted)" }}>·</span>
              <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
                <span style={{ color: "var(--muted)" }}>Frame</span>
                <input
                  type="number"
                  aria-label="Seek frame"
                  title="Jump directly to a 0-based frame index"
                  min={0}
                  max={totalFrames > 0 ? maxFrame : undefined}
                  style={{ width: 68, textAlign: "center", fontSize: 11, padding: "2px 4px" }}
                  value={frameIndex}
                  onChange={(e) => {
                    setPlaying(false);
                    const v = Math.max(0, Math.trunc(Number(e.target.value) || 0));
                    setFrameIndex(totalFrames > 0 ? Math.min(maxFrame, v) : v);
                  }}
                />
              </label>
              {totalFrames > 0 && (
                <span style={{ color: "var(--muted)" }}>
                  / {totalFrames.toLocaleString()} (GOP {currentGop}
                  {totalGops > 0 ? `/${totalGops}` : ""})
                </span>
              )}
            </div>
          </div>

          {totalFrames > 1 && (
            <input
              type="range"
              aria-label="Scrub video frames"
              title="Scrub to any exact frame in the MPEG-2 stream"
              min={0}
              max={maxFrame}
              value={Math.min(frameIndex, maxFrame)}
              onChange={(e) => {
                setPlaying(false);
                setFrameIndex(Number(e.target.value));
              }}
              style={{ width: "100%" }}
            />
          )}
        </div>
      )}

      {error && <div className="badge err">{error}</div>}
    </div>
  );
}
