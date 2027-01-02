/**
 * Keeps text selection steady on PDF.js text layers.
 */
const layers = new Map<HTMLElement, HTMLElement>();
let abort: AbortController | null = null;

function reset(end: HTMLElement, layer: HTMLElement) {
  layer.append(end);
  layer.classList.remove('selecting');
}

function enableGlobalListeners() {
  if (abort) return;
  abort = new AbortController();
  const { signal } = abort;
  let pointerDown = false;
  let prevRange: Range | null = null;

  const release = () => {
    pointerDown = false;
    layers.forEach(reset);
  };
  document.addEventListener('pointerdown', () => { pointerDown = true; }, { signal });
  document.addEventListener('pointerup', release, { signal });
  window.addEventListener('blur', release, { signal });
  document.addEventListener('keyup', () => { if (!pointerDown) layers.forEach(reset); }, { signal });

  document.addEventListener(
    'selectionchange',
    () => {
      const sel = document.getSelection();
      if (!sel || sel.rangeCount === 0 || sel.isCollapsed) {
        prevRange = null;
        if (!pointerDown) layers.forEach(reset);
        return;
      }
      const range = sel.getRangeAt(0);
      for (const [layer, end] of layers) {
        if (range.intersectsNode(layer)) layer.classList.add('selecting');
        else reset(end, layer);
      }

      const modifyStart =
        !!prevRange &&
        (range.compareBoundaryPoints(Range.END_TO_END, prevRange) === 0 ||
          range.compareBoundaryPoints(Range.START_TO_END, prevRange) === 0);
      let anchor: Node | null = modifyStart ? range.startContainer : range.endContainer;
      if (anchor.nodeType === Node.TEXT_NODE) anchor = anchor.parentNode;
      if (!modifyStart && range.endOffset === 0) {
        while (anchor && !layers.has(anchor as HTMLElement)) {
          anchor = anchor.previousSibling;
          if (!anchor || (anchor.childNodes.length && !(anchor as HTMLElement).classList.contains('endOfContent'))) break;
        }
      }
      const layer = anchor?.parentElement?.closest<HTMLElement>('.pdf-text-layer');
      const end = layer && layers.get(layer);
      if (anchor && end && anchor !== end) {
        anchor.parentElement!.insertBefore(end, modifyStart ? anchor : anchor.nextSibling);
      }
      prevRange = range.cloneRange();
    },
    { signal }
  );
}

/** Call once the text layer has rendered; returns a cleanup function. */
export function stabilizeTextLayer(layer: HTMLElement): () => void {
  const end = document.createElement('div');
  end.className = 'endOfContent';
  layer.append(end);
  const onMouseDown = (e: MouseEvent) => {
    const span = (e.target as HTMLElement).closest?.('span');
    if (span && layer.contains(span)) span.after(end);
    layer.classList.add('selecting');
  };
  layer.addEventListener('mousedown', onMouseDown);
  layers.set(layer, end);
  enableGlobalListeners();
  return () => {
    layer.removeEventListener('mousedown', onMouseDown);
    layers.delete(layer);
    end.remove();
    if (layers.size === 0) {
      abort?.abort();
      abort = null;
    }
  };
}

export interface TextRun {
  node: Text;
  rect: DOMRect;
}
export interface TextCaret {
  node: Text;
  offset: number;
}

export function collectTextRuns(layer: HTMLElement): TextRun[] {
  const runs: TextRun[] = [];
  const walker = document.createTreeWalker(layer, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode as Text;
    if (!node.data.trim()) continue;
    const rect = node.parentElement!.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) runs.push({ node, rect });
  }
  return runs;
}

export function caretNear(
  runs: TextRun[],
  x: number,
  y: number,
  maxDistance = Infinity
): TextCaret | null {
  const dyOf = (r: DOMRect) => Math.max(r.top - y, 0, y - r.bottom);
  const dxOf = (r: DOMRect) => Math.max(r.left - x, 0, x - r.right);
  let minDy = Infinity;
  for (const { rect } of runs) minDy = Math.min(minDy, dyOf(rect));
  let best: TextRun | null = null;
  let bestDx = Infinity;
  for (const run of runs) {
    if (dyOf(run.rect) > minDy + 1) continue;
    const dx = dxOf(run.rect);
    if (dx < bestDx) {
      best = run;
      bestDx = dx;
    }
  }
  if (!best || Math.hypot(bestDx, minDy) > maxDistance) return null;

  const range = document.createRange();
  let lo = 0;
  let hi = best.node.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    range.setStart(best.node, mid);
    range.setEnd(best.node, mid + 1);
    const r = range.getBoundingClientRect();
    if (x > r.left + r.width / 2) lo = mid + 1;
    else hi = mid;
  }
  return { node: best.node, offset: lo };
}
