import type { InkShape, InkStroke } from '../types';

type Pt = [number, number];

/** Smooth midpoint quadratic Bezier path for fluid handwriting */
export function smoothPath(points: Pt[], w: number, h: number): string {
  if (points.length === 0) return '';
  const at = (p: Pt) => `${(p[0] * w).toFixed(1)} ${(p[1] * h).toFixed(1)}`;
  if (points.length === 1) return `M ${at(points[0])} l 0.1 0.1`;
  let d = `M ${at(points[0])}`;
  for (let i = 1; i < points.length - 1; i++) {
    const mid: Pt = [(points[i][0] + points[i + 1][0]) / 2, (points[i][1] + points[i + 1][1]) / 2];
    d += ` Q ${at(points[i])} ${at(mid)}`;
  }
  return `${d} L ${at(points[points.length - 1])}`;
}

/** Pen pressure (0..1) to a width factor; 0.5 is the nominal width. */
const widthFactor = (pressure: number) => Math.min(1.5, Math.max(0.5, 0.5 + pressure));

/** Outline of a stroke whose width follows pen pressure, plus the thinnest width along it. */
export function pressureOutline(
  points: Pt[],
  pressures: number[],
  width: number,
  w: number,
  h: number
): { d: string; core: number } {
  const n = points.length;
  const px = points.map(([x, y]): Pt => [x * w, y * h]);
  // Average neighbours so sensor noise doesn't show up as lumps
  const radius = px.map((_, i) => {
    let sum = 0;
    let count = 0;
    for (let k = Math.max(0, i - 3); k <= Math.min(n - 1, i + 3); k++) {
      sum += widthFactor(pressures[k] ?? 0.5);
      count++;
    }
    return ((sum / count) * width) / 2;
  });
  const left: Pt[] = [];
  const right: Pt[] = [];
  for (let i = 0; i < n; i++) {
    const a = px[Math.max(0, i - 1)];
    const b = px[Math.min(n - 1, i + 1)];
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
    const nx = (-(b[1] - a[1]) / len) * radius[i];
    const ny = ((b[0] - a[0]) / len) * radius[i];
    left.push([px[i][0] + nx, px[i][1] + ny]);
    right.push([px[i][0] - nx, px[i][1] - ny]);
  }
  const back = smoothPath(right.reverse(), 1, 1).replace(/^M/, 'L');
  return { d: `${smoothPath(left, 1, 1)} ${back} Z`, core: 2 * Math.min(...radius) };
}

/**
 * Draw-and-hold: turns a rough line, circle or box into a clean one. Works in page pixels so that
 * circles are judged as they look. Returns null when the drawing isn't clearly one of them.
 */
export function recognizeShape(stroke: InkStroke, w: number, h: number): InkStroke | InkShape | null {
  const px = stroke.points.map(([x, y]): Pt => [x * w, y * h]);
  if (px.length < 3) return null;
  let length = 0;
  for (let i = 1; i < px.length; i++) length += Math.hypot(px[i][0] - px[i - 1][0], px[i][1] - px[i - 1][1]);
  if (length < 30) return null;
  const first = px[0];
  const last = px[px.length - 1];
  const chord = Math.hypot(last[0] - first[0], last[1] - first[1]);

  if (chord / length > 0.92) {
    return {
      ...stroke,
      points: [stroke.points[0], stroke.points[stroke.points.length - 1]],
      pressures: undefined,
      straight: true,
    };
  }
  if (stroke.tool === 'highlighter' || chord > length * 0.2) return null;

  const xs = px.map((p) => p[0]);
  const ys = px.map((p) => p[1]);
  const [minX, maxX, minY, maxY] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const rx = (maxX - minX) / 2;
  const ry = (maxY - minY) / 2;
  if (rx < 8 || ry < 8) return null;
  let ellipseError = 0;
  let rectError = 0;
  for (const [x, y] of px) {
    const u = (x - minX) / rx - 1;
    const v = (y - minY) / ry - 1;
    ellipseError += Math.abs(Math.hypot(u, v) - 1);
    rectError += 1 - Math.max(Math.abs(u), Math.abs(v));
  }
  ellipseError /= px.length;
  rectError /= px.length;
  if (Math.min(ellipseError, rectError) > 0.12) return null;
  return {
    id: stroke.id,
    tool: 'shape',
    shapeType: ellipseError <= rectError ? 'ellipse' : 'rect',
    color: stroke.color,
    width: stroke.width,
    start: [minX / w, minY / h],
    end: [maxX / w, maxY / h],
    fill: false,
  };
}

export function insidePolygon([x, y]: Pt, polygon: Pt[]): boolean {
  let inside = false;
  for (let i = 0, j = polygon.length - 1; i < polygon.length; j = i++) {
    const [xi, yi] = polygon[i];
    const [xj, yj] = polygon[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}
