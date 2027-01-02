import { useEffect, useRef, useState } from 'react';
import type { PDFDocumentProxy } from '/build/pdf.mjs';
import { Bookmark, Highlighter, PenTool, StickyNote, X } from 'lucide-react';
import type { SiteLang } from '../types';

interface PageGridModalProps {
  open: boolean;
  lang: SiteLang;
  pdf: PDFDocumentProxy;
  numPages: number;
  currentPage: number;
  bookmarkedPages: Set<number>;
  highlightedPages: Set<number>;
  inkPages: Set<number>;
  pinPages: Set<number>;
  onSelectPage: (page: number) => void;
  onClose: () => void;
}

function GridThumbnail({
  pdf,
  pageNumber,
  active,
  bookmarked,
  highlighted,
  hasInk,
  hasPin,
  onSelect,
}: {
  pdf: PDFDocumentProxy;
  pageNumber: number;
  active: boolean;
  bookmarked: boolean;
  highlighted: boolean;
  hasInk: boolean;
  hasPin: boolean;
  onSelect: () => void;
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
            const vp = page.getViewport({ scale: 0.34 });
            const ctx = el.getContext('2d');
            if (!ctx) return;
            el.width = vp.width;
            el.height = vp.height;
            await page.render({ canvasContext: ctx, canvas: el, viewport: vp }).promise;
            if (!cancelled) setRendered(true);
          } catch {}
        })();
      },
      { rootMargin: '200px' }
    );
    observer.observe(el);
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [pdf, pageNumber, rendered]);

  return (
    <button
      type="button"
      onClick={onSelect}
      className={`group relative flex flex-col items-center gap-2 rounded-2xl border p-2.5 transition-all hover:-translate-y-0.5 hover:shadow-md ${
        active
          ? 'border-[var(--accent)] bg-[var(--accent-soft)] ring-2 ring-[var(--accent)]/30'
          : 'border-[var(--border-color)] bg-[var(--bg-surface)]'
      }`}
    >
      <div className="relative flex aspect-[3/4] w-full items-center justify-center overflow-hidden rounded-lg bg-zinc-100 dark:bg-zinc-900">
        <canvas ref={canvasRef} className="max-h-full max-w-full bg-white object-contain shadow-xs" />
        <div className="absolute right-1.5 top-1.5 flex items-center gap-1">
          {bookmarked && (
            <span className="flex h-5 w-5 items-center justify-center rounded-full bg-amber-500 text-white shadow">
              <Bookmark className="h-2.5 w-2.5 fill-current" />
            </span>
          )}
          {highlighted && (
            <span className="flex h-5 w-5 items-center justify-center rounded-full bg-yellow-400 text-zinc-900 shadow">
              <Highlighter className="h-2.5 w-2.5" />
            </span>
          )}
          {hasInk && (
            <span className="flex h-5 w-5 items-center justify-center rounded-full bg-blue-600 text-white shadow">
              <PenTool className="h-2.5 w-2.5" />
            </span>
          )}
          {hasPin && (
            <span className="flex h-5 w-5 items-center justify-center rounded-full bg-emerald-600 text-white shadow">
              <StickyNote className="h-2.5 w-2.5" />
            </span>
          )}
        </div>
      </div>
      <span className="text-xs font-semibold text-[var(--text-secondary)]">p. {pageNumber}</span>
    </button>
  );
}

export function PageGridModal({
  open,
  lang,
  pdf,
  numPages,
  currentPage,
  bookmarkedPages,
  highlightedPages,
  inkPages,
  pinPages,
  onSelectPage,
  onClose,
}: PageGridModalProps) {
  const [filter, setFilter] = useState<'all' | 'bookmarked' | 'highlighted' | 'annotated'>('all');
  if (!open) return null;

  const pages = Array.from({ length: numPages }, (_, i) => i + 1).filter((p) => {
    if (filter === 'bookmarked') return bookmarkedPages.has(p);
    if (filter === 'highlighted') return highlightedPages.has(p);
    if (filter === 'annotated') return inkPages.has(p) || pinPages.has(p) || highlightedPages.has(p);
    return true;
  });

  const filterBtn = (key: typeof filter, label: string) => (
    <button
      type="button"
      onClick={() => setFilter(key)}
      className={`rounded-full px-3.5 py-1.5 text-xs font-medium transition-colors ${
        filter === key
          ? 'bg-[var(--text-primary)] text-[var(--bg-page)]'
          : 'bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
      }`}
    >
      {label}
    </button>
  );

  return (
    <div className="animate-fade-in fixed inset-0 z-50 flex flex-col bg-[var(--bg-page)]/95 backdrop-blur-md">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-color)] bg-[var(--bg-surface)] px-4 py-3.5 sm:px-6">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="mr-2 text-sm font-bold sm:text-base">
            {lang === 'ko' ? `페이지 전체 보기 (${numPages}p)` : `Page Overview (${numPages}p)`}
          </h2>
          {filterBtn('all', lang === 'ko' ? '전체' : 'All')}
          {filterBtn('bookmarked', lang === 'ko' ? `북마크 (${bookmarkedPages.size})` : `Bookmarked (${bookmarkedPages.size})`)}
          {filterBtn('highlighted', lang === 'ko' ? `형광펜 (${highlightedPages.size})` : `Highlighted (${highlightedPages.size})`)}
          {filterBtn('annotated', lang === 'ko' ? '필기됨' : 'Annotated')}
        </div>
        <button
          type="button"
          onClick={onClose}
          className="rounded-xl border border-[var(--border-color)] p-2 text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]"
        >
          <X className="h-4 w-4" />
        </button>
      </div>
      <div className="flex-1 overflow-y-auto p-4 sm:p-6">
        {pages.length === 0 ? (
          <div className="py-24 text-center text-sm text-[var(--text-muted)]">
            {lang === 'ko' ? '해당 조건의 페이지가 없습니다.' : 'No pages match this filter.'}
          </div>
        ) : (
          <div className="mx-auto grid max-w-6xl grid-cols-2 gap-4 sm:grid-cols-4 lg:grid-cols-6">
            {pages.map((p) => (
              <GridThumbnail
                key={p}
                pdf={pdf}
                pageNumber={p}
                active={p === currentPage}
                bookmarked={bookmarkedPages.has(p)}
                highlighted={highlightedPages.has(p)}
                hasInk={inkPages.has(p)}
                hasPin={pinPages.has(p)}
                onSelect={() => {
                  onSelectPage(p);
                  onClose();
                }}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
