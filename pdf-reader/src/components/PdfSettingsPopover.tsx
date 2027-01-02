import { Download, LayoutGrid, Maximize2, Minimize2, Save, ZoomIn, ZoomOut } from 'lucide-react';
import type { SiteLang } from '../types';
import type { ReaderTheme } from './AnnotatedPdfPage';

export type PdfLayoutMode = 'spread' | 'scroll' | 'single';

interface PdfSettingsPopoverProps {
  open: boolean;
  lang: SiteLang;
  layoutMode: PdfLayoutMode;
  onChangeLayout: (m: PdfLayoutMode) => void;
  scale: number;
  onChangeScale: (fn: (s: number) => number) => void;
  onResetScale: () => void;
  readerTheme: ReaderTheme;
  onChangeTheme: (t: ReaderTheme) => void;
  fullscreen: boolean;
  onToggleFullscreen: () => void;
  onOpenGrid: () => void;
  onOpenShortcuts: () => void;
  canOverwrite: boolean;
  onSave: (mode: 'overwrite' | 'saveas') => void;
  onClose: () => void;
}

export function PdfSettingsPopover({
  open,
  lang,
  layoutMode,
  onChangeLayout,
  scale,
  onChangeScale,
  onResetScale,
  readerTheme,
  onChangeTheme,
  fullscreen,
  onToggleFullscreen,
  onOpenGrid,
  onOpenShortcuts,
  canOverwrite,
  onSave,
  onClose,
}: PdfSettingsPopoverProps) {
  if (!open) return null;

  return (
    <div
      onClick={(e) => e.stopPropagation()}
      className="animate-pop-in absolute right-0 top-full z-50 mt-2 w-72 origin-top-right space-y-4 rounded-2xl border border-[var(--border-color)] bg-[var(--bg-surface)] p-4 text-xs shadow-2xl"
    >
      <div className="space-y-1.5">
        <p className="text-[11px] font-semibold text-[var(--text-muted)]">
          {lang === 'ko' ? '페이지 보기' : 'Layout'}
        </p>
        <div className="grid grid-cols-3 gap-1 rounded-xl bg-[var(--bg-subtle)] p-1">
          {(
            [
              ['spread', lang === 'ko' ? '양면 보기' : 'Spread'],
              ['scroll', lang === 'ko' ? '연속 스크롤' : 'Scroll'],
              ['single', lang === 'ko' ? '단면' : 'Single'],
            ] as [PdfLayoutMode, string][]
          ).map(([mode, label]) => (
            <button
              key={mode}
              onClick={() => onChangeLayout(mode)}
              className={`rounded-lg py-1.5 font-medium transition-colors ${
                layoutMode === mode
                  ? 'bg-[var(--bg-surface)] text-[var(--ink-strong)] shadow-xs'
                  : 'text-[var(--text-secondary)]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="space-y-1.5">
        <div className="flex items-center justify-between">
          <span className="text-[11px] font-semibold text-[var(--text-muted)]">
            {lang === 'ko' ? '확대 / 축소' : 'Zoom'}
          </span>
          <button
            data-key="0"
            aria-label={lang === 'ko' ? '화면 맞춤' : 'Fit'}
            onClick={onResetScale}
            className="text-[11px] font-semibold text-[var(--accent)] hover:underline"
          >
            {lang === 'ko' ? '화면 맞춤' : 'Reset Fit'}
          </button>
        </div>
        <div className="flex items-center justify-between rounded-xl border border-[var(--border-color)] px-2 py-1">
          <button
            data-key="-"
            aria-label={lang === 'ko' ? '축소' : 'Zoom out'}
            onClick={() => onChangeScale((s) => Math.max(0.5, Number((s - 0.05).toFixed(2))))}
            className="rounded-lg p-1.5 hover:bg-[var(--bg-subtle)]"
          >
            <ZoomOut className="h-3.5 w-3.5" />
          </button>
          <span className="font-mono-code font-semibold">{Math.round(scale * 100)}%</span>
          <button
            data-key="+"
            aria-label={lang === 'ko' ? '확대' : 'Zoom in'}
            onClick={() => onChangeScale((s) => Math.min(3.0, Number((s + 0.05).toFixed(2))))}
            className="rounded-lg p-1.5 hover:bg-[var(--bg-subtle)]"
          >
            <ZoomIn className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <div className="space-y-1.5">
        <p className="text-[11px] font-semibold text-[var(--text-muted)]">
          {lang === 'ko' ? '종이 테마' : 'Paper Theme'}
        </p>
        <div className="grid grid-cols-3 gap-2">
          {(
            [
              ['light', lang === 'ko' ? '라이트' : 'Light', '#FFFFFF', '#111111'],
              ['sepia', lang === 'ko' ? '세피아' : 'Sepia', '#F4ECD8', '#3B2E26'],
              ['dark', lang === 'ko' ? '다크' : 'Dark', '#18181B', '#F4F4F0'],
            ] as [ReaderTheme, string, string, string][]
          ).map(([t, label, bg, fg]) => (
            <button
              key={t}
              onClick={() => onChangeTheme(t)}
              style={{ backgroundColor: bg, color: fg }}
              className={`rounded-xl border py-2 font-semibold transition-all ${
                readerTheme === t
                  ? 'border-transparent ring-2 ring-[var(--accent)]'
                  : 'border-[var(--border-color)]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="grid grid-cols-4 gap-1 border-t border-[var(--border-color)] pt-2">
        <button
          data-key="G"
          data-tip={lang === 'ko' ? '전체 쪽 보기' : 'All pages'}
          onClick={() => {
            onClose();
            onOpenGrid();
          }}
          className="flex flex-col items-center gap-1 rounded-xl p-2 text-[11px] hover:bg-[var(--bg-subtle)]"
        >
          <LayoutGrid className="h-4 w-4" />
          <span>{lang === 'ko' ? '전체 쪽' : 'Grid'}</span>
        </button>
        <button
          data-key="F"
          data-tip={lang === 'ko' ? '전체화면' : 'Full screen'}
          onClick={() => {
            onClose();
            onToggleFullscreen();
          }}
          className="flex flex-col items-center gap-1 rounded-xl p-2 text-[11px] hover:bg-[var(--bg-subtle)]"
        >
          {fullscreen ? <Minimize2 className="h-4 w-4" /> : <Maximize2 className="h-4 w-4" />}
          <span>{lang === 'ko' ? '전체화면' : 'Full'}</span>
        </button>
        <button
          data-key="Ctrl+S"
          data-tip={canOverwrite ? (lang === 'ko' ? '필기 포함 덮어쓰기' : 'Overwrite PDF') : (lang === 'ko' ? '필기 포함 저장' : 'Save PDF')}
          onClick={() => {
            onClose();
            onSave('overwrite');
          }}
          className="flex flex-col items-center gap-1 rounded-xl p-2 text-[11px] hover:bg-[var(--bg-subtle)]"
        >
          <Save className="h-4 w-4" />
          <span>{lang === 'ko' ? '저장' : 'Save'}</span>
        </button>
        <button
          data-key="Ctrl+Shift+S"
          data-tip={lang === 'ko' ? '다른 이름으로 저장' : 'Save As'}
          onClick={() => {
            onClose();
            onSave('saveas');
          }}
          className="flex flex-col items-center gap-1 rounded-xl p-2 text-[11px] hover:bg-[var(--bg-subtle)]"
        >
          <Download className="h-4 w-4" />
          <span>{lang === 'ko' ? '새 저장' : 'Save As'}</span>
        </button>
      </div>

      <button
        type="button"
        onClick={() => {
          onClose();
          onOpenShortcuts();
        }}
        className="flex w-full items-center justify-between rounded-xl px-2 py-1.5 text-[11px] hover:bg-[var(--bg-subtle)]"
      >
        <span>{lang === 'ko' ? '단축키 보기' : 'Keyboard shortcuts'}</span>
        <kbd className="rounded border border-[var(--border-color)] px-1.5 font-mono-code">?</kbd>
      </button>
    </div>
  );
}
