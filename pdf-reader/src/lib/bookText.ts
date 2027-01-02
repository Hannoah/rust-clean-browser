/**
 * Turns PDF pages into sentences to be read aloud, each with its place on the page.
 *
 * A PDF only knows positioned pieces of text: lines are cut in the middle of Korean words, sentences run
 * over to the next page, and page numbers sit between them. No DOM here, so scripts can use it as well.
 */
export interface PageRect {
  page: number;
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface Sentence {
  text: string;
  /** Last sentence of its paragraph: a reader pauses a little longer */
  endsParagraph: boolean;
  /** Shares of the page size */
  rects: PageRect[];
}

interface TextItem {
  str: string;
  transform: number[];
  width: number;
  height: number;
}
interface PageSource {
  numPages: number;
  getPage(n: number): Promise<{
    view: number[];
    getTextContent(): Promise<{ items: unknown[] }>;
  }>;
}

interface Piece {
  at: number;
  length: number;
  x: number;
  width: number;
}
interface Line {
  page: number;
  text: string;
  pieces: Piece[];
  x: number;
  right: number;
  base: number;
  size: number;
  /** Distance of the baseline from the top, as a share of the page */
  depth: number;
}
interface Page {
  number: number;
  width: number;
  height: number;
  left: number;
  bottom: number;
  lines: Line[];
}
interface Draft {
  chars: { line: Line; col: number }[];
  text: string;
  endsParagraph: boolean;
}

const TERMINAL = /[.!?。…][”’"'」』)\]]*$|[”"」』]$/;
const LETTER = /[\p{L}\p{N}]/u;
const HANGUL = /[가-힣]/;
const BULLET = /^\s*(?:[•·▪■□●○◆◇▶▷✓※\-–—]\s|[①-⑳]|\(?\d{1,2}[.)]\s|제\s?\d+\s?[장절])/;
const trimWord = (w: string) => w.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, '');

const halfBefore = (line: string) => trimWord(line.trimEnd().split(/\s+/).pop() ?? '');
const halfAfter = (line: string) => trimWord(line.trimStart().split(/\s+/)[0] ?? '');

// Particles and endings that never stand alone, so at the start of a line they finish the previous word
const TAIL = new Set(
  '은 는 이 가 을 를 에 의 로 와 과 도 만 께 다 고 며 면 서 지 게 니 야 요 까 죠 네 든 란 랑 나 라 으로 에서 에게 에는 에도 까지 부터 처럼 보다 마다 조차 이나 이며 이고 이다 니다 습니다 입니다 합니다 됩니다 했다 한다 된다 었다 았다 였다 하는 하고 하여 해서 하며 하면 되는 되고 들은 들이 들을 들의 라는 라고 이라 이라는 다는 다고 적인 적으로 했습니다 있습니다'.split(' ')
);
// One-letter words that do stand alone at the end of a line
const ALONE = new Set('이 그 저 한 두 세 네 더 안 못 잘 다 또 수 것 곳 때 년 월 일 말 나 너 내 제 왜 및 등 각 첫 몇 새 할 될 볼 줄 뿐 채 중 전 후 즉 큰 온 늘 꼭 참 그건 그런'.split(' '));
const WORD_END = /[은는이가을를에의로도와과고며서면다지게한인할된던운린면만]$/;

function toLines(items: TextItem[], page: number, view: number[]): Line[] {
  const [, bottom, , top] = view;
  const lines: Line[] = [];
  let cur: Line | null = null;
  for (const item of items) {
    if (typeof item.str !== 'string' || !item.str) continue;
    const [a, b, , , x, base] = item.transform;
    if (Math.abs(b) > Math.abs(a) * 0.2) continue; // rotated text: watermarks, chart axes
    const size = item.height || Math.abs(a);
    if (!item.str.trim()) {
      if (cur && Math.abs(base - cur.base) < cur.size * 0.5 && !cur.text.endsWith(' ')) cur.text += ' ';
      continue;
    }
    const same =
      cur &&
      Math.abs(base - cur.base) < Math.max(size, cur.size) * 0.5 &&
      x > cur.right - cur.size &&
      // A note beside the text can share its baseline: set apart and in another size
      !(x - cur.right > cur.size * 1.2 && Math.abs(size - cur.size) > cur.size * 0.07);
    // Footnote marks
    if (same && size < cur!.size * 0.72 && /^[\d*)\s]+$/.test(item.str)) continue;
    if (!same) {
      cur = { page, text: '', pieces: [], x, right: x, base, size, depth: (top - base) / (top - bottom) };
      lines.push(cur);
    } else if (x - cur!.right > cur!.size * 0.18 && !cur!.text.endsWith(' ')) {
      cur!.text += ' ';
    }
    cur!.pieces.push({ at: cur!.text.length, length: item.str.length, x, width: item.width });
    cur!.text += item.str;
    cur!.right = Math.max(cur!.right, x + item.width);
    cur!.size = Math.max(cur!.size, size);
  }
  return lines.filter((l) => LETTER.test(l.text));
}

const isMargin = (l: Line) => l.depth < 0.09 || l.depth > 0.92;
const marginKey = (l: Line) => l.text.replace(/[\d\s]+/g, '');

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[sorted.length >> 1] ?? 0;
}

export class BookText {
  private pages = new Map<number, Promise<Page | null>>();
  private words = new Map<string, number>();
  /** Line breaks where both halves are words by themselves, and where only the joined word is known */
  private breaks: [string, string][] = [];
  private cutsWords = true;

  constructor(private readonly pdf: PageSource) {}

  private page(n: number): Promise<Page | null> {
    if (n < 1 || n > this.pdf.numPages) return Promise.resolve(null);
    let page = this.pages.get(n);
    if (!page) {
      page = this.load(n);
      this.pages.set(n, page);
      page.catch(() => this.pages.delete(n));
    }
    return page;
  }

  private async load(n: number): Promise<Page> {
    const source = await this.pdf.getPage(n);
    const { items } = await source.getTextContent();
    const [left, bottom, right, top] = source.view;
    const lines = toLines(items as TextItem[], n, source.view);
    for (const line of lines) {
      // Words at the edges may be cut in half
      for (const word of line.text.trim().split(/\s+/).slice(1, -1)) {
        const w = trimWord(word);
        if (w) this.words.set(w, (this.words.get(w) ?? 0) + 1);
      }
    }
    lines.slice(1).forEach((line, i) => {
      const [a, b] = [halfBefore(lines[i].text), halfAfter(line.text)];
      if (HANGUL.test(a.slice(-1)) && HANGUL.test(b[0] ?? '')) this.breaks.push([a, b]);
    });
    return { number: n, width: right - left, height: top - bottom, left, bottom, lines };
  }

  /** Learns the words of the pages around, and whether this book cuts words at the end of a line at all. */
  private async learn(n: number) {
    await Promise.all(Array.from({ length: 21 }, (_, i) => this.page(n - 10 + i)));
    let cut = 0;
    let whole = 0;
    for (const [a, b] of this.breaks) {
      const [joined, apart] = this.evidence(a, b);
      if (joined > apart) cut++;
      else if (apart > joined) whole++;
    }
    this.cutsWords = cut * 12 > whole;
  }

  private evidence(a: string, b: string): [joined: number, apart: number] {
    return [this.words.get(a + b) ?? 0, Math.min(this.words.get(a) ?? 0, this.words.get(b) ?? 0)];
  }

  /** Where the text column of a page is, going by its long lines. */
  private column(page: Page) {
    const long = page.lines.filter((l) => !isMargin(l) && l.right - l.x > page.width * 0.35);
    if (!long.length) return null;
    return {
      left: Math.min(...long.map((l) => l.x)),
      right: Math.max(...long.map((l) => l.right)),
      size: median(long.map((l) => l.size)),
    };
  }

  /**
   * Drops the notes beside the text column (term glosses, figure captions), which would be read in the middle
   * of a sentence. A page without long lines goes by the nearby pages laid out on the same side.
   */
  private async withoutSideNotes(page: Page, lines: Line[]): Promise<Line[]> {
    let column = this.column(page);
    for (const step of [-2, 2, -4, 4]) {
      if (column) break;
      const other = await this.page(page.number + step);
      column = other && this.column(other);
    }
    if (!column) return lines;
    const { left, right, size } = column;
    return lines.filter(
      (l) => (l.x < right && l.right > left) || l.right - l.x > page.width * 0.25 || l.size > size * 1.1
    );
  }

  /** Lines of running text: no page numbers, no repeating headers and footers, no side notes. */
  private async body(n: number): Promise<{ page: Page; lines: Line[] } | null> {
    const page = await this.page(n);
    if (!page) return null;
    const near = await Promise.all([n - 2, n - 1, n + 1, n + 2].map((k) => this.page(k)));
    const repeated = new Set(near.flatMap((p) => (p ? p.lines.filter(isMargin).map(marginKey) : [])));
    const lines = page.lines.filter((l) => {
      if (!isMargin(l)) return true;
      const key = marginKey(l);
      return key.replace(/[^\p{L}]/gu, '').length > 0 && !repeated.has(key);
    });
    return { page, lines: await this.withoutSideNotes(page, lines) };
  }

  /** Whether two halves around a line break belong to one word. */
  private isCutWord(before: string, after: string): boolean {
    const a = before.trimEnd();
    const lastChar = a.slice(-1);
    const firstChar = after.trimStart()[0] ?? '';
    if (before !== a || !LETTER.test(lastChar) || !LETTER.test(firstChar)) return false;
    const last = halfBefore(before);
    const first = halfAfter(after);
    if (!HANGUL.test(firstChar)) return false;
    if (!HANGUL.test(lastChar)) return TAIL.has(first);
    if (!this.cutsWords) return false;
    const [joined, apart] = this.evidence(last, first);
    if (joined || apart) return joined >= apart;
    if (TAIL.has(first)) return true;
    if (last.length === 1) return !ALONE.has(last);
    if (first.length === 1) return !ALONE.has(first);
    return !WORD_END.test(last);
  }

  private startsParagraph(prev: Line, next: Line, rightEdge: number, gap: number): boolean {
    if (Math.abs(prev.size - next.size) > Math.max(prev.size, next.size) * 0.15) return true;
    const step = prev.base - next.base;
    if (prev.page === next.page && (step <= 0 || step > gap * 1.45)) return true;
    if (BULLET.test(next.text)) return true;
    if (next.x > prev.x + next.size * 0.7) return true;
    // Unfinished sentences only end early when they are headings, well short of the edge
    if (!TERMINAL.test(prev.text.trim()) && prev.right > prev.x + (rightEdge - prev.x) * 0.6) return false;
    // The next word would have fitted on the previous line: it was ended on purpose
    const first = next.text.trimStart().split(/\s+/)[0] ?? '';
    const width = ((next.right - next.x) / Math.max(1, next.text.length)) * first.length;
    return prev.right + width + next.size < rightEdge;
  }

  private async drafts(n: number): Promise<{ list: Draft[]; lines: Line[]; edge: number } | null> {
    const body = await this.body(n);
    if (!body) return null;
    const { lines } = body;
    const size = median(lines.map((l) => l.size));
    const edge = Math.max(0, ...lines.filter((l) => Math.abs(l.size - size) < size * 0.15).map((l) => l.right));
    const steps = lines.slice(1).map((l, i) => lines[i].base - l.base);
    const gap = median(steps.filter((s) => s > size * 0.8 && s < size * 4)) || size * 1.7;

    const list: Draft[] = [];
    let text = '';
    let chars: Draft['chars'] = [];
    const flush = () => {
      list.push(...split(text, chars));
      text = '';
      chars = [];
    };
    lines.forEach((line, i) => {
      const prev = lines[i - 1];
      if (prev && this.startsParagraph(prev, line, edge, gap)) flush();
      else if (prev && !this.isCutWord(prev.text, line.text)) {
        text += ' ';
        chars.push({ line: prev, col: prev.text.length });
      }
      text += line.text;
      for (let col = 0; col < line.text.length; col++) chars.push({ line, col });
    });
    flush();
    return { list, lines, edge };
  }

  /**
   * The sentence of page n that goes on at the top of the next page: its place in the list of page n, and the
   * place of its other half in the list of page n + 1. Figures and tables between the halves are passed over.
   */
  private async runsOver(n: number): Promise<{ from: number; to: number } | null> {
    const [here, next] = await Promise.all([this.drafts(n), this.drafts(n + 1)]);
    if (!here || !next) return null;
    // The size of the long lines, as a page full of tables has more short lines than running text
    const [a, b] = await Promise.all([this.page(n), this.page(n + 1)]);
    const size =
      (a && this.column(a)?.size) ||
      (b && this.column(b)?.size) ||
      median([...here.lines, ...next.lines].map((l) => l.size));
    // Running text is in the size of the body; labels of figures and tables are not
    const isBody = (l: Line) => Math.abs(l.size - size) < size * 0.04;
    const lines = here.lines.filter(isBody);
    const first = next.lines.find(isBody);
    const last = lines.at(-1);
    if (!last || !first || TERMINAL.test(last.text.trim())) return null;
    // Only a full line can go on, and only into one that is not indented
    if (last.right < here.edge - size * 3) return null;
    const margin = Math.min(...next.lines.filter(isBody).map((l) => l.x));
    if (first.x > margin + size * 0.7 || BULLET.test(first.text)) return null;
    // A heading at the top of the next page starts something new
    if (next.lines.slice(0, next.lines.indexOf(first)).some((l) => l.size > size * 1.1)) return null;
    // The sentence still open at the end of that line: the last one to reach it
    let from = here.list.length - 1;
    while (from >= 0 && here.list[from].chars.at(-1)?.line !== last) from--;
    const to = next.list.findIndex((d) => d.chars[0]?.line === first);
    return from < 0 || to < 0 ? null : { from, to };
  }

  /**
   * The words a marker stroke was drawn over. Points are shares of the page size.
   * `lines` numbers the first and last line of text it touched.
   */
  async textUnder(n: number, points: [number, number][]): Promise<{ text: string; lines: [number, number] | null }> {
    await this.learn(n);
    const page = await this.page(n);
    if (!page) return { text: '', lines: null };
    const covered = new Map<number, [number, number]>();
    const visit = (px: number, py: number) => {
      const x = page.left + px * page.width;
      const y = page.bottom + (1 - py) * page.height;
      let best = -1;
      let distance = Infinity;
      page.lines.forEach((line, i) => {
        const d = Math.abs(y - (line.base + line.size * 0.35));
        if (d < line.size * 0.8 && d < distance && x > line.x - line.size && x < line.right + line.size) {
          best = i;
          distance = d;
        }
      });
      if (best < 0) return;
      const span = covered.get(best);
      if (span) covered.set(best, [Math.min(span[0], x), Math.max(span[1], x)]);
      else covered.set(best, [x, x]);
    };
    points.forEach(([px, py], i) => {
      const [qx, qy] = points[i + 1] ?? [px, py];
      const steps = Math.max(1, Math.ceil(Math.abs(qx - px) * page.width / 2 + Math.abs(qy - py) * page.height / 2));
      for (let k = 0; k < steps; k++) visit(px + ((qx - px) * k) / steps, py + ((qy - py) * k) / steps);
    });

    let text = '';
    let previous = '';
    let first = -1;
    let last = -1;
    for (const i of [...covered.keys()].sort((a, b) => a - b)) {
      const line = page.lines[i];
      const [from, to] = covered.get(i)!;
      // A stroke that only crosses a line has not marked it
      if (to - from < line.size * 0.8) continue;
      let start = -1;
      let end = -1;
      for (const piece of line.pieces) {
        for (let c = 0; c < piece.length; c++) {
          const middle = piece.x + (piece.width * (c + 0.5)) / piece.length;
          if (middle < from || middle > to) continue;
          if (start < 0) start = piece.at + c;
          end = piece.at + c + 1;
        }
      }
      if (start < 0) continue;
      // Whole words
      while (start > 0 && !/\s/.test(line.text[start - 1])) start--;
      while (end < line.text.length && !/\s/.test(line.text[end])) end++;
      const part = line.text.slice(start, end).trim();
      if (!part) continue;
      const wrapped = i === last + 1 && text && end > 0 && start === 0 && this.isCutWord(previous, part);
      text += (text && !wrapped ? ' ' : '') + part;
      previous = line.text;
      if (first < 0) first = i;
      last = i;
    }
    return { text, lines: first < 0 ? null : [first, last] };
  }

  async sentences(n: number): Promise<Sentence[]> {
    await this.learn(n);
    const here = await this.drafts(n);
    if (!here) return [];
    const [above, below] = await Promise.all([n > 1 ? this.runsOver(n - 1) : null, this.runsOver(n)]);
    const list = [...here.list];
    if (below) {
      const rest = (await this.drafts(n + 1))!.list[below.to];
      const last = list[below.from];
      const glue = this.isCutWord(last.text, rest.text) ? '' : ' ';
      list[below.from] = {
        text: last.text + glue + rest.text,
        chars: glue ? [...last.chars, last.chars[last.chars.length - 1], ...rest.chars] : [...last.chars, ...rest.chars],
        endsParagraph: rest.endsParagraph,
      };
    }
    // Said with the page before (unless it is also the one that goes on to the next)
    if (above && above.to !== below?.from) list.splice(above.to, 1);
    const result: Sentence[] = [];
    for (const draft of list) {
      const text = draft.text.replace(/\s+/g, ' ').trim();
      if (LETTER.test(text)) {
        result.push({ text, endsParagraph: draft.endsParagraph, rects: await this.rects(draft) });
      } else if (result.length) {
        result[result.length - 1].endsParagraph = true; // an ornament between scenes
      }
    }
    return result;
  }

  private async rects(draft: Draft): Promise<PageRect[]> {
    const spans = new Map<Line, [number, number]>();
    for (const { line, col } of draft.chars) {
      const span = spans.get(line);
      if (span) span[1] = Math.max(span[1], col + 1);
      else spans.set(line, [col, col + 1]);
    }
    const rects: PageRect[] = [];
    for (const [line, [from, to]] of spans) {
      const page = (await this.page(line.page))!;
      const xAt = (col: number) => {
        const piece = line.pieces.filter((p) => p.at <= col).pop() ?? line.pieces[0];
        return piece.x + piece.width * Math.min(1, Math.max(0, (col - piece.at) / piece.length));
      };
      const x = xAt(from);
      const w = xAt(to) - x;
      if (w <= 0) continue;
      rects.push({
        page: line.page,
        x: (x - page.left) / page.width,
        y: 1 - (line.base + line.size * 0.95 - page.bottom) / page.height,
        w: w / page.width,
        h: (line.size * 1.25) / page.height,
      });
    }
    return rects;
  }
}

/** Cuts a paragraph after sentence endings (with any closing quote), but not inside numbers like 5.8 or "1." */
function split(text: string, chars: Draft['chars']): Draft[] {
  const drafts: Draft[] = [];
  const add = (from: number, to: number) => {
    const part = text.slice(from, to);
    const prev = drafts[drafts.length - 1];
    // Too little to be a sentence of its own: "1.", "38.", "네."
    if (prev && prev.text.trim().length < 4) {
      prev.text += part;
      prev.chars.push(...chars.slice(from, to));
    } else if (part.trim()) {
      drafts.push({ text: part, chars: chars.slice(from, to), endsParagraph: false });
    }
  };
  let from = 0;
  for (const m of text.matchAll(/[.!?。…]+[”’"'」』)\]]*(?=\s)/g)) {
    const to = m.index + m[0].length;
    add(from, to);
    from = to;
  }
  add(from, text.length);
  if (drafts.length) drafts[drafts.length - 1].endsParagraph = true;
  return drafts;
}

/** What to say for a sentence: drops what only makes sense on paper. */
export function spokenText(text: string): string {
  return text
    .replace(/https?:\/\/\S+/g, '')
    .replace(/[“”"‘’「」『』《》〈〉*＊•▪■□●○◆◇▶▷✓※|]/g, ' ')
    .replace(/(\d)\s*[~∼]\s*(\d)/g, '$1에서 $2')
    .replace(/\s*[—–]\s*/g, ', ')
    .replace(/\s+/g, ' ')
    .trim();
}
