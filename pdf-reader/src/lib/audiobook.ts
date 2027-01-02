import { useEffect, useState, useSyncExternalStore } from 'react';
import type { PDFDocumentProxy } from '/build/pdf.mjs';
import { BookText, spokenText, type PageRect } from './bookText';

export type AudiobookIssue = 'unsupported' | 'no-voice' | 'no-text' | 'failed' | null;

export interface AudiobookState {
  open: boolean;
  status: 'paused' | 'loading' | 'playing';
  page: number;
  rects: PageRect[];
  rate: number;
  voices: SpeechSynthesisVoice[];
  voiceUri: string;
  issue: AudiobookIssue;
}

const RATE_KEY = 'rcb_pdf_audiobook_rate';
const VOICE_KEY = 'rcb_pdf_audiobook_voice';
const HANGUL = /[가-힣]/;

function readSetting(key: string): string {
  try {
    return localStorage.getItem(key) ?? '';
  } catch {
    return '';
  }
}
function saveSetting(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {}
}

function voiceRank(v: SpeechSynthesisVoice): number {
  const id = `${v.name} ${v.voiceURI}`;
  if (/natural|neural|premium|프리미엄/i.test(id)) return 0;
  if (/enhanced|고품질|siri/i.test(id)) return 1;
  if (/google/i.test(id)) return 2;
  return /compact|espeak/i.test(id) ? 4 : 3;
}
const languageOf = (v: SpeechSynthesisVoice) => v.lang.toLowerCase().replace('_', '-').split('-')[0];
const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const hasSpeech = () => 'speechSynthesis' in window && 'SpeechSynthesisUtterance' in window;

class AudiobookPlayer {
  state: AudiobookState = {
    open: false,
    status: 'paused',
    page: 1,
    rects: [],
    rate: Number(readSetting(RATE_KEY)) || 1,
    voices: [],
    voiceUri: readSetting(VOICE_KEY),
    issue: null,
  };
  private listeners = new Set<() => void>();
  private text: BookText;
  private index = 0;
  private turn = 0;
  private speaking: SpeechSynthesisUtterance | null = null;
  private lock: WakeLockSentinel | null = null;

  constructor(private readonly pdf: PDFDocumentProxy, title: string) {
    this.text = new BookText(pdf);
    if (hasSpeech()) {
      speechSynthesis.addEventListener?.('voiceschanged', this.loadVoices);
      this.loadVoices();
    }
    document.addEventListener('visibilitychange', this.onVisible);
    if ('mediaSession' in navigator) {
      navigator.mediaSession.metadata = new MediaMetadata({ title, artist: 'Rust Clean Browser' });
      navigator.mediaSession.setActionHandler('previoustrack', () => this.step(-1));
      navigator.mediaSession.setActionHandler('nexttrack', () => this.step(1));
    }
  }

  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => void this.listeners.delete(fn);
  };
  snapshot = () => this.state;

  private set(patch: Partial<AudiobookState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((fn) => fn());
    if (patch.status) void this.keepAwake(this.state.status !== 'paused');
  }

  private loadVoices = () => {
    const voices = speechSynthesis
      .getVoices()
      .filter((v) => languageOf(v) === 'ko' || languageOf(v) === 'en')
      .sort((a, b) => voiceRank(a) - voiceRank(b));
    this.set({ voices });
  };

  private async keepAwake(on: boolean) {
    try {
      if (!on) {
        await this.lock?.release();
        this.lock = null;
      } else if (!this.lock || this.lock.released) {
        this.lock = (await navigator.wakeLock?.request('screen')) ?? null;
        if (this.state.status === 'paused') void this.keepAwake(false);
      }
    } catch {}
  }
  private onVisible = () => {
    if (!document.hidden && this.state.status !== 'paused') void this.keepAwake(true);
  };

  start(page: number, sentence: number | 'last' = 0) {
    this.silence();
    const turn = this.turn;
    this.set({ open: true, status: 'loading', page, issue: null });
    if (!hasSpeech()) {
      this.set({ status: 'paused', issue: 'unsupported' });
      return;
    }
    const unlock = new SpeechSynthesisUtterance(' ');
    unlock.volume = 0;
    speechSynthesis.speak(unlock);
    void this.readPages(page, sentence, turn);
  }

  toggle() {
    if (this.state.status !== 'paused') {
      this.silence();
      this.set({ status: 'paused' });
    } else {
      this.start(this.state.page, this.index);
    }
  }

  step(dir: -1 | 1) {
    const { page } = this.state;
    const target = this.index + dir;
    if (target >= 0) this.start(page, target);
    else if (page > 1) this.start(page - 1, 'last');
    else this.start(page, 0);
  }

  close() {
    this.silence();
    this.set({ open: false, status: 'paused', rects: [], issue: null });
  }

  setRate(rate: number) {
    saveSetting(RATE_KEY, String(rate));
    this.set({ rate });
    if (this.state.status === 'playing') this.start(this.state.page, this.index);
  }

  setVoice(voiceUri: string) {
    saveSetting(VOICE_KEY, voiceUri);
    this.set({ voiceUri });
    if (this.state.status === 'playing') this.start(this.state.page, this.index);
  }

  dispose() {
    this.silence();
    this.listeners.clear();
    void this.keepAwake(false);
    this.state = { ...this.state, status: 'paused' };
    if (hasSpeech()) speechSynthesis.removeEventListener?.('voiceschanged', this.loadVoices);
    document.removeEventListener('visibilitychange', this.onVisible);
    if ('mediaSession' in navigator) {
      navigator.mediaSession.metadata = null;
      navigator.mediaSession.setActionHandler('previoustrack', null);
      navigator.mediaSession.setActionHandler('nexttrack', null);
    }
  }

  private silence() {
    this.turn++;
    if (hasSpeech()) speechSynthesis.cancel();
  }

  private async readPages(from: number, sentence: number | 'last', turn: number) {
    let start: number | 'last' = sentence;
    let read = sentence !== 0;
    try {
      if (!this.state.voices.length) await wait(600);
      for (let page = from; page <= this.pdf.numPages; page++) {
        const sentences = await this.text.sentences(page);
        if (turn !== this.turn) return;
        for (let i = start === 'last' ? Math.max(0, sentences.length - 1) : start; i < sentences.length; i++) {
          const { text, rects, endsParagraph } = sentences[i];
          const voice = this.pickVoice(text);
          if (voice === null) {
            this.set({ status: 'paused', issue: 'no-voice' });
            return;
          }
          this.index = i;
          read = true;
          this.set({ status: 'playing', page, rects, issue: null });
          await this.speak(spokenText(text), voice, turn);
          if (turn !== this.turn) return;
          await wait((endsParagraph ? 380 : 90) / this.state.rate);
          if (turn !== this.turn) return;
        }
        start = 0;
      }
      if (read) this.close();
      else this.set({ status: 'paused', issue: 'no-text' });
    } catch {
      if (turn === this.turn) this.set({ status: 'paused', issue: 'failed' });
    }
  }

  private pickVoice(text: string): SpeechSynthesisVoice | null | undefined {
    const all = speechSynthesis.getVoices();
    if (!HANGUL.test(text)) {
      const enVoices = all.filter((v) => languageOf(v) === 'en').sort((a, b) => voiceRank(a) - voiceRank(b));
      return enVoices.find((v) => v.voiceURI === this.state.voiceUri) ?? enVoices[0];
    }
    const koVoices = this.state.voices.filter((v) => languageOf(v) === 'ko');
    if (koVoices.length) return koVoices.find((v) => v.voiceURI === this.state.voiceUri) ?? koVoices[0];
    return all.length ? null : undefined;
  }

  private speak(text: string, voice: SpeechSynthesisVoice | undefined, turn: number): Promise<void> {
    if (!text) return Promise.resolve();
    return new Promise((resolve, reject) => {
      const u = new SpeechSynthesisUtterance(text);
      this.speaking = u;
      u.lang = voice?.lang ?? (HANGUL.test(text) ? 'ko-KR' : 'en-US');
      if (voice) u.voice = voice;
      u.rate = this.state.rate;
      const limit = setTimeout(resolve, 8000 + (text.length * 450) / this.state.rate);
      const done = () => {
        clearTimeout(limit);
        if (this.speaking === u) this.speaking = null;
        resolve();
      };
      u.onend = done;
      u.onerror = (e) => {
        if (turn !== this.turn || e.error === 'canceled' || e.error === 'interrupted') return done();
        clearTimeout(limit);
        reject(new Error(e.error));
      };
      speechSynthesis.speak(u);
    });
  }
}

const CLOSED: AudiobookState = {
  open: false,
  status: 'paused',
  page: 1,
  rects: [],
  rate: 1,
  voices: [],
  voiceUri: '',
  issue: null,
};

const noSubscribe = () => () => {};
const closedSnapshot = () => CLOSED;

export function useAudiobook(pdf: PDFDocumentProxy | null, title = '') {
  const [player, setPlayer] = useState<AudiobookPlayer | null>(null);

  useEffect(() => {
    if (!pdf) return;
    const p = new AudiobookPlayer(pdf, title);
    setPlayer(p);
    return () => {
      p.dispose();
      setPlayer(null);
    };
  }, [pdf, title]);

  const state = useSyncExternalStore(player?.subscribe ?? noSubscribe, player?.snapshot ?? closedSnapshot);
  return { player, state };
}
