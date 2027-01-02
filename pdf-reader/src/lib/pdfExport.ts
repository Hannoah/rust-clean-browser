import { LineCapStyle, PDFDocument, rgb } from 'pdf-lib';
import type {
  CanvasTextBox,
  HighlightItem,
  HighlightRect,
  InkShape,
  InkStroke,
  PageCanvasItem,
  PinItem,
} from '../types';

function hexToRgb(hex: string) {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec((hex || '').trim());
  if (!m) return rgb(0.09, 0.09, 0.11);
  return rgb(parseInt(m[1], 16) / 255, parseInt(m[2], 16) / 255, parseInt(m[3], 16) / 255);
}

/** Rasterizes a text box (or pin badge) to PNG so Korean/CJK/emoji text renders accurately in saved PDFs. */
async function renderTextBoxPng(tb: CanvasTextBox): Promise<{ bytes: Uint8Array; w: number; h: number } | null> {
  const text = tb.text || '';
  if (!text.trim()) return null;
  const dpr = 2;
  const fontSize = tb.fontSize || 14;
  const font = `500 ${fontSize}px -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans KR", sans-serif`;
  const padX = 10;
  const padY = 6;
  const lineH = fontSize * 1.4;
  const maxW = 240;

  const tmp = document.createElement('canvas');
  const tctx = tmp.getContext('2d');
  if (!tctx) return null;
  tctx.font = font;

  const lines: string[] = [];
  for (const para of text.split('\n')) {
    let cur = '';
    for (const ch of Array.from(para)) {
      const next = cur + ch;
      if (cur && tctx.measureText(next).width > maxW - padX * 2) {
        lines.push(cur);
        cur = ch;
      } else {
        cur = next;
      }
    }
    lines.push(cur);
  }
  const w = Math.ceil(Math.min(maxW, Math.max(40, ...lines.map((l) => tctx.measureText(l).width + padX * 2))));
  const h = Math.ceil(lines.length * lineH + padY * 2);

  const canvas = document.createElement('canvas');
  canvas.width = w * dpr;
  canvas.height = h * dpr;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  ctx.scale(dpr, dpr);

  if (tb.bg === 'paper' || tb.bg === 'yellow') {
    ctx.fillStyle = tb.bg === 'yellow' ? 'rgba(254, 243, 199, 0.96)' : 'rgba(255, 255, 255, 0.96)';
    ctx.strokeStyle = tb.bg === 'yellow' ? '#fcd34d' : '#e4e4e7';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.roundRect(0.5, 0.5, w - 1, h - 1, 6);
    ctx.fill();
    ctx.stroke();
  }
  ctx.font = font;
  ctx.fillStyle = tb.color || '#18181B';
  ctx.textBaseline = 'top';
  lines.forEach((line, i) => ctx.fillText(line, padX, padY + i * lineH));

  const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/png'));
  if (!blob) return null;
  return { bytes: new Uint8Array(await blob.arrayBuffer()), w, h };
}

function drawStroke(
  page: ReturnType<PDFDocument['getPage']>,
  stroke: InkStroke,
  w: number,
  h: number
) {
  const color = hexToRgb(stroke.color);
  const opacity = stroke.tool === 'highlighter' ? 0.36 : 0.92;
  const baseThick = Math.max(0.5, stroke.width * 0.75);
  const pts = stroke.points;
  if (pts.length === 0) return;
  if (pts.length === 1) {
    page.drawCircle({
      x: pts[0][0] * w,
      y: (1 - pts[0][1]) * h,
      size: baseThick / 2,
      color,
      opacity,
    });
    return;
  }
  for (let i = 1; i < pts.length; i++) {
    const p0 = pts[i - 1];
    const p1 = pts[i];
    const pressure = stroke.pressures ? ((stroke.pressures[i - 1] ?? 0.5) + (stroke.pressures[i] ?? 0.5)) / 2 : 0.5;
    const thickness = stroke.pressures ? baseThick * Math.min(1.5, Math.max(0.5, 0.5 + pressure)) : baseThick;
    page.drawLine({
      start: { x: p0[0] * w, y: (1 - p0[1]) * h },
      end: { x: p1[0] * w, y: (1 - p1[1]) * h },
      thickness,
      color,
      opacity,
      lineCap: LineCapStyle.Round,
    });
  }
}

function drawShape(
  page: ReturnType<PDFDocument['getPage']>,
  shape: InkShape,
  w: number,
  h: number
) {
  const color = hexToRgb(shape.color);
  const thickness = Math.max(0.6, shape.width * 0.75);
  const x1 = shape.start[0] * w;
  const y1 = (1 - shape.start[1]) * h;
  const x2 = shape.end[0] * w;
  const y2 = (1 - shape.end[1]) * h;

  if (shape.shapeType === 'line') {
    page.drawLine({ start: { x: x1, y: y1 }, end: { x: x2, y: y2 }, thickness, color, opacity: 0.92, lineCap: LineCapStyle.Round });
  } else if (shape.shapeType === 'arrow') {
    page.drawLine({ start: { x: x1, y: y1 }, end: { x: x2, y: y2 }, thickness, color, opacity: 0.92, lineCap: LineCapStyle.Round });
    const angle = Math.atan2(y2 - y1, x2 - x1);
    const head = Math.max(8, thickness * 4);
    for (const side of [-Math.PI / 6, Math.PI / 6]) {
      page.drawLine({
        start: { x: x2, y: y2 },
        end: { x: x2 - head * Math.cos(angle + side), y: y2 - head * Math.sin(angle + side) },
        thickness,
        color,
        opacity: 0.92,
        lineCap: LineCapStyle.Round,
      });
    }
  } else if (shape.shapeType === 'rect') {
    page.drawRectangle({
      x: Math.min(x1, x2),
      y: Math.min(y1, y2),
      width: Math.abs(x2 - x1),
      height: Math.abs(y2 - y1),
      borderColor: color,
      borderWidth: thickness,
      borderOpacity: 0.92,
      ...(shape.fill === false ? {} : { color, opacity: 0.08 }),
    });
  } else {
    page.drawEllipse({
      x: (x1 + x2) / 2,
      y: (y1 + y2) / 2,
      xScale: Math.abs(x2 - x1) / 2,
      yScale: Math.abs(y2 - y1) / 2,
      borderColor: color,
      borderWidth: thickness,
      borderOpacity: 0.92,
      ...(shape.fill === false ? {} : { color, opacity: 0.08 }),
    });
  }
}

/**
 * Produces a downloadable/overwritable PDF with all reader highlights, underlines,
 * freehand ink, shapes, text boxes, and sticky-note pin markers baked into the pages.
 */
export async function exportAnnotatedPdf(
  sourceBytes: Uint8Array,
  highlights: HighlightItem[],
  itemsByPage: Record<number, PageCanvasItem[]>,
  pins: PinItem[]
): Promise<Uint8Array> {
  const hasAny =
    highlights.length > 0 ||
    pins.length > 0 ||
    Object.values(itemsByPage).some((arr) => Array.isArray(arr) && arr.length > 0);
  if (!hasAny) return sourceBytes;

  const pdfDoc = await PDFDocument.load(sourceBytes, { ignoreEncryption: true });
  const pages = pdfDoc.getPages();

  // 1. Text highlights & underlines
  for (const hl of highlights) {
    const page = pages[hl.page_number - 1];
    if (!page) continue;
    const { width: w, height: h } = page.getSize();
    let rects: HighlightRect[] = [];
    try {
      rects = JSON.parse(hl.rects_json);
    } catch {}
    const color = hexToRgb(hl.color);
    for (const r of rects) {
      if (hl.style === 'underline') {
        const y = (1 - (r.y + r.h)) * h;
        page.drawLine({
          start: { x: r.x * w, y },
          end: { x: (r.x + r.w) * w, y },
          thickness: 1.5,
          color,
          opacity: 0.9,
        });
      } else {
        page.drawRectangle({
          x: r.x * w,
          y: (1 - (r.y + r.h)) * h,
          width: r.w * w,
          height: r.h * h,
          color,
          opacity: 0.35,
        });
      }
    }
  }

  // 2. Canvas ink, shapes & text boxes
  for (const [pgKey, items] of Object.entries(itemsByPage)) {
    const page = pages[Number(pgKey) - 1];
    if (!page || !Array.isArray(items)) continue;
    const { width: w, height: h } = page.getSize();
    for (const item of items) {
      if (item.tool === 'pen' || item.tool === 'highlighter') {
        drawStroke(page, item, w, h);
      } else if (item.tool === 'shape') {
        drawShape(page, item, w, h);
      } else if (item.tool === 'textbox') {
        const rendered = await renderTextBoxPng(item);
        if (!rendered) continue;
        const img = await pdfDoc.embedPng(rendered.bytes);
        const scale = Math.min(1, w / 612);
        const drawW = rendered.w * scale;
        const drawH = rendered.h * scale;
        page.drawImage(img, {
          x: item.x * w,
          y: (1 - item.y) * h - drawH,
          width: drawW,
          height: drawH,
        });
      }
    }
  }

  // 3. Sticky-note pin badges
  for (const pin of pins) {
    const page = pages[pin.page_number - 1];
    if (!page) continue;
    const { width: w, height: h } = page.getSize();
    page.drawCircle({
      x: pin.x * w,
      y: (1 - pin.y) * h,
      size: 7,
      color: hexToRgb(pin.color || '#F59E0B'),
      borderColor: rgb(1, 1, 1),
      borderWidth: 1.5,
      opacity: 0.95,
    });
  }

  return pdfDoc.save();
}
