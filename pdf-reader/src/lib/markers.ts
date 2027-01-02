import type { InkStroke, PageCanvasItem } from '../types';

/** Changes when a stroke is moved or cut, so its words are read again */
export const strokeKey = (s: InkStroke) => `${s.points.length}:${s.points[0]}:${s.points[s.points.length - 1]}`;

export const isMarker = (item: PageCanvasItem): item is InkStroke => item.tool === 'highlighter';

export interface MarkerEntry {
  id: string;
  page: number;
  color: string;
  /** Empty for marks on pictures, scans and margins */
  text: string;
}

/** Marker strokes as a reader sees them: strokes of one colour over neighbouring lines are one mark. */
export function markerEntries(itemsByPage: Record<number, PageCanvasItem[]>): MarkerEntry[] {
  const entries: MarkerEntry[] = [];
  for (const [page, items] of Object.entries(itemsByPage)) {
    const strokes = (Array.isArray(items) ? items : [])
      .filter(isMarker)
      .filter((s) => s.marked)
      .sort((a, b) => (a.marked!.lines?.[0] ?? 1e6) - (b.marked!.lines?.[0] ?? 1e6) || a.points[0][0] - b.points[0][0]);
    const open = new Map<string, MarkerEntry & { end: number }>();
    for (const stroke of strokes) {
      const { text, lines } = stroke.marked!;
      const current = open.get(stroke.color);
      if (lines && current && lines[0] <= current.end + 1) {
        if (!current.text.includes(text)) current.text += ` ${text}`;
        current.end = Math.max(current.end, lines[1]);
        continue;
      }
      const entry = { id: stroke.id, page: Number(page), color: stroke.color, text: lines ? text : '', end: lines?.[1] ?? -9 };
      entries.push(entry);
      if (lines) open.set(stroke.color, entry);
    }
  }
  return entries.sort((a, b) => a.page - b.page);
}
