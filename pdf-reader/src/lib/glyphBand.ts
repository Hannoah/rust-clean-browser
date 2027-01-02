import { collectTextRuns } from './pdfTextSelection';

interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}
export interface Band {
  top: number;
  bottom: number;
}

/**
 * Where the letters really are inside a text box, read from the rendered page (client pixels).
 * Text layer boxes use a stand-in font, so they reach further below the letters than above them, by an
 * amount that differs per device. Returns null when the area doesn't look like one line of text.
 */
export function glyphBand(canvas: HTMLCanvasElement, box: Box): Band | null {
  const page = canvas.getBoundingClientRect();
  if (!page.width || !page.height || box.width < 4 || box.height < 4) return null;
  const k = canvas.height / page.height;
  const margin = box.height * 0.35;
  const x = Math.max(0, Math.round((box.left - page.left) * k));
  const y = Math.max(0, Math.round((box.top - margin - page.top) * k));
  const w = Math.min(canvas.width - x, Math.round(box.width * k));
  const h = Math.min(canvas.height - y, Math.round((box.height + margin * 2) * k));
  if (w < 4 || h < 4) return null;

  // A small copy: reading the page canvas directly can push it off the GPU
  const copy = document.createElement('canvas');
  copy.width = w;
  copy.height = h;
  const ctx = copy.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;
  ctx.drawImage(canvas, x, y, w, h, 0, 0, w, h);
  const { data } = ctx.getImageData(0, 0, w, h);

  const light = new Uint8Array(w * h);
  const histogram = new Uint32Array(256);
  for (let i = 0; i < light.length; i++) {
    const v = Math.round(0.299 * data[i * 4] + 0.587 * data[i * 4 + 1] + 0.114 * data[i * 4 + 2]);
    light[i] = v;
    histogram[v]++;
  }
  const background = histogram.indexOf(Math.max(...histogram));
  const rows: number[] = [];
  for (let j = 0; j < h; j++) {
    let ink = 0;
    for (let i = 0; i < w; i++) if (Math.abs(light[j * w + i] - background) > 60) ink++;
    rows.push(ink > w * 0.85 ? 0 : ink); // a full-width row is a table rule or box edge
  }

  // Grow from the busiest row of the box itself; the margins may show parts of the next line
  const from = Math.round(margin * k);
  let peak = from;
  for (let j = from; j < Math.min(h, h - from); j++) if (rows[j] > rows[peak]) peak = j;
  if (!rows[peak]) return null;
  const floor = Math.max(1, rows[peak] * 0.06);
  const gap = Math.max(1, Math.round(box.height * k * 0.12));
  const grow = (step: 1 | -1) => {
    let edge = peak;
    for (let j = peak + step; j >= 0 && j < h && Math.abs(j - edge) <= gap; j += step) if (rows[j] >= floor) edge = j;
    return edge;
  };
  const first = grow(-1);
  const last = grow(1) + 1;
  const height = (last - first) / k;
  if (height < box.height * 0.4 || height > box.height * 1.25) return null;
  return { top: page.top + (y + first) / k, bottom: page.top + (y + last) / k };
}

/** Moves selection boxes onto the letters they cover; boxes of one line share one height. */
export function fitToGlyphs(canvas: HTMLCanvasElement, boxes: Box[]): Box[] {
  const PAD = 1.5;
  const lines: { mid: number; reach: number; members: number[]; band: Band | null }[] = [];
  boxes.forEach((box, i) => {
    const band = glyphBand(canvas, box);
    const mid = box.top + box.height / 2;
    let line = lines.find((l) => Math.abs(l.mid - mid) < Math.min(l.reach, box.height * 0.4));
    if (!line) {
      line = { mid, reach: box.height * 0.4, members: [], band: null };
      lines.push(line);
    }
    line.members.push(i);
    if (band) {
      line.band = line.band
        ? { top: Math.min(line.band.top, band.top), bottom: Math.max(line.band.bottom, band.bottom) }
        : band;
    }
  });
  const fitted = [...boxes];
  for (const { members, band } of lines) {
    if (!band) continue;
    for (const i of members) {
      fitted[i] = { ...boxes[i], top: band.top - PAD, height: band.bottom - band.top + PAD * 2 };
    }
  }
  return fitted;
}

/** Middle of the line of text at a point, or null when the point isn't on (or just beside) one. */
export function textLineCenterAt(canvas: HTMLCanvasElement, layer: HTMLElement, x: number, y: number): number | null {
  const runs = collectTextRuns(layer);
  let best: DOMRect | null = null;
  let bestScore = Infinity;
  for (const { rect } of runs) {
    const dy = Math.abs(y - (rect.top + rect.height / 2));
    const dx = Math.max(rect.left - x, x - rect.right, 0);
    if (dy > rect.height * 0.7 || dx > 40) continue;
    const score = dy * 4 + dx;
    if (score < bestScore) {
      best = rect;
      bestScore = score;
    }
  }
  if (!best) return null;

  // Runs can be as short as one letter, which says little about the line: measure all of the line's runs
  const { top, height } = best;
  const line = runs
    .map((run) => run.rect)
    .filter((r) => Math.abs(r.top + r.height / 2 - (top + height / 2)) < height * 0.25);
  const left = Math.min(...line.map((r) => r.left));
  const right = Math.max(...line.map((r) => r.right));
  const band = glyphBand(canvas, { left, top, width: right - left, height });
  return band && (band.top + band.bottom) / 2;
}
