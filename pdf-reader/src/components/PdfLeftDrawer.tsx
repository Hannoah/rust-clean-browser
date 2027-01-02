import { useEffect, useRef, useState } from 'react';
import type { PDFDocumentProxy } from '/build/pdf.mjs';
import { Bookmark, FileText, Highlighter, List, Trash2, X } from 'lucide-react';
import type { BookmarkItem, HighlightItem, SiteLang } from '../types';
import type { MarkerEntry } from '../lib/markers';

export interface OutlineItem {
  title: string;
  dest: any;
  items?: OutlineItem[];
}

function PdfThumbnail({
  pdf,
  pageNumber,
  active,
  onSelect,
  lang,
}: {
  pdf: PDFDocumentProxy;
  pageNumber: number;
  active: boolean;
  onSelect: () => void;
  lang: SiteLang;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [rendered, setRendered] = useState(false);

  useEffect(() => {
    const el = canvasRef.current;
    if (!el || rendered) return;
    let cancelled = false;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries[0]?.isIntersecting) return;
        observer.disconnect();
        (async () => {
          try {
            const page = await pdf.getPage(pageNumber);
            if (cancelled) return;
            const vp = page.getViewport({ scale: 0.24 });
            const ctx = el.getContext('2d');
            if (!ctx) return;
            el.width = vp.width;
            el.height = vp.height;
            await page.render({ canvasContext: ctx, canvas: el, viewport: vp }).promise;
            if (!cancelled) setRendered(true);
          } catch {}
        })();
      },
      { rootMargin: '120px' }
    );
    observer.observe(el);
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [pdf, pageNumber, rendered]);

  return (
    <button
      onClick={onSelect}
      className={`flex w-full flex-col items-center gap-1.5 rounded-xl border p-2 transition-colors ${
        active
          ? 'border-[var(--accent)] bg-[var(--accent-soft)]'
          : 'border-transparent hover:bg-[var(--bg-subtle)]'
      }`}
    >
      <canvas ref={canvasRef} className="max-w-full rounded border border-[var(--border-color)] bg-white" />
      <span className="text-[11px] font-medium text-[var(--text-secondary)]">
        {lang === 'ko' ? `${pageNumber}쪽` : `p. ${pageNumber}`}
      </span>
    </button>
  );
}

function resolveOutlineDest(item: OutlineItem): any {
  if (item.dest) return item.dest;
  if (item.items && item.items.length > 0) {
    for (const child of item.items) {
      const found = resolveOutlineDest(child);
      if (found) return found;
    }
  }
  return null;
}

function OutlineTree({
  items,
  depth = 0,
  onSelectOutline,
}: {
  items: OutlineItem[];
  depth?: number;
  onSelectOutline: (dest: any) => void;
}) {
  return (
    <ul className={depth === 0 ? 'space-y-1 text-xs' : 'ml-3 space-y-0.5 border-l border-[var(--border-color)] pl-2'}>
      {items.map((item, i) => {
        const dest = resolveOutlineDest(item);
        return (
          <li key={i}>
            <button
              type="button"
              onClick={() => dest && onSelectOutline(dest)}
              disabled={!dest}
              className={`line-clamp-2 w-full rounded-lg px-2 py-1.5 text-left transition-colors ${
                depth === 0
                  ? 'font-medium text-[var(--text-primary)]'
                  : 'text-[11px] text-[var(--text-secondary)]'
              } ${dest ? 'cursor-pointer hover:bg-[var(--bg-subtle)]' : 'cursor-default opacity-50'}`}
            >
              {item.title}
            </button>
            {item.items && item.items.length > 0 && (
              <OutlineTree items={item.items} depth={depth + 1} onSelectOutline={onSelectOutline} />
            )}
          </li>
        );
      })}
    </ul>
  );
}

interface Mark {
  id: string;
  page: number;
  color: string;
  text: string;
  note?: string;
  pen: boolean;
}

function HighlightList({ lang, marks, onSelect }: { lang: SiteLang; marks: Mark[]; onSelect: (page: number) => void }) {
  const [color, setColor] = useState('');
  const [copied, setCopied] = useState(false);
  const t = (ko: string, en: string) => (lang === 'ko' ? ko : en);
  const colors = [...new Set(marks.map((m) => m.color))];
  const shown = colors.includes(color) ? marks.filter((m) => m.color === color) : marks;

  if (!marks.length) {
    return (
      <p className="py-8 text-center text-xs text-[var(--text-muted)]">
        {t('본문을 선택해 칠하거나 필기 모드의 형광펜으로 칠하면 이곳에 모입니다.', 'Highlights and marker strokes are collected here.')}
      </p>
    );
  }
  const copy = async () => {
    const text = shown
      .filter((m) => m.text)
      .map((m) => `[${t(`${m.page}쪽`, `p. ${m.page}`)}] ${m.text}${m.note ? ` → ${m.note}` : ''}`)
      .join('\n');
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {}
  };

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-1 text-[11px]">
        {colors.length > 1 &&
          colors.map((c) => (
            <button
              key={c}
              type="button"
              onClick={() => setColor(c === color ? '' : c)}
              aria-pressed={c === color}
              aria-label={t(`이 색만 보기 ${c}`, `Only ${c}`)}
              className={`inline-flex items-center justify-center rounded-full p-1 ${c === color ? 'bg-[var(--bg-subtle)] ring-1 ring-[var(--ink-strong)]' : ''}`}
            >
              <span className="h-4 w-4 rounded-full border border-black/10" style={{ backgroundColor: c }} />
            </button>
          ))}
        <button
          type="button"
          onClick={() => void copy()}
          className="ml-auto inline-flex items-center rounded-lg border border-[var(--border-color)] px-2.5 py-1 font-medium hover:bg-[var(--bg-subtle)]"
        >
          {copied ? t('복사됨', 'Copied') : t('모두 복사', 'Copy all')}
        </button>
      </div>
      {shown.map((m) => (
        <button
          key={m.id}
          onClick={() => onSelect(m.page)}
          className="w-full space-y-1 rounded-xl border border-[var(--border-color)] p-2.5 text-left text-xs hover:bg-[var(--bg-subtle)]"
        >
          <div className="flex items-center gap-1.5 font-semibold text-[var(--text-muted)]">
            <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: m.color }} />
            <span>{t(`${m.page}쪽`, `p. ${m.page}`)}</span>
            {m.pen && <span className="ml-auto text-[11px] font-medium">{t('필기', 'Pen')}</span>}
          </div>
          {m.text ? (
            <p className="line-clamp-4 text-[var(--text-primary)]">&ldquo;{m.text}&rdquo;</p>
          ) : (
            <p className="text-[var(--text-muted)]">{t('글자가 없는 곳에 칠한 표시', 'Mark outside the text')}</p>
          )}
          {m.note && <p className="line-clamp-2 text-[11px] text-[var(--accent)]">→ {m.note}</p>}
        </button>
      ))}
    </div>
  );
}

interface PdfLeftDrawerProps {
  open: boolean;
  lang: SiteLang;
  tab: 'outline' | 'thumbs' | 'highlights' | 'bookmarks';
  onChangeTab: (t: 'outline' | 'thumbs' | 'highlights' | 'bookmarks') => void;
  pdf: PDFDocumentProxy;
  numPages: number;
  currentPage: number;
  outline: OutlineItem[];
  highlights: HighlightItem[];
  markers: MarkerEntry[];
  bookmarks: BookmarkItem[];
  onSelectPage: (p: number) => void;
  onSelectOutline: (dest: any) => void;
  onDeleteBookmark: (id: string) => void;
  onClose: () => void;
}

export function PdfLeftDrawer({
  open,
  lang,
  tab,
  onChangeTab,
  pdf,
  numPages,
  currentPage,
  outline,
  highlights,
  markers,
  bookmarks,
  onSelectPage,
  onSelectOutline,
  onDeleteBookmark,
  onClose,
}: PdfLeftDrawerProps) {
  if (!open) return null;

  const marks: Mark[] = [
    ...highlights.map((h) => ({ id: h.id, page: h.page_number, color: h.color, text: h.quote, note: h.note, pen: false })),
    ...markers.map((m) => ({ ...m, note: '', pen: true })),
  ].sort((a, b) => a.page - b.page);

  return (
    <>
      <div onClick={onClose} className="animate-fade-in fixed inset-0 z-40 bg-black/30 backdrop-blur-xs" />
      <aside className="animate-slide-in-left fixed inset-y-0 left-0 z-50 flex w-80 max-w-[90vw] flex-col border-r border-[var(--border-color)] bg-[var(--bg-surface)] shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--border-color)] px-4 py-3">
          <span className="text-xs font-bold">{lang === 'ko' ? '목차 및 기록' : 'Contents & Highlights'}</span>
          <button onClick={onClose} className="p-1 text-[var(--text-muted)] hover:text-[var(--ink-strong)]">
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid grid-cols-4 border-b border-[var(--border-color)] text-[11px] font-medium">
          <button
            onClick={() => onChangeTab('outline')}
            className={`flex flex-col items-center justify-center gap-0.5 py-2.5 ${
              tab === 'outline' ? 'border-b-2 border-[var(--ink-strong)] font-semibold text-[var(--ink-strong)]' : 'text-[var(--text-muted)]'
            }`}
          >
            <List className="h-3.5 w-3.5" /> {lang === 'ko' ? '목차' : 'TOC'}
          </button>
          <button
            onClick={() => onChangeTab('thumbs')}
            className={`flex flex-col items-center justify-center gap-0.5 py-2.5 ${
              tab === 'thumbs' ? 'border-b-2 border-[var(--ink-strong)] font-semibold text-[var(--ink-strong)]' : 'text-[var(--text-muted)]'
            }`}
          >
            <FileText className="h-3.5 w-3.5" /> {lang === 'ko' ? '페이지' : 'Pages'}
          </button>
          <button
            onClick={() => onChangeTab('highlights')}
            className={`flex flex-col items-center justify-center gap-0.5 py-2.5 ${
              tab === 'highlights' ? 'border-b-2 border-[var(--ink-strong)] font-semibold text-[var(--ink-strong)]' : 'text-[var(--text-muted)]'
            }`}
          >
            <Highlighter className="h-3.5 w-3.5" /> ({marks.length})
          </button>
          <button
            onClick={() => onChangeTab('bookmarks')}
            className={`flex flex-col items-center justify-center gap-0.5 py-2.5 ${
              tab === 'bookmarks' ? 'border-b-2 border-[var(--ink-strong)] font-semibold text-[var(--ink-strong)]' : 'text-[var(--text-muted)]'
            }`}
          >
            <Bookmark className="h-3.5 w-3.5" /> ({bookmarks.length})
          </button>
        </div>

        <div className="flex-1 overflow-y-auto p-3">
          {tab === 'outline' &&
            (outline.length === 0 ? (
              <p className="py-8 text-center text-xs text-[var(--text-muted)]">
                {lang === 'ko' ? '내장된 목차가 없습니다.' : 'No embedded outline.'}
              </p>
            ) : (
              <OutlineTree items={outline} onSelectOutline={onSelectOutline} />
            ))}

          {tab === 'thumbs' && (
            <div className="grid grid-cols-2 gap-2">
              {Array.from({ length: numPages }, (_, idx) => idx + 1).map((p) => (
                <PdfThumbnail
                  key={p}
                  pdf={pdf}
                  pageNumber={p}
                  active={currentPage === p}
                  lang={lang}
                  onSelect={() => {
                    onSelectPage(p);
                    onClose();
                  }}
                />
              ))}
            </div>
          )}

          {tab === 'highlights' && (
            <HighlightList
              lang={lang}
              marks={marks}
              onSelect={(p) => {
                onSelectPage(p);
                onClose();
              }}
            />
          )}

          {tab === 'bookmarks' &&
            (bookmarks.length === 0 ? (
              <p className="py-8 text-center text-xs text-[var(--text-muted)]">
                {lang === 'ko' ? '상단 북마크 아이콘으로 페이지를 저장하세요.' : 'Click Bookmark above to save pages.'}
              </p>
            ) : (
              <div className="space-y-1.5">
                {bookmarks.map((bm) => (
                  <div
                    key={bm.id}
                    className="flex items-center justify-between rounded-lg border border-[var(--border-color)] px-3 py-2 text-xs hover:bg-[var(--bg-subtle)]"
                  >
                    <button
                      onClick={() => {
                        onSelectPage(bm.page_number);
                        onClose();
                      }}
                      className="flex-1 text-left font-medium"
                    >
                      {bm.label || (lang === 'ko' ? `${bm.page_number}쪽` : `Page ${bm.page_number}`)}
                    </button>
                    <button
                      onClick={() => onDeleteBookmark(bm.id)}
                      className="text-[var(--text-muted)] hover:text-red-500"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            ))}
        </div>
      </aside>
    </>
  );
}
