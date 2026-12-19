export type ProjectOrder = "recent" | "title" | "shortest" | "longest";
type ProjectRow = { id: string; title: string; durationMs: number };

const titleOrder = new Intl.Collator("ru-RU", { sensitivity: "base", numeric: true });

export function sortProjectRows<T extends ProjectRow>(
  projects: readonly T[],
  pinnedIds: ReadonlySet<string>,
  order: ProjectOrder,
): readonly T[] {
  if (!pinnedIds.size && order === "recent") return projects;
  return [...projects].sort((a, b) => {
    const pinOrder = Number(pinnedIds.has(b.id)) - Number(pinnedIds.has(a.id));
    if (pinOrder !== 0 || order === "recent") return pinOrder;
    if (order === "title") return titleOrder.compare(a.title, b.title);

    const validA = Number.isFinite(a.durationMs) && a.durationMs > 0;
    const validB = Number.isFinite(b.durationMs) && b.durationMs > 0;
    if (!validA || !validB) return Number(validB) - Number(validA);
    return order === "shortest" ? a.durationMs - b.durationMs : b.durationMs - a.durationMs;
  });
}
