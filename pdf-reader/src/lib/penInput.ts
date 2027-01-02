/**
 * Shared stylus state. Only the pen knows when it is on the glass, but palm rejection has to happen
 * wherever touches are handled (page ink layer + scrolling stage), so it lives outside React.
 */
export const penInput = {
  down: false,
  lastAt: -Infinity,
  seen: false,
  /** Discards the finger stroke in progress (set while a finger is drawing). */
  cancelFingerInk: null as (() => void) | null,
};

const PALM_GUARD_MS = 300;

/** True while the pen is writing and briefly after, when remaining touches are most likely a palm. */
export function isPenBusy(): boolean {
  return penInput.down || performance.now() - penInput.lastAt < PALM_GUARD_MS;
}

export function isStylusTouch(t: Touch): boolean {
  return (t as Touch & { touchType?: string }).touchType === 'stylus';
}

if (typeof window !== 'undefined') {
  const lift = () => {
    if (!penInput.down) return;
    penInput.down = false;
    penInput.lastAt = performance.now();
  };
  window.addEventListener(
    'pointerdown',
    (e) => {
      if (e.pointerType !== 'pen') return;
      penInput.down = true;
      penInput.seen = true;
    },
    { capture: true, passive: true }
  );
  const onLift = (e: PointerEvent) => {
    if (e.pointerType === 'pen') lift();
  };
  window.addEventListener('pointerup', onLift, { capture: true, passive: true });
  window.addEventListener('pointercancel', onLift, { capture: true, passive: true });
  window.addEventListener('blur', lift);
}
