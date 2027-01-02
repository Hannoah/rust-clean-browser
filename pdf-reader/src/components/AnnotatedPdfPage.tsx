import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import * as pdfjsLib from '/build/pdf.mjs';
import { Check, Copy, CopyPlus, MessageSquarePlus, StickyNote, Trash2, Underline } from 'lucide-react';
import type {
  CanvasTextBox,
  HighlightRect,
  InkShape,
  InkStroke,
  PageCanvasItem,
  ShapeKind,
  HighlightItem,
  PinItem,
  SiteLang,
} from '../types';
import { InkItem, LiveInk, inkColorOn, markerBlendOn, markerOpacityOn, type LiveInkHandle } from './InkLayer';
import { insidePolygon, recognizeShape, smoothPath } from '../lib/inkGeometry';
import { isPenBusy, penInput } from '../lib/penInput';
import {
  caretNear,
  collectTextRuns,
  stabilizeTextLayer,
  type TextCaret,
  type TextRun,
} from '../lib/pdfTextSelection';
import { fitToGlyphs, textLineCenterAt } from '../lib/glyphBand';

export type AnnotationTool =
  | 'select'
  | 'highlighter'
  | 'pen'
  | 'shape'
  | 'textbox'
  | 'lasso'
  | 'eraser'
  | 'pin'
  | 'laser';

/** Tools that draw by dragging: the pen writes with these while a finger keeps scrolling. */
export const INK_TOOLS: ReadonlySet<AnnotationTool> = new Set([
  'pen',
  'highlighter',
  'shape',
  'lasso',
  'eraser',
  'laser',
]);

export type ReaderTheme = 'light' | 'sepia' | 'dark';

export const HIGHLIGHT_COLORS = ['#FDE047', '#86EFAC', '#93C5FD', '#F9A8D4', '#FDBA74'];
export const PEN_COLORS = ['#18181B', '#2563EB', '#DC2626', '#059669', '#D97706'];

interface AnnotatedPdfPageProps {
  pdf: pdfjsLib.PDFDocumentProxy;
  lang: SiteLang;
  pageNumber: number;
  scale: number;
  readerTheme: ReaderTheme;
  widthHint: number;
  /** Page height / width used until this page has loaded its own size. */
  defaultAspect: number;
  activeTool: AnnotationTool;
  activeColor: string;
  strokeWidth: number;
  /** Eraser radius in screen pixels */
  eraserRadius: number;
  shapeType: ShapeKind;
  straightHighlight: boolean;
  fingerDraw: boolean;
  /** Pen double-tap: switch between the eraser and the previous tool. */
  onToggleEraser: () => void;
  highlights: HighlightItem[];
  items: PageCanvasItem[];
  pins: PinItem[];
  /** The sentence being read aloud */
  spoken: HighlightRect[];
  onNavigateDest?: (dest: any) => void;
  onCreateHighlight: (payload: {
    page_number: number;
    color: string;
    style: 'highlight' | 'underline';
    quote: string;
    note?: string;
    rects: HighlightRect[];
  }) => Promise<void>;
  onUpdateHighlight: (id: string, patch: { color?: string; note?: string }) => Promise<void>;
  onDeleteHighlight: (id: string) => Promise<void>;
  /** `sameEdit` continues the previous change (one eraser swipe is one undo step). */
  onChangeItems: (pageNumber: number, nextItems: PageCanvasItem[], sameEdit?: boolean) => void;
  onCreatePin: (payload: { page_number: number; x: number; y: number; content: string }) => Promise<void>;
  onUpdatePin: (id: string, content: string) => Promise<void>;
  onDeletePin: (id: string) => Promise<void>;
}

const DOUBLE_TAP_MS = 300;
/** Keep the pen still this long at the end of a stroke to clean it up into a line, circle or box. */
const HOLD_MS = 550;

function snapStraightPoint(start: [number, number], end: [number, number]): [number, number] {
  const dx = end[0] - start[0];
  const dy = end[1] - start[1];
  const angle = Math.abs(Math.atan2(dy, dx) * (180 / Math.PI));
  if (angle < 12 || angle > 168) {
    return [end[0], start[1]];
  }
  if (Math.abs(angle - 90) < 12) {
    return [start[0], end[1]];
  }
  return end;
}

function distToSegment(p: [number, number], a: [number, number], b: [number, number]): number {
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const lenSq = dx * dx + dy * dy;
  if (lenSq === 0) return Math.hypot(p[0] - a[0], p[1] - a[1]);
  const t = Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / lenSq));
  return Math.hypot(p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy));
}

/** `threshold` is a share of the page width; `aspect` (height / width) keeps the reach circular. */
function hitTestItem(
  item: PageCanvasItem,
  point: [number, number],
  aspect: number,
  threshold = 0.025
): boolean {
  const flat = ([x, y]: [number, number]): [number, number] => [x, y * aspect];
  const pt = flat(point);
  if (item.tool === 'pen' || item.tool === 'highlighter') {
    const points = item.points.map(flat);
    if (points.length === 1) return Math.hypot(points[0][0] - pt[0], points[0][1] - pt[1]) < threshold;
    return points.some((p, i) => i > 0 && distToSegment(pt, points[i - 1], p) < threshold);
  }
  if (item.tool === 'shape') {
    const start = flat(item.start);
    const end = flat(item.end);
    if (item.shapeType === 'line' || item.shapeType === 'arrow') {
      return distToSegment(pt, start, end) < threshold;
    }
    const minX = Math.min(start[0], end[0]) - threshold;
    const maxX = Math.max(start[0], end[0]) + threshold;
    const minY = Math.min(start[1], end[1]) - threshold;
    const maxY = Math.max(start[1], end[1]) + threshold;
    const inside = pt[0] >= minX && pt[0] <= maxX && pt[1] >= minY && pt[1] <= maxY;
    // An unfilled shape is only its outline: writing inside a circle can be erased on its own
    if (!inside || item.fill !== false) return inside;
    if (item.shapeType === 'ellipse') {
      const rx = Math.max(0.001, Math.abs(end[0] - start[0]) / 2);
      const ry = Math.max(0.001, Math.abs(end[1] - start[1]) / 2);
      const u = (pt[0] - (start[0] + end[0]) / 2) / rx;
      const v = (pt[1] - (start[1] + end[1]) / 2) / ry;
      return Math.abs(Math.hypot(u, v) - 1) * Math.min(rx, ry) < threshold;
    }
    return !(
      pt[0] > minX + 2 * threshold &&
      pt[0] < maxX - 2 * threshold &&
      pt[1] > minY + 2 * threshold &&
      pt[1] < maxY - 2 * threshold
    );
  }
  if (item.tool === 'textbox') {
    return (
      pt[0] >= item.x - threshold &&
      pt[0] <= item.x + 0.24 + threshold &&
      pt[1] >= item.y * aspect - threshold &&
      pt[1] <= (item.y + 0.06) * aspect + threshold
    );
  }
  return false;
}

function getItemBounds(item: PageCanvasItem): { x: number; y: number; w: number; h: number } | null {
  if (item.tool === 'pen' || item.tool === 'highlighter') {
    if (item.points.length === 0) return null;
    let minX = 1, maxX = 0, minY = 1, maxY = 0;
    for (const [x, y] of item.points) {
      if (x < minX) minX = x;
      if (x > maxX) maxX = x;
      if (y < minY) minY = y;
      if (y > maxY) maxY = y;
    }
    return { x: minX, y: minY, w: Math.max(0.02, maxX - minX), h: Math.max(0.02, maxY - minY) };
  }
  if (item.tool === 'shape') {
    const minX = Math.min(item.start[0], item.end[0]);
    const minY = Math.min(item.start[1], item.end[1]);
    return {
      x: minX,
      y: minY,
      w: Math.max(0.02, Math.abs(item.end[0] - item.start[0])),
      h: Math.max(0.02, Math.abs(item.end[1] - item.start[1])),
    };
  }
  if (item.tool === 'textbox') {
    return { x: item.x, y: item.y, w: 0.24, h: 0.06 };
  }
  return null;
}

/** Whether a freehand loop encloses (most of) an item. */
function isInLoop(item: PageCanvasItem, loop: [number, number][]): boolean {
  if (item.tool === 'pen' || item.tool === 'highlighter') {
    return item.points.filter((p) => insidePolygon(p, loop)).length >= item.points.length / 2;
  }
  const b = getItemBounds(item);
  return !!b && insidePolygon([b.x + b.w / 2, b.y + b.h / 2], loop);
}

function translateItem(item: PageCanvasItem, dx: number, dy: number): PageCanvasItem {
  if (item.tool === 'pen' || item.tool === 'highlighter') {
    return { ...item, points: item.points.map(([x, y]) => [x + dx, y + dy]) };
  }
  if (item.tool === 'shape') {
    return {
      ...item,
      start: [item.start[0] + dx, item.start[1] + dy],
      end: [item.end[0] + dx, item.end[1] + dy],
    };
  }
  if (item.tool === 'textbox') {
    return { ...item, x: item.x + dx, y: item.y + dy };
  }
  return item;
}

function mergeSelectionRects(rects: HighlightRect[]): HighlightRect[] {
  const valid = rects.filter((r) => r.w > 0.002 && r.h > 0.002);
  valid.sort((a, b) => (Math.abs(a.y - b.y) < 0.008 ? a.x - b.x : a.y - b.y));
  const merged: HighlightRect[] = [];
  for (const r of valid) {
    const last = merged[merged.length - 1];
    if (
      last &&
      Math.abs(last.y - r.y) < 0.01 &&
      Math.abs(last.h - r.h) < 0.01 &&
      r.x <= last.x + last.w + 0.015
    ) {
      const right = Math.max(last.x + last.w, r.x + r.w);
      last.x = Math.min(last.x, r.x);
      last.w = right - last.x;
      last.h = Math.max(last.h, r.h);
    } else {
      merged.push({ ...r });
    }
  }
  return merged;
}

export const AnnotatedPdfPage = React.memo(function AnnotatedPdfPage({
  pdf,
  lang,
  pageNumber,
  scale,
  readerTheme,
  widthHint,
  defaultAspect,
  activeTool,
  activeColor,
  strokeWidth,
  eraserRadius,
  shapeType,
  straightHighlight,
  fingerDraw,
  onToggleEraser,
  highlights,
  items,
  pins,
  spoken,
  onNavigateDest,
  onCreateHighlight,
  onUpdateHighlight,
  onDeleteHighlight,
  onChangeItems,
  onCreatePin,
  onUpdatePin,
  onDeletePin,
}: AnnotatedPdfPageProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const textLayerRef = useRef<HTMLDivElement>(null);

  const svgRef = useRef<SVGSVGElement>(null);

  // Size follows zoom immediately (the canvas is stretched until the sharp re-render lands), so the
  // stage can keep the pinched spot in place without waiting for PDF.js.
  const [pageBase, setPageBase] = useState<{ width: number; aspect: number } | null>(null);
  const dims = useMemo(() => {
    const width = Math.round(widthHint * scale);
    return { width, height: Math.round(width * (pageBase?.aspect ?? defaultAspect)) };
  }, [widthHint, scale, pageBase, defaultAspect]);
  useLayoutEffect(() => {
    if (!pageBase || !textLayerRef.current) return;
    const factor = String((widthHint / pageBase.width) * scale);
    textLayerRef.current.style.setProperty('--scale-factor', factor);
    textLayerRef.current.style.setProperty('--total-scale-factor', factor);
  }, [pageBase, widthHint, scale]);
  const [pageLinks, setPageLinks] = useState<
    { id: string; x: number; y: number; w: number; h: number; dest?: any; url?: string }[]
  >([]);
  const liveInkRef = useRef<LiveInkHandle>(null);
  const setDrawingItem = (item: InkStroke | InkShape | null) => liveInkRef.current?.show(item);
  const drawingRef = useRef<InkStroke | InkShape | null>(null);
  const erasingRef = useRef(false);
  const activePointerRef = useRef<{ id: number; type: string } | null>(null);
  // Pen double-tap detection; the eraser waits for it so that switching back never erases anything
  const penDownRef = useRef<{ x: number; y: number; t: number; moved: boolean } | null>(null);
  const lastPenTapRef = useRef<{ x: number; y: number; t: number; strokeId?: string } | null>(null);
  const pendingEraseRef = useRef<{ pt: [number, number]; timer?: any } | null>(null);
  const holdRef = useRef<{ x: number; y: number; timer: any } | null>(null);
  const snappedRef = useRef(false);
  /** Where a straight marker touched down, and the height it runs at when level (the text line, if any). */
  const straightFromRef = useRef<{ touch: [number, number]; lineY: number } | null>(null);
  const erasedInSwipeRef = useRef(false);
  const [eraserAt, setEraserAt] = useState<[number, number] | null>(null);
  const tapRef = useRef<{ id: number; x: number; y: number } | null>(null);
  // Latest items, also between renders: quick strokes must not be based on a stale list
  const itemsRef = useRef(items);
  useLayoutEffect(() => {
    itemsRef.current = items;
  }, [items]);

  // Lasso selection & drag (local preview offset so Undo isn't flooded per-pixel)
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [loopPoints, setLoopPoints] = useState<[number, number][]>([]);
  const loopRef = useRef<[number, number][] | null>(null);
  const [dragOffset, setDragOffset] = useState<{ ids: string[]; dx: number; dy: number } | null>(null);
  const draggingLassoRef = useRef<{ ids: string[]; startPt: [number, number] } | null>(null);

  // Transient laser pointer
  const [laserPoints, setLaserPoints] = useState<[number, number][]>([]);
  const laserActiveRef = useRef(false);
  const laserClearTimer = useRef<any>(null);

  // Active editing textbox
  const [activeTextId, setActiveTextId] = useState<string | null>(null);
  const draggingTextRef = useRef<{ id: string; startPt: [number, number] } | null>(null);

  const [selectionPopup, setSelectionPopup] = useState<{
    x: number;
    y: number;
    bottomY: number;
    quote: string;
    rects: HighlightRect[];
  } | null>(null);
  const [pendingNoteMode, setPendingNoteMode] = useState(false);
  const [pendingNoteText, setPendingNoteText] = useState('');
  const [copiedToast, setCopiedToast] = useState(false);
  const popupRef = useRef<HTMLDivElement>(null);
  const pendingNoteModeRef = useRef(false);

  useEffect(() => {
    pendingNoteModeRef.current = pendingNoteMode;
  }, [pendingNoteMode]);

  const [editingHighlightId, setEditingHighlightId] = useState<string | null>(null);
  const [hlNoteDraft, setHlNoteDraft] = useState('');

  const [editingPinId, setEditingPinId] = useState<string | null>(null);
  const [pinDraft, setPinDraft] = useState('');

  // Render PDF Canvas + TextLayer
  useEffect(() => {
    let cancelled = false;
    let renderTask: any = null;
    let textLayerInstance: any = null;
    let releaseTextLayer: (() => void) | null = null;

    (async () => {
      try {
        const page = await pdf.getPage(pageNumber);
        if (cancelled) return;

        const baseViewport = page.getViewport({ scale: 1 });
        const effectiveScale = (widthHint / baseViewport.width) * scale;
        const viewport = page.getViewport({ scale: effectiveScale });
        const rawDpr = window.devicePixelRatio || 1;
        const minMobileScale =
          viewport.width < 640 ? Math.min(3.5, 1280 / Math.max(1, viewport.width)) : 1;
        let dpr = Math.max(Math.min(rawDpr, 3), minMobileScale);
        // Keep total canvas pixels safely under iOS Safari's ~16MP limit
        const maxPixels = 12_000_000;
        const projectedPixels = viewport.width * viewport.height * dpr * dpr;
        if (projectedPixels > maxPixels) {
          dpr = Math.sqrt(maxPixels / Math.max(1, viewport.width * viewport.height));
        }

        const canvas = canvasRef.current;
        const textEl = textLayerRef.current;
        if (!canvas || !textEl) return;
        const ctx = canvas.getContext('2d');
        if (!ctx) return;

        const targetW = Math.floor(viewport.width);
        const targetH = Math.floor(viewport.height);
        const offscreen = document.createElement('canvas');
        offscreen.width = Math.round(viewport.width * dpr);
        offscreen.height = Math.round(viewport.height * dpr);
        const offCtx = offscreen.getContext('2d');
        if (!offCtx) return;
        offCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

        renderTask = page.render({ canvasContext: offCtx, canvas: offscreen, viewport });
        await renderTask.promise;
        if (cancelled) return;

        setPageBase((prev) => {
          const aspect = baseViewport.height / baseViewport.width;
          return prev && prev.width === baseViewport.width && prev.aspect === aspect
            ? prev
            : { width: baseViewport.width, aspect };
        });

        canvas.width = offscreen.width;
        canvas.height = offscreen.height;
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.imageSmoothingEnabled = true;
        ctx.imageSmoothingQuality = 'high';
        ctx.clearRect(0, 0, canvas.width, canvas.height);
        ctx.drawImage(offscreen, 0, 0);

        textEl.innerHTML = '';
        textEl.style.setProperty('--scale-factor', String(effectiveScale));
        textEl.style.setProperty('--total-scale-factor', String(effectiveScale));
        const textContent = await page.getTextContent();
        if (cancelled) return;

        textLayerInstance = new pdfjsLib.TextLayer({
          textContentSource: textContent,
          container: textEl,
          viewport,
        });
        await textLayerInstance.render();
        if (cancelled) return;
        releaseTextLayer = stabilizeTextLayer(textEl);

        const annots = await page.getAnnotations().catch(() => []);
        if (cancelled) return;
        const links = (annots || [])
          .filter((a: any) => a?.subtype === 'Link' && Array.isArray(a.rect) && (a.dest || a.url))
          .map((a: any, idx: number) => {
            const [x1, y1, x2, y2] = viewport.convertToViewportRectangle(a.rect);
            const left = Math.min(x1, x2) / Math.max(1, targetW);
            const top = Math.min(y1, y2) / Math.max(1, targetH);
            const w = Math.abs(x2 - x1) / Math.max(1, targetW);
            const h = Math.abs(y2 - y1) / Math.max(1, targetH);
            return {
              id: a.id || `link-${idx}`,
              x: left,
              y: top,
              w,
              h,
              dest: a.dest,
              url: a.url,
            };
          })
          .filter((l: any) => l.w > 0.002 && l.h > 0.002);
        setPageLinks(links);
      } catch {}
    })();

    return () => {
      cancelled = true;
      try { renderTask?.cancel(); } catch {}
      try { textLayerInstance?.cancel(); } catch {}
      releaseTextLayer?.();
    };
  }, [pdf, pageNumber, scale, widthHint]);

  // Clear selection when switching away from lasso
  useEffect(() => {
    if (activeTool !== 'lasso') setSelectedIds([]);
    if (activeTool !== 'textbox') setActiveTextId(null);
  }, [activeTool]);

  // Listen for text selection and dismissal in 'select' mode
  useEffect(() => {
    if (activeTool !== 'select') {
      setSelectionPopup(null);
      setPendingNoteMode(false);
      return;
    }

    const dismissIfOutside = (e: PointerEvent) => {
      if (popupRef.current && popupRef.current.contains(e.target as Node)) return;
      setSelectionPopup(null);
      setPendingNoteMode(false);
    };

    let settleTimer: any = null;
    let pointerIsDown = false;
    const handleSelectionChange = () => {
      if (pendingNoteModeRef.current) return;
      const sel = window.getSelection();
      const textLayer = textLayerRef.current;
      clearTimeout(settleTimer);
      if (!sel || sel.isCollapsed || !sel.toString().trim()) {
        setSelectionPopup(null);
        return;
      }
      if (textLayer && !textLayer.contains(sel.anchorNode) && !textLayer.contains(sel.focusNode)) {
        setSelectionPopup(null);
        return;
      }
      // Native selection handles fire no touch events, so follow the selection once it settles
      settleTimer = setTimeout(() => {
        if (!pointerIsDown) showPopupForSelection();
      }, 260);
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setSelectionPopup(null);
        setPendingNoteMode(false);
        setEditingHighlightId(null);
        setEditingPinId(null);
        setActiveTextId(null);
      }
    };

    const showPopupForSelection = () => {
        if (pendingNoteModeRef.current) return;
        const sel = window.getSelection();
        const container = containerRef.current;
        const textLayer = textLayerRef.current;
        if (!sel || sel.isCollapsed || !container || !textLayer) {
          setSelectionPopup(null);
          return;
        }
        if (!textLayer.contains(sel.getRangeAt(0).startContainer)) {
          setSelectionPopup(null);
          return;
        }

        const quote = sel.toString().trim();
        if (!quote) {
          setSelectionPopup(null);
          return;
        }

        const range = sel.getRangeAt(0);
        const containerRect = container.getBoundingClientRect();
        const normalize = (r: { left: number; top: number; width: number; height: number }) => ({
          x: (r.left - containerRect.left) / containerRect.width,
          y: (r.top - containerRect.top) / containerRect.height,
          w: r.width / containerRect.width,
          h: r.height / containerRect.height,
        });
        // Drop boxes outside this page and page-sized helper elements
        const lineRects = mergeSelectionRects(
          Array.from(range.getClientRects())
            .map(normalize)
            .filter((r) => r.h < 0.5 && r.y > -0.01 && r.y + r.h < 1.01)
        );
        const boxes = lineRects.map((r) => ({
          left: containerRect.left + r.x * containerRect.width,
          top: containerRect.top + r.y * containerRect.height,
          width: r.w * containerRect.width,
          height: r.h * containerRect.height,
        }));
        const rects = canvasRef.current
          ? mergeSelectionRects(fitToGlyphs(canvasRef.current, boxes).map(normalize))
          : lineRects;
        if (rects.length === 0) {
          setSelectionPopup(null);
          return;
        }

        const first = rects[0];
        const minX = Math.min(...rects.map((r) => r.x));
        const maxX = Math.max(...rects.map((r) => r.x + r.w));
        const maxBottom = Math.max(...rects.map((r) => r.y + r.h));
        setPendingNoteMode(false);
        setPendingNoteText('');
        setCopiedToast(false);
        setSelectionPopup({
          x: Math.min(0.86, Math.max(0.14, (minX + maxX) / 2)),
          y: Math.max(0.02, first.y),
          bottomY: Math.min(0.96, maxBottom),
          quote,
          rects,
        });
    };

    const handleMouseUp = () => {
      setTimeout(showPopupForSelection, 20);
    };
    const markDown = () => {
      pointerIsDown = true;
    };
    const markUp = () => {
      pointerIsDown = false;
    };

    document.addEventListener('pointerdown', markDown, true);
    document.addEventListener('pointerup', markUp, true);
    document.addEventListener('pointercancel', markUp, true);
    document.addEventListener('pointerdown', dismissIfOutside);
    document.addEventListener('selectionchange', handleSelectionChange);
    document.addEventListener('keydown', handleKeyDown);
    document.addEventListener('mouseup', handleMouseUp);
    document.addEventListener('touchend', handleMouseUp);
    return () => {
      clearTimeout(settleTimer);
      document.removeEventListener('pointerdown', markDown, true);
      document.removeEventListener('pointerup', markUp, true);
      document.removeEventListener('pointercancel', markUp, true);
      document.removeEventListener('pointerdown', dismissIfOutside);
      document.removeEventListener('selectionchange', handleSelectionChange);
      document.removeEventListener('keydown', handleKeyDown);
      document.removeEventListener('mouseup', handleMouseUp);
      document.removeEventListener('touchend', handleMouseUp);
    };
  }, [activeTool]);

  // Pen in 'select' mode: drag across text to select it, measured from glyph positions
  useEffect(() => {
    const layer = textLayerRef.current;
    if (activeTool !== 'select' || !layer) return;
    let drag: { id: number; x: number; y: number; runs: TextRun[]; anchor: TextCaret; moved: boolean } | null = null;

    const onOver = (e: PointerEvent) => {
      if (e.pointerType === 'pen') layer.style.touchAction = 'none';
    };
    const onLeave = (e: PointerEvent) => {
      if (e.pointerType === 'pen') layer.style.touchAction = '';
    };
    const onDown = (e: PointerEvent) => {
      if (e.pointerType !== 'pen' || e.button !== 0) return;
      const runs = collectTextRuns(layer);
      const anchor = caretNear(runs, e.clientX, e.clientY, 28);
      if (!anchor) return;
      e.preventDefault();
      window.getSelection()?.removeAllRanges();
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY, runs, anchor, moved: false };
    };
    const onMove = (e: PointerEvent) => {
      if (!drag || e.pointerId !== drag.id) return;
      if (!drag.moved) {
        if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 5) return;
        drag.moved = true;
        try { layer.setPointerCapture(e.pointerId); } catch {}
      }
      const focus = caretNear(drag.runs, e.clientX, e.clientY);
      if (focus) {
        window
          .getSelection()
          ?.setBaseAndExtent(drag.anchor.node, drag.anchor.offset, focus.node, focus.offset);
      }
    };
    const onEnd = (e: PointerEvent) => {
      if (drag && e.pointerId === drag.id) drag = null;
    };
    const onTouchMove = (e: TouchEvent) => {
      if (drag && e.cancelable) e.preventDefault();
    };

    layer.addEventListener('pointerover', onOver);
    layer.addEventListener('pointerleave', onLeave);
    layer.addEventListener('pointerdown', onDown);
    layer.addEventListener('pointermove', onMove);
    layer.addEventListener('pointerup', onEnd);
    layer.addEventListener('pointercancel', onEnd);
    layer.addEventListener('touchmove', onTouchMove, { passive: false });
    return () => {
      layer.style.touchAction = '';
      layer.removeEventListener('pointerover', onOver);
      layer.removeEventListener('pointerleave', onLeave);
      layer.removeEventListener('pointerdown', onDown);
      layer.removeEventListener('pointermove', onMove);
      layer.removeEventListener('pointerup', onEnd);
      layer.removeEventListener('pointercancel', onEnd);
      layer.removeEventListener('touchmove', onTouchMove);
    };
  }, [activeTool]);

  const selectedItems = items.filter((it) => selectedIds.includes(it.id));
  const selectedBounds = (() => {
    const boxes = selectedItems.map(getItemBounds).filter((b) => b !== null);
    if (boxes.length === 0) return null;
    const x = Math.min(...boxes.map((b) => b.x));
    const y = Math.min(...boxes.map((b) => b.y));
    return {
      x: x + (dragOffset?.dx ?? 0),
      y: y + (dragOffset?.dy ?? 0),
      w: Math.max(...boxes.map((b) => b.x + b.w)) - x,
      h: Math.max(...boxes.map((b) => b.y + b.h)) - y,
    };
  })();

  const toNormPoint = (clientX: number, clientY: number, rect: DOMRect): [number, number] => {
    const x = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    const y = Math.min(1, Math.max(0, (clientY - rect.top) / rect.height));
    return [Number(x.toFixed(4)), Number(y.toFixed(4))];
  };
  const getNormPoint = (e: React.PointerEvent): [number, number] =>
    toNormPoint(e.clientX, e.clientY, containerRef.current!.getBoundingClientRect());

  /** Every sample since the last frame: pens report faster than the screen refreshes. */
  const getStrokePoints = (e: React.PointerEvent): [number, number][] => {
    const rect = containerRef.current!.getBoundingClientRect();
    const samples = e.nativeEvent.getCoalescedEvents?.() ?? [];
    return (samples.length > 0 ? samples : [e]).map((s) => toNormPoint(s.clientX, s.clientY, rect));
  };

  /** Adds the browser's guess of the next few milliseconds, on screen only, to close the gap to the tip. */
  const withPrediction = (stroke: InkStroke, e: React.PointerEvent): InkStroke => {
    const ahead = (e.nativeEvent.getPredictedEvents?.() ?? []).slice(0, 2);
    if (ahead.length === 0) return stroke;
    const rect = containerRef.current!.getBoundingClientRect();
    const lastPressure = stroke.pressures?.[stroke.pressures.length - 1] ?? 0.5;
    return {
      ...stroke,
      points: [...stroke.points, ...ahead.map((p) => toNormPoint(p.clientX, p.clientY, rect))],
      ...(stroke.pressures ? { pressures: [...stroke.pressures, ...ahead.map(() => lastPressure)] } : {}),
    };
  };

  const commitItems = (next: PageCanvasItem[], sameEdit = false) => {
    itemsRef.current = next;
    onChangeItems(pageNumber, next, sameEdit);
  };

  const aspect = dims.height / dims.width;
  const eraseAt = (points: [number, number][]) => {
    setEraserAt(points[points.length - 1]);
    const reach = eraserRadius / dims.width;
    const next = itemsRef.current.filter((it) => !points.some((pt) => hitTestItem(it, pt, aspect, reach)));
    if (next.length === itemsRef.current.length) return;
    commitItems(next, erasedInSwipeRef.current);
    erasedInSwipeRef.current = true;
  };

  const stopHold = () => clearTimeout(holdRef.current?.timer);
  /** (Re)starts the draw-and-hold timer unless the pen is resting where it was. */
  const watchHold = (x: number, y: number) => {
    const hold = holdRef.current;
    if (hold && Math.hypot(x - hold.x, y - hold.y) < 4) return;
    stopHold();
    holdRef.current = {
      x,
      y,
      timer: setTimeout(() => {
        const cur = drawingRef.current;
        if (!cur || cur.tool === 'shape' || cur.straight) return;
        const shape = recognizeShape(cur, dims.width, dims.height);
        if (!shape) return;
        snappedRef.current = shape.tool === 'shape';
        drawingRef.current = shape;
        setDrawingItem(shape);
        navigator.vibrate?.(8);
      }, HOLD_MS),
    };
  };

  const flushPendingErase = () => {
    const pending = pendingEraseRef.current;
    if (!pending) return;
    clearTimeout(pending.timer);
    pendingEraseRef.current = null;
    eraseAt([pending.pt]);
    if (!erasingRef.current) setEraserAt(null);
  };

  // Fingers scroll vertically by default; sideways movement is handled by the stage so that a
  // slightly slanted swipe never drifts. Only finger-drawing takes touches away from scrolling.
  const isInkTool = INK_TOOLS.has(activeTool);
  const inkTouchAction = isInkTool && fingerDraw ? 'none' : 'pan-y';
  const penLeaveTimer = useRef<any>(null);
  const releaseTouchAfter = (ms: number) => {
    clearTimeout(penLeaveTimer.current);
    penLeaveTimer.current = setTimeout(() => {
      if (penInput.down) return;
      if (svgRef.current) svgRef.current.style.touchAction = inkTouchAction;
    }, ms);
  };
  const handlePenHover = (e: React.PointerEvent) => {
    if (e.pointerType !== 'pen' || !isInkTool) return;
    if (svgRef.current) svgRef.current.style.touchAction = 'none';
    // Not every device reports the pen leaving, so scrolling comes back once it goes quiet
    releaseTouchAfter(900);
  };
  const handlePenLeave = (e: React.PointerEvent) => {
    if (e.pointerType === 'pen') releaseTouchAfter(300);
  };
  useEffect(() => {
    clearTimeout(penLeaveTimer.current);
    if (svgRef.current) svgRef.current.style.touchAction = inkTouchAction;
    return () => clearTimeout(penLeaveTimer.current);
  }, [inkTouchAction, activeTool]);

  const discardInk = useCallback(() => {
    activePointerRef.current = null;
    drawingRef.current = null;
    setDrawingItem(null);
    erasingRef.current = false;
    setEraserAt(null);
    clearTimeout(holdRef.current?.timer);
    holdRef.current = null;
    loopRef.current = null;
    setLoopPoints([]);
    draggingLassoRef.current = null;
    setDragOffset(null);
    laserActiveRef.current = false;
    setLaserPoints([]);
    if (penInput.cancelFingerInk === discardInk) penInput.cancelFingerInk = null;
  }, []);
  useEffect(() => discardInk, [discardInk, activeTool]);

  const placeAt = (pt: [number, number]) => {
    if (activeTool === 'pin') {
      void onCreatePin({ page_number: pageNumber, x: pt[0], y: pt[1], content: '' });
      return;
    }
    const tb: CanvasTextBox = {
      id: `tb-${Date.now().toString(36)}`,
      tool: 'textbox',
      x: Math.min(0.75, Math.max(0.05, pt[0])),
      y: Math.min(0.9, Math.max(0.05, pt[1])),
      text: '',
      color: '#18181B',
      fontSize: 14,
      bg: 'paper',
    };
    commitItems([...itemsRef.current, tb]);
    setActiveTextId(tb.id);
  };

  const handlePointerDown = (e: React.PointerEvent) => {
    if (activeTool === 'select') return;
    const isTouch = e.pointerType === 'touch';

    if (!isInkTool) {
      // Pin / text box: a tap places it, a swipe scrolls
      if (isTouch) {
        tapRef.current = { id: e.pointerId, x: e.clientX, y: e.clientY };
        return;
      }
      if (e.button !== 0) return;
      e.preventDefault();
      placeAt(getNormPoint(e));
      return;
    }

    if (isTouch && (!fingerDraw || isPenBusy())) return;
    // Eraser end (32) or side button (2) held down: erase for as long as it is held
    const penEraser = e.pointerType === 'pen' && (e.buttons & (32 | 2)) !== 0;
    if (e.button !== 0 && !penEraser) return;
    if (activePointerRef.current) {
      // The pen always wins over a resting finger; extra fingers never add strokes
      if (e.pointerType !== 'pen' || activePointerRef.current.type === 'pen') return;
      discardInk();
    }

    e.preventDefault();
    try { (e.currentTarget as Element).setPointerCapture(e.pointerId); } catch {}
    activePointerRef.current = { id: e.pointerId, type: e.pointerType };
    if (isTouch) penInput.cancelFingerInk = discardInk;
    const pt = getNormPoint(e);

    penDownRef.current =
      e.pointerType === 'pen' && !penEraser
        ? { x: e.clientX, y: e.clientY, t: performance.now(), moved: false }
        : null;
    if (penDownRef.current) {
      const prev = lastPenTapRef.current;
      const isDoubleTap =
        prev &&
        activeTool !== 'lasso' &&
        activeTool !== 'laser' &&
        performance.now() - prev.t < DOUBLE_TAP_MS &&
        Math.hypot(e.clientX - prev.x, e.clientY - prev.y) < 12;
      lastPenTapRef.current = null;
      if (isDoubleTap) {
        clearTimeout(pendingEraseRef.current?.timer);
        pendingEraseRef.current = null;
        penDownRef.current = null;
        if (prev.strokeId && itemsRef.current.some((it) => it.id === prev.strokeId)) {
          commitItems(itemsRef.current.filter((it) => it.id !== prev.strokeId));
        }
        activePointerRef.current = null;
        onToggleEraser();
        return;
      }
    }

    if (activeTool === 'eraser' || penEraser) {
      flushPendingErase();
      erasedInSwipeRef.current = false;
      erasingRef.current = true;
      if (penDownRef.current) pendingEraseRef.current = { pt };
      else eraseAt([pt]);
      return;
    }

    if (activeTool === 'lasso') {
      const box = selectedBounds;
      const onSelection =
        box &&
        pt[0] >= box.x - 0.02 &&
        pt[0] <= box.x + box.w + 0.02 &&
        pt[1] >= box.y - 0.02 &&
        pt[1] <= box.y + box.h + 0.02;
      const hit = onSelection
        ? null
        : [...itemsRef.current].reverse().find((it) => hitTestItem(it, pt, aspect, 0.02));
      if (onSelection || hit) {
        const ids = onSelection ? selectedIds : [hit!.id];
        setSelectedIds(ids);
        draggingLassoRef.current = { ids, startPt: pt };
        setDragOffset({ ids, dx: 0, dy: 0 });
      } else {
        setSelectedIds([]);
        loopRef.current = [pt];
        setLoopPoints([pt]);
      }
      return;
    }

    if (activeTool === 'laser') {
      clearTimeout(laserClearTimer.current);
      laserActiveRef.current = true;
      setLaserPoints([pt]);
      return;
    }

    if (activeTool === 'shape') {
      const shape: InkShape = {
        id: `sh-${Date.now().toString(36)}`,
        tool: 'shape',
        shapeType,
        color: activeColor,
        width: strokeWidth,
        start: pt,
        end: pt,
      };
      drawingRef.current = shape;
      setDrawingItem(shape);
      return;
    }

    const straight = activeTool === 'highlighter' && (straightHighlight || e.shiftKey);
    // A straight marker keeps the height it started at, so a touch slightly off the line would show all along it
    const lineY =
      straight && canvasRef.current && textLayerRef.current
        ? textLineCenterAt(canvasRef.current, textLayerRef.current, e.clientX, e.clientY)
        : null;
    straightFromRef.current = {
      touch: pt,
      lineY: lineY === null ? pt[1] : toNormPoint(e.clientX, lineY, containerRef.current!.getBoundingClientRect())[1],
    };
    const stroke: InkStroke = {
      id: `st-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      tool: activeTool === 'highlighter' ? 'highlighter' : 'pen',
      color: activeColor,
      width: activeTool === 'highlighter' ? Math.max(14, strokeWidth * 5) : strokeWidth,
      points: [[pt[0], straightFromRef.current.lineY]],
      straight,
      ...(activeTool === 'pen' && e.pointerType === 'pen' && e.pressure > 0
        ? { pressures: [Number(e.pressure.toFixed(2))] }
        : {}),
    };
    snappedRef.current = false;
    holdRef.current = null;
    watchHold(e.clientX, e.clientY);
    drawingRef.current = stroke;
    setDrawingItem(stroke);
  };

  const handlePointerMove = (e: React.PointerEvent) => {
    handlePenHover(e);
    if (activePointerRef.current?.id !== e.pointerId) return;
    const down = penDownRef.current;
    if (down && !down.moved && Math.hypot(e.clientX - down.x, e.clientY - down.y) > 5) down.moved = true;

    if (erasingRef.current) {
      if (pendingEraseRef.current && !down?.moved) return;
      flushPendingErase();
      eraseAt(getStrokePoints(e));
      return;
    }

    const pt = getNormPoint(e);

    if (draggingLassoRef.current) {
      const { ids, startPt } = draggingLassoRef.current;
      setDragOffset({ ids, dx: pt[0] - startPt[0], dy: pt[1] - startPt[1] });
      return;
    }

    if (loopRef.current) {
      loopRef.current = [...loopRef.current, ...getStrokePoints(e)];
      setLoopPoints(loopRef.current);
      return;
    }

    if (laserActiveRef.current) {
      setLaserPoints((prev) => [...prev.slice(-26), pt]);
      return;
    }

    const cur = drawingRef.current;
    if (!cur || snappedRef.current) return;
    watchHold(e.clientX, e.clientY);

    let updated: InkStroke | InkShape;
    if (cur.tool === 'shape') {
      updated = { ...cur, end: pt };
    } else if (cur.straight || (cur.tool === 'highlighter' && e.shiftKey)) {
      const { touch, lineY } = straightFromRef.current ?? { touch: cur.points[0], lineY: cur.points[0][1] };
      const end = snapStraightPoint(touch, pt);
      const level = end[1] === touch[1];
      updated = { ...cur, points: level ? [[touch[0], lineY], [end[0], lineY]] : [touch, end] };
    } else {
      const points = [...cur.points];
      const pressures = cur.pressures && [...cur.pressures];
      const samples = e.nativeEvent.getCoalescedEvents?.() ?? [];
      getStrokePoints(e).forEach((p, i) => {
        const last = points[points.length - 1];
        if (Math.hypot(p[0] - last[0], p[1] - last[1]) < 0.0008) return;
        points.push(p);
        pressures?.push(Number((samples[i]?.pressure ?? e.pressure).toFixed(2)));
      });
      if (points.length === cur.points.length) return;
      updated = pressures ? { ...cur, points, pressures } : { ...cur, points };
    }
    drawingRef.current = updated;
    setDrawingItem(updated.tool === 'shape' || updated.straight ? updated : withPrediction(updated, e));
  };

  const handlePointerUp = (e: React.PointerEvent) => {
    handlePenHover(e);
    const tap = tapRef.current;
    if (tap && tap.id === e.pointerId) {
      tapRef.current = null;
      if (!isInkTool && Math.hypot(e.clientX - tap.x, e.clientY - tap.y) < 10) placeAt(getNormPoint(e));
      return;
    }
    if (activePointerRef.current?.id !== e.pointerId) return;
    activePointerRef.current = null;
    if (penInput.cancelFingerInk === discardInk) penInput.cancelFingerInk = null;
    const down = penDownRef.current;
    penDownRef.current = null;
    if (down && !down.moved && performance.now() - down.t < 220) {
      lastPenTapRef.current = { x: down.x, y: down.y, t: performance.now(), strokeId: drawingRef.current?.id };
    }

    stopHold();
    snappedRef.current = false;
    if (erasingRef.current) {
      erasingRef.current = false;
      setEraserAt(null);
      if (pendingEraseRef.current) {
        if (lastPenTapRef.current) pendingEraseRef.current.timer = setTimeout(flushPendingErase, DOUBLE_TAP_MS);
        else flushPendingErase();
      }
      return;
    }
    if (draggingLassoRef.current) {
      const { ids, startPt } = draggingLassoRef.current;
      const pt = getNormPoint(e);
      const dx = pt[0] - startPt[0];
      const dy = pt[1] - startPt[1];
      if (Math.abs(dx) > 0.001 || Math.abs(dy) > 0.001) {
        commitItems(itemsRef.current.map((it) => (ids.includes(it.id) ? translateItem(it, dx, dy) : it)));
      }
      draggingLassoRef.current = null;
      setDragOffset(null);
      return;
    }
    if (loopRef.current) {
      const loop = loopRef.current;
      loopRef.current = null;
      setLoopPoints([]);
      if (loop.length > 5) {
        setSelectedIds(itemsRef.current.filter((it) => isInLoop(it, loop)).map((it) => it.id));
      }
      return;
    }
    if (laserActiveRef.current) {
      laserActiveRef.current = false;
      laserClearTimer.current = setTimeout(() => setLaserPoints([]), 1100);
      return;
    }
    const finished = drawingRef.current;
    if (!finished) return;
    drawingRef.current = null;
    setDrawingItem(null);
    commitItems([...itemsRef.current, finished]);
  };

  const handlePointerCancel = (e: React.PointerEvent) => {
    if (tapRef.current?.id === e.pointerId) tapRef.current = null;
    if (activePointerRef.current?.id !== e.pointerId) return;
    // Never lose pen writing to a system interruption; a cancelled touch was a gesture, not ink
    if (e.pointerType === 'pen' && drawingRef.current) handlePointerUp(e);
    else discardInk();
  };

  const commitHighlight = async (color: string, style: 'highlight' | 'underline', note = '') => {
    if (!selectionPopup) return;
    const { quote, rects } = selectionPopup;
    window.getSelection()?.removeAllRanges();
    setSelectionPopup(null);
    setPendingNoteMode(false);
    // The underline is drawn inside the box, so give it room below the letters
    const boxes = style === 'underline' ? rects.map((r) => ({ ...r, h: r.h + 3 / dims.height })) : rects;
    await onCreateHighlight({ page_number: pageNumber, color, style, quote, note, rects: boxes });
  };

  const isDark = readerTheme === 'dark';
  const markerBlend = markerBlendOn(isDark);
  const filterClass =
    readerTheme === 'dark'
      ? 'invert-[.88] hue-rotate-180 contrast-[0.95]'
      : readerTheme === 'sepia'
      ? 'sepia-[.28] contrast-[0.96] brightness-[0.98]'
      : '';

  const moved = (it: PageCanvasItem) =>
    dragOffset?.ids.includes(it.id) ? translateItem(it, dragOffset.dx, dragOffset.dy) : it;
  const renderedItems = dragOffset ? items.map(moved) : items;
  const editingHighlight = highlights.find((h) => h.id === editingHighlightId);
  const textBoxes = renderedItems.filter((it): it is CanvasTextBox => it.tool === 'textbox');
  const renderInk = (it: InkStroke | InkShape) => (
    <InkItem key={it.id} item={it} width={dims.width} height={dims.height} scale={scale} dark={isDark} />
  );
  // Saved ink does not change while a stroke is being drawn, so don't rebuild it on every pen sample
  const { savedMarker, savedInk } = useMemo(
    () => {
      const drawn = (dragOffset ? items.map(moved) : items)
        .filter((it): it is InkStroke | InkShape => it.tool !== 'textbox');
      return {
        savedMarker: drawn.filter((it) => it.tool === 'highlighter').map(renderInk),
        savedInk: drawn.filter((it) => it.tool !== 'highlighter').map(renderInk),
      };
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [items, dragOffset, dims, isDark]
  );
  const allowOverlayInteraction = activeTool === 'select' || activeTool === 'textbox' || activeTool === 'pin';

  return (
    <div
      ref={containerRef}
      style={{ width: dims.width, height: dims.height }}
      data-page-surface
      className={`relative shrink-0 shadow-xl rounded-md bg-white ${
        activeTool === 'select' ? '' : 'pdf-ink-mode select-none'
      }`}
    >
      {/* 1. PDF Canvas */}
      <canvas ref={canvasRef} className={`block h-full w-full rounded-md ${filterClass}`} />

      {/* Marker ink. The blend mode must sit on the positioned layer itself: inside a z-indexed layer it
          would only blend with that layer, and the colour would veil the text instead of sitting behind it. */}
      <svg
        viewBox={`0 0 ${dims.width} ${dims.height}`}
        style={{ mixBlendMode: markerBlend }}
        className="pointer-events-none absolute inset-0 z-[1] h-full w-full"
      >
        {savedMarker}
      </svg>

      {spoken.length > 0 && (
        <div data-spoken className="pointer-events-none absolute inset-0 z-[1]" style={{ mixBlendMode: markerBlend }}>
          {spoken.map((r, idx) => (
            <div
              key={idx}
              style={{ left: `${r.x * 100}%`, top: `${r.y * 100}%`, width: `${r.w * 100}%`, height: `${r.h * 100}%` }}
              className="absolute rounded-[3px] bg-[var(--accent)] opacity-20"
            />
          ))}
        </div>
      )}

      {/* 2. Saved Text Highlights Overlay */}
      <div className="pointer-events-none absolute inset-0 z-[1]" style={{ mixBlendMode: markerBlend }}>
        {highlights.map((hl) => {
          let rects: HighlightRect[] = [];
          try { rects = JSON.parse(hl.rects_json); } catch {}
          return rects.map((r, idx) => (
            <div
              key={`${hl.id}-${idx}`}
              onClick={(e) => {
                e.stopPropagation();
                setEditingHighlightId(hl.id);
                setHlNoteDraft(hl.note || '');
              }}
              style={{
                left: `${r.x * 100}%`,
                top: `${r.y * 100}%`,
                width: `${r.w * 100}%`,
                height: `${r.h * 100}%`,
                backgroundColor: hl.style === 'highlight' ? hl.color : 'transparent',
                borderBottom: hl.style === 'underline' ? `2.5px solid ${hl.color}` : 'none',
                opacity: hl.style === 'highlight' ? markerOpacityOn(isDark) : 1,
              }}
              className="pointer-events-auto absolute cursor-pointer rounded-[2px] transition-opacity hover:opacity-65"
              title={hl.note || hl.quote}
            />
          ));
        })}
      </div>

      {/* 3. PDF.js TextLayer */}
      <div
        ref={textLayerRef}
        className={`pdf-text-layer ${activeTool !== 'select' ? 'pointer-events-none select-none' : ''}`}
      />

      {/* 3.5. PDF Internal TOC & Link Hotspots */}
      {activeTool === 'select' && pageLinks.length > 0 && (
        <div className="pointer-events-none absolute inset-0 z-[2]">
          {pageLinks.map((lnk) =>
            lnk.url ? (
              <a
                key={lnk.id}
                href={lnk.url}
                target="_blank"
                rel="noopener noreferrer"
                style={{
                  left: `${lnk.x * 100}%`,
                  top: `${lnk.y * 100}%`,
                  width: `${lnk.w * 100}%`,
                  height: `${lnk.h * 100}%`,
                }}
                className="pdf-link-hotspot pointer-events-auto absolute block"
                title={lnk.url}
              />
            ) : (
              <button
                key={lnk.id}
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  if (lnk.dest && onNavigateDest) onNavigateDest(lnk.dest);
                }}
                style={{
                  left: `${lnk.x * 100}%`,
                  top: `${lnk.y * 100}%`,
                  width: `${lnk.w * 100}%`,
                  height: `${lnk.h * 100}%`,
                }}
                className="pdf-link-hotspot pointer-events-auto absolute block border-0 bg-transparent p-0"
                title={lang === 'ko' ? '클릭하여 이동' : 'Jump to section'}
              />
            )
          )}
        </div>
      )}

      {/* 4. GoodNotes Freehand Ink, Shapes, Lasso & Laser SVG Layer */}
      <svg
        ref={svgRef}
        viewBox={`0 0 ${dims.width} ${dims.height}`}
        onPointerEnter={handlePenHover}
        onPointerLeave={handlePenLeave}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerCancel}
        onContextMenu={(e) => e.preventDefault()}
        style={{ touchAction: inkTouchAction, willChange: isInkTool ? 'transform' : undefined }}
        className={`absolute inset-0 z-[3] h-full w-full ${
          activeTool === 'select'
            ? 'pointer-events-none'
            : activeTool === 'lasso'
            ? 'cursor-move'
            : activeTool === 'eraser'
            ? 'cursor-cell'
            : 'cursor-crosshair'
        }`}
      >
        {savedInk}
      </svg>

      <LiveInk
        ref={liveInkRef}
        width={dims.width}
        height={dims.height}
        scale={scale}
        dark={isDark}
      />

      {/* Tool feedback, also apart from the saved ink so that moving it doesn't repaint the page */}
      <svg
        viewBox={`0 0 ${dims.width} ${dims.height}`}
        style={{ willChange: isInkTool ? 'transform' : undefined }}
        className="pointer-events-none absolute inset-0 z-[3] h-full w-full"
      >

        {/* Lasso Selection Ring */}
        {selectedBounds && (
          <rect
            x={selectedBounds.x * dims.width - 6}
            y={selectedBounds.y * dims.height - 6}
            width={selectedBounds.w * dims.width + 12}
            height={selectedBounds.h * dims.height + 12}
            rx={6}
            fill="rgba(37, 99, 235, 0.06)"
            stroke="#2563EB"
            strokeWidth={1.5}
            strokeDasharray="4 3"
          />
        )}

        {loopPoints.length > 1 && (
          <path
            d={smoothPath(loopPoints, dims.width, dims.height)}
            fill="rgba(37, 99, 235, 0.06)"
            stroke="#2563EB"
            strokeWidth={1.5}
            strokeDasharray="5 4"
            strokeLinecap="round"
          />
        )}

        {eraserAt && (
          <circle
            cx={eraserAt[0] * dims.width}
            cy={eraserAt[1] * dims.height}
            r={eraserRadius}
            fill="rgba(120, 120, 128, 0.16)"
            stroke="rgba(120, 120, 128, 0.7)"
          />
        )}

        {/* Transient Laser Pointer Trail */}
        {laserPoints.length > 1 && (
          <>
            <path
              d={smoothPath(laserPoints, dims.width, dims.height)}
              fill="none"
              stroke="#EF4444"
              strokeWidth={6}
              strokeLinecap="round"
              strokeOpacity={0.28}
            />
            <path
              d={smoothPath(laserPoints, dims.width, dims.height)}
              fill="none"
              stroke="#EF4444"
              strokeWidth={2.5}
              strokeLinecap="round"
              strokeOpacity={0.95}
            />
            <circle
              cx={laserPoints[laserPoints.length - 1][0] * dims.width}
              cy={laserPoints[laserPoints.length - 1][1] * dims.height}
              r={5}
              fill="#EF4444"
            />
          </>
        )}
      </svg>

      {/* Lasso Floating Action Bar */}
      {selectedBounds && !dragOffset && (
        <div
          style={{
            left: `${Math.min(0.85, Math.max(0.15, selectedBounds.x + selectedBounds.w / 2)) * 100}%`,
            top: `${Math.max(0.05, selectedBounds.y) * 100}%`,
          }}
          className="absolute z-30 -translate-x-1/2 -translate-y-full -mt-2 pdf-ink-bar flex items-center gap-1.5 rounded-xl border border-[var(--border-color)] bg-[var(--bg-surface)] px-2.5 py-1.5 shadow-xl text-xs"
          onPointerDown={(e) => e.stopPropagation()}
        >
          {PEN_COLORS.map((c) => (
            <button
              key={c}
              type="button"
              onClick={() =>
                onChangeItems(
                  pageNumber,
                  items.map((it) => (selectedIds.includes(it.id) ? { ...it, color: c } : it))
                )
              }
              aria-label={c}
              className="pdf-ink-swatch h-4 w-4 rounded-full border border-black/15"
              style={{ backgroundColor: c }}
            />
          ))}
          <div className="h-3.5 w-px bg-[var(--border-color)] mx-0.5" />
          <button
            type="button"
            aria-label={lang === 'ko' ? '복제' : 'Duplicate'}
            onClick={() => {
              const stamp = Date.now().toString(36);
              const copies = selectedItems.map((it, i) => ({
                ...translateItem(it, 0.03, 0.02),
                id: `cp-${stamp}-${i}`,
              }));
              commitItems([...itemsRef.current, ...copies]);
              setSelectedIds(copies.map((it) => it.id));
            }}
            className="inline-flex items-center justify-center text-[var(--text-secondary)]"
          >
            <CopyPlus className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            aria-label={lang === 'ko' ? '삭제' : 'Delete'}
            onClick={() => {
              commitItems(itemsRef.current.filter((it) => !selectedIds.includes(it.id)));
              setSelectedIds([]);
            }}
            className="inline-flex items-center justify-center gap-1 font-medium text-red-500"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* 5. Direct Canvas Text Boxes (GoodNotes 'T' Tool) */}
      <div className="pointer-events-none absolute inset-0 z-[4]">
        {textBoxes.map((tb) => {
          const isEditing = activeTextId === tb.id;
          const bgStyle =
            tb.bg === 'yellow'
              ? 'bg-amber-100/95 border-amber-300'
              : tb.bg === 'paper'
              ? 'bg-white/95 border-zinc-200 shadow-sm'
              : 'bg-transparent border-dashed border-blue-400/70';

          return (
            <div
              key={tb.id}
              style={{ left: `${tb.x * 100}%`, top: `${tb.y * 100}%` }}
              className={`${allowOverlayInteraction ? 'pointer-events-auto' : 'pointer-events-none'} absolute max-w-[260px]`}
              onClick={(e) => {
                if (!allowOverlayInteraction) return;
                e.stopPropagation();
                setActiveTextId(tb.id);
              }}
            >
              {isEditing && (
                <div className="mb-1 flex items-center gap-1 rounded-lg border border-[var(--border-color)] bg-[var(--bg-surface)] px-1.5 py-1 shadow-lg text-[10px]">
                  {[12, 14, 18, 24].map((sz) => (
                    <button
                      key={sz}
                      type="button"
                      onClick={() =>
                        onChangeItems(
                          pageNumber,
                          items.map((it) => (it.id === tb.id ? { ...it, fontSize: sz } : it))
                        )
                      }
                      className={`rounded px-1 ${tb.fontSize === sz ? 'bg-[var(--accent)] text-white' : ''}`}
                    >
                      {sz}
                    </button>
                  ))}
                  <span className="h-3 w-px bg-[var(--border-color)] mx-0.5" />
                  {(['none', 'paper', 'yellow'] as const).map((bg) => (
                    <button
                      key={bg}
                      type="button"
                      onClick={() =>
                        onChangeItems(
                          pageNumber,
                          items.map((it) => (it.id === tb.id ? { ...it, bg } : it))
                        )
                      }
                      className={`rounded px-1.5 py-0.5 border ${
                        bg === 'yellow' ? 'bg-amber-200' : bg === 'paper' ? 'bg-white text-zinc-900' : 'bg-transparent'
                      }`}
                    >
                      {bg === 'none' ? 'T' : bg === 'paper' ? 'W' : 'Y'}
                    </button>
                  ))}
                  <button
                    type="button"
                    onClick={() => {
                      onChangeItems(pageNumber, items.filter((it) => it.id !== tb.id));
                      setActiveTextId(null);
                    }}
                    className="ml-auto text-red-500 p-0.5"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              )}

              {isEditing ? (
                <textarea
                  autoFocus
                  rows={2}
                  value={tb.text}
                  onChange={(e) =>
                    onChangeItems(
                      pageNumber,
                      items.map((it) => (it.id === tb.id ? { ...it, text: e.target.value } : it))
                    )
                  }
                  placeholder={lang === 'ko' ? '텍스트 입력...' : 'Type text...'}
                  style={{ fontSize: tb.fontSize, color: inkColorOn(tb.color, isDark && tb.bg === 'none') }}
                  className={`pdf-page-text min-w-[140px] rounded-lg border px-2 py-1 leading-snug focus:outline-none ${bgStyle}`}
                />
              ) : (
                <div
                  onPointerDown={(e) => {
                    if (!allowOverlayInteraction) return;
                    e.stopPropagation();
                    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
                    draggingTextRef.current = { id: tb.id, startPt: getNormPoint(e) };
                    setDragOffset({ ids: [tb.id], dx: 0, dy: 0 });
                  }}
                  onPointerMove={(e) => {
                    if (!draggingTextRef.current || draggingTextRef.current.id !== tb.id) return;
                    const pt = getNormPoint(e);
                    setDragOffset({
                      ids: [tb.id],
                      dx: pt[0] - draggingTextRef.current.startPt[0],
                      dy: pt[1] - draggingTextRef.current.startPt[1],
                    });
                  }}
                  onPointerUp={() => {
                    if (draggingTextRef.current && dragOffset && dragOffset.ids.includes(tb.id) && (Math.abs(dragOffset.dx) > 0.001 || Math.abs(dragOffset.dy) > 0.001)) {
                      onChangeItems(
                        pageNumber,
                        items.map((it) => (it.id === tb.id ? translateItem(it, dragOffset.dx, dragOffset.dy) : it))
                      );
                    }
                    draggingTextRef.current = null;
                    setDragOffset(null);
                  }}
                  style={{ fontSize: tb.fontSize, color: inkColorOn(tb.color, isDark && tb.bg === 'none') }}
                  className={`cursor-move whitespace-pre-wrap rounded-lg border px-2 py-1 leading-snug ${
                    tb.bg === 'none' ? 'border-transparent hover:border-blue-300' : bgStyle
                  }`}
                >
                  {tb.text || (lang === 'ko' ? '빈 텍스트' : 'Empty text')}
                </div>
              )}
            </div>
          );
        })}
      </div>

      {/* 6. Sticky Note Pins */}
      <div className="pointer-events-none absolute inset-0 z-[5]">
        {pins.map((pin) => (
          <div
            key={pin.id}
            style={{ left: `${pin.x * 100}%`, top: `${pin.y * 100}%` }}
            className={`${allowOverlayInteraction ? 'pointer-events-auto' : 'pointer-events-none'} absolute -translate-x-1/2 -translate-y-1/2`}
          >
            <button
              type="button"
              onClick={() => {
                setEditingPinId(pin.id);
                setPinDraft(pin.content || '');
              }}
              className="flex h-7 w-7 items-center justify-center rounded-full bg-amber-400 text-zinc-900 shadow-md ring-2 ring-white hover:scale-110 transition-transform"
              title={pin.content || (lang === 'ko' ? '메모 보기' : 'View note')}
            >
              <StickyNote className="h-3.5 w-3.5" />
            </button>

            {editingPinId === pin.id && (
              <div
                onClick={(e) => e.stopPropagation()}
                className="absolute left-1/2 top-8 z-30 w-60 -translate-x-1/2 rounded-xl border border-[var(--border-color)] bg-[var(--bg-surface)] p-3 shadow-2xl text-xs"
              >
                <textarea
                  autoFocus
                  rows={3}
                  value={pinDraft}
                  onChange={(e) => setPinDraft(e.target.value)}
                  placeholder={lang === 'ko' ? '페이지 메모 입력...' : 'Write page note...'}
                  className="w-full resize-none rounded-lg border border-[var(--border-color)] bg-[var(--bg-page)] p-2 text-xs text-[var(--text-primary)] focus:outline-none"
                />
                <div className="mt-2 flex items-center justify-between">
                  <button
                    type="button"
                    onClick={async () => {
                      await onDeletePin(pin.id);
                      setEditingPinId(null);
                    }}
                    className="inline-flex items-center gap-1 text-red-500 hover:underline"
                  >
                    <Trash2 className="h-3 w-3" /> {lang === 'ko' ? '삭제' : 'Delete'}
                  </button>
                  <div className="flex gap-1.5">
                    <button
                      type="button"
                      onClick={() => setEditingPinId(null)}
                      className="rounded px-2 py-1 text-[var(--text-muted)]"
                    >
                      {lang === 'ko' ? '닫기' : 'Close'}
                    </button>
                    <button
                      type="button"
                      onClick={async () => {
                        await onUpdatePin(pin.id, pinDraft);
                        setEditingPinId(null);
                      }}
                      className="rounded bg-[var(--accent)] px-2.5 py-1 font-semibold text-white"
                    >
                      {lang === 'ko' ? '저장' : 'Save'}
                    </button>
                  </div>
                </div>
              </div>
            )}
          </div>
        ))}
      </div>

      {/* 7. Floating Text Selection Highlighter Popover (Apple Books × Toss) */}
      {selectionPopup && (() => {
        const flipBelow = selectionPopup.y < 0.14;
        return (
          <div
            ref={popupRef}
            style={{
              left: `${selectionPopup.x * 100}%`,
              top: `${(flipBelow ? selectionPopup.bottomY : selectionPopup.y) * 100}%`,
            }}
            className={`animate-pop-in absolute z-30 -translate-x-1/2 ${
              flipBelow ? 'mt-2.5' : '-translate-y-full -mt-2.5'
            } ${
              pendingNoteMode ? 'rounded-2xl p-3' : 'rounded-full px-2.5 py-1.5'
            } border border-white/15 bg-zinc-900/92 text-white backdrop-blur-xl shadow-[0_14px_36px_-8px_rgba(0,0,0,0.45)]`}
            onPointerDown={(e) => e.stopPropagation()}
            onMouseDown={(e) => e.stopPropagation()}
          >
            {/* Pointer Caret */}
            <span
              aria-hidden="true"
              className={`pointer-events-none absolute left-1/2 -translate-x-1/2 h-2 w-2 rotate-45 bg-zinc-900/92 ${
                flipBelow ? '-top-1 border-l border-t border-white/15' : '-bottom-1 border-r border-b border-white/15'
              }`}
            />

            {!pendingNoteMode ? (
              <div className="relative flex items-center gap-1.5">
                {HIGHLIGHT_COLORS.map((c) => (
                  <button
                    key={c}
                    type="button"
                    onClick={() => commitHighlight(c, 'highlight')}
                    className="tactile h-5 w-5 rounded-full ring-1 ring-white/25 hover:scale-115 transition-transform"
                    style={{ backgroundColor: c }}
                    title={lang === 'ko' ? '형광펜' : 'Highlight'}
                  />
                ))}
                <div className="mx-0.5 h-3.5 w-px bg-white/15" />
                <button
                  type="button"
                  onClick={() => commitHighlight('#60A5FA', 'underline')}
                  className="tactile rounded-full p-1.5 text-zinc-200 hover:bg-white/15 hover:text-white transition-colors"
                  title={lang === 'ko' ? '밑줄' : 'Underline'}
                >
                  <Underline className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => setPendingNoteMode(true)}
                  className="tactile inline-flex items-center gap-1 rounded-full px-2.5 py-1 text-[11px] font-medium text-zinc-100 hover:bg-white/15 transition-colors"
                >
                  <MessageSquarePlus className="h-3.5 w-3.5 text-amber-300" />
                  <span>{lang === 'ko' ? '메모' : 'Note'}</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    navigator.clipboard.writeText(selectionPopup.quote);
                    setCopiedToast(true);
                    setTimeout(() => {
                      window.getSelection()?.removeAllRanges();
                      setSelectionPopup(null);
                      setCopiedToast(false);
                    }, 420);
                  }}
                  className="tactile rounded-full p-1.5 text-zinc-200 hover:bg-white/15 hover:text-white transition-colors"
                  title={lang === 'ko' ? '복사' : 'Copy'}
                >
                  {copiedToast ? <Check className="h-3.5 w-3.5 text-emerald-400" /> : <Copy className="h-3.5 w-3.5" />}
                </button>
              </div>
            ) : (
              <div className="w-64 space-y-2.5 text-xs">
                <textarea
                  autoFocus
                  rows={2}
                  value={pendingNoteText}
                  onChange={(e) => setPendingNoteText(e.target.value)}
                  placeholder={lang === 'ko' ? '이 구절에 메모 남기기...' : 'Add a note to this highlight...'}
                  className="w-full resize-none rounded-xl border border-white/15 bg-white/10 p-2 text-xs text-white placeholder:text-zinc-400 focus:border-white/35 focus:outline-none"
                />
                <div className="flex justify-end gap-1.5">
                  <button
                    type="button"
                    onClick={() => setPendingNoteMode(false)}
                    className="tactile rounded-lg px-2.5 py-1 text-zinc-300 hover:bg-white/10"
                  >
                    {lang === 'ko' ? '취소' : 'Cancel'}
                  </button>
                  <button
                    type="button"
                    onClick={() => commitHighlight(HIGHLIGHT_COLORS[0], 'highlight', pendingNoteText)}
                    className="tactile rounded-lg bg-white px-3 py-1 font-semibold text-zinc-900 hover:bg-zinc-100"
                  >
                    {lang === 'ko' ? '저장' : 'Save'}
                  </button>
                </div>
              </div>
            )}
          </div>
        );
      })()}

      {/* 8. Edit Existing Highlight Popover */}
      {editingHighlight && (
        <div
          className="absolute left-1/2 top-4 z-30 w-68 -translate-x-1/2 rounded-xl border border-[var(--border-color)] bg-[var(--bg-surface)] p-3 shadow-2xl text-xs"
          onClick={(e) => e.stopPropagation()}
        >
          <p className="mb-2 line-clamp-2 italic text-[var(--text-secondary)] border-l-2 border-[var(--accent)] pl-2">
            &ldquo;{editingHighlight.quote}&rdquo;
          </p>
          <div className="flex items-center gap-1.5 mb-2">
            {HIGHLIGHT_COLORS.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => onUpdateHighlight(editingHighlight.id, { color: c })}
                className={`h-4 w-4 rounded-full border ${
                  editingHighlight.color === c ? 'ring-2 ring-[var(--text-primary)]' : 'border-black/15'
                }`}
                style={{ backgroundColor: c }}
              />
            ))}
          </div>
          <textarea
            rows={2}
            value={hlNoteDraft}
            onChange={(e) => setHlNoteDraft(e.target.value)}
            placeholder={lang === 'ko' ? '형광펜 메모...' : 'Highlight note...'}
            className="w-full resize-none rounded-lg border border-[var(--border-color)] bg-[var(--bg-page)] p-2 focus:outline-none"
          />
          <div className="mt-2 flex items-center justify-between">
            <button
              type="button"
              onClick={async () => {
                await onDeleteHighlight(editingHighlight.id);
                setEditingHighlightId(null);
              }}
              className="inline-flex items-center gap-1 text-red-500 hover:underline"
            >
              <Trash2 className="h-3 w-3" /> {lang === 'ko' ? '삭제' : 'Delete'}
            </button>
            <div className="flex gap-1.5">
              <button
                type="button"
                onClick={() => setEditingHighlightId(null)}
                className="px-2 py-1 text-[var(--text-muted)]"
              >
                {lang === 'ko' ? '닫기' : 'Close'}
              </button>
              <button
                type="button"
                onClick={async () => {
                  await onUpdateHighlight(editingHighlight.id, { note: hlNoteDraft });
                  setEditingHighlightId(null);
                }}
                className="rounded-lg bg-[var(--accent)] px-2.5 py-1 font-semibold text-white"
              >
                {lang === 'ko' ? '저장' : 'Save'}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
});
