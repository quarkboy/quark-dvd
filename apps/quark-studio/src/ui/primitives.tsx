/** Reusable accessible UI primitives shared across all Quark DVD Studio views. */

import { type ReactNode, useEffect } from "react";
import { useNumberField } from "../hooks/useNumberField";

export function InsetPanel({
  children,
  className = "",
}: {
  children: ReactNode;
  className?: string;
}) {
  return <div className={`inset-panel ${className}`.trim()}>{children}</div>;
}

export function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <label className="field">
      <span className="field-label">
        {label}
        {hint && <span className="field-hint">{hint}</span>}
      </span>
      {children}
    </label>
  );
}

export function NumberField({
  value,
  onChange,
  min,
  max,
  step,
  integer,
  disabled,
  ariaLabel,
}: {
  value: number;
  onChange: (next: number) => void;
  min?: number;
  max?: number;
  step?: number;
  integer?: boolean;
  disabled?: boolean;
  ariaLabel?: string;
}) {
  const binding = useNumberField(value, onChange, { min, max, integer });
  return (
    <input
      type="number"
      className="mono"
      title={ariaLabel}
      value={binding.draft}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      aria-label={ariaLabel}
      onChange={(e) => binding.onChange(e.target.value)}
      onBlur={binding.onBlur}
    />
  );
}

export function PathPicker({
  value,
  onChange,
  onBrowse,
  placeholder,
  disabled,
  ariaLabel,
}: {
  value: string;
  onChange: (next: string) => void;
  onBrowse: () => void;
  placeholder?: string;
  disabled?: boolean;
  ariaLabel?: string;
}) {
  return (
    <div className="path-picker">
      <input
        className="mono"
        title={ariaLabel || placeholder}
        value={value}
        placeholder={placeholder}
        disabled={disabled}
        aria-label={ariaLabel}
        onChange={(e) => onChange(e.target.value)}
      />
      <button
        type="button"
        className="secondary"
        disabled={disabled}
        aria-label={ariaLabel ? `Browse for ${ariaLabel}` : "Browse filesystem"}
        onClick={onBrowse}
      >
        Browse…
      </button>
    </div>
  );
}

export function Kpi({
  label,
  value,
  tone = "neutral",
}: {
  label: string;
  value: ReactNode;
  tone?: "neutral" | "ok" | "warn" | "err";
}) {
  return (
    <div className={`kpi-tile kpi-${tone}`}>
      <div className="kpi-label">{label}</div>
      <div className="kpi-value mono">{value}</div>
    </div>
  );
}

export function ErrorBanner({ message }: { message: string | null | undefined }) {
  if (!message) return null;
  return (
    <div className="error-banner" role="alert">
      {message}
    </div>
  );
}

export function Modal({
  title,
  onClose,
  children,
  width = 680,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  width?: number;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="card modal-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        style={{ width }}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <h3>{title}</h3>
          <button type="button" className="secondary" onClick={onClose} aria-label="Close dialog">
            Close
          </button>
        </div>
        {children}
      </div>
    </div>
  );
}

export function DPad({
  onDir,
  onOk,
  disabled,
}: {
  onDir: (dir: "up" | "down" | "left" | "right") => void;
  onOk: () => void;
  disabled?: boolean;
}) {
  return (
    <div className="dpad-grid" role="group" aria-label="DVD remote directional pad">
      <div />
      <button
        type="button"
        className="secondary"
        disabled={disabled}
        aria-label="Up"
        onClick={() => onDir("up")}
      >
        ▲
      </button>
      <div />
      <button
        type="button"
        className="secondary"
        disabled={disabled}
        aria-label="Left"
        onClick={() => onDir("left")}
      >
        ◀
      </button>
      <button
        type="button"
        className="primary"
        disabled={disabled}
        aria-label="Activate button"
        onClick={onOk}
      >
        OK
      </button>
      <button
        type="button"
        className="secondary"
        disabled={disabled}
        aria-label="Right"
        onClick={() => onDir("right")}
      >
        ▶
      </button>
      <div />
      <button
        type="button"
        className="secondary"
        disabled={disabled}
        aria-label="Down"
        onClick={() => onDir("down")}
      >
        ▼
      </button>
      <div />
    </div>
  );
}
