import { DEFAULT_VIDEO_FILTERS, type VideoFilterConfig } from "../../api/quark";

interface VideoCleanupPanelProps {
  filters: VideoFilterConfig;
  onChange: (next: VideoFilterConfig) => void;
}

export function VideoCleanupPanel({ filters, onChange }: VideoCleanupPanelProps) {
  return (
    <div className="card" style={{ display: "grid", gap: 12 }}>
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: 10,
        }}
      >
        <div>
          <h3 style={{ margin: 0 }}>Video Cleanup Pipeline (AviSynth-Inspired, Pure Rust)</h3>
          <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
            Order: Stab → DeSpot → MDegrain → LSF Sharpen → Deband → Levels / Limiter / ChromaShift
          </div>
        </div>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
          <button
            className="secondary"
            style={{ fontSize: 11 }}
            onClick={() => onChange({ ...DEFAULT_VIDEO_FILTERS })}
          >
            Bypass All
          </button>
          <button
            className="secondary"
            style={{ fontSize: 11 }}
            onClick={() =>
              onChange({
                ...DEFAULT_VIDEO_FILTERS,
                stabEnabled: true,
                stabMaxShift: 4,
                despotEnabled: true,
                despotThreshold: 18,
                degrainEnabled: true,
                degrainThSad: 280,
                sharpenStrength: 0.35,
                sharpenOvershoot: 1,
                broadcastLimiter: true,
              })
            }
          >
            Film Restoration
          </button>
          <button
            className="secondary"
            style={{ fontSize: 11 }}
            onClick={() =>
              onChange({
                ...DEFAULT_VIDEO_FILTERS,
                stabEnabled: true,
                stabMaxShift: 6,
                despotEnabled: true,
                despotThreshold: 16,
                degrainEnabled: true,
                degrainThSad: 450,
                sharpenStrength: 0.45,
                sharpenOvershoot: 1,
                broadcastLimiter: true,
                chromaShiftX: -1,
              })
            }
          >
            VHS / Analog Rescue
          </button>
          <button
            className="secondary"
            style={{ fontSize: 11 }}
            onClick={() =>
              onChange({
                ...DEFAULT_VIDEO_FILTERS,
                degrainEnabled: true,
                degrainThSad: 200,
                sharpenStrength: 0.25,
                sharpenOvershoot: 0,
                debandEnabled: true,
                debandThreshold: 12,
                debandRange: 12,
                debandGrain: 3,
                broadcastLimiter: true,
              })
            }
          >
            Anime Polish
          </button>
        </div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 10 }}>
        {/* 1. Stab / DePan */}
        <div
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            display: "grid",
            gap: 8,
            alignContent: "start",
          }}
        >
          <label
            title="Enable micro-jitter and film gate-weave stabilization"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontWeight: 600,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              title="Enable micro-jitter and film gate-weave stabilization"
              checked={filters.stabEnabled}
              onChange={(e) => onChange({ ...filters, stabEnabled: e.target.checked })}
            />
            <span>1. Stabilize (Stab / DePan)</span>
          </label>
          <div style={{ fontSize: 11, color: "var(--muted)" }}>
            Cancels film gate weave &amp; micro-jitter with mirrored edge fill.
          </div>
          <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
            <span style={{ color: "var(--muted)" }}>Max Shift (px): {filters.stabMaxShift}</span>
            <input
              type="range"
              title="Maximum horizontal/vertical stabilization correction in pixels"
              min={1}
              max={16}
              disabled={!filters.stabEnabled}
              value={filters.stabMaxShift}
              onChange={(e) => onChange({ ...filters, stabMaxShift: Number(e.target.value) })}
            />
          </label>
        </div>

        {/* 2. DeSpot */}
        <div
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            display: "grid",
            gap: 8,
            alignContent: "start",
          }}
        >
          <label
            title="Remove single-frame film dust specks and analog tape dropouts"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontWeight: 600,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              title="Remove single-frame film dust specks and analog tape dropouts"
              checked={filters.despotEnabled}
              onChange={(e) => onChange({ ...filters, despotEnabled: e.target.checked })}
            />
            <span>2. Dust &amp; Dropout (DeSpot)</span>
          </label>
          <div style={{ fontSize: 11, color: "var(--muted)" }}>
            Removes single-frame bright/dark dust specks &amp; analog dropouts.
          </div>
          <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
            <span style={{ color: "var(--muted)" }}>
              Impulse Threshold: {filters.despotThreshold}
            </span>
            <input
              type="range"
              title="Brightness difference required to treat a single-frame speck as dust (lower removes more specks)"
              min={4}
              max={80}
              disabled={!filters.despotEnabled}
              value={filters.despotThreshold}
              onChange={(e) => onChange({ ...filters, despotThreshold: Number(e.target.value) })}
            />
          </label>
        </div>

        {/* 3. MDegrain */}
        <div
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            display: "grid",
            gap: 8,
            alignContent: "start",
          }}
        >
          <label
            title="Enable motion-compensated temporal denoising to clean grain and save MPEG-2 bitrate"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontWeight: 600,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              title="Enable motion-compensated temporal denoising to clean grain and save MPEG-2 bitrate"
              checked={filters.degrainEnabled}
              onChange={(e) => onChange({ ...filters, degrainEnabled: e.target.checked })}
            />
            <span>3. MC Degrain (MDegrain1)</span>
          </label>
          <div style={{ fontSize: 11, color: "var(--muted)" }}>
            Motion-compensated temporal degrainer (big MPEG-2 bitrate saver).
          </div>
          <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
            <span style={{ color: "var(--muted)" }}>thSAD: {filters.degrainThSad}</span>
            <input
              type="range"
              title="Denoising strength threshold (higher removes heavier grain/noise; 200–400 is typical)"
              min={50}
              max={1000}
              step={25}
              disabled={!filters.degrainEnabled}
              value={filters.degrainThSad}
              onChange={(e) => onChange({ ...filters, degrainThSad: Number(e.target.value) })}
            />
          </label>
        </div>

        {/* 4. LSF Limited Sharpen */}
        <div
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            display: "grid",
            gap: 8,
            alignContent: "start",
          }}
        >
          <div style={{ fontWeight: 600 }}>4. Halo-Free Sharpen (LSFmod)</div>
          <div style={{ fontSize: 11, color: "var(--muted)" }}>
            Local-extrema-clamped luma sharpener (zero edge halos).
          </div>
          <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
            <span style={{ color: "var(--muted)" }}>
              Strength: {filters.sharpenStrength.toFixed(2)}{" "}
              {filters.sharpenStrength === 0 ? "(Off)" : ""}
            </span>
            <input
              type="range"
              title="Edge sharpening strength (0 = off; 0.25–0.50 adds crispness without amplifying noise)"
              min={0}
              max={2}
              step={0.05}
              value={filters.sharpenStrength}
              onChange={(e) => onChange({ ...filters, sharpenStrength: Number(e.target.value) })}
            />
          </label>
          <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
            <span style={{ color: "var(--muted)" }}>
              Overshoot Limit: {filters.sharpenOvershoot}
            </span>
            <input
              type="range"
              title="Maximum brightness overshoot allowed on edges (0–1 prevents white/dark ringing halos)"
              min={0}
              max={16}
              disabled={filters.sharpenStrength === 0}
              value={filters.sharpenOvershoot}
              onChange={(e) => onChange({ ...filters, sharpenOvershoot: Number(e.target.value) })}
            />
          </label>
        </div>

        {/* 5. Deband (f3kdb / GradFun3) */}
        <div
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            display: "grid",
            gap: 8,
            alignContent: "start",
          }}
        >
          <label
            title="Smooth flat color gradients to remove 8-bit contour banding"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontWeight: 600,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              title="Smooth flat color gradients to remove 8-bit contour banding"
              checked={filters.debandEnabled}
              onChange={(e) => onChange({ ...filters, debandEnabled: e.target.checked })}
            />
            <span>5. Deband (f3kdb / GradFun3)</span>
          </label>
          <div style={{ fontSize: 11, color: "var(--muted)" }}>
            Smooths 8-bit gradient banding &amp; adds subtle dither grain.
          </div>
          <div
            style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 6, fontSize: 11 }}
          >
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Thr</span>
              <input
                type="number"
                title="Deband difference threshold (higher smooths stronger banding, lower preserves fine detail)"
                min={2}
                max={48}
                disabled={!filters.debandEnabled}
                value={filters.debandThreshold}
                onChange={(e) =>
                  onChange({ ...filters, debandThreshold: Number(e.target.value) || 12 })
                }
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Range</span>
              <input
                type="number"
                title="Sampling radius in pixels used to blend banded gradients"
                min={4}
                max={32}
                disabled={!filters.debandEnabled}
                value={filters.debandRange}
                onChange={(e) =>
                  onChange({ ...filters, debandRange: Number(e.target.value) || 12 })
                }
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Grain</span>
              <input
                type="number"
                title="Subtle dither grain added after debanding so banding doesn't return during MPEG-2 encoding"
                min={0}
                max={16}
                disabled={!filters.debandEnabled}
                value={filters.debandGrain}
                onChange={(e) => onChange({ ...filters, debandGrain: Number(e.target.value) || 0 })}
              />
            </label>
          </div>
        </div>

        {/* 6. Levels / Tweak / Limiter / ChromaShift */}
        <div
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            display: "grid",
            gap: 8,
            alignContent: "start",
          }}
        >
          <div style={{ fontWeight: 600 }}>6. Levels, Limiter &amp; ChromaShift</div>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6, fontSize: 11 }}>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Bright ({filters.brightness})</span>
              <input
                type="number"
                title="Brightness offset (-64 to +64; 0 = unchanged)"
                min={-64}
                max={64}
                value={filters.brightness}
                onChange={(e) => onChange({ ...filters, brightness: Number(e.target.value) || 0 })}
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Contrast</span>
              <input
                type="number"
                title="Contrast multiplier (1.0 = unchanged)"
                min={0.5}
                max={2.0}
                step={0.05}
                value={filters.contrast}
                onChange={(e) => onChange({ ...filters, contrast: Number(e.target.value) || 1.0 })}
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Gamma</span>
              <input
                type="number"
                title="Midtone gamma adjustment (1.0 = unchanged; higher brightens shadows)"
                min={0.5}
                max={2.0}
                step={0.05}
                value={filters.gamma}
                onChange={(e) => onChange({ ...filters, gamma: Number(e.target.value) || 1.0 })}
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Saturation</span>
              <input
                type="number"
                title="Color saturation multiplier (0 = grayscale, 1.0 = unchanged)"
                min={0.0}
                max={2.0}
                step={0.05}
                value={filters.saturation}
                onChange={(e) =>
                  onChange({ ...filters, saturation: Number(e.target.value) || 1.0 })
                }
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Chroma X</span>
              <input
                type="number"
                title="Horizontal color plane shift in pixels (useful to fix color bleed on VHS captures)"
                min={-8}
                max={8}
                value={filters.chromaShiftX}
                onChange={(e) =>
                  onChange({ ...filters, chromaShiftX: Number(e.target.value) || 0 })
                }
              />
            </label>
            <label style={{ display: "grid", gap: 2 }}>
              <span style={{ color: "var(--muted)" }}>Chroma Y</span>
              <input
                type="number"
                title="Vertical color plane shift in pixels (useful to fix VHS color offset)"
                min={-8}
                max={8}
                value={filters.chromaShiftY}
                onChange={(e) =>
                  onChange({ ...filters, chromaShiftY: Number(e.target.value) || 0 })
                }
              />
            </label>
          </div>
          <label
            title="Clamp video levels to broadcast-safe DVD range (Y 16–235, Cb/Cr 16–240)"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              fontSize: 11,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              title="Clamp video levels to broadcast-safe DVD range (Y 16–235, Cb/Cr 16–240)"
              checked={filters.broadcastLimiter}
              onChange={(e) => onChange({ ...filters, broadcastLimiter: e.target.checked })}
            />
            <span>Broadcast Limiter (Y 16–235, C 16–240)</span>
          </label>
        </div>
      </div>
    </div>
  );
}
