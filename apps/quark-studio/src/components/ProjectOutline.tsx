import { useEffect, useState } from "react";
import type { QuarkProject } from "../api/types";
import { Modal } from "../ui/primitives";

interface Props {
  project: QuarkProject;
  open: boolean;
  wide: boolean;
  pinned: boolean;
  onPin: (value: boolean) => void;
  current?: string;
  onClose: () => void;
  onTitle: (id: string) => void;
  onMenu: (id: string) => void;
}

export function ProjectOutline({
  project,
  open,
  wide,
  pinned,
  onPin,
  current,
  onClose,
  onTitle,
  onMenu,
}: Props) {
  const [query, setQuery] = useState("");
  const [collapsed, setCollapsed] = useState(new Set<number>());
  const entries = [
    ...project.titles.map((t) => ({
      id: t.id,
      name: t.name,
      vts: t.vts,
      kind: "Title",
      open: onTitle,
    })),
    ...project.menus.map((m) => ({
      id: m.id,
      name: m.name,
      vts: m.domain === "VMGM" ? 0 : m.vts,
      kind: "Menu",
      open: onMenu,
    })),
  ];
  const filtered = entries.filter((e) => {
    const domain = e.vts ? `VTS ${e.vts}` : "VMGM";
    return `${e.name} ${e.kind} ${domain}`.toLowerCase().includes(query.toLowerCase().trim());
  });
  const groups = [...new Set(filtered.map((e) => e.vts))].sort((a, b) => a - b);
  const group = entries.find((e) => e.kind + ":" + e.id === current)?.vts;
  useEffect(() => {
    if (group !== undefined)
      setCollapsed((previous) => {
        if (!previous.has(group)) return previous;
        const next = new Set(previous);
        next.delete(group);
        return next;
      });
  }, [current, group]);
  const docked = pinned && wide;
  if (!docked && !open) return null;
  const content = (
    <>
      <input
        className="outline-search"
        autoFocus={!docked}
        type="search"
        aria-label="Find a title or menu"
        title="Quickly filter titles and menus in the project outline"
        placeholder="Find a title or menu"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && filtered.length === 1) filtered[0].open(filtered[0].id);
        }}
      />
      <div className="outline-results">
        {groups.map((vts) => (
          <section key={vts}>
            <h4>
              <button
                aria-expanded={!!query || !collapsed.has(vts)}
                onClick={() =>
                  setCollapsed((prev) => {
                    const next = new Set(prev);
                    if (next.has(vts)) next.delete(vts);
                    else next.add(vts);
                    return next;
                  })
                }
              >
                {query || !collapsed.has(vts) ? "▾" : "▸"}{" "}
                {vts ? "Title set " + vts : "Video manager"}
              </button>
            </h4>
            {(query || !collapsed.has(vts)) &&
              filtered
                .filter((e) => e.vts === vts)
                .map((e) => (
                  <button
                    key={e.kind + e.id}
                    aria-current={current === e.kind + ":" + e.id ? "location" : undefined}
                    onClick={() => e.open(e.id)}
                  >
                    <span>{e.name}</span>
                    <small>{e.kind}</small>
                  </button>
                ))}
          </section>
        ))}
        {!groups.length && <p>No matching title or menu.</p>}
      </div>
    </>
  );
  if (docked)
    return (
      <aside className="outline-dock" aria-label="Project outline">
        <header>
          <strong>Project outline</strong>
          <button onClick={() => onPin(false)}>Unpin</button>
        </header>
        {content}
      </aside>
    );
  return (
    <Modal title="Project outline" onClose={onClose}>
      {wide && (
        <button
          className="pin-outline"
          onClick={() => {
            onPin(true);
            onClose();
          }}
        >
          Pin outline
        </button>
      )}
      {content}
    </Modal>
  );
}
