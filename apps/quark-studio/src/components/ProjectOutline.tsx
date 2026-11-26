import { useState } from "react";
import type { QuarkProject } from "../api/types";
import { Modal } from "../ui/primitives";

interface Props {
  project: QuarkProject;
  onClose: () => void;
  onTitle: (id: string) => void;
  onMenu: (id: string) => void;
}

export function ProjectOutline({ project, onClose, onTitle, onMenu }: Props) {
  const [query, setQuery] = useState("");
  const entries = [
    ...project.titles.map(t => ({ id: t.id, name: t.name, vts: t.vts, kind: "Title", open: onTitle })),
    ...project.menus.map(m => ({ id: m.id, name: m.name, vts: m.domain === "VMGM" ? 0 : m.vts, kind: "Menu", open: onMenu })),
  ];
  const filtered = entries.filter(e => {
    const domain = e.vts ? `VTS ${e.vts}` : "VMGM";
    return `${e.name} ${e.kind} ${domain}`.toLowerCase().includes(query.toLowerCase().trim());
  });
  const groups = [...new Set(filtered.map(e => e.vts))].sort((a, b) => a - b);
  return <Modal title="Project outline" onClose={onClose}>
    <input className="outline-search" autoFocus type="search" aria-label="Find a title or menu"
      placeholder="Find a title or menu" value={query} onChange={e => setQuery(e.target.value)}
      onKeyDown={e => { if (e.key === "Enter" && filtered.length === 1) filtered[0].open(filtered[0].id); }} />
    <div className="outline-results">
      {groups.map(vts => <section key={vts}>
        <h4>{vts ? `Title set ${vts}` : "Video manager"}</h4>
        {filtered.filter(e => e.vts === vts).map(e =>
          <button key={e.kind + e.id} onClick={() => e.open(e.id)}><span>{e.name}</span><small>{e.kind}</small></button>)}
      </section>)}
      {!groups.length && <p>No matching title or menu.</p>}
    </div>
  </Modal>;
}
