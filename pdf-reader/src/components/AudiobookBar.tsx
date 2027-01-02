import { useState } from 'react';
import { Pause, Play, Settings2, SkipBack, SkipForward, X } from 'lucide-react';
import type { SiteLang } from '../types';
import type { useAudiobook } from '../lib/audiobook';

const RATES = [0.8, 1, 1.2, 1.5, 1.75, 2];

export function AudiobookBar({
  audiobook,
  lang,
  currentPage,
}: {
  audiobook: ReturnType<typeof useAudiobook>;
  lang: SiteLang;
  currentPage: number;
}) {
  const { player, state } = audiobook;
  const [settingsOpen, setSettingsOpen] = useState(false);
  if (!player) return null;
  const t = (ko: string, en: string) => (lang === 'ko' ? ko : en);
  const playing = state.status !== 'paused';
  const elsewhere = Math.abs(currentPage - state.page) > 1;

  const issue = {
    unsupported: t('이 브라우저는 음성 읽기를 지원하지 않습니다.', 'This browser cannot read aloud.'),
    'no-voice': t(
      '이 기기에 한국어 음성이 없습니다. 기기 설정에서 한국어 음성을 내려받아 주세요.',
      'This device has no Korean voice. Download one in device settings.'
    ),
    'no-text': t('여기부터는 읽을 글자가 없습니다.', 'There is no text to read from here.'),
    failed: t('재생하지 못했습니다. 다시 눌러 주세요.', 'Playback failed. Please try again.'),
  };
  const iconButton =
    'tactile inline-flex shrink-0 items-center justify-center rounded-full p-1.5 text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] hover:text-[var(--ink-strong)]';

  return (
    <div
      data-audiobook
      onClick={(e) => e.stopPropagation()}
      className="pb-safe pointer-events-none absolute bottom-0 left-1/2 z-20 w-[min(94vw,460px)] -translate-x-1/2"
    >
      <div className="animate-dock-up pointer-events-auto rounded-3xl border border-[var(--border-color)] bg-[var(--bg-surface)]/95 text-xs shadow-lg backdrop-blur-xl">
        {settingsOpen && (
          <div className="max-h-[45vh] space-y-2.5 overflow-y-auto border-b border-[var(--border-color)] p-4">
            {state.voices.length > 0 && (
              <label className="block space-y-1">
                <span className="font-medium text-[var(--text-secondary)]">{t('기기 음성', 'Device voice')}</span>
                <select
                  value={state.voices.some((v) => v.voiceURI === state.voiceUri) ? state.voiceUri : state.voices[0].voiceURI}
                  onChange={(e) => player.setVoice(e.target.value)}
                  className="w-full rounded-lg border border-[var(--border-color)] bg-[var(--bg-page)] px-2 py-1.5"
                >
                  {state.voices.map((v) => (
                    <option key={v.voiceURI} value={v.voiceURI}>
                      {v.name} ({v.lang})
                    </option>
                  ))}
                </select>
              </label>
            )}
            <p className="text-[11px] leading-relaxed text-[var(--text-muted)]">
              {t('기기에 설치된 음성으로 PDF 본문을 문장 단위로 읽어줍니다.', 'Reads PDF text sentence by sentence using your device voice.')}
            </p>
          </div>
        )}
        {state.issue && (
          <p role="alert" className="px-4 pt-2.5 text-center text-[11px] text-red-500">
            {issue[state.issue]}
          </p>
        )}
        <div className="flex items-center gap-1 px-2 py-1">
          <button className={iconButton} onClick={() => player.step(-1)} aria-label={t('이전 문장', 'Previous sentence')} data-key="[">
            <SkipBack className="h-4 w-4" />
          </button>
          <button
            onClick={() => player.toggle()}
            aria-label={playing ? t('일시정지', 'Pause') : t('재생', 'Play')}
            data-key="Space"
            className="tactile inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-full bg-[var(--ink-strong)] text-[var(--bg-page)]"
          >
            {playing ? <Pause className="h-4 w-4 fill-current" /> : <Play className="ml-0.5 h-4 w-4 fill-current" />}
          </button>
          <button className={iconButton} onClick={() => player.step(1)} aria-label={t('다음 문장', 'Next sentence')} data-key="]">
            <SkipForward className="h-4 w-4" />
          </button>
          <button
            type="button"
            onClick={() => player.start(currentPage)}
            title={t('보고 있는 쪽부터 듣기', 'Listen from the page in view')}
            className="min-w-0 flex-1 rounded-lg px-1 py-1 text-left hover:bg-[var(--bg-subtle)]"
          >
            <span className="block truncate font-medium text-[var(--ink-strong)]">
              {elsewhere
                ? t(`${currentPage}쪽부터 듣기`, `From page ${currentPage}`)
                : t(`${state.page}쪽 듣는 중`, `Page ${state.page}`)}
            </span>
            <span className="block truncate text-[11px] text-[var(--text-muted)]">
              {state.status === 'loading' ? t('준비 중...', 'Loading...') : t('기기 음성', 'Device voice')}
            </span>
          </button>
          <button
            className={`${iconButton} min-w-10 font-mono-code font-semibold`}
            onClick={() => player.setRate(RATES[(RATES.indexOf(state.rate) + 1) % RATES.length])}
            aria-label={t(`속도 ${state.rate}배`, `Speed ${state.rate}x`)}
          >
            {state.rate}x
          </button>
          <button
            className={iconButton}
            onClick={() => setSettingsOpen((v) => !v)}
            aria-expanded={settingsOpen}
            aria-label={t('듣기 설정', 'Listening settings')}
          >
            <Settings2 className="h-4 w-4" />
          </button>
          <button className={iconButton} onClick={() => player.close()} aria-label={t('듣기 끝내기', 'Stop listening')} data-key="L">
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>
    </div>
  );
}
