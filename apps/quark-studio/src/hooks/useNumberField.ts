/** String-draft number field hook so clearing or typing intermediate values never snaps back. */

import { useEffect, useState } from "react";

export interface NumberFieldBinding {
  draft: string;
  onChange: (raw: string) => void;
  onBlur: () => void;
}

export function useNumberField(
  value: number,
  onCommit: (next: number) => void,
  opts?: { min?: number; max?: number; integer?: boolean }
): NumberFieldBinding {
  const [draft, setDraft] = useState<string>(String(value));

  useEffect(() => {
    setDraft(String(value));
  }, [value]);

  const commit = (raw: string) => {
    const trimmed = raw.trim();
    if (trimmed === "") {
      setDraft(String(value));
      return;
    }
    let parsed = Number(trimmed);
    if (!Number.isFinite(parsed)) {
      setDraft(String(value));
      return;
    }
    if (opts?.integer) parsed = Math.round(parsed);
    if (opts?.min !== undefined) parsed = Math.max(opts.min, parsed);
    if (opts?.max !== undefined) parsed = Math.min(opts.max, parsed);
    onCommit(parsed);
    setDraft(String(parsed));
  };

  return {
    draft,
    onChange: (raw: string) => {
      setDraft(raw);
      const trimmed = raw.trim();
      if (trimmed !== "" && trimmed !== "-" && !trimmed.endsWith(".")) {
        const parsed = Number(trimmed);
        if (Number.isFinite(parsed)) {
          let next = opts?.integer ? Math.round(parsed) : parsed;
          if (opts?.min !== undefined) next = Math.max(opts.min, next);
          if (opts?.max !== undefined) next = Math.min(opts.max, next);
          onCommit(next);
        }
      }
    },
    onBlur: () => commit(draft),
  };
}
