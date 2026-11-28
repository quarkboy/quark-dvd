import { useState } from "react";
import type { QuantMatrixPresetDef } from "../../api/quark";
import {
  FALLBACK_INTRA_QM as DEFAULT_INTRA,
  FALLBACK_NON_INTRA_QM as DEFAULT_NON_INTRA,
} from "../../domain/quantMatrices";

function parseMatrix64(text: string, lockDc8: boolean): number[] | null {
  const nums = text
    .split(/[\s,;]+/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((s) => Number.parseInt(s, 10))
    .filter((n) => Number.isFinite(n));
  if (nums.length !== 64) return null;
  const clamped = nums.map((v) => Math.max(1, Math.min(255, v)));
  if (lockDc8) clamped[0] = 8;
  return clamped;
}

function MatrixGrid({
  title,
  subtitle,
  values,
  editable,
  lockFirstTo8,
  onChange,
}: {
  title: string;
  subtitle: string;
  values: number[];
  editable: boolean;
  lockFirstTo8: boolean;
  onChange: (next: number[]) => void;
}) {
  const [pasteOpen, setPasteOpen] = useState(false);
  const [pasteText, setPasteText] = useState("");
  const [pasteErr, setPasteErr] = useState("");

  const maxVal = Math.max(32, ...values);

  const handleCell = (idx: number, raw: string) => {
    const parsed = Number.parseInt(raw, 10);
    const val = Number.isFinite(parsed) ? Math.max(1, Math.min(255, parsed)) : 1;
    const next = [...values];
    next[idx] = lockFirstTo8 && idx === 0 ? 8 : val;
    onChange(next);
  };

  const applyPaste = () => {
    const parsed = parseMatrix64(pasteText, lockFirstTo8);
    if (!parsed) {
      setPasteErr("Expected exactly 64 integers (whitespace or comma separated).");
      return;
    }
    onChange(parsed);
    setPasteOpen(false);
    setPasteErr("");
    setPasteText("");
  };

  return (
    <div
      style={{
        padding: 10,
        background: "var(--bg-0)",
        borderRadius: 6,
        border: "1px solid var(--border)",
        display: "grid",
        gap: 8,
      }}
    >
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 6,
        }}
      >
        <div>
          <div style={{ fontWeight: 600, fontSize: 12 }}>{title}</div>
          <div className="mono" style={{ fontSize: 10.5, color: "var(--muted)" }}>
            {subtitle}
          </div>
        </div>
        {editable && (
          <button
            className="secondary"
            style={{ padding: "3px 7px", fontSize: 11 }}
            onClick={() => {
              setPasteOpen((o) => !o);
              setPasteErr("");
            }}
          >
            {pasteOpen ? "Close" : "Paste 64…"}
          </button>
        )}
      </div>

      {pasteOpen && editable && (
        <div style={{ display: "grid", gap: 6 }}>
          <textarea
            rows={3}
            className="mono"
            title="Paste 64 integers (1–255) in row-major order to fill this 8×8 quantization matrix"
            style={{ fontSize: 11 }}
            placeholder="Paste 64 integers (raster order, space/newline/comma separated)…"
            value={pasteText}
            onChange={(e) => setPasteText(e.target.value)}
          />
          {pasteErr && <div style={{ fontSize: 11, color: "var(--err)" }}>{pasteErr}</div>}
          <div style={{ display: "flex", gap: 6 }}>
            <button
              className="primary"
              style={{ padding: "4px 9px", fontSize: 11 }}
              onClick={applyPaste}
            >
              Apply Matrix
            </button>
          </div>
        </div>
      )}

      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(8, minmax(0, 1fr))",
          gap: 3,
        }}
      >
        {values.slice(0, 64).map((val, idx) => {
          const locked = lockFirstTo8 && idx === 0;
          const intensity = Math.min(1, val / maxVal);
          const bg = locked
            ? "rgba(79, 134, 255, 0.22)"
            : `rgba(79, 134, 255, ${(0.04 + intensity * 0.22).toFixed(3)})`;
          return editable && !locked ? (
            <input
              key={idx}
              type="number"
              title={`Quantization weight [${Math.floor(idx / 8)},${idx % 8}] (1–255; lower keeps more high-frequency detail)`}
              min={1}
              max={255}
              value={val}
              onChange={(e) => handleCell(idx, e.target.value)}
              className="mono"
              style={{
                width: "100%",
                padding: "3px 2px",
                textAlign: "center",
                fontSize: 11,
                background: bg,
                border: "1px solid var(--border)",
                borderRadius: 4,
              }}
            />
          ) : (
            <div
              key={idx}
              className="mono"
              title={
                locked
                  ? "Intra DC [0,0] is fixed to 8 by ISO/IEC 13818-2"
                  : `Entry [${Math.floor(idx / 8)},${idx % 8}] = ${val}`
              }
              style={{
                padding: "4px 2px",
                textAlign: "center",
                fontSize: 11,
                background: bg,
                border: "1px solid var(--border)",
                borderRadius: 4,
                color: locked ? "var(--accent)" : "var(--text)",
                fontWeight: locked ? 700 : 500,
              }}
            >
              {val}
            </div>
          );
        })}
      </div>
    </div>
  );
}

interface QuantMatrixEditorProps {
  presets: QuantMatrixPresetDef[];
  matrixPreset: string;
  useCustomMatrix: boolean;
  displayedIntra: number[];
  displayedNonIntra: number[];
  activePresetDef?: QuantMatrixPresetDef;
  onSelectPreset: (presetId: string) => void;
  onToggleCustom: (checked: boolean) => void;
  onCopyFromPreset: () => void;
  onChangeCustomIntra: (next: number[]) => void;
  onChangeCustomNonIntra: (next: number[]) => void;
}

export function QuantMatrixEditor({
  presets,
  matrixPreset,
  useCustomMatrix,
  displayedIntra,
  displayedNonIntra,
  activePresetDef,
  onSelectPreset,
  onToggleCustom,
  onCopyFromPreset,
  onChangeCustomIntra,
  onChangeCustomNonIntra,
}: QuantMatrixEditorProps) {
  const options =
    presets.length > 0
      ? presets
      : [
          {
            id: "hc-mpeg",
            label: "Quark Balanced (Default)",
            description: "",
            intra: DEFAULT_INTRA,
            nonIntra: DEFAULT_NON_INTRA,
          },
          {
            id: "default",
            label: "MPEG-2 Standard",
            description: "",
            intra: DEFAULT_INTRA,
            nonIntra: Array(64).fill(16),
          },
        ];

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
          <h3 style={{ margin: 0 }}>Quantization Matrices (8×8 Intra &amp; Non-Intra)</h3>
          <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
            {useCustomMatrix
              ? "Custom matrices active — edit any cell (1–255; Intra [0,0] fixed at 8 per ISO/IEC 13818-2)"
              : (activePresetDef?.description ??
                "Select a built-in DVD quantization matrix or customize")}
          </div>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <select
            title="Built-in DVD quantization matrix preset controlling how fine detail vs compression is balanced"
            value={matrixPreset}
            onChange={(e) => onSelectPreset(e.target.value)}
          >
            {options.map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
          </select>

          <label
            title="Unlock the 8×8 grids below to edit quantization weights manually"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              cursor: "pointer",
              fontSize: 12,
            }}
          >
            <input
              type="checkbox"
              title="Unlock the 8×8 grids below to edit quantization weights manually"
              checked={useCustomMatrix}
              onChange={(e) => onToggleCustom(e.target.checked)}
            />
            <span>Custom Matrix</span>
          </label>

          {useCustomMatrix && (
            <button
              className="secondary"
              style={{ padding: "4px 8px", fontSize: 11 }}
              onClick={onCopyFromPreset}
            >
              Copy from Preset
            </button>
          )}
        </div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12 }}>
        <MatrixGrid
          title="Intra Quantization Matrix (8×8)"
          subtitle="I-frame & Intra MB spatial frequency weights"
          values={displayedIntra}
          editable={useCustomMatrix}
          lockFirstTo8={true}
          onChange={onChangeCustomIntra}
        />
        <MatrixGrid
          title="Non-Intra Quantization Matrix (8×8)"
          subtitle="P/B-frame Inter residual frequency weights"
          values={displayedNonIntra}
          editable={useCustomMatrix}
          lockFirstTo8={false}
          onChange={onChangeCustomNonIntra}
        />
      </div>
    </div>
  );
}
