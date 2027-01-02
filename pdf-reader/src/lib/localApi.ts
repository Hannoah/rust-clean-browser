import type { PdfAnnotationStore, PdfMeta } from '../types';

export function getPdfToken(): string {
  const fileParam = new URLSearchParams(location.search).get('file') || '';
  const m = fileParam.match(/^\/pdf\/([^/]+)\//);
  return m ? decodeURIComponent(m[1]) : '';
}

export function getPdfFileUrl(): string {
  return new URLSearchParams(location.search).get('file') || '';
}

export function getInitialLang(): 'ko' | 'en' {
  const raw = (new URLSearchParams(location.search).get('lang') || '').toLowerCase();
  if (raw.startsWith('en') || raw.startsWith('zh') || raw.startsWith('ja')) return 'en';
  if (raw.startsWith('ko')) return 'ko';
  return navigator.language.toLowerCase().startsWith('ko') ? 'ko' : 'en';
}

export async function fetchMeta(token: string): Promise<PdfMeta> {
  if (!token) return { canOverwrite: false, fileName: 'document.pdf' };
  const res = await fetch(`/meta/${encodeURIComponent(token)}`, { cache: 'no-store' });
  if (!res.ok) return { canOverwrite: false, fileName: 'document.pdf' };
  const j = await res.json();
  return {
    canOverwrite: Boolean(j?.canOverwrite),
    fileName: String(j?.fileName || 'document.pdf'),
  };
}

export async function loadAnnotations(token: string): Promise<PdfAnnotationStore> {
  const empty: PdfAnnotationStore = {
    version: 1,
    lastPage: 1,
    bookmarks: [],
    notes: [],
    highlights: [],
    itemsByPage: {},
    pins: [],
  };
  if (!token) return empty;
  try {
    const res = await fetch(`/ann/${encodeURIComponent(token)}`, { cache: 'no-store' });
    if (!res.ok) return empty;
    const data = await res.json();
    return {
      version: 1,
      lastPage: Math.max(1, Number(data?.lastPage) || 1),
      bookmarks: Array.isArray(data?.bookmarks) ? data.bookmarks : [],
      notes: Array.isArray(data?.notes) ? data.notes : [],
      highlights: Array.isArray(data?.highlights) ? data.highlights : [],
      itemsByPage: data?.itemsByPage && typeof data.itemsByPage === 'object' ? data.itemsByPage : {},
      pins: Array.isArray(data?.pins) ? data.pins : [],
    };
  } catch {
    return empty;
  }
}

export async function saveAnnotations(
  token: string,
  store: PdfAnnotationStore,
  keepalive = false
): Promise<boolean> {
  if (!token) return false;
  try {
    const body = JSON.stringify({ ...store, version: 1 });
    const res = await fetch(`/ann/${encodeURIComponent(token)}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body,
      keepalive: keepalive && body.length < 60_000,
    });
    return res.ok;
  } catch {
    return false;
  }
}

export async function savePdfBytes(
  token: string,
  bytes: Uint8Array,
  mode: 'overwrite' | 'saveas'
): Promise<{ status: 'saved' | 'cancelled' | 'error'; fileName?: string; canOverwrite?: boolean; message?: string }> {
  if (!token) return { status: 'error', message: 'Missing PDF token' };
  const res = await fetch(`/save/${encodeURIComponent(token)}?mode=${mode}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/pdf' },
    body: bytes as unknown as BodyInit,
  });
  return res.json();
}
