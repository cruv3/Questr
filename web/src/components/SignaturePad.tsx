import { useEffect, useRef, useState } from 'react';

/** Ink colour: dark blue, like a ballpoint pen. */
const INK = '#1a2a6c';
/** The canvas draws at this many pixels per CSS pixel, for a sharp print. */
const SCALE = 3;

type Point = { x: number; y: number; t: number };

/** One piece of a stroke, smoothed; a faster stroke is thinner, as with a pen. */
function drawSegment(ctx: CanvasRenderingContext2D, points: Point[], i: number) {
  const a = points[i - 1];
  const b = points[i];
  const speed = Math.hypot(b.x - a.x, b.y - a.y) / Math.max(1, b.t - a.t);
  ctx.lineWidth = Math.max(1.4, Math.min(3.2, 3.4 - speed * 1.1));
  ctx.beginPath();
  if (i >= 2) {
    // A curve through the midpoints, with the points as control points.
    const p = points[i - 2];
    ctx.moveTo((p.x + a.x) / 2, (p.y + a.y) / 2);
    ctx.quadraticCurveTo(a.x, a.y, (a.x + b.x) / 2, (a.y + b.y) / 2);
  } else {
    ctx.moveTo(a.x, a.y);
    ctx.lineTo(b.x, b.y);
  }
  ctx.stroke();
}

/**
 * A field to sign in with the mouse, a pen or a finger. `onChange` gets
 * whether anything is drawn; `exportPng` returns the strokes cropped to
 * their bounds, on a transparent background.
 */
export function SignaturePad({
  onChange,
  padRef,
}: {
  onChange: (hasInk: boolean) => void;
  padRef: React.RefObject<SignaturePadHandle | null>;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const strokes = useRef<Point[][]>([]);
  const drawing = useRef(false);
  const [size, setSize] = useState({ w: 560, h: 180 });

  // Follow the width of the card.
  useEffect(() => {
    const el = canvas.current?.parentElement;
    if (!el) return;
    const observer = new ResizeObserver(() => {
      const w = Math.min(640, el.clientWidth);
      setSize({ w, h: Math.round(w * 0.32) });
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => redraw(), [size]); // eslint-disable-line react-hooks/exhaustive-deps

  function context() {
    const ctx = canvas.current?.getContext('2d');
    if (!ctx) return null;
    ctx.setTransform(SCALE, 0, 0, SCALE, 0, 0);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.strokeStyle = INK;
    return ctx;
  }

  function redraw() {
    const ctx = context();
    if (!ctx) return;
    ctx.clearRect(0, 0, size.w, size.h);
    for (const points of strokes.current) {
      if (points.length === 1) {
        ctx.fillStyle = INK;
        ctx.beginPath();
        ctx.arc(points[0].x, points[0].y, 1.5, 0, Math.PI * 2);
        ctx.fill();
      }
      for (let i = 1; i < points.length; i++) drawSegment(ctx, points, i);
    }
  }

  function point(e: React.PointerEvent): Point {
    const rect = canvas.current!.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top, t: e.timeStamp };
  }

  padRef.current = {
    clear() {
      strokes.current = [];
      redraw();
      onChange(false);
    },
    exportPng() {
      return exportStrokes(strokes.current);
    },
  };

  return (
    <canvas
      ref={canvas}
      className="signature-pad"
      width={size.w * SCALE}
      height={size.h * SCALE}
      style={{ width: size.w, height: size.h }}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        drawing.current = true;
        strokes.current.push([point(e)]);
        redraw();
        onChange(true);
      }}
      onPointerMove={(e) => {
        if (!drawing.current) return;
        const points = strokes.current[strokes.current.length - 1];
        for (const ev of e.nativeEvent.getCoalescedEvents?.() ?? [e.nativeEvent]) {
          const rect = canvas.current!.getBoundingClientRect();
          points.push({ x: ev.clientX - rect.left, y: ev.clientY - rect.top, t: ev.timeStamp });
          const ctx = context();
          if (ctx) drawSegment(ctx, points, points.length - 1);
        }
      }}
      onPointerUp={() => (drawing.current = false)}
      onPointerCancel={() => (drawing.current = false)}
    />
  );
}

export type SignaturePadHandle = {
  clear: () => void;
  exportPng: () => Promise<Blob | null>;
};

/** Draws the strokes again, cropped to their bounds, at print resolution. */
async function exportStrokes(strokes: Point[][]): Promise<Blob | null> {
  const all = strokes.flat();
  if (all.length < 2) return null;
  const pad = 6;
  const minX = Math.min(...all.map((p) => p.x)) - pad;
  const minY = Math.min(...all.map((p) => p.y)) - pad;
  const maxX = Math.max(...all.map((p) => p.x)) + pad;
  const maxY = Math.max(...all.map((p) => p.y)) + pad;
  const out = document.createElement('canvas');
  out.width = Math.ceil((maxX - minX) * SCALE);
  out.height = Math.ceil((maxY - minY) * SCALE);
  const ctx = out.getContext('2d')!;
  ctx.setTransform(SCALE, 0, 0, SCALE, -minX * SCALE, -minY * SCALE);
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.strokeStyle = INK;
  ctx.fillStyle = INK;
  for (const points of strokes) {
    if (points.length === 1) {
      ctx.beginPath();
      ctx.arc(points[0].x, points[0].y, 1.5, 0, Math.PI * 2);
      ctx.fill();
    }
    for (let i = 1; i < points.length; i++) drawSegment(ctx, points, i);
  }
  return new Promise((resolve) => out.toBlob(resolve, 'image/png'));
}
