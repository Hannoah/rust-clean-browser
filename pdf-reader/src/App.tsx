import React, { Suspense, lazy, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import * as pdfjsLib from '/build/pdf.mjs';
import {
  ArrowUpRight,
  Bookmark,
  ChevronLeft,
  ChevronRight,
  Circle,
  Eraser,
  FileText,
  Hand,
  Headphones,
  Highlighter,
  Lasso,
  List,
  Minus,
  MousePointer2,
  PenTool,
  Pointer,
  Redo2,
  Save,
  Search,
  Shapes,
  SlidersHorizontal,
  Square,
  StickyNote,
  Trash2,
  Type,
  Undo2,
} from 'lucide-react';
import { isStylusTouch, penInput } from './lib/penInput';
import type {
  BookmarkItem,
  HighlightItem,
  HighlightRect,
  NoteItem,
  PageCanvasItem,
  PdfAnnotationStore,
  PinItem,
  ShapeKind,
  SiteLang,
} from './types';
import {
  AnnotatedPdfPage,
  HIGHLIGHT_COLORS,
  INK_TOOLS,
  PEN_COLORS,
  type AnnotationTool,
  type ReaderTheme,
} from './components/AnnotatedPdfPage';
import { PageGridModal } from './components/PageGridModal';
import { PdfSettingsPopover, type PdfLayoutMode } from './components/PdfSettingsPopover';
import { KeyTips } from './components/KeyTips';
import { ShortcutsHelp } from './components/ShortcutsHelp';
import { AudiobookBar } from './components/AudiobookBar';
import { PdfLeftDrawer, type OutlineItem } from './components/PdfLeftDrawer';

const loadNotesPanel = () => import('./components/StudyNotesPanel');
const StudyNotesPanel = lazy(() => loadNotesPanel().then((m) => ({ default: m.StudyNotesPanel })));
import { useAudiobook } from './lib/audiobook';
import { BookText } from './lib/bookText';
import { isMarker, markerEntries, strokeKey } from './lib/markers';
import {
  fetchMeta,
  getInitialLang,
  getPdfFileUrl,
  getPdfToken,
  loadAnnotations,
  saveAnnotations,
  savePdfBytes,
} from './lib/localApi';
import { exportAnnotatedPdf } from './lib/pdfExport';

pdfjsLib.GlobalWorkerOptions.workerSrc = '/build/pdf.worker.mjs';

const EMPTY: never[] = [];
type StyledTool = 'pen' | 'highlighter' | 'shape';
type ToolStyle = { color: string; width: number };

const DEFAULT_TOOL_STYLES: Record<StyledTool, ToolStyle> = {
  pen: { color: PEN_COLORS[0], width: 2.5 },
  highlighter: { color: HIGHLIGHT_COLORS[0], width: 2.5 },
  shape: { color: PEN_COLORS[1], width: 2.5 },
};

function groupByPage<T extends { page_number: number }>(list: T[]): Record<number, T[]> {
  const map: Record<number, T[]> = {};
  for (const it of list) (map[it.page_number] ||= []).push(it);
  return map;
}

function LazyScrollPage({
  pageNumber,
  initialPage,
  width,
  defaultAspect,
  caption,
  onBecomeVisible,
  children,
}: {
  pageNumber: number;
  initialPage: number;
  width: number;
  defaultAspect: number;
  caption: string;
  onBecomeVisible: (p: number) => void;
  children: React.ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const aspectRef = useRef<number | null>(null);
  const [visible, setVisible] = useState(() => Math.abs(pageNumber - initialPage) <= 1);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const root = el.closest('[data-pdf-stage]');
    const renderObserver = new IntersectionObserver(
      (entries) => {
        const near = entries[entries.length - 1].isIntersecting;
        if (!near) {
          const page = el.querySelector<HTMLElement>('[data-page-surface]');
          if (page?.offsetWidth) aspectRef.current = page.offsetHeight / page.offsetWidth;
        }
        setVisible(near);
      },
      { root, rootMargin: '1400px 0px' }
    );
    const activeObserver = new IntersectionObserver(
      (entries) => {
        if (entries[entries.length - 1].isIntersecting) onBecomeVisible(pageNumber);
      },
      { root, rootMargin: '-50% 0px -50% 0px' }
    );
    renderObserver.observe(el);
    activeObserver.observe(el);
    return () => {
      renderObserver.disconnect();
      activeObserver.disconnect();
    };
  }, [pageNumber, onBecomeVisible]);

  const w = Math.round(width);
  return (
    <div ref={ref} data-pdf-page={pageNumber} className="flex flex-col items-center gap-1.5">
      {visible ? (
        children
      ) : (
        <div
          data-page-surface
          style={{ width: w, height: Math.round(w * (aspectRef.current ?? defaultAspect)) }}
          className="shrink-0 rounded-md bg-white/60 shadow-sm dark:bg-zinc-900/60"
        />
      )}
      <span className="font-mono-code text-[11px] text-[var(--text-muted)]">{caption}</span>
    </div>
  );
}

export function App() {
  const token = useMemo(() => getPdfToken(), []);
  const fileUrl = useMemo(() => getPdfFileUrl(), []);
  const lang: SiteLang = useMemo(() => getInitialLang(), []);
  const rootRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);

  const [fileName, setFileName] = useState('document.pdf');
  const [canOverwrite, setCanOverwrite] = useState(false);
  const [dirtyPdf, setDirtyPdf] = useState(false);
  const [savingPdf, setSavingPdf] = useState(false);

  const [bookmarks, setBookmarks] = useState<BookmarkItem[]>([]);
  const [notes, setNotes] = useState<NoteItem[]>([]);
  const [highlights, setHighlights] = useState<HighlightItem[]>([]);
  const [itemsByPage, setItemsByPage] = useState<Record<number, PageCanvasItem[]>>({});
  const [pins, setPins] = useState<PinItem[]>([]);

  const [undoStack, setUndoStack] = useState<Record<number, PageCanvasItem[][]>>({});
  const [redoStack, setRedoStack] = useState<Record<number, PageCanvasItem[][]>>({});

  const [pdf, setPdf] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [outline, setOutline] = useState<OutlineItem[]>([]);
  const [numPages, setNumPages] = useState(0);
  const [defaultAspect, setDefaultAspect] = useState(1.414);
  const [currentPage, setCurrentPage] = useState(1);
  const [scale, setScale] = useState(1.0);
  const [liveScale, setLiveScale] = useState(1.0);
  const [zoomOrigin, setZoomOrigin] = useState('center top');
  const [zoomToast, setZoomToast] = useState<number | null>(null);
  const scaleRef = useRef(1.0);
  const liveScaleRef = useRef(1.0);
  const targetScaleRef = useRef(1.0);
  const zoomRafRef = useRef<number | null>(null);
  const zoomWrapRef = useRef<HTMLDivElement>(null);
  const zoomPointRef = useRef<{ x: number; y: number } | null>(null);
  const pendingAnchorRef = useRef<{ el: HTMLElement; fx: number; fy: number; x: number; y: number } | null>(null);
  const zoomWheelAtRef = useRef(-Infinity);
  const shiftInertialScrollRef = useRef<(dx: number, dy: number) => void>(() => {});
  const zoomCommitTimerRef = useRef<number | null>(null);
  const zoomToastTimerRef = useRef<number | null>(null);
  const [spacePressed, setSpacePressed] = useState(false);
  const [isPanning, setIsPanning] = useState(false);
  const panRef = useRef<{ startX: number; startY: number; scrollLeft: number; scrollTop: number } | null>(null);
  const [stageSize, setStageSize] = useState({
    w: typeof window !== 'undefined' ? window.innerWidth : 1200,
    h: typeof window !== 'undefined' ? window.innerHeight - 100 : 720,
  });

  const [layoutMode, setLayoutMode] = useState<PdfLayoutMode>(() => {
    try {
      const saved = localStorage.getItem('rcb-pdf-layout-mode');
      if (saved === 'scroll' || saved === 'single' || saved === 'spread') return saved;
    } catch {}
    return 'scroll';
  });

  const [readerTheme, setReaderTheme] = useState<ReaderTheme>(() => {
    try {
      const saved = localStorage.getItem('rcb-pdf-reader-theme');
      if (saved === 'light' || saved === 'sepia' || saved === 'dark') return saved;
    } catch {}
    return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  });

  useEffect(() => {
    document.documentElement.classList.toggle('dark', readerTheme === 'dark');
    document.documentElement.classList.toggle('sepia', readerTheme === 'sepia');
  }, [readerTheme]);

  const handleChangeReaderTheme = useCallback((next: ReaderTheme) => {
    setReaderTheme(next);
    try {
      localStorage.setItem('rcb-pdf-reader-theme', next);
    } catch {}
  }, []);

  const [annotateMode, setAnnotateMode] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [leftOpen, setLeftOpen] = useState(false);
  const [leftTab, setLeftTab] = useState<'outline' | 'thumbs' | 'highlights' | 'bookmarks'>('outline');
  const [rightOpen, setRightOpen] = useState(false);
  const [gridOpen, setGridOpen] = useState(false);

  const [activeTool, setActiveTool] = useState<AnnotationTool>('select');
  const [toolStyles, setToolStyles] = useState<Record<StyledTool, ToolStyle>>(() => {
    try {
      return { ...DEFAULT_TOOL_STYLES, ...JSON.parse(localStorage.getItem('rcb-pdf-tool-styles') || '{}') };
    } catch {
      return DEFAULT_TOOL_STYLES;
    }
  });
  const [eraserRadius, setEraserRadius] = useState(12);
  const styledTool: StyledTool = activeTool === 'highlighter' || activeTool === 'shape' ? activeTool : 'pen';
  const { color: activeColor, width: strokeWidth } = toolStyles[styledTool];
  const setToolStyle = (patch: Partial<ToolStyle>) => {
    const next = { ...toolStyles, [styledTool]: { ...toolStyles[styledTool], ...patch } };
    setToolStyles(next);
    try {
      localStorage.setItem('rcb-pdf-tool-styles', JSON.stringify(next));
    } catch {}
  };
  const [shapeType, setShapeType] = useState<ShapeKind>('arrow');
  const [straightHighlight, setStraightHighlight] = useState(true);

  const [fingerDraw, setFingerDraw] = useState<boolean>(() => {
    try {
      return localStorage.getItem('rcb-pdf-finger-draw') === '1';
    } catch {
      return false;
    }
  });
  const [gestureToast, setGestureToast] = useState<string | null>(null);
  const gestureToastTimerRef = useRef<number | null>(null);
  const showGestureToast = useCallback((text: string, ms = 1400) => {
    setGestureToast(text);
    if (gestureToastTimerRef.current !== null) clearTimeout(gestureToastTimerRef.current);
    gestureToastTimerRef.current = window.setTimeout(() => setGestureToast(null), ms);
  }, []);
  const fingerHintShownRef = useRef(false);
  const horizontalPanAtRef = useRef(0);
  const touchPinchRef = useRef(false);
  const inkInputRef = useRef({ inkTool: false, fingerDraw: false });
  const twoFingerTapRef = useRef<() => void>(() => {});
  const fingerScrollHintRef = useRef<() => void>(() => {});

  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [searchMatches, setSearchMatches] = useState<number[]>([]);
  const [searchIdx, setSearchIdx] = useState(0);
  const [searchDone, setSearchDone] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [turnDir, setTurnDir] = useState<'next' | 'prev' | 'none'>('none');
  const [pageInputOpen, setPageInputOpen] = useState(false);
  const [pageInputVal, setPageInputVal] = useState('');
  const [helpOpen, setHelpOpen] = useState(false);

  const touchStartRef = useRef<{ x: number; y: number; time: number } | null>(null);
  const lastTapRef = useRef<{ time: number; x: number; y: number } | null>(null);
  const singleTapTimerRef = useRef<number | null>(null);
  const lastPinchEndRef = useRef(0);
  const [mobileChromeHidden, setMobileChromeHidden] = useState(false);

  const suppressScrollObserverUntilRef = useRef(0);
  const pendingScrollPageRef = useRef<number | null>(null);
  const lastEditedPageRef = useRef<number | null>(null);
  const layoutModeRef = useRef<PdfLayoutMode>(layoutMode);
  const stepSpreadRef = useRef<(dir: -1 | 1) => void>(() => {});
  const stopInertialScrollRef = useRef<() => void>(() => {});
  const scrollToTargetPageRef = useRef<(pageNum: number, smooth?: boolean) => void>(() => {});
  const tocRealignTimerRef = useRef<number | null>(null);
  const latestPageRef = useRef(1);
  const loadedAnnRef = useRef(false);
  const storeRef = useRef<PdfAnnotationStore>({
    lastPage: 1,
    bookmarks: [],
    notes: [],
    highlights: [],
    itemsByPage: {},
    pins: [],
  });
  const annSaveTimerRef = useRef<number | null>(null);

  useEffect(() => { layoutModeRef.current = layoutMode; }, [layoutMode]);
  useEffect(() => { latestPageRef.current = currentPage; }, [currentPage]);
  useEffect(() => { if (!annotateMode) setActiveTool('select'); }, [annotateMode]);
  useEffect(() => { scaleRef.current = scale; }, [scale]);

  useLayoutEffect(() => {
    storeRef.current = { lastPage: currentPage, bookmarks, notes, highlights, itemsByPage, pins };
  }, [currentPage, bookmarks, notes, highlights, itemsByPage, pins]);

  const scheduleAnnSave = useCallback(() => {
    if (!loadedAnnRef.current || !token) return;
    if (annSaveTimerRef.current !== null) clearTimeout(annSaveTimerRef.current);
    annSaveTimerRef.current = window.setTimeout(() => {
      void saveAnnotations(token, storeRef.current, false);
    }, 450);
  }, [token]);

  useEffect(() => {
    scheduleAnnSave();
  }, [currentPage, bookmarks, notes, highlights, itemsByPage, pins, scheduleAnnSave]);

  useEffect(() => {
    const flush = () => {
      if (!loadedAnnRef.current || !token) return;
      if (annSaveTimerRef.current !== null) clearTimeout(annSaveTimerRef.current);
      void saveAnnotations(token, storeRef.current, true);
    };
    const onVisibility = () => {
      if (document.visibilityState === 'hidden') flush();
    };
    window.addEventListener('pagehide', flush);
    window.addEventListener('beforeunload', flush);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      flush();
      window.removeEventListener('pagehide', flush);
      window.removeEventListener('beforeunload', flush);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [token]);

  const holdSpot = useCallback((x: number, y: number) => {
    let nearest: { el: HTMLElement; rect: DOMRect; dist: number } | null = null;
    for (const page of stageRef.current?.querySelectorAll<HTMLElement>('[data-page-surface]') ?? []) {
      const rect = page.getBoundingClientRect();
      const dist = Math.max(rect.top - y, 0, y - rect.bottom) + Math.max(rect.left - x, 0, x - rect.right);
      if (!nearest || dist < nearest.dist) nearest = { el: page, rect, dist };
      if (dist === 0) break;
    }
    if (!nearest) return;
    const { el, rect } = nearest;
    pendingAnchorRef.current = { el, fx: (x - rect.left) / rect.width, fy: (y - rect.top) / rect.height, x, y };
  }, []);

  const commitScale = useCallback((nextScale: number, x: number, y: number) => {
    suppressScrollObserverUntilRef.current = performance.now() + 500;
    if (nextScale !== scaleRef.current) holdSpot(x, y);
    scaleRef.current = nextScale;
    liveScaleRef.current = nextScale;
    targetScaleRef.current = nextScale;
    setScale(nextScale);
    setLiveScale(nextScale);
  }, [holdSpot]);

  useLayoutEffect(() => {
    const anchor = pendingAnchorRef.current;
    const el = stageRef.current;
    pendingAnchorRef.current = null;
    if (!anchor || !el || !anchor.el.isConnected) return;
    const rect = anchor.el.getBoundingClientRect();
    const { scrollLeft, scrollTop } = el;
    el.scrollLeft += rect.left + anchor.fx * rect.width - anchor.x;
    el.scrollTop += rect.top + anchor.fy * rect.height - anchor.y;
    shiftInertialScrollRef.current(el.scrollLeft - scrollLeft, el.scrollTop - scrollTop);
  }, [scale, stageSize]);

  const beginZoomAt = useCallback((x: number, y: number) => {
    if (Math.abs(liveScaleRef.current - scaleRef.current) > 0.0005) {
      flushSync(() => commitScale(liveScaleRef.current, x, y));
    }
    zoomPointRef.current = { x, y };
    const rect = zoomWrapRef.current?.getBoundingClientRect();
    if (rect) setZoomOrigin(`${Math.round(x - rect.left)}px ${Math.round(y - rect.top)}px`);
  }, [commitScale]);

  const snap5 = useCallback((v: number) => Math.min(3.0, Math.max(0.5, Number((Math.round(v * 20) / 20).toFixed(2)))), []);

  const animateZoomTo = useCallback((nextRaw: number, commitDelayMs = 160, at?: { x: number; y: number }) => {
    const target = snap5(nextRaw);
    stopInertialScrollRef.current();
    if (tocRealignTimerRef.current !== null) clearTimeout(tocRealignTimerRef.current);
    targetScaleRef.current = target;
    setZoomToast(Math.round(target * 100));
    if (zoomToastTimerRef.current !== null) clearTimeout(zoomToastTimerRef.current);
    zoomToastTimerRef.current = window.setTimeout(() => setZoomToast(null), 900);
    if (zoomCommitTimerRef.current !== null) clearTimeout(zoomCommitTimerRef.current);

    if (zoomRafRef.current === null) {
      const stage = stageRef.current?.getBoundingClientRect();
      const point = at ?? (stage && { x: stage.left + stage.width / 2, y: stage.top + stage.height / 2 });
      if (point && Math.abs(liveScaleRef.current - scaleRef.current) < 0.0005) beginZoomAt(point.x, point.y);
      let lastTime = performance.now();
      const step = (now: number) => {
        const dt = Math.min(50, Math.max(1, now - lastTime));
        lastTime = now;
        const alpha = 1 - Math.pow(0.0004, dt / 1000);
        const diff = targetScaleRef.current - liveScaleRef.current;
        if (Math.abs(diff) < 0.0012) {
          liveScaleRef.current = targetScaleRef.current;
          setLiveScale(targetScaleRef.current);
          zoomRafRef.current = null;
          zoomCommitTimerRef.current = window.setTimeout(() => {
            const pt = zoomPointRef.current ?? { x: window.innerWidth / 2, y: window.innerHeight / 2 };
            commitScale(targetScaleRef.current, pt.x, pt.y);
          }, commitDelayMs);
          return;
        }
        liveScaleRef.current += diff * alpha;
        setLiveScale(liveScaleRef.current);
        zoomRafRef.current = requestAnimationFrame(step);
      };
      zoomRafRef.current = requestAnimationFrame(step);
    }
  }, [snap5, commitScale, beginZoomAt]);

  useEffect(() => () => {
    if (zoomRafRef.current !== null) cancelAnimationFrame(zoomRafRef.current);
  }, []);

  const applyScale = useCallback((nextOrUpdater: number | ((prev: number) => number)) => {
    const raw = typeof nextOrUpdater === 'function' ? nextOrUpdater(targetScaleRef.current) : nextOrUpdater;
    animateZoomTo(raw, 140);
  }, [animateZoomTo]);

  // Ctrl/Cmd + Wheel & trackpad pinch zoom
  useEffect(() => {
    const handledWheel = new WeakSet<WheelEvent>();
    let wheelZoomAccum = 0;
    let lastWheelZoomAt = 0;

    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      e.stopPropagation();
      if (handledWheel.has(e)) return;
      handledWheel.add(e);
      zoomWheelAtRef.current = performance.now();

      const normDeltaY = e.deltaMode === 1 ? e.deltaY * 32 : e.deltaMode === 2 ? e.deltaY * 240 : e.deltaY;
      if (normDeltaY === 0) return;

      if (Math.abs(normDeltaY) >= 40) {
        wheelZoomAccum = 0;
        animateZoomTo(targetScaleRef.current + (normDeltaY < 0 ? 0.05 : -0.05), 180, { x: e.clientX, y: e.clientY });
      } else {
        const now = performance.now();
        if (now - lastWheelZoomAt > 220 || (wheelZoomAccum !== 0 && Math.sign(wheelZoomAccum) !== Math.sign(normDeltaY))) {
          wheelZoomAccum = 0;
        }
        lastWheelZoomAt = now;
        wheelZoomAccum += normDeltaY;
        while (Math.abs(wheelZoomAccum) >= 24) {
          animateZoomTo(targetScaleRef.current + (wheelZoomAccum < 0 ? 0.05 : -0.05), 180, { x: e.clientX, y: e.clientY });
          wheelZoomAccum -= Math.sign(wheelZoomAccum) * 24;
        }
      }
    };

    let gestureStartScale = targetScaleRef.current;
    const onGestureStart = (e: Event) => {
      e.preventDefault();
      gestureStartScale = targetScaleRef.current;
    };
    const onGestureChange = (e: any) => {
      e.preventDefault();
      if (touchPinchRef.current) return;
      animateZoomTo(gestureStartScale * (e.scale || 1), 180);
    };
    const onGestureEnd = (e: Event) => {
      e.preventDefault();
    };

    window.addEventListener('wheel', onWheel, { passive: false, capture: true });
    document.addEventListener('wheel', onWheel, { passive: false, capture: true });
    window.addEventListener('gesturestart', onGestureStart, { passive: false, capture: true });
    window.addEventListener('gesturechange', onGestureChange, { passive: false, capture: true });
    window.addEventListener('gestureend', onGestureEnd, { passive: false, capture: true });
    return () => {
      window.removeEventListener('wheel', onWheel, { capture: true });
      document.removeEventListener('wheel', onWheel, { capture: true });
      window.removeEventListener('gesturestart', onGestureStart, { capture: true });
      window.removeEventListener('gesturechange', onGestureChange, { capture: true });
      window.removeEventListener('gestureend', onGestureEnd, { capture: true });
      if (zoomCommitTimerRef.current !== null) clearTimeout(zoomCommitTimerRef.current);
      if (zoomToastTimerRef.current !== null) clearTimeout(zoomToastTimerRef.current);
    };
  }, [animateZoomTo]);

  // Touch gestures on the stage (pinch-zoom, two-finger pan, two-finger tap undo, palm rejection, inertial fling).
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;

    type Point = { x: number; y: number };
    let pan: { mode: 'pending' | 'free' | 'vertical' | 'native'; driven: boolean; start: Point; last: Point } | null = null;
    const palms = new Set<number>();
    const fingersOf = (e: TouchEvent) => Array.from(e.touches).filter((t) => !palms.has(t.identifier));
    let duo: { startDist: number; startScale: number; zooming: boolean; startedAt: number; travel: number; last: Point } | null = null;
    let samples: { t: number; x: number; y: number }[] = [];
    let flingRaf: number | null = null;

    const stopFling = () => {
      if (flingRaf !== null) cancelAnimationFrame(flingRaf);
      flingRaf = null;
    };
    const track = (p: Point) => {
      const t = performance.now();
      samples = [...samples.filter((s) => t - s.t < 100), { t, ...p }];
    };
    const scrollByDrag = (from: Point, to: Point) => {
      el.scrollLeft -= to.x - from.x;
      el.scrollTop -= to.y - from.y;
    };
    const fling = () => {
      const first = samples[0];
      const last = samples[samples.length - 1];
      samples = [];
      if (!first || !last || last.t - first.t < 8 || performance.now() - last.t > 60) return;
      let vx = (last.x - first.x) / (last.t - first.t);
      let vy = (last.y - first.y) / (last.t - first.t);
      let left = el.scrollLeft;
      let top = el.scrollTop;
      let prev = performance.now();
      const step = (now: number) => {
        const dt = Math.min(40, Math.max(1, now - prev));
        prev = now;
        left -= vx * dt;
        top -= vy * dt;
        el.scrollLeft = left;
        el.scrollTop = top;
        const decay = Math.pow(0.997, dt);
        vx *= decay;
        vy *= decay;
        flingRaf = Math.hypot(vx, vy) > 0.03 ? requestAnimationFrame(step) : null;
      };
      flingRaf = requestAnimationFrame(step);
    };

    const getDist = (t: Touch[]) => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
    const getMid = (t: Touch[]): Point => ({ x: (t[0].clientX + t[1].clientX) / 2, y: (t[0].clientY + t[1].clientY) / 2 });

    const onTouchStart = (e: TouchEvent) => {
      stopFling();
      const { inkTool, fingerDraw: fingerInk } = inkInputRef.current;
      if (inkTool && (penInput.down || Array.from(e.touches).some(isStylusTouch))) {
        for (const t of Array.from(e.touches)) palms.add(t.identifier);
        if (e.cancelable) e.preventDefault();
        pan = null;
        return;
      }
      const fingers = fingersOf(e);
      if (fingers.length === 0) return;
      if (fingers.length === 2) {
        if (e.cancelable) e.preventDefault();
        penInput.cancelFingerInk?.();
        if (zoomRafRef.current !== null) { cancelAnimationFrame(zoomRafRef.current); zoomRafRef.current = null; }
        if (zoomCommitTimerRef.current !== null) clearTimeout(zoomCommitTimerRef.current);
        stopInertialScrollRef.current();
        pan = null;
        samples = [];
        touchPinchRef.current = true;
        const mid = getMid(fingers);
        beginZoomAt(mid.x, mid.y);
        duo = { startDist: getDist(fingers), startScale: liveScaleRef.current, zooming: false, startedAt: performance.now(), travel: 0, last: mid };
        return;
      }
      if (fingers.length > 2) {
        if (e.cancelable) e.preventDefault();
        if (duo) duo.travel = Infinity;
        return;
      }
      const onInk = (e.target as Element).closest?.('.pdf-ink-mode');
      if (inkTool && fingerInk && onInk) { pan = null; return; }
      const p = { x: fingers[0].clientX, y: fingers[0].clientY };
      samples = [];
      const surface = (e.target as Element).closest?.<HTMLElement>('.pdf-ink-mode > svg, .pdf-text-layer');
      pan = { mode: 'pending', driven: surface?.style.touchAction === 'none', start: p, last: p };
    };

    const onTouchMove = (e: TouchEvent) => {
      if (penInput.down && inkInputRef.current.inkTool) {
        for (const t of Array.from(e.touches)) palms.add(t.identifier);
        pan = null;
        if (e.cancelable) e.preventDefault();
        return;
      }
      const fingers = fingersOf(e);
      if (duo && fingers.length === 2) {
        const blocked = e.cancelable;
        if (blocked) e.preventDefault();
        const mid = getMid(fingers);
        duo.travel += Math.hypot(mid.x - duo.last.x, mid.y - duo.last.y);
        const dist = getDist(fingers);
        if (!duo.zooming && Math.abs(dist / duo.startDist - 1) > 0.07 && Math.abs(dist - duo.startDist) > 14) {
          duo.zooming = true;
          duo.startDist = dist;
        }
        if (blocked) { scrollByDrag(duo.last, mid); track(mid); }
        duo.last = mid;
        zoomPointRef.current = mid;
        if (duo.zooming) {
          const next = Math.min(3.0, Math.max(0.5, Number(((duo.startScale * dist) / duo.startDist).toFixed(3))));
          liveScaleRef.current = next;
          targetScaleRef.current = next;
          setLiveScale(next);
          setZoomToast(Math.round(next * 100));
        }
        return;
      }
      if (!pan || pan.mode === 'native' || fingers.length !== 1) return;
      const p = { x: fingers[0].clientX, y: fingers[0].clientY };
      if (pan.mode === 'pending') {
        const dx = Math.abs(p.x - pan.start.x);
        const dy = Math.abs(p.y - pan.start.y);
        if (Math.hypot(dx, dy) < 8) return;
        if (inkInputRef.current.inkTool) fingerScrollHintRef.current();
        const canPanSideways = el.scrollWidth > el.clientWidth + 1;
        const selecting = !(window.getSelection()?.isCollapsed ?? true);
        if (selecting || !e.cancelable) pan.mode = 'native';
        else if (dx > dy && canPanSideways) pan.mode = 'free';
        else pan.mode = pan.driven && dy >= dx ? 'vertical' : 'native';
        if (pan.mode === 'native') return;
      }
      if (e.cancelable) e.preventDefault();
      const to = pan.mode === 'vertical' ? { x: pan.start.x, y: p.y } : p;
      scrollByDrag(pan.mode === 'vertical' ? { x: to.x, y: pan.last.y } : pan.last, to);
      track(to);
      pan.last = p;
      if (pan.mode === 'free') horizontalPanAtRef.current = performance.now();
    };

    const onTouchEnd = (e: TouchEvent) => {
      for (const t of Array.from(e.changedTouches)) palms.delete(t.identifier);
      const fingers = fingersOf(e);
      if (duo && fingers.length < 2) {
        const done = duo;
        duo = null;
        touchPinchRef.current = false;
        lastPinchEndRef.current = performance.now();
        if (done.zooming) {
          const live = liveScaleRef.current;
          const committed = Math.abs(live - 1) < 0.03 ? 1 : Number(live.toFixed(2));
          setZoomToast(Math.round(committed * 100));
          if (zoomToastTimerRef.current !== null) clearTimeout(zoomToastTimerRef.current);
          zoomToastTimerRef.current = window.setTimeout(() => setZoomToast(null), 900);
          commitScale(committed, done.last.x, done.last.y);
        } else if (e.type === 'touchend' && performance.now() - done.startedAt < 260 && done.travel < 10) {
          twoFingerTapRef.current();
        } else {
          fling();
        }
        return;
      }
      if (pan && fingers.length === 0) {
        if (pan.mode !== 'native' && pan.mode !== 'pending' && e.type === 'touchend') fling();
        pan = null;
      }
    };

    el.addEventListener('touchstart', onTouchStart, { passive: false });
    el.addEventListener('touchmove', onTouchMove, { passive: false });
    el.addEventListener('touchend', onTouchEnd, { passive: true });
    el.addEventListener('touchcancel', onTouchEnd, { passive: true });
    el.addEventListener('wheel', stopFling, { passive: true });
    return () => {
      stopFling();
      touchPinchRef.current = false;
      el.removeEventListener('touchstart', onTouchStart);
      el.removeEventListener('touchmove', onTouchMove);
      el.removeEventListener('touchend', onTouchEnd);
      el.removeEventListener('touchcancel', onTouchEnd);
      el.removeEventListener('wheel', stopFling);
    };
  }, [loading, beginZoomAt, commitScale]);

  // Smooth inertial wheel scroll
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    let rafId: number | null = null;
    let targetTop = el.scrollTop;
    let targetLeft = el.scrollLeft;
    let atTop = targetTop;
    let atLeft = targetLeft;
    let lastTime = 0;
    let wheelTurnAccum = 0;
    let lastWheelInputAt = 0;
    let lastWheelTurnAt = 0;

    const stopScroll = () => {
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
    };

    const tick = (now: number) => {
      const dt = Math.min(50, Math.max(1, now - lastTime));
      lastTime = now;
      const alpha = 1 - Math.pow(0.0008, dt / 1000);
      atTop += (targetTop - atTop) * alpha;
      atLeft += (targetLeft - atLeft) * alpha;
      const arrived = Math.abs(targetTop - atTop) < 0.5 && Math.abs(targetLeft - atLeft) < 0.5;
      el.scrollTop = arrived ? targetTop : atTop;
      el.scrollLeft = arrived ? targetLeft : atLeft;
      rafId = arrived ? null : requestAnimationFrame(tick);
    };

    const onStageWheel = (e: WheelEvent) => {
      if (e.ctrlKey || e.metaKey) { e.preventDefault(); return; }
      if (performance.now() - zoomWheelAtRef.current < 200) { e.preventDefault(); return; }
      const maxTop = Math.max(0, el.scrollHeight - el.clientHeight);
      const maxLeft = Math.max(0, el.scrollWidth - el.clientWidth);
      const mult = e.deltaMode === 1 ? 28 : e.deltaMode === 2 ? el.clientHeight * 0.85 : 1;
      const dy = e.deltaY * mult;
      const dx = e.deltaX * mult;

      if (layoutModeRef.current !== 'scroll' && Math.abs(dy) >= Math.abs(dx) && Math.abs(dy) > 0) {
        const atBoundary = maxTop <= 2 || (dy > 0 && el.scrollTop >= maxTop - 2) || (dy < 0 && el.scrollTop <= 2);
        if (atBoundary) {
          e.preventDefault();
          const now = performance.now();
          if (now - lastWheelInputAt > 250 || (wheelTurnAccum !== 0 && Math.sign(wheelTurnAccum) !== Math.sign(dy))) {
            wheelTurnAccum = 0;
          }
          lastWheelInputAt = now;
          wheelTurnAccum += dy;
          if (Math.abs(wheelTurnAccum) >= 55 && now - lastWheelTurnAt >= 320) {
            const dir = wheelTurnAccum > 0 ? 1 : -1;
            wheelTurnAccum = 0;
            lastWheelTurnAt = now;
            stopScroll();
            el.scrollTop = 0;
            stepSpreadRef.current(dir);
          }
          return;
        }
      }

      if (maxTop <= 2 && maxLeft <= 2) return;
      e.preventDefault();
      if (rafId === null) {
        targetTop = atTop = el.scrollTop;
        targetLeft = atLeft = el.scrollLeft;
      }
      targetTop = Math.min(maxTop, Math.max(0, targetTop + dy));
      targetLeft = Math.min(maxLeft, Math.max(0, targetLeft + dx));
      if (rafId === null) {
        lastTime = performance.now();
        rafId = requestAnimationFrame(tick);
      }
    };

    const onManualStop = () => {
      stopScroll();
      if (tocRealignTimerRef.current !== null) clearTimeout(tocRealignTimerRef.current);
      suppressScrollObserverUntilRef.current = 0;
    };

    stopInertialScrollRef.current = stopScroll;
    shiftInertialScrollRef.current = (dx, dy) => {
      atLeft += dx; targetLeft += dx; atTop += dy; targetTop += dy;
    };

    el.addEventListener('wheel', onStageWheel, { passive: false });
    el.addEventListener('pointerdown', onManualStop, { passive: true });
    return () => {
      stopInertialScrollRef.current = () => {};
      shiftInertialScrollRef.current = () => {};
      el.removeEventListener('wheel', onStageWheel);
      el.removeEventListener('pointerdown', onManualStop);
      stopScroll();
    };
  }, [loading]);

  // Debounced ResizeObserver
  useEffect(() => {
    let timer: number | null = null;
    const updateSize = () => {
      if (timer !== null) clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!stageRef.current) return;
        const view = stageRef.current.getBoundingClientRect();
        if (layoutModeRef.current === 'scroll') holdSpot(view.left + view.width / 2, view.top + view.height / 2);
        setStageSize({ w: stageRef.current.clientWidth, h: stageRef.current.clientHeight });
      }, 100);
    };
    if (stageRef.current) {
      setStageSize({ w: stageRef.current.clientWidth, h: stageRef.current.clientHeight });
    }
    const ro = new ResizeObserver(updateSize);
    if (stageRef.current) ro.observe(stageRef.current);
    return () => {
      if (timer !== null) clearTimeout(timer);
      ro.disconnect();
    };
  }, [loading, holdSpot]);

  // Load PDF metadata, local saved annotations, and PDF document
  useEffect(() => {
    if (!fileUrl) {
      setError(lang === 'ko' ? 'PDF 파일 주소가 없습니다.' : 'Missing PDF file URL.');
      setLoading(false);
      return;
    }
    let cancelled = false;
    let loadingTask: any = null;
    let loadedDoc: pdfjsLib.PDFDocumentProxy | null = null;
    setLoading(true);
    setError('');
    setPdf(null);
    setOutline([]);
    setUndoStack({});
    setRedoStack({});
    loadedAnnRef.current = false;

    (async () => {
      try {
        const [meta, ann] = await Promise.all([fetchMeta(token), loadAnnotations(token)]);
        if (cancelled) return;
        setFileName(meta.fileName);
        setCanOverwrite(meta.canOverwrite);
        document.title = meta.fileName;

        setBookmarks(ann.bookmarks);
        setNotes(ann.notes);
        setHighlights(ann.highlights);
        setItemsByPage(ann.itemsByPage);
        setPins(ann.pins);
        const startPage = Math.max(1, ann.lastPage || 1);
        setCurrentPage(startPage);
        latestPageRef.current = startPage;
        loadedAnnRef.current = true;

        if (layoutModeRef.current === 'scroll' && startPage > 1) {
          suppressScrollObserverUntilRef.current = performance.now() + 800;
          pendingScrollPageRef.current = startPage;
        }

        loadingTask = pdfjsLib.getDocument({
          url: fileUrl,
          cMapUrl: '/web/cmaps/',
          cMapPacked: true,
          iccUrl: '/web/iccs/',
          wasmUrl: '/web/wasm/',
          enableXfa: false,
          isEvalSupported: false,
        });
        const pdfDoc = await loadingTask.promise;
        loadedDoc = pdfDoc;
        if (cancelled) {
          pdfDoc.destroy().catch(() => {});
          return;
        }

        const firstPage = await pdfDoc.getPage(1).catch(() => null);
        if (cancelled) return;
        if (firstPage) {
          const vp = firstPage.getViewport({ scale: 1 });
          setDefaultAspect(vp.height / vp.width);
        }

        setPdf(pdfDoc);
        setNumPages(pdfDoc.numPages);
        if (startPage > pdfDoc.numPages) {
          pendingScrollPageRef.current = null;
          setCurrentPage(1);
        }

        const rawOutline = await pdfDoc.getOutline().catch(() => null);
        if (!cancelled && rawOutline && rawOutline.length > 0) {
          setOutline(rawOutline as OutlineItem[]);
        } else if (!cancelled) {
          setLeftTab('thumbs');
        }
      } catch (err: any) {
        if (!cancelled) setError(err?.message || (lang === 'ko' ? 'PDF를 열 수 없습니다.' : 'Failed to load PDF'));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();

    return () => {
      cancelled = true;
      try { loadingTask?.destroy(); } catch {}
      try { loadedDoc?.destroy(); } catch {}
    };
  }, [fileUrl, token, lang]);

  const handleSavePdf = useCallback(async (mode: 'overwrite' | 'saveas') => {
    if (!pdf || savingPdf) return;
    setSavingPdf(true);
    try {
      const sourceBytes = await pdf.getData();
      const outBytes = await exportAnnotatedPdf(
        sourceBytes,
        storeRef.current.highlights,
        storeRef.current.itemsByPage,
        storeRef.current.pins
      );
      const res = await savePdfBytes(token, outBytes, mode);
      if (res.status === 'saved') {
        if (res.fileName) {
          setFileName(res.fileName);
          document.title = res.fileName;
        }
        if (typeof res.canOverwrite === 'boolean') setCanOverwrite(res.canOverwrite);
        setDirtyPdf(false);
        showGestureToast(lang === 'ko' ? `저장됨: ${res.fileName || fileName}` : `Saved: ${res.fileName || fileName}`, 2000);
      } else if (res.status === 'error') {
        showGestureToast(lang === 'ko' ? `저장 실패: ${res.message || ''}` : `Save failed: ${res.message || ''}`, 2600);
      }
    } catch (e: any) {
      showGestureToast(lang === 'ko' ? `저장 실패: ${e?.message || ''}` : `Save failed: ${e?.message || ''}`, 2600);
    } finally {
      setSavingPdf(false);
    }
  }, [pdf, savingPdf, token, fileName, lang, showGestureToast]);

  const handleChangeLayout = useCallback((nextMode: PdfLayoutMode) => {
    try { localStorage.setItem('rcb-pdf-layout-mode', nextMode); } catch {}
    if (nextMode === 'scroll') {
      suppressScrollObserverUntilRef.current = performance.now() + 600;
      pendingScrollPageRef.current = currentPage;
    } else if (stageRef.current) {
      stageRef.current.scrollTop = 0;
      stageRef.current.scrollLeft = 0;
    }
    setLayoutMode(nextMode);
  }, [currentPage]);

  const handleScrollPageVisible = useCallback((p: number) => {
    if (performance.now() < suppressScrollObserverUntilRef.current) return;
    setCurrentPage(p);
  }, []);

  const scrollToTargetPage = useCallback((pageNum: number, smooth = false) => {
    const stage = stageRef.current;
    if (!stage) return;
    const el = stage.querySelector(`[data-pdf-page="${pageNum}"]`) as HTMLElement | null;
    if (!el) return;
    const stageRect = stage.getBoundingClientRect();
    const elRect = el.getBoundingClientRect();
    const targetTop = stage.scrollTop + (elRect.top - stageRect.top) - 12;
    stage.scrollTo({ top: Math.max(0, targetTop), behavior: smooth ? 'smooth' : 'auto' });
  }, []);

  useEffect(() => { scrollToTargetPageRef.current = scrollToTargetPage; }, [scrollToTargetPage]);

  useEffect(() => {
    if (loading || layoutMode !== 'scroll' || !pendingScrollPageRef.current || numPages === 0) return;
    const target = pendingScrollPageRef.current;
    pendingScrollPageRef.current = null;
    suppressScrollObserverUntilRef.current = performance.now() + 800;
    latestPageRef.current = target;
    setCurrentPage(target);
    requestAnimationFrame(() => scrollToTargetPage(target, false));
  }, [loading, layoutMode, numPages, scrollToTargetPage]);

  const goToPage = useCallback((p: number) => {
    const clamped = Math.max(1, Math.min(numPages || 1, p));
    const jumpDist = Math.abs(clamped - latestPageRef.current);
    stopInertialScrollRef.current();
    if (tocRealignTimerRef.current !== null) clearTimeout(tocRealignTimerRef.current);
    latestPageRef.current = clamped;
    setCurrentPage(clamped);
    if (layoutMode === 'scroll') {
      suppressScrollObserverUntilRef.current = performance.now() + 1200;
      requestAnimationFrame(() => scrollToTargetPage(clamped, jumpDist <= 4));
      tocRealignTimerRef.current = window.setTimeout(() => {
        if (latestPageRef.current === clamped && performance.now() < suppressScrollObserverUntilRef.current) {
          scrollToTargetPage(clamped, false);
        }
      }, 260);
    }
  }, [numPages, layoutMode, scrollToTargetPage]);

  const audiobook = useAudiobook(pdf, fileName);
  const spokenRects = audiobook.state.rects;
  const spokenByPage = useMemo(() => {
    const byPage: Record<number, HighlightRect[]> = {};
    for (const rect of spokenRects) (byPage[rect.page] ??= []).push(rect);
    return byPage;
  }, [spokenRects]);

  const spokenBox = useCallback((rect: { page: number; y: number; h: number } | undefined) => {
    const surface = rect && stageRef.current?.querySelector(`[data-pdf-page="${rect.page}"] [data-page-surface]`);
    if (!rect || !surface) return null;
    const box = surface.getBoundingClientRect();
    return { top: box.top + rect.y * box.height, bottom: box.top + (rect.y + rect.h) * box.height };
  }, []);

  const lastSpokenRef = useRef<typeof spokenRects>([]);
  useEffect(() => {
    const before = lastSpokenRef.current;
    lastSpokenRef.current = spokenRects;
    const stage = stageRef.current;
    if (!stage || !spokenRects.length) return;
    const next = spokenRects[0];
    if (layoutMode !== 'scroll') {
      const shown = (p: number) =>
        p === latestPageRef.current || (layoutMode === 'spread' && Math.floor(p / 2) === Math.floor(latestPageRef.current / 2));
      if (!shown(next.page) && (!before.length || shown(before[0].page))) goToPage(next.page);
      return;
    }
    const view = stage.getBoundingClientRect();
    const old = spokenBox(before[0]);
    if (before.length && (!old || old.bottom < view.top || old.top > view.bottom)) return;
    const now = spokenBox(next);
    if (!now) { goToPage(next.page); return; }
    const last = spokenBox(spokenRects[spokenRects.length - 1]) ?? now;
    if (now.top >= view.top + 24 && last.bottom <= view.bottom - 110) return;
    stopInertialScrollRef.current();
    stage.scrollTo({ top: stage.scrollTop + now.top - view.top - view.height * 0.22, behavior: 'smooth' });
  }, [spokenRects, layoutMode, goToPage, spokenBox]);

  const spreadPair = useMemo<[number, number | null]>(() => {
    if (currentPage <= 1) return [1, null];
    const left = currentPage % 2 === 0 ? currentPage : currentPage - 1;
    const right = left + 1 <= numPages ? left + 1 : null;
    return [left, right];
  }, [currentPage, numPages]);

  const stepSpread = useCallback((dir: -1 | 1) => {
    setTurnDir(dir === 1 ? 'next' : 'prev');
    if (layoutMode !== 'spread') {
      goToPage(currentPage + dir);
      return;
    }
    if (dir === 1) goToPage(currentPage <= 1 ? 2 : spreadPair[0] + 2);
    else goToPage(spreadPair[0] <= 2 ? 1 : spreadPair[0] - 2);
  }, [layoutMode, currentPage, spreadPair, goToPage]);

  useEffect(() => { stepSpreadRef.current = stepSpread; }, [stepSpread]);

  const autoPageWidth = useMemo(() => {
    if (layoutMode === 'spread') {
      const maxByWidth = Math.floor((stageSize.w - 110) / 2);
      const maxByHeight = Math.floor((stageSize.h - 48) * 0.72);
      return Math.max(260, Math.min(maxByWidth, maxByHeight));
    }
    if (layoutMode === 'scroll') {
      return stageSize.w < 640 ? Math.max(280, stageSize.w - 8) : Math.max(280, Math.min(840, stageSize.w - 48));
    }
    const maxByHeight = Math.floor((stageSize.h - 48) * 0.72);
    return Math.max(280, Math.min(840, stageSize.w - 48, maxByHeight));
  }, [layoutMode, stageSize]);

  const itemsByPageRef = useRef(itemsByPage);
  useLayoutEffect(() => { itemsByPageRef.current = itemsByPage; }, [itemsByPage]);

  const bookText = useMemo(() => (pdf ? new BookText(pdf) : null), [pdf]);
  useEffect(() => {
    if (!bookText) return;
    const unread = (item: PageCanvasItem) => isMarker(item) && item.marked?.key !== strokeKey(item);
    const pages = Object.keys(itemsByPage).map(Number).filter((p) => itemsByPage[p]?.some(unread));
    if (!pages.length) return;
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      for (const page of pages) {
        try {
          const found = new Map<string, { key: string; text: string; lines: [number, number] | null }>();
          for (const item of itemsByPageRef.current[page] ?? []) {
            if (!isMarker(item) || !unread(item)) continue;
            found.set(item.id, { key: strokeKey(item), ...(await bookText.textUnder(page, item.points)) });
          }
          if (cancelled) return;
          setItemsByPage((prev) => ({
            ...prev,
            [page]: (prev[page] ?? []).map((item) =>
              isMarker(item) && found.get(item.id)?.key === strokeKey(item) ? { ...item, marked: found.get(item.id) } : item
            ),
          }));
        } catch {}
      }
    }, 650);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [bookText, itemsByPage]);

  const markers = useMemo(() => markerEntries(itemsByPage), [itemsByPage]);

  const handleChangeItems = useCallback((pageNum: number, nextItems: PageCanvasItem[], sameEdit = false) => {
    lastEditedPageRef.current = pageNum;
    setDirtyPdf(true);
    if (!sameEdit) {
      const prevItems = itemsByPageRef.current[pageNum] || [];
      setUndoStack((u) => ({ ...u, [pageNum]: [...(u[pageNum] || []).slice(-30), prevItems] }));
      setRedoStack((r) => ({ ...r, [pageNum]: [] }));
    }
    const nextMap = { ...itemsByPageRef.current, [pageNum]: nextItems };
    itemsByPageRef.current = nextMap;
    setItemsByPage(nextMap);
  }, []);

  const targetEditPage = lastEditedPageRef.current ?? currentPage;

  const handleUndo = useCallback(() => {
    const pg = undoStack[targetEditPage]?.length ? targetEditPage : currentPage;
    const stack = undoStack[pg] || [];
    if (stack.length === 0) return;
    const prevSnapshot = stack[stack.length - 1];
    const currentSnapshot = itemsByPage[pg] || [];
    setUndoStack((u) => ({ ...u, [pg]: stack.slice(0, -1) }));
    setRedoStack((r) => ({ ...r, [pg]: [...(r[pg] || []), currentSnapshot] }));
    setDirtyPdf(true);
    setItemsByPage((prev) => ({ ...prev, [pg]: prevSnapshot }));
  }, [undoStack, targetEditPage, currentPage, itemsByPage]);

  const handleRedo = useCallback(() => {
    const pg = redoStack[targetEditPage]?.length ? targetEditPage : currentPage;
    const stack = redoStack[pg] || [];
    if (stack.length === 0) return;
    const nextSnapshot = stack[stack.length - 1];
    const currentSnapshot = itemsByPage[pg] || [];
    setRedoStack((r) => ({ ...r, [pg]: stack.slice(0, -1) }));
    setUndoStack((u) => ({ ...u, [pg]: [...(u[pg] || []), currentSnapshot] }));
    setDirtyPdf(true);
    setItemsByPage((prev) => ({ ...prev, [pg]: nextSnapshot }));
  }, [redoStack, targetEditPage, currentPage, itemsByPage]);

  const handleCreateHighlight = useCallback(async (payload: {
    page_number: number;
    color: string;
    style: 'highlight' | 'underline';
    quote: string;
    note?: string;
    rects: HighlightRect[];
  }) => {
    const now = new Date().toISOString();
    const { rects, ...rest } = { note: '', ...payload };
    setDirtyPdf(true);
    setHighlights((prev) => [
      ...prev,
      { id: `hl-${crypto.randomUUID()}`, ...rest, rects_json: JSON.stringify(rects), created_at: now, updated_at: now },
    ]);
  }, []);

  const handleUpdateHighlight = useCallback(async (hlId: string, patch: { color?: string; note?: string }) => {
    setDirtyPdf(true);
    setHighlights((prev) => prev.map((h) => (h.id === hlId ? { ...h, ...patch, updated_at: new Date().toISOString() } : h)));
  }, []);

  const handleDeleteHighlight = useCallback(async (hlId: string) => {
    setDirtyPdf(true);
    setHighlights((prev) => prev.filter((h) => h.id !== hlId));
  }, []);

  const handleCreatePin = useCallback(async (payload: { page_number: number; x: number; y: number; content: string }) => {
    const now = new Date().toISOString();
    setDirtyPdf(true);
    setPins((prev) => [
      ...prev,
      { id: `pin-${crypto.randomUUID()}`, ...payload, color: '#F59E0B', created_at: now, updated_at: now },
    ]);
  }, []);

  const handleUpdatePin = useCallback(async (pinId: string, content: string) => {
    setDirtyPdf(true);
    setPins((prev) => prev.map((p) => (p.id === pinId ? { ...p, content, updated_at: new Date().toISOString() } : p)));
  }, []);

  const handleDeletePin = useCallback(async (pinId: string) => {
    setDirtyPdf(true);
    setPins((prev) => prev.filter((p) => p.id !== pinId));
  }, []);

  const handleSaveNote = useCallback(async (pageNum: number, contentHtml: string) => {
    setNotes((prev) => {
      const rest = prev.filter((n) => n.page_number !== pageNum);
      return [...rest, { id: `note-${pageNum}`, page_number: pageNum, content: contentHtml, updated_at: new Date().toISOString() }];
    });
  }, []);

  const toggleBookmark = useCallback(() => {
    setBookmarks((prev) => {
      const existing = prev.find((b) => b.page_number === currentPage);
      if (existing) {
        showGestureToast(lang === 'ko' ? `북마크 해제 (p.${currentPage})` : `Bookmark removed (p.${currentPage})`, 1200);
        return prev.filter((b) => b.id !== existing.id);
      }
      showGestureToast(lang === 'ko' ? `북마크 추가 (p.${currentPage})` : `Bookmarked (p.${currentPage})`, 1200);
      return [
        ...prev,
        { id: `bm-${Date.now()}`, page_number: currentPage, label: `${currentPage}${lang === 'ko' ? '쪽' : 'p'}`, created_at: new Date().toISOString() },
      ].sort((a, b) => a.page_number - b.page_number);
    });
  }, [currentPage, lang, showGestureToast]);

  const handleDeleteBookmark = useCallback((bmId: string) => {
    setBookmarks((prev) => prev.filter((b) => b.id !== bmId));
  }, []);

  const toggleFullscreen = useCallback(() => {
    if (!document.fullscreenElement) rootRef.current?.requestFullscreen?.().catch(() => {});
    else document.exitFullscreen?.().catch(() => {});
  }, []);

  useEffect(() => {
    const onFs = () => setFullscreen(Boolean(document.fullscreenElement));
    document.addEventListener('fullscreenchange', onFs);
    return () => document.removeEventListener('fullscreenchange', onFs);
  }, []);

  // Keyboard shortcuts (physical e.code so Korean IME works seamlessly)
  const spaceRef = useRef<{ at: number; dragged: boolean } | null>(null);
  const lastWritingToolRef = useRef<AnnotationTool>('pen');
  const keysRef = useRef<{ down: (e: KeyboardEvent) => void; up: (e: KeyboardEvent) => void }>(null!);
  useLayoutEffect(() => {
    const tool = (next: AnnotationTool) => {
      setAnnotateMode(true);
      setActiveTool(next);
      if (next === 'pen' || next === 'highlighter') lastWritingToolRef.current = next;
    };
    const scroll = (amount: number) => stageRef.current?.scrollBy({ top: amount, behavior: 'smooth' });
    const letters: Record<string, () => void> = {
      KeyF: () => toggleFullscreen(),
      KeyB: () => toggleBookmark(),
      KeyC: () => setLeftOpen((v) => !v),
      KeyG: () => setGridOpen((v) => !v),
      KeyN: () => setRightOpen((v) => !v),
      KeyL: () => (audiobook.state.open ? audiobook.player?.close() : audiobook.player?.start(currentPage)),
      KeyP: () => tool('pen'),
      KeyH: () => tool('highlighter'),
      KeyE: () => tool('eraser'),
      KeyT: () => tool('textbox'),
      KeyS: () => tool('shape'),
      KeyQ: () => tool('lasso'),
      KeyV: () => tool('select'),
      KeyJ: () => stepSpread(1),
      KeyK: () => stepSpread(-1),
    };

    keysRef.current = {
      down: (e) => {
        const command = e.metaKey || e.ctrlKey;
        if (command && e.code === 'KeyS') {
          e.preventDefault();
          void handleSavePdf(e.shiftKey ? 'saveas' : 'overwrite');
          return;
        }
        if (command && /^(Equal|Minus|Digit0|NumpadAdd|NumpadSubtract|Numpad0)$/.test(e.code)) {
          e.preventDefault();
          if (/0$/.test(e.code)) applyScale(1.0);
          else applyScale((v) => v + (/Minus|Subtract/.test(e.code) ? -0.05 : 0.05));
          return;
        }

        const target = e.target as HTMLElement;
        const slider = target instanceof HTMLInputElement && target.type === 'range';
        if (!slider && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))) return;

        if (command) {
          if (e.code === 'KeyZ' || e.code === 'KeyY') {
            e.preventDefault();
            if (e.shiftKey || e.code === 'KeyY') handleRedo();
            else handleUndo();
          } else if (e.code === 'KeyF') {
            e.preventDefault();
            setSearchOpen(true);
          }
          return;
        }
        if (e.altKey) return;

        if (e.code === 'Escape') {
          if (helpOpen) setHelpOpen(false);
          else if (gridOpen) setGridOpen(false);
          else if (leftOpen || rightOpen) { setLeftOpen(false); setRightOpen(false); }
          else if (settingsOpen) setSettingsOpen(false);
          else if (searchOpen) setSearchOpen(false);
          else if (annotateMode) { setAnnotateMode(false); setActiveTool('select'); }
          else if (audiobook.state.open) audiobook.player?.close();
          return;
        }
        if (e.key === '?' || (e.shiftKey && e.code === 'Slash')) { e.preventDefault(); setHelpOpen((v) => !v); return; }
        if (helpOpen || gridOpen) return;

        if (e.code === 'Space') {
          if (/^(BUTTON|A)$/.test(target.tagName) && target.matches(':focus-visible')) return;
          e.preventDefault();
          if (!e.repeat) spaceRef.current = { at: performance.now(), dragged: false };
          setSpacePressed(true);
          return;
        }
        if (slider && /^(Arrow|Home|End|Page)/.test(e.code)) return;

        let run: (() => void) | undefined = letters[e.code];
        if (e.code === 'ArrowRight' || e.code === 'PageDown') run = () => stepSpread(1);
        else if (e.code === 'ArrowLeft' || e.code === 'PageUp') run = () => stepSpread(-1);
        else if (e.code === 'ArrowDown') run = () => scroll(120);
        else if (e.code === 'ArrowUp') run = () => scroll(-120);
        else if (e.code === 'Home') run = () => goToPage(1);
        else if (e.code === 'End') run = () => goToPage(numPages);
        else if (e.key === '+' || e.key === '=') run = () => applyScale((v) => v + 0.05);
        else if (e.key === '-') run = () => applyScale((v) => v - 0.05);
        else if (e.key === '0') run = () => applyScale(1.0);
        else if (e.key === '/') run = () => setSearchOpen(true);
        else if (e.code === 'BracketLeft') run = () => audiobook.state.open && audiobook.player?.step(-1);
        else if (e.code === 'BracketRight') run = () => audiobook.state.open && audiobook.player?.step(1);
        if (!run) return;
        e.preventDefault();
        if (e.repeat && letters[e.code] && e.code !== 'KeyJ' && e.code !== 'KeyK') return;
        run();
      },
      up: (e) => {
        if (e.code !== 'Space') return;
        const press = spaceRef.current;
        spaceRef.current = null;
        setSpacePressed(false);
        setIsPanning(false);
        panRef.current = null;
        if (!press || press.dragged || performance.now() - press.at > 400) return;
        e.preventDefault();
        if (audiobook.state.open) audiobook.player?.toggle();
        else if (layoutMode === 'scroll') scroll((e.shiftKey ? -0.85 : 0.85) * (stageRef.current?.clientHeight ?? 0));
        else stepSpread(e.shiftKey ? -1 : 1);
      },
    };
    (window as any).__rcbPdfShortcut = (code: string, shift: boolean) => {
      if (code === 'KeyS') {
        void handleSavePdf(shift ? 'saveas' : 'overwrite');
      } else if (code === 'KeyF') {
        setSearchOpen(true);
      } else if (code === 'Equal') {
        applyScale((v) => v + 0.05);
      } else if (code === 'Minus') {
        applyScale((v) => v - 0.05);
      } else if (code === 'Digit0') {
        applyScale(1.0);
      } else if (code === 'KeyZ' || code === 'KeyY') {
        const el = document.activeElement as HTMLElement | null;
        if (el && (el.isContentEditable || /^(INPUT|TEXTAREA)$/.test(el.tagName))) {
          document.execCommand(shift || code === 'KeyY' ? 'redo' : 'undo');
        } else if (shift || code === 'KeyY') {
          handleRedo();
        } else {
          handleUndo();
        }
      }
    };
  });

  useEffect(() => {
    const down = (e: KeyboardEvent) => keysRef.current.down(e);
    const up = (e: KeyboardEvent) => keysRef.current.up(e);
    window.addEventListener('keydown', down, { capture: true });
    window.addEventListener('keyup', up);
    return () => {
      window.removeEventListener('keydown', down, { capture: true });
      window.removeEventListener('keyup', up);
      delete (window as any).__rcbPdfShortcut;
    };
  }, []);

  const handleOutlineClick = useCallback(async (dest: any) => {
    if (!pdf || !dest) return;
    try {
      const resolved = typeof dest === 'string' ? await pdf.getDestination(dest) : dest;
      if (!Array.isArray(resolved) || resolved.length === 0) return;
      const target = resolved[0];
      let pageIdx = -1;
      if (typeof target === 'number') pageIdx = target;
      else if (target && typeof target === 'object') pageIdx = await pdf.getPageIndex(target);
      if (pageIdx >= 0) {
        goToPage(pageIdx + 1);
        setLeftOpen(false);
      }
    } catch {}
  }, [pdf, goToPage]);

  const runSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!pdf || !searchQuery.trim()) return;
    setSearchDone(false);
    const q = searchQuery.trim().toLowerCase();
    const hits: number[] = [];
    for (let i = 1; i <= pdf.numPages; i++) {
      const page = await pdf.getPage(i);
      const tc = await page.getTextContent();
      const text = tc.items.map((it: any) => it.str || '').join(' ').toLowerCase();
      if (text.includes(q)) hits.push(i);
    }
    setSearchMatches(hits);
    setSearchIdx(0);
    setSearchDone(true);
    if (hits.length > 0) goToPage(hits[0]);
  };

  const selectTool = (tool: AnnotationTool) => {
    setActiveTool(tool);
    if (tool === 'pen' || tool === 'highlighter') lastWritingToolRef.current = tool;
  };

  const inkBeforeEraserRef = useRef<AnnotationTool>('pen');
  const handleToggleEraser = useCallback(() => {
    if (activeTool === 'eraser') {
      setActiveTool(inkBeforeEraserRef.current);
      showGestureToast(lang === 'ko' ? '필기로 돌아왔어요' : 'Back to writing');
    } else {
      inkBeforeEraserRef.current = activeTool;
      setActiveTool('eraser');
      showGestureToast(lang === 'ko' ? '지우개' : 'Eraser');
    }
  }, [activeTool, lang, showGestureToast]);

  useLayoutEffect(() => {
    inkInputRef.current = { inkTool: INK_TOOLS.has(activeTool), fingerDraw };
    twoFingerTapRef.current = () => {
      if (!annotateMode) return;
      const pg = undoStack[targetEditPage]?.length ? targetEditPage : currentPage;
      if (!undoStack[pg]?.length) return;
      handleUndo();
      showGestureToast(lang === 'ko' ? '실행 취소' : 'Undo');
    };
    fingerScrollHintRef.current = () => {
      if (fingerHintShownRef.current || penInput.seen) return;
      fingerHintShownRef.current = true;
      showGestureToast(
        lang === 'ko' ? '손가락은 화면을 움직여요. 손가락으로 쓰려면 ‘손가락 필기’를 켜세요' : 'Fingers move the page. Turn on “Finger draw” to write',
        3200
      );
    };
  });

  const bookmarkedPages = useMemo(() => new Set(bookmarks.map((b) => b.page_number)), [bookmarks]);
  const highlightedPages = useMemo(() => new Set(highlights.map((h) => h.page_number)), [highlights]);
  const inkPages = useMemo(() => new Set(Object.entries(itemsByPage).filter(([, arr]) => arr.length > 0).map(([pg]) => Number(pg))), [itemsByPage]);
  const pinPages = useMemo(() => new Set(pins.map((p) => p.page_number)), [pins]);
  const highlightsByPage = useMemo(() => groupByPage(highlights), [highlights]);
  const pinsByPage = useMemo(() => groupByPage(pins), [pins]);

  const isBookmarked = bookmarkedPages.has(currentPage);
  const palette = activeTool === 'highlighter' ? HIGHLIGHT_COLORS : PEN_COLORS;
  const showDrawingOptions = activeTool === 'pen' || activeTool === 'highlighter' || activeTool === 'shape';

  const pagePropsFor = (pg: number) => ({
    pdf: pdf!,
    lang,
    pageNumber: pg,
    scale,
    readerTheme,
    widthHint: autoPageWidth,
    defaultAspect,
    activeTool,
    activeColor,
    strokeWidth,
    eraserRadius,
    shapeType,
    straightHighlight,
    fingerDraw,
    onToggleEraser: handleToggleEraser,
    highlights: highlightsByPage[pg] || (EMPTY as HighlightItem[]),
    items: itemsByPage[pg] || (EMPTY as PageCanvasItem[]),
    pins: pinsByPage[pg] || (EMPTY as PinItem[]),
    spoken: spokenByPage[pg] || (EMPTY as HighlightRect[]),
    onNavigateDest: handleOutlineClick,
    onCreateHighlight: handleCreateHighlight,
    onUpdateHighlight: handleUpdateHighlight,
    onDeleteHighlight: handleDeleteHighlight,
    onChangeItems: handleChangeItems,
    onCreatePin: handleCreatePin,
    onUpdatePin: handleUpdatePin,
    onDeletePin: handleDeletePin,
  });

  if (loading) {
    return (
      <div className="flex h-full items-center justify-center bg-[var(--bg-page)] text-sm text-[var(--text-muted)]">
        {lang === 'ko' ? 'PDF를 여는 중...' : 'Opening PDF...'}
      </div>
    );
  }

  if (error || !pdf) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 bg-[var(--bg-page)] p-8 text-center">
        <p className="text-sm font-medium text-red-500">{error || 'Unable to open PDF'}</p>
      </div>
    );
  }

  const stageBg =
    readerTheme === 'dark' ? 'bg-[#121215]' : readerTheme === 'sepia' ? 'bg-[#EAE1D2]' : 'bg-[#ECEAE3]';
  const progressPct = numPages > 0 ? Math.round((currentPage / numPages) * 100) : 0;
  const cssZoomRatio = scale > 0 ? liveScale / scale : 1;
  const turnAnimClass = turnDir === 'next' ? 'animate-page-next' : turnDir === 'prev' ? 'animate-page-prev' : '';

  const handleStageMouseDown = (e: React.MouseEvent) => {
    if (!spacePressed && e.button !== 1) return;
    if (spaceRef.current) spaceRef.current.dragged = true;
    if (!stageRef.current) return;
    e.preventDefault();
    setIsPanning(true);
    panRef.current = { startX: e.clientX, startY: e.clientY, scrollLeft: stageRef.current.scrollLeft, scrollTop: stageRef.current.scrollTop };
  };
  const handleStageMouseMove = (e: React.MouseEvent) => {
    if (!panRef.current || !stageRef.current) return;
    stageRef.current.scrollLeft = panRef.current.scrollLeft - (e.clientX - panRef.current.startX);
    stageRef.current.scrollTop = panRef.current.scrollTop - (e.clientY - panRef.current.startY);
  };
  const handleStageMouseUp = () => {
    if (!panRef.current) return;
    panRef.current = null;
    setIsPanning(false);
  };

  const toolKeys: Partial<Record<AnnotationTool, string>> = {
    select: 'V', pen: 'P', highlighter: 'H', shape: 'S', textbox: 'T', lasso: 'Q', eraser: 'E',
  };
  const toolBtn = (tool: AnnotationTool, label: string, icon: React.ReactNode) => (
    <button
      type="button"
      onClick={() => selectTool(tool)}
      aria-label={label}
      aria-pressed={activeTool === tool}
      data-key={toolKeys[tool] ?? ''}
      className={`tactile inline-flex shrink-0 items-center justify-center gap-1 rounded-full px-2.5 py-1.5 text-xs font-medium transition-all ${
        activeTool === tool ? 'bg-[var(--ink-strong)] text-[var(--bg-page)] shadow-xs' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
      }`}
    >
      {icon}
      <span className="hidden xl:inline">{label}</span>
    </button>
  );

  const handleStageTouchStart = (e: React.TouchEvent) => {
    if (performance.now() - lastPinchEndRef.current < 350) return;
    touchStartRef.current = null;
    if (e.touches.length !== 1 || isStylusTouch(e.touches[0] as unknown as Touch) || penInput.down) return;
    if (INK_TOOLS.has(activeTool) && fingerDraw) return;
    touchStartRef.current = { x: e.touches[0].clientX, y: e.touches[0].clientY, time: Date.now() };
  };

  const handleStageTouchEnd = (e: React.TouchEvent) => {
    if (performance.now() - lastPinchEndRef.current < 350) { touchStartRef.current = null; return; }
    if (!touchStartRef.current) return;
    const dx = e.changedTouches[0].clientX - touchStartRef.current.x;
    const dy = e.changedTouches[0].clientY - touchStartRef.current.y;
    const elapsed = Date.now() - touchStartRef.current.time;
    touchStartRef.current = null;
    const selecting = !(window.getSelection()?.isCollapsed ?? true);
    const panned = performance.now() - horizontalPanAtRef.current < 400;
    if (!selecting && !panned && layoutMode !== 'scroll' && Math.abs(dx) > 55 && Math.abs(dx) > Math.abs(dy) * 1.4) {
      stepSpread(dx < 0 ? 1 : -1);
      return;
    }
    if (
      window.innerWidth < 640 &&
      !annotateMode &&
      elapsed < 280 &&
      Math.hypot(dx, dy) < 10 &&
      (!window.getSelection() || window.getSelection()?.isCollapsed)
    ) {
      const target = e.target as HTMLElement;
      if (!target.closest('button, a, input, textarea')) {
        const now = Date.now();
        const cx = e.changedTouches[0].clientX;
        const cy = e.changedTouches[0].clientY;
        const prevTap = lastTapRef.current;
        if (prevTap && now - prevTap.time < 300 && Math.hypot(cx - prevTap.x, cy - prevTap.y) < 32) {
          lastTapRef.current = null;
          if (singleTapTimerRef.current !== null) clearTimeout(singleTapTimerRef.current);
          animateZoomTo(targetScaleRef.current > 1.15 ? 1.0 : 1.5, 140, { x: cx, y: cy });
        } else {
          lastTapRef.current = { time: now, x: cx, y: cy };
          if (singleTapTimerRef.current !== null) clearTimeout(singleTapTimerRef.current);
          singleTapTimerRef.current = window.setTimeout(() => setMobileChromeHidden((v) => !v), 240);
        }
      }
    }
  };

  return (
    <div ref={rootRef} className="pdf-reader-root relative flex h-full flex-col overflow-hidden bg-[var(--bg-page)]">
      {/* Top Bar */}
      <div className={`relative z-30 flex h-12 shrink-0 items-center justify-between border-b border-[var(--border-color)] bg-[var(--bg-surface)]/95 px-2.5 backdrop-blur-md transition-all duration-200 sm:px-5 ${mobileChromeHidden ? 'max-sm:-mt-12 max-sm:opacity-0 max-sm:pointer-events-none' : ''}`}>
        <div className="flex min-w-0 items-center gap-2">
          <FileText className="h-4 w-4 shrink-0 text-[var(--accent)]" />
          <h1 className="max-w-[180px] truncate text-xs font-semibold text-[var(--ink-strong)] sm:max-w-md sm:text-sm" title={fileName}>
            {fileName}
          </h1>
          <button
            onClick={toggleBookmark}
            data-key="B"
            aria-label={lang === 'ko' ? '북마크' : 'Bookmark'}
            className={`rounded-full p-1.5 transition-colors ${
              isBookmarked ? 'text-[var(--accent)]' : 'text-[var(--text-muted)] hover:text-[var(--ink-strong)]'
            }`}
          >
            <Bookmark className={`h-3.5 w-3.5 ${isBookmarked ? 'fill-current' : ''}`} />
          </button>
        </div>

        <div className="flex shrink-0 items-center gap-1 sm:gap-1.5">
          <button
            onClick={() => setLeftOpen((v) => !v)}
            aria-label={lang === 'ko' ? '목차' : 'Contents'}
            data-key="C"
            className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1.5 text-xs font-medium transition-colors ${
              leftOpen ? 'bg-[var(--ink-strong)] text-[var(--bg-page)]' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
            }`}
          >
            <List className="h-3.5 w-3.5" />
            <span className="hidden sm:inline">{lang === 'ko' ? '목차' : 'Contents'}</span>
          </button>

          <button
            onClick={() => setSearchOpen((v) => !v)}
            data-key="/"
            aria-label={lang === 'ko' ? '본문 검색' : 'Search'}
            className={`rounded-full p-1.5 transition-colors ${
              searchOpen ? 'bg-[var(--accent-soft)] text-[var(--accent)]' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
            }`}
          >
            <Search className="h-3.5 w-3.5" />
          </button>

          <button
            onClick={() => (audiobook.state.open ? audiobook.player?.close() : audiobook.player?.start(currentPage))}
            data-key="L"
            data-tip={lang === 'ko' ? '이 쪽부터 듣기' : 'Listen from this page'}
            aria-label={lang === 'ko' ? '듣기' : 'Listen'}
            aria-pressed={audiobook.state.open}
            className={`inline-flex items-center gap-1.5 rounded-full p-1.5 text-xs font-medium transition-colors sm:px-2.5 ${
              audiobook.state.open ? 'bg-[var(--accent-soft)] text-[var(--accent)]' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
            }`}
          >
            <Headphones className="h-3.5 w-3.5" />
            <span className="hidden sm:inline">{lang === 'ko' ? '듣기' : 'Listen'}</span>
          </button>

          <button
            onClick={() => {
              if (!annotateMode) setActiveTool(lastWritingToolRef.current);
              setAnnotateMode(!annotateMode);
            }}
            data-key="P"
            aria-label={lang === 'ko' ? '필기' : 'Annotate'}
            className={`inline-flex items-center gap-1.5 rounded-full p-1.5 text-xs font-medium transition-all sm:px-2.5 ${
              annotateMode ? 'bg-[var(--accent)] text-white shadow-xs' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
            }`}
          >
            <PenTool className="h-3.5 w-3.5" />
            <span className="hidden sm:inline">{lang === 'ko' ? '필기' : 'Annotate'}</span>
          </button>

          <button
            onClick={() => setRightOpen((v) => !v)}
            onPointerEnter={() => void loadNotesPanel().catch(() => {})}
            aria-label={lang === 'ko' ? '노트' : 'Notes'}
            data-key="N"
            className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1.5 text-xs font-medium transition-colors ${
              rightOpen ? 'bg-[var(--ink-strong)] text-[var(--bg-page)]' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
            }`}
          >
            <StickyNote className="h-3.5 w-3.5" />
            <span className="hidden sm:inline">{lang === 'ko' ? '노트' : 'Notes'}</span>
          </button>

          <button
            onClick={() => void handleSavePdf('overwrite')}
            disabled={savingPdf}
            data-key="Ctrl+S"
            data-tip={canOverwrite ? (lang === 'ko' ? 'PDF에 필기 포함 덮어쓰기' : 'Save annotated PDF') : (lang === 'ko' ? '필기 포함 PDF 저장' : 'Save PDF as')}
            aria-label={lang === 'ko' ? '저장' : 'Save'}
            className="relative inline-flex items-center gap-1.5 rounded-full px-2.5 py-1.5 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-subtle)] disabled:opacity-50"
          >
            <Save className="h-3.5 w-3.5" />
            <span className="hidden md:inline">{lang === 'ko' ? '저장' : 'Save'}</span>
            {dirtyPdf && <span className="absolute right-1.5 top-1.5 h-2 w-2 rounded-full bg-blue-600 ring-1 ring-white" />}
          </button>

          <div className="relative">
            <button
              onClick={() => setSettingsOpen((v) => !v)}
              title={lang === 'ko' ? '보기 설정' : 'Display Settings'}
              className={`inline-flex items-center gap-1 rounded-full p-1.5 text-xs font-medium transition-colors sm:px-2.5 ${
                settingsOpen ? 'bg-[var(--ink-strong)] text-[var(--bg-page)]' : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
              }`}
            >
              <SlidersHorizontal className="h-3.5 w-3.5" />
              <span className="hidden md:inline">{lang === 'ko' ? '보기' : 'View'}</span>
            </button>

            <PdfSettingsPopover
              open={settingsOpen}
              lang={lang}
              layoutMode={layoutMode}
              onChangeLayout={handleChangeLayout}
              scale={liveScale}
              onChangeScale={applyScale}
              onResetScale={() => applyScale(1.0)}
              readerTheme={readerTheme}
              onChangeTheme={handleChangeReaderTheme}
              fullscreen={fullscreen}
              onToggleFullscreen={toggleFullscreen}
              onOpenGrid={() => setGridOpen(true)}
              onOpenShortcuts={() => setHelpOpen(true)}
              canOverwrite={canOverwrite}
              onSave={(mode) => void handleSavePdf(mode)}
              onClose={() => setSettingsOpen(false)}
            />
          </div>
        </div>
      </div>

      {/* Search Strip */}
      {searchOpen && (
        <div className="z-20 flex items-center justify-between gap-3 border-b border-[var(--border-color)] bg-[var(--bg-surface)] px-4 py-2 text-xs">
          <form onSubmit={runSearch} className="flex max-w-md flex-1 items-center gap-2">
            <Search className="h-3.5 w-3.5 text-[var(--text-muted)]" />
            <input
              type="text"
              autoFocus
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder={lang === 'ko' ? '본문 검색...' : 'Search in PDF...'}
              className="flex-1 rounded-lg border border-[var(--border-color)] bg-[var(--bg-page)] px-2.5 py-1 text-xs focus:outline-none"
            />
            <button type="submit" className="rounded-lg bg-[var(--ink-strong)] px-3 py-1 font-medium text-[var(--bg-page)]">
              {lang === 'ko' ? '찾기' : 'Find'}
            </button>
          </form>
          {searchDone && searchMatches.length === 0 && (
            <span className="shrink-0 text-[var(--text-muted)]">{lang === 'ko' ? '검색 결과 없음' : 'No matches'}</span>
          )}
          {searchMatches.length > 0 && (
            <div className="flex items-center gap-2">
              <span className="font-mono-code text-[var(--text-secondary)]">
                {searchIdx + 1}/{searchMatches.length} ({lang === 'ko' ? `${searchMatches[searchIdx]}쪽` : `p.${searchMatches[searchIdx]}`})
              </span>
              <button
                onClick={() => {
                  const next = (searchIdx - 1 + searchMatches.length) % searchMatches.length;
                  setSearchIdx(next);
                  goToPage(searchMatches[next]);
                }}
                className="rounded border border-[var(--border-color)] px-2 py-0.5"
              >
                {lang === 'ko' ? '이전' : 'Prev'}
              </button>
              <button
                onClick={() => {
                  const next = (searchIdx + 1) % searchMatches.length;
                  setSearchIdx(next);
                  goToPage(searchMatches[next]);
                }}
                className="rounded border border-[var(--border-color)] px-2 py-0.5"
              >
                {lang === 'ko' ? '다음' : 'Next'}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Ink Toolbar */}
      {annotateMode && (
        <div
          role="toolbar"
          aria-label={lang === 'ko' ? '필기 도구' : 'Ink tools'}
          onClick={() => setSettingsOpen(false)}
          className="animate-fade-in relative z-20 shrink-0 border-b border-[var(--border-color)] bg-[var(--bg-surface)] shadow-xs"
        >
          <div className="pdf-ink-bar no-scrollbar mx-auto flex w-max max-w-full items-center gap-1 overflow-x-auto px-2.5 py-1.5">
            <button
              type="button"
              onClick={handleUndo}
              disabled={(undoStack[targetEditPage]?.length ? undoStack[targetEditPage] : undoStack[currentPage] || []).length === 0}
              data-key="Ctrl+Z"
              aria-label={lang === 'ko' ? '실행 취소' : 'Undo'}
              className="shrink-0 rounded-full p-1.5 text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] disabled:opacity-30"
            >
              <Undo2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={handleRedo}
              disabled={(redoStack[targetEditPage]?.length ? redoStack[targetEditPage] : redoStack[currentPage] || []).length === 0}
              data-key="Ctrl+Shift+Z"
              aria-label={lang === 'ko' ? '다시 실행' : 'Redo'}
              className="shrink-0 rounded-full p-1.5 text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] disabled:opacity-30"
            >
              <Redo2 className="h-3.5 w-3.5" />
            </button>
            <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
            {toolBtn('select', lang === 'ko' ? '선택' : 'Select', <MousePointer2 className="h-3.5 w-3.5" />)}
            {toolBtn('pen', lang === 'ko' ? '펜' : 'Pen', <PenTool className="h-3.5 w-3.5" />)}
            {toolBtn('highlighter', lang === 'ko' ? '형광펜' : 'Highlight', <Highlighter className="h-3.5 w-3.5" />)}
            {toolBtn('shape', lang === 'ko' ? '도형' : 'Shape', <Shapes className="h-3.5 w-3.5" />)}
            {toolBtn('textbox', lang === 'ko' ? '텍스트' : 'Text', <Type className="h-3.5 w-3.5" />)}
            {toolBtn('lasso', lang === 'ko' ? '올가미' : 'Lasso', <Lasso className="h-3.5 w-3.5" />)}
            {toolBtn('eraser', lang === 'ko' ? '지우개' : 'Eraser', <Eraser className="h-3.5 w-3.5" />)}
            {toolBtn('pin', lang === 'ko' ? '메모핀' : 'Pin', <StickyNote className="h-3.5 w-3.5" />)}
            {toolBtn('laser', lang === 'ko' ? '레이저' : 'Laser', <Pointer className="h-3.5 w-3.5" />)}

            {INK_TOOLS.has(activeTool) && navigator.maxTouchPoints > 0 && (
              <>
                <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
                <button
                  type="button"
                  aria-pressed={fingerDraw}
                  onClick={() => {
                    const next = !fingerDraw;
                    setFingerDraw(next);
                    try { localStorage.setItem('rcb-pdf-finger-draw', next ? '1' : '0'); } catch {}
                  }}
                  className={`inline-flex shrink-0 items-center justify-center gap-1 rounded-full px-2.5 py-1 text-[11px] font-medium ${
                    fingerDraw ? 'bg-[var(--accent-soft)] text-[var(--accent)]' : 'text-[var(--text-muted)]'
                  }`}
                >
                  <Hand className="h-3.5 w-3.5" />
                  {lang === 'ko' ? '손가락 필기' : 'Finger draw'}
                </button>
              </>
            )}

            {activeTool === 'highlighter' && (
              <>
                <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
                <button
                  type="button"
                  onClick={() => setStraightHighlight((v) => !v)}
                  className={`shrink-0 rounded-full px-2.5 py-1 text-[11px] font-medium ${
                    straightHighlight ? 'bg-[var(--accent-soft)] text-[var(--accent)]' : 'text-[var(--text-muted)]'
                  }`}
                >
                  {lang === 'ko' ? '직선' : 'Straight'}
                </button>
              </>
            )}

            {activeTool === 'shape' && (
              <>
                <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
                {([
                  ['line', <Minus className="h-3.5 w-3.5" />],
                  ['arrow', <ArrowUpRight className="h-3.5 w-3.5" />],
                  ['rect', <Square className="h-3.5 w-3.5" />],
                  ['ellipse', <Circle className="h-3.5 w-3.5" />],
                ] as [ShapeKind, React.ReactNode][]).map(([kind, icon]) => (
                  <button
                    key={kind}
                    type="button"
                    onClick={() => setShapeType(kind)}
                    className={`shrink-0 rounded-full p-1.5 ${
                      shapeType === kind ? 'bg-[var(--accent-soft)] text-[var(--accent)]' : 'text-[var(--text-secondary)]'
                    }`}
                  >
                    {icon}
                  </button>
                ))}
              </>
            )}

            {activeTool === 'eraser' && (
              <>
                <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
                {[6, 12, 24].map((radius) => (
                  <button
                    key={radius}
                    type="button"
                    aria-label={`${lang === 'ko' ? '지우개 크기' : 'Eraser size'} ${radius}`}
                    aria-pressed={eraserRadius === radius}
                    onClick={() => setEraserRadius(radius)}
                    className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-full ${
                      eraserRadius === radius ? 'bg-[var(--bg-subtle)] ring-1 ring-[var(--ink-strong)]' : ''
                    }`}
                  >
                    <span
                      className="rounded-full border-[1.5px] border-[var(--ink-strong)]"
                      style={{ width: 6 + radius / 1.7, height: 6 + radius / 1.7 }}
                    />
                  </button>
                ))}
              </>
            )}

            {showDrawingOptions && (
              <>
                <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
                <div className="flex shrink-0 items-center gap-1">
                  {palette.map((c) => (
                    <button
                      key={c}
                      type="button"
                      onClick={() => setToolStyle({ color: c })}
                      aria-label={c}
                      className={`h-4 w-4 shrink-0 rounded-full border transition-transform ${
                        activeColor === c ? 'scale-115 ring-2 ring-[var(--ink-strong)]' : 'border-black/20'
                      }`}
                      style={{ backgroundColor: c }}
                    />
                  ))}
                  <label
                    title={lang === 'ko' ? '다른 색' : 'Custom color'}
                    className={`relative h-4 w-4 shrink-0 overflow-hidden rounded-full border border-black/20 ${
                      palette.includes(activeColor) ? '' : 'ring-2 ring-[var(--ink-strong)]'
                    }`}
                    style={{
                      background: palette.includes(activeColor)
                        ? 'conic-gradient(#ef4444,#f59e0b,#22c55e,#3b82f6,#a855f7,#ef4444)'
                        : activeColor,
                    }}
                  >
                    <input
                      type="color"
                      aria-label={lang === 'ko' ? '다른 색' : 'Custom color'}
                      value={activeColor}
                      onChange={(e) => setToolStyle({ color: e.target.value })}
                      className="absolute inset-0 h-full w-full cursor-pointer opacity-0"
                    />
                  </label>
                </div>
                <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
                <div className="flex shrink-0 items-center gap-1">
                  {[1.5, 2.5, 4.5].map((w) => (
                    <button
                      key={w}
                      type="button"
                      aria-label={`${w}`}
                      aria-pressed={strokeWidth === w}
                      onClick={() => setToolStyle({ width: w })}
                      className={`flex h-6 w-6 items-center justify-center rounded-full ${
                        strokeWidth === w ? 'bg-[var(--bg-subtle)] ring-1 ring-[var(--ink-strong)]' : ''
                      }`}
                    >
                      <span className="rounded-full bg-[var(--ink-strong)]" style={{ width: w * 2 + 2, height: w * 2 + 2 }} />
                    </button>
                  ))}
                </div>
              </>
            )}

            <div className="mx-1 h-4 w-px shrink-0 bg-[var(--border-color)]" />
            <button
              type="button"
              onClick={() => handleChangeItems(targetEditPage, [])}
              disabled={(itemsByPage[targetEditPage] || []).length === 0}
              title={lang === 'ko' ? '페이지 필기 지우기' : 'Clear Page'}
              className="shrink-0 rounded-full p-1.5 text-red-500 hover:bg-red-500/10 disabled:opacity-30"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* Stage */}
      <div className={`relative flex min-h-0 flex-1 flex-col ${stageBg}`} onClick={() => setSettingsOpen(false)}>
        {zoomToast !== null && (
          <div className="animate-fade-in font-mono-code pointer-events-none absolute left-1/2 top-3 z-30 -translate-x-1/2 rounded-full bg-zinc-900/85 px-3 py-1 text-xs text-white shadow-lg backdrop-blur-md">
            {zoomToast}%
          </div>
        )}
        {gestureToast && (
          <div
            role="status"
            className="animate-fade-in pointer-events-none absolute left-1/2 top-12 z-30 w-max max-w-[88vw] -translate-x-1/2 rounded-2xl bg-zinc-900/90 px-4 py-2 text-center text-xs font-medium text-white shadow-lg backdrop-blur-md"
          >
            {gestureToast}
          </div>
        )}

        {layoutMode !== 'scroll' && (
          <>
            <button
              onClick={() => stepSpread(-1)}
              disabled={currentPage <= 1}
              data-key="←"
              aria-label={lang === 'ko' ? '이전 쪽' : 'Previous page'}
              className="tactile absolute left-3 top-1/2 z-20 hidden h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-[var(--border-color)] bg-[var(--bg-surface)]/80 text-[var(--ink-strong)] opacity-45 shadow-md backdrop-blur-md transition-all hover:opacity-100 disabled:opacity-0 sm:flex"
            >
              <ChevronLeft className="h-5 w-5" />
            </button>
            <button
              onClick={() => stepSpread(1)}
              disabled={layoutMode === 'spread' ? (spreadPair[1] ?? spreadPair[0]) >= numPages : currentPage >= numPages}
              data-key="→"
              aria-label={lang === 'ko' ? '다음 쪽' : 'Next page'}
              className="tactile absolute right-3 top-1/2 z-20 hidden h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-[var(--border-color)] bg-[var(--bg-surface)]/80 text-[var(--ink-strong)] opacity-45 shadow-md backdrop-blur-md transition-all hover:opacity-100 disabled:opacity-0 sm:flex"
            >
              <ChevronRight className="h-5 w-5" />
            </button>
          </>
        )}

        <div
          ref={stageRef}
          data-pdf-stage
          onTouchStart={handleStageTouchStart}
          onTouchEnd={handleStageTouchEnd}
          onMouseDown={handleStageMouseDown}
          onMouseMove={handleStageMouseMove}
          onMouseUp={handleStageMouseUp}
          onMouseLeave={handleStageMouseUp}
          style={{ touchAction: 'pan-y', overflowAnchor: 'none' }}
          className={`pdf-stage flex flex-1 flex-col items-center overflow-auto overscroll-contain p-2 sm:p-6 ${
            annotateMode ? 'pb-safe' : 'pb-16'
          } ${isPanning ? 'cursor-grabbing select-none' : spacePressed ? 'cursor-grab select-none' : ''}`}
        >
          <div
            ref={zoomWrapRef}
            style={
              cssZoomRatio !== 1
                ? { transform: `scale(${cssZoomRatio})`, transformOrigin: zoomOrigin, willChange: 'transform' }
                : undefined
            }
            className={layoutMode !== 'scroll' ? 'm-auto flex flex-col items-center' : 'mx-auto flex flex-col items-center'}
          >
            {layoutMode === 'spread' && (
              <div key={`spread-${spreadPair[0]}`} className={`flex items-center justify-center ${turnAnimClass}`}>
                {spreadPair[1] === null ? (
                  <div className="rounded-sm shadow-2xl">
                    <AnnotatedPdfPage {...pagePropsFor(spreadPair[0])} />
                  </div>
                ) : (
                  <div className="flex items-center justify-center rounded-sm shadow-2xl">
                    <div className="relative">
                      <AnnotatedPdfPage {...pagePropsFor(spreadPair[0])} />
                      <div className="pointer-events-none absolute inset-y-0 right-0 z-[6] w-6 bg-gradient-to-l from-black/15 to-transparent" />
                    </div>
                    <div className="relative border-l border-black/10">
                      <AnnotatedPdfPage {...pagePropsFor(spreadPair[1])} />
                      <div className="pointer-events-none absolute inset-y-0 left-0 z-[6] w-6 bg-gradient-to-r from-black/15 to-transparent" />
                    </div>
                  </div>
                )}
              </div>
            )}

            {layoutMode === 'single' && (
              <div key={`single-${currentPage}`} className={`rounded-sm shadow-2xl ${turnAnimClass}`}>
                <AnnotatedPdfPage {...pagePropsFor(currentPage)} />
              </div>
            )}

            {layoutMode === 'scroll' && (
              <div className="flex flex-col items-center gap-3 sm:gap-6">
                {Array.from({ length: numPages }, (_, i) => i + 1).map((p) => (
                  <LazyScrollPage
                    key={p}
                    pageNumber={p}
                    initialPage={currentPage}
                    width={autoPageWidth * scale}
                    defaultAspect={defaultAspect}
                    caption={lang === 'ko' ? `${p}쪽` : `Page ${p}`}
                    onBecomeVisible={handleScrollPageVisible}
                  >
                    <AnnotatedPdfPage {...pagePropsFor(p)} />
                  </LazyScrollPage>
                ))}
              </div>
            )}
          </div>
        </div>

        {/* Bottom Floating Bar */}
        {audiobook.state.open ? (
          <AudiobookBar audiobook={audiobook} lang={lang} currentPage={currentPage} />
        ) : !annotateMode ? (
          <div className={`pb-safe pointer-events-none absolute bottom-0 left-1/2 z-20 w-[min(92vw,460px)] -translate-x-1/2 transition-all duration-200 ${mobileChromeHidden ? 'max-sm:translate-y-20 max-sm:opacity-0' : ''}`}>
            <div className="animate-dock-up pointer-events-auto flex items-center gap-3 rounded-full border border-[var(--border-color)] bg-[var(--bg-surface)]/90 px-4 py-2 text-xs shadow-lg backdrop-blur-xl">
              <button
                onClick={() => stepSpread(-1)}
                aria-label={lang === 'ko' ? '이전 쪽' : 'Previous page'}
                data-key="←"
                disabled={currentPage <= 1}
                className="tactile p-0.5 text-[var(--text-secondary)] hover:text-[var(--ink-strong)] disabled:opacity-30"
              >
                <ChevronLeft className="h-4 w-4" />
              </button>
              <input
                type="range"
                min={1}
                max={Math.max(1, numPages)}
                value={currentPage}
                onChange={(e) => goToPage(Number(e.target.value))}
                aria-label={lang === 'ko' ? '쪽 이동' : 'Go to page'}
                className="h-1 min-w-0 flex-1 cursor-pointer accent-[var(--ink-strong)]"
              />
              {pageInputOpen ? (
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    const parsed = Number(pageInputVal);
                    if (Number.isFinite(parsed) && parsed >= 1 && parsed <= numPages) goToPage(Math.round(parsed));
                    setPageInputOpen(false);
                  }}
                  className="inline-flex shrink-0 items-center gap-1"
                >
                  <input
                    type="number"
                    min={1}
                    max={Math.max(1, numPages)}
                    autoFocus
                    value={pageInputVal}
                    onChange={(e) => setPageInputVal(e.target.value)}
                    onKeyDown={(e) => { if (e.key === 'Escape') setPageInputOpen(false); }}
                    onBlur={() => {
                      const parsed = Number(pageInputVal);
                      if (Number.isFinite(parsed) && parsed >= 1 && parsed <= numPages) goToPage(Math.round(parsed));
                      setPageInputOpen(false);
                    }}
                    className="font-mono-code w-12 rounded border border-[var(--border-color)] bg-[var(--bg-page)] px-1 py-0.5 text-center text-[11px] focus:border-[var(--accent)] focus:outline-none"
                  />
                  <span className="font-mono-code text-[11px] text-[var(--text-muted)]">/{numPages}</span>
                </form>
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    setPageInputVal(String(currentPage));
                    setPageInputOpen(true);
                  }}
                  title={lang === 'ko' ? '클릭하여 페이지 직접 이동' : 'Click to jump to page'}
                  className="tactile font-mono-code shrink-0 rounded-md px-1.5 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] hover:text-[var(--ink-strong)]"
                >
                  {lang === 'ko' ? `${currentPage}/${numPages}쪽` : `${currentPage}/${numPages}`} · {progressPct}%
                </button>
              )}
              <button
                onClick={() => stepSpread(1)}
                aria-label={lang === 'ko' ? '다음 쪽' : 'Next page'}
                data-key="→"
                disabled={currentPage >= numPages}
                className="tactile p-0.5 text-[var(--text-secondary)] hover:text-[var(--ink-strong)] disabled:opacity-30"
              >
                <ChevronRight className="h-4 w-4" />
              </button>
            </div>
          </div>
        ) : null}
      </div>

      {/* Left Drawer */}
      <PdfLeftDrawer
        open={leftOpen}
        lang={lang}
        tab={leftTab}
        onChangeTab={setLeftTab}
        pdf={pdf}
        numPages={numPages}
        currentPage={currentPage}
        outline={outline}
        highlights={highlights}
        markers={markers}
        bookmarks={bookmarks}
        onSelectPage={goToPage}
        onSelectOutline={handleOutlineClick}
        onDeleteBookmark={handleDeleteBookmark}
        onClose={() => setLeftOpen(false)}
      />

      {/* Right Notes Drawer */}
      {rightOpen && (
        <>
          <div onClick={() => setRightOpen(false)} className="animate-fade-in fixed inset-0 z-40 bg-black/30 backdrop-blur-xs" />
          <aside className="animate-slide-in-right fixed inset-y-0 right-0 z-50 w-96 max-w-[92vw] border-l border-[var(--border-color)] shadow-2xl">
            <Suspense fallback={<div className="h-full space-y-4 bg-[var(--bg-surface)] p-5"><div className="skeleton h-5 w-1/2" /><div className="skeleton h-40 w-full" /></div>}>
              <StudyNotesPanel
                lang={lang}
                bookId={fileName}
                bookTitle={fileName}
                currentPage={currentPage}
                notes={notes}
                highlights={[
                  ...highlights,
                  ...markers
                    .filter((m) => m.text)
                    .map((m) => ({
                      id: m.id,
                      page_number: m.page,
                      color: m.color,
                      style: 'highlight' as const,
                      quote: m.text,
                      note: '',
                      rects_json: '[]',
                      created_at: '',
                      updated_at: '',
                    })),
                ]}
                onSaveNote={handleSaveNote}
                onClose={() => setRightOpen(false)}
              />
            </Suspense>
          </aside>
        </>
      )}

      <KeyTips />
      {helpOpen && <ShortcutsHelp lang={lang} onClose={() => setHelpOpen(false)} />}

      <PageGridModal
        open={gridOpen}
        lang={lang}
        pdf={pdf}
        numPages={numPages}
        currentPage={currentPage}
        bookmarkedPages={bookmarkedPages}
        highlightedPages={highlightedPages}
        inkPages={inkPages}
        pinPages={pinPages}
        onSelectPage={goToPage}
        onClose={() => setGridOpen(false)}
      />
    </div>
  );
}
