import { useEffect, useLayoutEffect, useRef, useState } from 'react';

const MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);

export function KeyTips() {
  const [tip, setTip] = useState<{ el: HTMLElement; name: string; keys: string } | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let timer = 0;
    let over: HTMLElement | null = null;
    const hide = () => {
      clearTimeout(timer);
      setTip(null);
    };
    const onOver = (e: PointerEvent) => {
      const el = e.pointerType === 'mouse' ? (e.target as Element).closest<HTMLElement>('[data-key]') : null;
      if (el === over) return;
      over = el;
      hide();
      if (!el) return;
      timer = window.setTimeout(() => {
        const keys = el.dataset.key ?? '';
        setTip({
          el,
          name: el.dataset.tip || el.getAttribute('aria-label') || '',
          keys: MAC ? keys.replace('Ctrl+', '⌘').replace('Shift+', '⇧') : keys,
        });
      }, 250);
    };
    document.addEventListener('pointerover', onOver);
    document.addEventListener('pointerdown', hide, true);
    document.addEventListener('keydown', hide, true);
    document.addEventListener('scroll', hide, true);
    return () => {
      clearTimeout(timer);
      document.removeEventListener('pointerover', onOver);
      document.removeEventListener('pointerdown', hide, true);
      document.removeEventListener('keydown', hide, true);
      document.removeEventListener('scroll', hide, true);
    };
  }, []);

  useLayoutEffect(() => {
    const box = ref.current;
    if (!tip || !box) return;
    const r = tip.el.getBoundingClientRect();
    const left = r.left + r.width / 2 - box.offsetWidth / 2;
    const below = r.bottom + 6;
    box.style.left = `${Math.max(6, Math.min(window.innerWidth - box.offsetWidth - 6, left))}px`;
    box.style.top = `${below + box.offsetHeight > window.innerHeight - 6 ? r.top - box.offsetHeight - 6 : below}px`;
    box.style.visibility = 'visible';
  }, [tip]);

  if (!tip || !tip.el.isConnected) return null;
  return (
    <div
      ref={ref}
      role="tooltip"
      style={{ visibility: 'hidden' }}
      className="pointer-events-none fixed z-[70] flex items-center gap-1.5 whitespace-nowrap rounded-lg bg-[var(--ink-strong)] px-2 py-1 text-[11px] font-medium text-[var(--bg-page)] shadow-lg"
    >
      {tip.name}
      {tip.keys && <kbd className="rounded border border-current px-1 font-mono-code opacity-70">{tip.keys}</kbd>}
    </div>
  );
}
