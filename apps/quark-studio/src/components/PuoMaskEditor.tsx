const PUO_FLAGS: Array<{ bit: number; label: string }> = [
  { bit: 0, label: "Time / Chapter Play & Search" },
  { bit: 1, label: "Chapter Play / Search" },
  { bit: 2, label: "Title Play" },
  { bit: 3, label: "Stop" },
  { bit: 4, label: "Go Up" },
  { bit: 5, label: "Time / Chapter Search" },
  { bit: 6, label: "Prev / Top Program" },
  { bit: 7, label: "Next Program" },
  { bit: 8, label: "Forward Scan (FF)" },
  { bit: 9, label: "Backward Scan (REW)" },
  { bit: 10, label: "Title Menu Call" },
  { bit: 11, label: "Root Menu Call" },
  { bit: 12, label: "Subpicture Menu Call" },
  { bit: 13, label: "Audio Menu Call" },
  { bit: 14, label: "Angle Menu Call" },
  { bit: 15, label: "Chapter (PTT) Menu Call" },
  { bit: 16, label: "Resume" },
  { bit: 17, label: "Button Select / Activate" },
  { bit: 18, label: "Still Off" },
  { bit: 19, label: "Pause On" },
  { bit: 20, label: "Audio Stream Change" },
  { bit: 21, label: "Subpicture Stream Change" },
  { bit: 22, label: "Angle Change" },
  { bit: 23, label: "Karaoke Audio Mode Change" },
  { bit: 24, label: "Video Presentation Mode Change" },
];

// Lock Intro / FBI Warning: blocks skipping, scanning, and menu calls (still allows Stop/Pause)
const PRESET_LOCK_INTRO =
  (1 << 0) |
  (1 << 1) |
  (1 << 2) |
  (1 << 4) |
  (1 << 5) |
  (1 << 6) |
  (1 << 7) |
  (1 << 8) |
  (1 << 9) |
  (1 << 10) |
  (1 << 11) |
  (1 << 12) |
  (1 << 13) |
  (1 << 14) |
  (1 << 15) |
  (1 << 16);

// Lock Menu Skip: blocks FF/REW and Prev/Next/Title jumps on menu cells
const PRESET_LOCK_MENU = (1 << 0) | (1 << 1) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9);

export function PuoMaskEditor({
  value,
  onChange,
  title = "Prohibited User Operations (UOP / PUO)",
}: {
  value: number;
  onChange: (nextMask: number) => void;
  title?: string;
}) {
  const mask = value >>> 0;
  const count = PUO_FLAGS.reduce((acc, f) => acc + ((mask & (1 << f.bit)) !== 0 ? 1 : 0), 0);

  const toggle = (bit: number) => {
    onChange((mask ^ (1 << bit)) >>> 0);
  };

  return (
    <details className="card" style={{ padding: "8px 12px" }}>
      <summary style={{ cursor: "pointer", fontSize: 12, fontWeight: 600 }}>
        {title} —{" "}
        <span className="mono" style={{ color: count > 0 ? "#f59e0b" : "var(--muted)" }}>
          {count === 0
            ? "All allowed (0x00000000)"
            : `${count} prohibited (0x${mask.toString(16).padStart(8, "0")})`}
        </span>
      </summary>
      <div style={{ display: "grid", gap: 8, marginTop: 8 }}>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          <button type="button" onClick={() => onChange(0)}>
            Allow All
          </button>
          <button type="button" onClick={() => onChange(PRESET_LOCK_INTRO)}>
            Lock Intro / Warning
          </button>
          <button type="button" onClick={() => onChange(PRESET_LOCK_MENU)}>
            Lock Menu Scan/Skip
          </button>
        </div>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fill, minmax(220px, 1fr))",
            gap: "6px 12px",
            fontSize: 12,
          }}
        >
          {PUO_FLAGS.map((f) => {
            const checked = (mask & (1 << f.bit)) !== 0;
            return (
              <label
                key={f.bit}
                title={`Prohibit the viewer from using "${f.label}" during playback (UOP bit ${f.bit})`}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  padding: "4px 6px",
                  borderRadius: 4,
                  background: checked ? "rgba(245, 158, 11, 0.08)" : "transparent",
                  cursor: "pointer",
                  lineHeight: 1.25,
                }}
              >
                <input
                  type="checkbox"
                  style={{ width: "auto", margin: 0, flexShrink: 0 }}
                  title={`Prohibit the viewer from using "${f.label}" during playback (UOP bit ${f.bit})`}
                  checked={checked}
                  onChange={() => toggle(f.bit)}
                />
                <span>{f.label}</span>
              </label>
            );
          })}
        </div>
      </div>
    </details>
  );
}
