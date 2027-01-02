export declare const version: string;
export declare const GlobalWorkerOptions: { workerSrc: string };

export interface PDFPageViewport {
  width: number;
  height: number;
  scale: number;
  convertToViewportRectangle(rect: number[]): number[];
}

export interface PDFPageProxy {
  view: number[];
  getViewport(params: { scale: number; rotation?: number }): PDFPageViewport;
  render(params: { canvasContext: CanvasRenderingContext2D; canvas?: HTMLCanvasElement; viewport: PDFPageViewport }): {
    promise: Promise<void>;
    cancel(): void;
  };
  getTextContent(): Promise<{ items: unknown[]; styles: Record<string, unknown> }>;
  getAnnotations(): Promise<any[]>;
}

export interface PDFDocumentProxy {
  numPages: number;
  getPage(n: number): Promise<PDFPageProxy>;
  getOutline(): Promise<any[] | null>;
  getDestination(dest: string): Promise<any>;
  getPageIndex(ref: any): Promise<number>;
  getData(): Promise<Uint8Array>;
  destroy(): Promise<void>;
}

export declare class TextLayer {
  constructor(params: { textContentSource: unknown; container: HTMLElement; viewport: PDFPageViewport });
  render(): Promise<void>;
  cancel(): void;
}

export declare function getDocument(src: Record<string, unknown>): {
  promise: Promise<PDFDocumentProxy>;
  destroy(): void;
};
