import React, { useEffect, useImperativeHandle, useRef, useState } from 'react';
import type { InkShape, InkStroke } from '../types';
import { pressureOutline, smoothPath } from '../lib/inkGeometry';

/** Light text needs a dimmer marker behind it than dark text does. */
export const markerOpacityOn = (dark: boolean) => (dark ? 0.36 : 0.6);

type Ink = InkStroke | InkShape;

/** Black ink would vanish on a night-mode page, so near-black is shown light. The saved colour stays. */
export function inkColorOn(color: string, dark: boolean): string {
  const m = dark && /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(color);
  if (!m) return color;
  const [red, green, blue] = m.slice(1).map((v) => parseInt(v, 16));
  return 0.299 * red + 0.587 * green + 0.114 * blue < 60 ? '#F4F4F5' : color;
}

interface InkItemProps {
  item: Ink;
  width: number;
  height: number;
  scale: number;
  dark: boolean;
}

/** One stroke or shape. Memoized: adding a stroke must not rebuild every other one on the page. */
export const InkItem = React.memo(function InkItem({ item: saved, width, height, scale, dark }: InkItemProps) {
  const color = inkColorOn(saved.color, dark);
  const item = color === saved.color ? saved : { ...saved, color };
  const lineWidth = item.width * scale;
  if (item.tool === 'shape') return <Shape shape={item} lineWidth={lineWidth} width={width} height={height} />;

  if (item.pressures && item.points.length > 2) {
    const { d, core } = pressureOutline(item.points, item.pressures, lineWidth, width, height);
    return (
      <g opacity={0.92}>
        <path d={d} fill={item.color} />
        <path
          d={smoothPath(item.points, width, height)}
          fill="none"
          stroke={item.color}
          strokeWidth={core}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </g>
    );
  }
  return (
    <path
      d={smoothPath(item.points, width, height)}
      fill="none"
      stroke={item.color}
      strokeWidth={lineWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeOpacity={item.tool === 'highlighter' ? markerOpacityOn(dark) : 0.92}
    />
  );
});

function Shape({
  shape,
  lineWidth,
  width,
  height,
}: {
  shape: InkShape;
  lineWidth: number;
  width: number;
  height: number;
}) {
  const x1 = shape.start[0] * width;
  const y1 = shape.start[1] * height;
  const x2 = shape.end[0] * width;
  const y2 = shape.end[1] * height;
  const stroke = { stroke: shape.color, strokeWidth: lineWidth };
  const fill = { fill: shape.fill === false ? 'none' : shape.color, fillOpacity: 0.07 };

  switch (shape.shapeType) {
    case 'line':
      return <line x1={x1} y1={y1} x2={x2} y2={y2} strokeLinecap="round" {...stroke} />;
    case 'arrow': {
      const angle = Math.atan2(y2 - y1, x2 - x1);
      const head = Math.max(10, lineWidth * 4);
      const wing = (side: number) =>
        `${(x2 - head * Math.cos(angle + side)).toFixed(1)} ${(y2 - head * Math.sin(angle + side)).toFixed(1)}`;
      return (
        <g strokeLinecap="round" fill="none" {...stroke}>
          <line x1={x1} y1={y1} x2={x2} y2={y2} />
          <path d={`M ${wing(-Math.PI / 6)} L ${x2.toFixed(1)} ${y2.toFixed(1)} L ${wing(Math.PI / 6)}`} />
        </g>
      );
    }
    case 'rect':
      return (
        <rect
          x={Math.min(x1, x2)}
          y={Math.min(y1, y2)}
          width={Math.abs(x2 - x1)}
          height={Math.abs(y2 - y1)}
          rx={4}
          {...stroke}
          {...fill}
        />
      );
    default:
      return (
        <ellipse
          cx={(x1 + x2) / 2}
          cy={(y1 + y2) / 2}
          rx={Math.abs(x2 - x1) / 2}
          ry={Math.abs(y2 - y1) / 2}
          {...stroke}
          {...fill}
        />
      );
  }
}

export const markerBlendOn = (dark: boolean) => (dark ? 'screen' : 'multiply');

export interface LiveInkHandle {
  show: (item: Ink | null) => void;
}

export function LiveInk({
  ref,
  width,
  height,
  scale,
  dark,
}: {
  ref: React.Ref<LiveInkHandle>;
  width: number;
  height: number;
  scale: number;
  dark: boolean;
}) {
  const [item, setItem] = useState<Ink | null>(null);
  const latestRef = useRef<Ink | null>(null);
  const frameRef = useRef<number | null>(null);

  useImperativeHandle(
    ref,
    () => ({
      show(next) {
        latestRef.current = next;
        if (next === null) {
          if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
          frameRef.current = null;
          setItem(null);
          return;
        }
        frameRef.current ??= requestAnimationFrame(() => {
          frameRef.current = null;
          setItem(latestRef.current);
        });
      },
    }),
    []
  );
  useEffect(
    () => () => {
      if (frameRef.current !== null) cancelAnimationFrame(frameRef.current);
      frameRef.current = null;
    },
    []
  );

  if (!item) return null;
  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      style={{
        willChange: 'transform',
        mixBlendMode: item.tool === 'highlighter' ? markerBlendOn(dark) : undefined,
      }}
      className="pointer-events-none absolute inset-0 z-[3] h-full w-full"
    >
      <InkItem item={item} width={width} height={height} scale={scale} dark={dark} />
    </svg>
  );
}
