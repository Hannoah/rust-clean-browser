import React, { useEffect, useRef, useState } from 'react';
import { EditorContent, useEditor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import Underline from '@tiptap/extension-underline';
import Highlight from '@tiptap/extension-highlight';
import TaskList from '@tiptap/extension-task-list';
import TaskItem from '@tiptap/extension-task-item';
import Placeholder from '@tiptap/extension-placeholder';
import {
  Bold,
  CheckSquare,
  Code,
  Download,
  Highlighter,
  Italic,
  List,
  Quote,
  Sparkles,
  StickyNote,
  X,
} from 'lucide-react';
import type { HighlightItem, NoteItem, SiteLang } from '../types';

interface StudyNotesPanelProps {
  lang: SiteLang;
  bookId: string;
  bookTitle: string;
  currentPage: number;
  notes: NoteItem[];
  highlights: HighlightItem[];
  onSaveNote: (pageNumber: number, contentHtml: string) => Promise<void>;
  onClose?: () => void;
}

function escapeHtml(raw: string): string {
  return String(raw || '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export function StudyNotesPanel({
  lang,
  bookId,
  bookTitle,
  currentPage,
  notes,
  highlights,
  onSaveNote,
  onClose,
}: StudyNotesPanelProps) {
  const [scope, setScope] = useState<'page' | 'book'>('page');
  const [saveState, setSaveState] = useState<'saved' | 'saving' | ''>('');
  const lastLoadedKeyRef = useRef<string>('');
  const targetPage = scope === 'book' ? 0 : currentPage;

  const getInitialContent = (pg: number) => {
    const dbNote = notes.find((n) => n.page_number === pg);
    if (dbNote?.content) return dbNote.content;
    try {
      return localStorage.getItem(`rcb-pdf-note-${bookId}-${pg}`) || '';
    } catch {
      return '';
    }
  };

  const editor = useEditor({
    extensions: [
      StarterKit,
      Underline,
      Highlight.configure({ multicolor: false }),
      TaskList,
      TaskItem.configure({ nested: true }),
      Placeholder.configure({
        placeholder:
          lang === 'ko'
            ? '핵심 요약, 질문, 체크리스트를 자유롭게 필기하세요...'
            : 'Write structured takeaways, questions, and checklists...',
      }),
    ],
    content: getInitialContent(targetPage),
    editorProps: {
      attributes: {
        class: 'editorial-prose text-sm min-h-[260px] focus:outline-none',
      },
    },
    onUpdate: ({ editor: ed }) => {
      const html = ed.getHTML();
      try {
        localStorage.setItem(`noah-pdf-note-${bookId}-${targetPage}`, html);
      } catch {}
      setSaveState('saving');
    },
  });

  // Sync editor content ONLY when switching book/page/scope (avoid overwriting active typing on async save)
  useEffect(() => {
    if (!editor) return;
    const key = `${bookId}:${targetPage}`;
    if (lastLoadedKeyRef.current === key) return;
    lastLoadedKeyRef.current = key;
    const nextContent = getInitialContent(targetPage);
    if (editor.getHTML() !== nextContent) {
      editor.commands.setContent(nextContent || '', false);
    }
    setSaveState('');
  }, [targetPage, bookId, editor, notes]);

  // Debounced persist + flush pending edit on page switch / unmount
  useEffect(() => {
    if (saveState !== 'saving' || !editor) return;
    const html = editor.getHTML();
    let flushed = false;
    const flush = async () => {
      if (flushed) return;
      flushed = true;
      try {
        await onSaveNote(targetPage, html);
        setSaveState('saved');
      } catch {
        setSaveState('');
      }
    };
    const timer = setTimeout(flush, 800);
    return () => {
      clearTimeout(timer);
      void flush();
    };
  }, [saveState, targetPage, editor, onSaveNote]);

  const insertPageRef = () => {
    editor?.chain().focus().insertContent(`<strong>[p. ${currentPage}]</strong> `).run();
  };

  const importPageHighlights = () => {
    if (!editor) return;
    const pageHls = highlights.filter((h) => h.page_number === currentPage);
    if (pageHls.length === 0) return;
    const blocks = pageHls
      .map(
        (h) =>
          `<blockquote><p>${escapeHtml(h.quote)}</p></blockquote>${h.note ? `<p>→ ${escapeHtml(h.note)}</p>` : ''}`
      )
      .join('');
    editor.chain().focus().insertContent(blocks).run();
  };

  const exportMarkdown = () => {
    const lines: string[] = [`# ${bookTitle} — Study Notes\n`];
    if (highlights.length > 0) {
      lines.push('## Highlights');
      for (const h of highlights) {
        lines.push(`- **[p. ${h.page_number}]** "${h.quote}"${h.note ? ` — _${h.note}_` : ''}`);
      }
      lines.push('');
    }
    lines.push('## Notes');
    const sorted = [...notes].sort((a, b) => a.page_number - b.page_number);
    for (const n of sorted) {
      const plain = n.content.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();
      if (!plain) continue;
      lines.push(`### ${n.page_number === 0 ? 'Book Overview' : `Page ${n.page_number}`}`);
      lines.push(plain + '\n');
    }
    const blob = new Blob([lines.join('\n')], { type: 'text/markdown;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `${bookTitle}-notes.md`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  if (!editor) return null;

  const btn = (active?: boolean) =>
    `rounded-md p-1.5 transition-colors ${
      active
        ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
        : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
    }`;

  const pageHighlightCount = highlights.filter((h) => h.page_number === currentPage).length;

  return (
    <div className="flex h-full flex-col bg-[var(--bg-surface)]">
      {/* Header */}
      <div className="flex items-center justify-between border-b border-[var(--border-color)] px-4 py-3">
        <div className="flex items-center gap-2 text-xs font-semibold">
          <StickyNote className="h-4 w-4 text-[var(--accent)]" />
          <span>{lang === 'ko' ? '스터디 노트' : 'Study Notes'}</span>
        </div>
        <div className="flex items-center gap-2">
          {saveState && (
            <span className="text-[11px] text-[var(--text-muted)]">
              {saveState === 'saving'
                ? lang === 'ko' ? '저장 중...' : 'Saving...'
                : lang === 'ko' ? '저장됨' : 'Saved'}
            </span>
          )}
          <button
            type="button"
            onClick={exportMarkdown}
            className="rounded-md p-1 text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)]"
            title={lang === 'ko' ? '노트 & 형광펜 내보내기 (.md)' : 'Export Notes (.md)'}
          >
            <Download className="h-3.5 w-3.5" />
          </button>
          {onClose && (
            <button
              type="button"
              onClick={onClose}
              className="rounded-md p-1 text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)]"
              title={lang === 'ko' ? '닫기' : 'Close'}
              aria-label={lang === 'ko' ? '닫기' : 'Close'}
            >
              <X className="h-4 w-4" />
            </button>
          )}
        </div>
      </div>

      {/* Scope Tabs */}
      <div className="grid grid-cols-2 border-b border-[var(--border-color)] p-1 text-xs">
        <button
          type="button"
          onClick={() => setScope('page')}
          className={`rounded-md py-1.5 font-medium ${
            scope === 'page' ? 'bg-[var(--bg-subtle)] text-[var(--text-primary)]' : 'text-[var(--text-muted)]'
          }`}
        >
          {lang === 'ko' ? `현재 페이지 (p.${currentPage})` : `Page ${currentPage}`}
        </button>
        <button
          type="button"
          onClick={() => setScope('book')}
          className={`rounded-md py-1.5 font-medium ${
            scope === 'book' ? 'bg-[var(--bg-subtle)] text-[var(--text-primary)]' : 'text-[var(--text-muted)]'
          }`}
        >
          {lang === 'ko' ? '전체 요약' : 'Book Overview'}
        </button>
      </div>

      {/* Rich Formatting Bar */}
      <div className="flex flex-wrap items-center gap-0.5 border-b border-[var(--border-color)] px-2.5 py-1.5">
        <button type="button" onClick={() => editor.chain().focus().toggleBold().run()} className={btn(editor.isActive('bold'))}>
          <Bold className="h-3.5 w-3.5" />
        </button>
        <button type="button" onClick={() => editor.chain().focus().toggleItalic().run()} className={btn(editor.isActive('italic'))}>
          <Italic className="h-3.5 w-3.5" />
        </button>
        <button type="button" onClick={() => editor.chain().focus().toggleHighlight().run()} className={btn(editor.isActive('highlight'))}>
          <Highlighter className="h-3.5 w-3.5" />
        </button>
        <button type="button" onClick={() => editor.chain().focus().toggleBulletList().run()} className={btn(editor.isActive('bulletList'))}>
          <List className="h-3.5 w-3.5" />
        </button>
        <button type="button" onClick={() => editor.chain().focus().toggleTaskList().run()} className={btn(editor.isActive('taskList'))}>
          <CheckSquare className="h-3.5 w-3.5" />
        </button>
        <button type="button" onClick={() => editor.chain().focus().toggleBlockquote().run()} className={btn(editor.isActive('blockquote'))}>
          <Quote className="h-3.5 w-3.5" />
        </button>
        <button type="button" onClick={() => editor.chain().focus().toggleCodeBlock().run()} className={btn(editor.isActive('codeBlock'))}>
          <Code className="h-3.5 w-3.5" />
        </button>
      </div>

      {/* Quick Study Actions */}
      <div className="flex items-center gap-1.5 border-b border-[var(--border-color)] bg-[var(--bg-page)] px-3 py-1.5 text-[11px]">
        <button
          type="button"
          onClick={insertPageRef}
          className="rounded-md border border-[var(--border-color)] bg-[var(--bg-surface)] px-2 py-0.5 font-medium hover:border-[var(--accent)]"
        >
          + [p.{currentPage}]
        </button>
        {pageHighlightCount > 0 && (
          <button
            type="button"
            onClick={importPageHighlights}
            className="inline-flex items-center gap-1 rounded-md bg-[var(--accent-soft)] px-2 py-0.5 font-medium text-[var(--accent)] hover:opacity-85"
          >
            <Sparkles className="h-3 w-3" />
            {lang === 'ko'
              ? `형광펜 ${pageHighlightCount}개 가져오기`
              : `Import ${pageHighlightCount} highlights`}
          </button>
        )}
      </div>

      {/* Rich Note Canvas */}
      <div className="flex-1 overflow-y-auto p-4">
        <EditorContent editor={editor} />
      </div>
    </div>
  );
}
