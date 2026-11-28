import { useEffect, useRef, useState } from "react";
import type { QuarkProject } from "../api/types";
import { reviewRemoval, type Removal } from "../domain/objectRemoval";

export function RemoveObjectDialog({
  project,
  removal,
  onApply,
  onCancel,
}: {
  project: QuarkProject;
  removal: Removal;
  onApply: (p: QuarkProject) => void;
  onCancel: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [choices, setChoices] = useState(new Map<string, string>());
  const [reviewed, setReviewed] = useState(false);
  useEffect(() => {
    const d = dialog.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  const review = reviewRemoval(project, removal, choices);
  const ready =
    review.impacts.every((i) => i.after || i.options.some((o) => o.id === choices.get(i.key))) &&
    (!review.inspect.length || reviewed);
  return (
    <dialog
      className="media-repair chapter-edit"
      ref={dialog}
      onCancel={(e) => {
        e.preventDefault();
        onCancel();
      }}
    >
      <header>
        <h2>Delete {review.deleted.name}?</h2>
      </header>
      {review.impacts.map((i) => (
        <div key={i.key}>
          <strong>{i.owner}</strong>
          <p>
            {i.before}
            {i.after && " → " + i.after}
          </p>
          {!i.after &&
            (i.options.length ? (
              <label>
                Replacement destination
                <select
                  title="Choose a replacement destination for links that pointed to the deleted item"
                  value={choices.get(i.key) ?? ""}
                  onChange={(e) => setChoices(new Map(choices).set(i.key, e.target.value))}
                >
                  <option value="" disabled>
                    Choose a destination
                  </option>
                  {i.options.map((o) => (
                    <option key={o.id} value={o.id}>
                      {o.name}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <p>Edit this command first. There is no compatible replacement in its DVD domain.</p>
            ))}
        </div>
      ))}
      {!!review.inspect.length && (
        <section>
          <strong>Imported navigation requires manual review</strong>
          <ul>
            {review.inspect.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ul>
          <label title="Confirm you have checked imported navigation scripts affected by renumbering">
            <input
              type="checkbox"
              title="Confirm you have checked imported navigation scripts affected by renumbering"
              checked={reviewed}
              onChange={(e) => setReviewed(e.target.checked)}
            />
            I reviewed these imported destinations for the new numbering.
          </label>
        </section>
      )}
      <footer className="build-actions">
        <button onClick={onCancel}>Cancel</button>
        <button className="primary" disabled={!ready} onClick={() => onApply(review.project)}>
          Delete and update links
        </button>
      </footer>
    </dialog>
  );
}
