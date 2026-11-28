import { useEffect, useRef, useState } from "react";
import { quark, type BankChapter } from "../api/quark";
import { impactKey, withBankJumps, type ChapterReview } from "../domain/chapterEdit";

interface Props {
  review: ChapterReview;
  onApply: (review: ChapterReview, choices: Map<string, number>) => void;
  onCancel: () => void;
}

export function ChapterEditDialog({ review: initial, onApply, onCancel }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const [choices, setChoices] = useState(new Map<string, number>());
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  const [review, setReview] = useState(initial);
  const [reading, setReading] = useState(initial.bankMenus.length > 0);
  const [bankError, setBankError] = useState("");
  useEffect(() => {
    let live = true;
    async function readBanks() {
      const banks = new Map<string, BankChapter[]>();
      try {
        for (const menu of initial.bankMenus) {
          const path = menu.navigationPath!;
          if (banks.has(path)) continue;
          const { jumps } = await quark.menuBankChapters(path);
          if (!live) return;
          banks.set(path, jumps);
        }
        if (live) setReview(withBankJumps(initial, banks));
      } catch (e) {
        if (live) setBankError(String(e));
      } finally {
        if (live) setReading(false);
      }
    }
    if (initial.bankMenus.length) void readBanks();
    return () => {
      live = false;
    };
  }, [initial]);
  const ready =
    !reading &&
    !bankError &&
    review.impacts.every((r) => {
      const part = r.newPart ?? choices.get(impactKey(r));
      return part !== undefined && part >= 1 && part <= 1023;
    });
  return (
    <dialog
      ref={ref}
      className="media-repair chapter-edit"
      aria-labelledby="chapter-edit-heading"
      onCancel={(e) => {
        e.preventDefault();
        onCancel();
      }}
    >
      <header>
        <h2 id="chapter-edit-heading">Review chapter edit</h2>
        <p>
          {review.title.name} · {review.before.length} → {review.after.length} chapters
        </p>
      </header>
      {review.impacts.some((row) => (row.newPart ?? 0) > 1023) && (
        <p role="alert">A destination exceeds the DVD chapter jump limit of 1023.</p>
      )}
      {reading && <p role="status">Reading imported menu buttons…</p>}
      {bankError && (
        <p role="alert">Relink the imported navigation file to review its buttons. {bankError}</p>
      )}
      <div className="repair-list">
        {review.impacts.map((row) => (
          <div className="repair-row" key={impactKey(row)}>
            <strong>{row.label}</strong>
            <span>
              Chapter {row.oldPart} · {review.before[row.oldPart - 1].name} · GOP{" "}
              {review.before[row.oldPart - 1].gopIndex}
            </span>
            {row.newPart ? (
              <span>
                → Chapter {row.newPart} · {review.after[row.newPart - 1].name} · GOP{" "}
                {review.after[row.newPart - 1].gopIndex}
              </span>
            ) : (
              <label>
                Replacement chapter
                <select
                  title="Choose which remaining chapter this button should jump to after the deleted chapter is removed"
                  value={choices.get(impactKey(row)) ?? ""}
                  onChange={(e) => {
                    const next = new Map(choices);
                    if (e.target.value) next.set(impactKey(row), Number(e.target.value));
                    else next.delete(impactKey(row));
                    setChoices(next);
                  }}
                >
                  <option value="">Choose a chapter</option>
                  {review.after.map((c, i) => (
                    <option key={i} value={i + 1} disabled={i >= 1023}>
                      {i + 1} · {c.name} · GOP {c.gopIndex}
                    </option>
                  ))}
                </select>
              </label>
            )}
          </div>
        ))}
        {review.inspect.length > 0 && (
          <details>
            <summary>
              {review.inspect.length} script or imported navigation{" "}
              {review.inspect.length === 1 ? "item needs" : "items need"} manual review
            </summary>
            <ul>
              {review.inspect.map((name, i) => (
                <li key={i}>{name}</li>
              ))}
            </ul>
          </details>
        )}
      </div>
      <footer className="build-actions">
        <button onClick={onCancel}>Cancel</button>
        <button className="primary" disabled={!ready} onClick={() => onApply(review, choices)}>
          Apply chapter edit
        </button>
      </footer>
    </dialog>
  );
}

export function ChapterPosition({
  value,
  last,
  taken,
  onMove,
}: {
  value: number;
  last?: number;
  taken: (gop: number) => boolean;
  onMove: (gop: number) => void;
}) {
  const [draft, setDraft] = useState(String(value));
  const gop = Number(draft);
  const valid =
    draft.trim() !== "" &&
    Number.isSafeInteger(gop) &&
    gop >= 0 &&
    (last === undefined || gop <= last) &&
    !taken(gop);
  function move() {
    if (!valid || gop === value) return;
    setDraft(String(value));
    onMove(gop);
  }
  return (
    <div>
      <input
        aria-label="Chapter GOP"
        type="number"
        min={0}
        max={last}
        value={draft}
        aria-invalid={!valid}
        title="0-based GOP index"
        style={{ width: "100%" }}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            move();
          }
          if (e.key === "Escape") setDraft(String(value));
        }}
      />
      {draft !== String(value) && (
        <button type="button" disabled={!valid} onClick={move}>
          Move
        </button>
      )}
    </div>
  );
}
