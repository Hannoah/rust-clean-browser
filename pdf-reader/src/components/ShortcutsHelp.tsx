import { X } from 'lucide-react';
import type { SiteLang } from '../types';

const GROUPS: [string, string, [string, string, string][]][] = [
  [
    '읽기',
    'Reading',
    [
      ['← →', '이전 · 다음 쪽', 'Previous / next page'],
      ['↑ ↓', '위 · 아래로 스크롤', 'Scroll up / down'],
      ['Space', '다음 화면 (Shift: 이전)', 'Next screen (Shift: back)'],
      ['Home End', '첫 쪽 · 마지막 쪽', 'First / last page'],
      ['+ − 0', '확대 · 축소 · 화면 맞춤', 'Zoom in / out / fit'],
      ['F', '전체화면', 'Full screen'],
      ['Ctrl+S', 'PDF 저장 (Shift: 다른 이름)', 'Save PDF (Shift: Save As)'],
    ],
  ],
  [
    '찾기',
    'Finding',
    [
      ['C', '목차', 'Contents'],
      ['G', '전체 쪽 보기', 'All pages'],
      ['/  Ctrl+F', '본문 검색', 'Search'],
      ['B', '북마크', 'Bookmark'],
      ['N', '노트', 'Notes'],
    ],
  ],
  [
    '듣기',
    'Listening',
    [
      ['L', '듣기 시작 · 끝내기', 'Start / stop listening'],
      ['Space', '재생 · 일시정지 (듣는 중)', 'Play / pause'],
      ['[ ]', '이전 · 다음 문장', 'Previous / next sentence'],
    ],
  ],
  [
    '필기',
    'Annotating',
    [
      ['P', '펜', 'Pen'],
      ['H', '형광펜', 'Highlighter'],
      ['E', '지우개', 'Eraser'],
      ['T', '텍스트 상자', 'Text box'],
      ['S', '도형', 'Shapes'],
      ['Q', '올가미', 'Lasso'],
      ['V', '글자 선택', 'Select text'],
      ['Ctrl+Z', '되돌리기 (Shift: 다시)', 'Undo (Shift: redo)'],
      ['Esc', '닫기 · 필기 끝내기', 'Close / stop annotating'],
    ],
  ],
];

export function ShortcutsHelp({ lang, onClose }: { lang: SiteLang; onClose: () => void }) {
  const ko = lang === 'ko';
  return (
    <div className="animate-fade-in fixed inset-0 z-[60] flex items-center justify-center bg-black/40 p-4" onClick={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={ko ? '단축키' : 'Keyboard shortcuts'}
        onClick={(e) => e.stopPropagation()}
        className="max-h-full w-full max-w-2xl overflow-y-auto rounded-2xl border border-[var(--border-color)] bg-[var(--bg-surface)] p-5 shadow-2xl"
      >
        <div className="mb-3 flex items-center justify-between">
          <h2 className="text-sm font-bold text-[var(--ink-strong)]">{ko ? '단축키' : 'Keyboard shortcuts'}</h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={ko ? '닫기' : 'Close'}
            className="rounded-full p-1.5 text-[var(--text-muted)] hover:bg-[var(--bg-subtle)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="grid gap-x-8 gap-y-4 text-xs sm:grid-cols-2">
          {GROUPS.map(([titleKo, titleEn, rows]) => (
            <section key={titleEn}>
              <h3 className="mb-1.5 font-semibold text-[var(--accent)]">{ko ? titleKo : titleEn}</h3>
              <dl className="space-y-1">
                {rows.map(([keys, textKo, textEn]) => (
                  <div key={keys + textEn} className="flex items-center justify-between gap-3">
                    <dt className="text-[var(--text-secondary)]">{ko ? textKo : textEn}</dt>
                    <dd>
                      <kbd className="whitespace-pre rounded border border-[var(--border-color)] bg-[var(--bg-page)] px-1.5 py-0.5 font-mono-code text-[11px]">
                        {keys}
                      </kbd>
                    </dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}
