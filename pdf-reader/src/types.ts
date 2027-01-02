export type SiteLang = 'ko' | 'en';

export interface BookmarkItem {
  id: string;
  page_number: number;
  label: string;
  created_at: string;
}

export interface NoteItem {
  id: string;
  page_number: number;
  content: string;
  updated_at: string;
}

export interface HighlightRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface HighlightItem {
  id: string;
  page_number: number;
  color: string;
  style: 'highlight' | 'underline';
  quote: string;
  note: string;
  rects_json: string;
  created_at: string;
  updated_at: string;
}

export interface InkStroke {
  id: string;
  tool: 'pen' | 'highlighter';
  color: string;
  width: number;
  points: [number, number][];
  straight?: boolean;
  /** Marker strokes: the words underneath. Stale once `key` no longer matches the points. */
  marked?: { key: string; text: string; lines: [number, number] | null };
  /** Pen pressure (0..1) per point; absent for mouse, finger and marker strokes. */
  pressures?: number[];
}

export type ShapeKind = 'line' | 'arrow' | 'rect' | 'ellipse';

export interface InkShape {
  id: string;
  tool: 'shape';
  shapeType: ShapeKind;
  color: string;
  width: number;
  start: [number, number];
  end: [number, number];
  fill?: boolean;
}

export interface CanvasTextBox {
  id: string;
  tool: 'textbox';
  x: number;
  y: number;
  text: string;
  color: string;
  fontSize: number;
  bg?: 'none' | 'paper' | 'yellow';
}

export type PageCanvasItem = InkStroke | InkShape | CanvasTextBox;

export interface PinItem {
  id: string;
  page_number: number;
  x: number;
  y: number;
  color: string;
  content: string;
  created_at: string;
  updated_at: string;
}

export interface PdfAnnotationStore {
  version?: number;
  lastPage?: number;
  bookmarks: BookmarkItem[];
  notes: NoteItem[];
  highlights: HighlightItem[];
  itemsByPage: Record<number, PageCanvasItem[]>;
  pins: PinItem[];
}

export interface PdfMeta {
  canOverwrite: boolean;
  fileName: string;
}
