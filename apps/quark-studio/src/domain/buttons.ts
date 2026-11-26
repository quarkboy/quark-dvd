/** Menu button geometry, overlap, and directional-link remapping helpers. */

import type { MenuBtn } from "../api/types";

export function snapEven(v: number): number {
  return Math.round(v / 2) * 2;
}

export function buttonsOverlap(a: MenuBtn, b: MenuBtn): boolean {
  return a.x1 < b.x2 && a.x2 > b.x1 && a.y1 < b.y2 && a.y2 > b.y1;
}

/**
 * Deletes button `targetId`, renumbers the remaining buttons `1..=N`, and remaps
 * every `up/down/left/right` pointer so links to surviving buttons stay intact and
 * links to the deleted button point back to themselves.
 */
export function deleteButtonRemap(buttons: MenuBtn[], targetId: number): MenuBtn[] {
  const kept = buttons.filter((b) => b.id !== targetId);
  const idMap = new Map<number, number>();
  kept.forEach((b, idx) => idMap.set(b.id, idx + 1));

  return kept.map((b, idx) => {
    const selfId = idx + 1;
    const remap = (oldTarget: number) => idMap.get(oldTarget) ?? selfId;
    return {
      ...b,
      id: selfId,
      up: remap(b.up),
      down: remap(b.down),
      left: remap(b.left),
      right: remap(b.right),
    };
  });
}
