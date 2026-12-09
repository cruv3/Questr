// The live view of Questr's Chrome: tabs, an address bar and the page as a
// canvas. Clicks, keys and pasted text go to the page. Frames come over a
// WebSocket (/api/browser/live) as JPEGs; see backend/src/browser/live.rs.

import { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowLeft, Plus, RotateCw, X } from 'lucide-react';
import type { Tab } from '../api/generated/Tab';

type Meta = { deviceWidth: number; deviceHeight: number };
type ServerMessage =
  | { type: 'tabs'; tabs: Tab[] }
  | { type: 'frame'; data: string; metadata: Meta }
  | { type: 'error'; message: string };

const BUTTONS = ['left', 'middle', 'right'];

const modifiers = (e: { altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }) =>
  (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);

/** `focusTab`: select this tab once it exists (for example a login page the agent waits on). */
export function LiveBrowser({ focusTab }: { focusTab?: string | null }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const metaRef = useRef<Meta | null>(null);
  const selectedRef = useRef<string | null>(null);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  // What the user types in the address bar; null shows the tab's address.
  const [draft, setDraft] = useState<string | null>(null);
  const [status, setStatus] = useState<'connecting' | 'open' | 'closed'>('connecting');
  const [error, setError] = useState<string | null>(null);

  const send = useCallback((msg: object) => {
    const ws = wsRef.current;
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(msg));
  }, []);

  const select = useCallback(
    (targetId: string) => {
      if (selectedRef.current === targetId) return;
      selectedRef.current = targetId;
      setSelected(targetId);
      send({ cmd: 'select', targetId });
    },
    [send],
  );

  // Connect, and reconnect after a lost connection.
  useEffect(() => {
    let closed = false;
    let retry: number | undefined;
    const connect = () => {
      setStatus('connecting');
      const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/browser/live`);
      wsRef.current = ws;
      ws.onopen = () => {
        setStatus('open');
        setError(null);
        selectedRef.current = null;
        setSelected(null);
      };
      ws.onclose = () => {
        setStatus('closed');
        if (!closed) retry = window.setTimeout(connect, 1500);
      };
      ws.onmessage = (e) => {
        const msg = JSON.parse(e.data) as ServerMessage;
        if (msg.type === 'tabs') setTabs(msg.tabs);
        else if (msg.type === 'frame') draw(msg.data, msg.metadata);
        else if (msg.type === 'error') setError(msg.message);
      };
    };
    // Only the newest frame is drawn: while one decodes, a newer one
    // replaces the waiting one instead of queueing up behind it.
    let decoding = false;
    let waiting: { data: string; meta: Meta } | null = null;
    const draw = (data: string, meta: Meta) => {
      if (decoding) {
        waiting = { data, meta };
        return;
      }
      decoding = true;
      const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
      createImageBitmap(new Blob([bytes], { type: 'image/jpeg' }))
        .then((bitmap) => {
          metaRef.current = meta;
          const canvas = canvasRef.current;
          if (canvas) {
            if (canvas.width !== bitmap.width || canvas.height !== bitmap.height) {
              canvas.width = bitmap.width;
              canvas.height = bitmap.height;
            }
            canvas.getContext('2d')?.drawImage(bitmap, 0, 0);
          }
          bitmap.close();
        })
        .catch(() => {})
        .finally(() => {
          decoding = false;
          const next = waiting;
          waiting = null;
          if (next) draw(next.data, next.meta);
        });
    };
    connect();
    return () => {
      closed = true;
      window.clearTimeout(retry);
      wsRef.current?.close();
    };
  }, []);

  // Keep a tab selected: the one asked for, else the newest.
  useEffect(() => {
    if (status !== 'open') return;
    if (focusTab && tabs.some((t) => t.targetId === focusTab) && selectedRef.current !== focusTab) {
      select(focusTab);
      return;
    }
    if (!tabs.some((t) => t.targetId === selectedRef.current)) {
      selectedRef.current = null;
      setSelected(null);
      if (tabs.length) select(tabs[tabs.length - 1].targetId);
      else canvasRef.current?.getContext('2d')?.clearRect(0, 0, canvasRef.current.width, canvasRef.current.height);
    }
  }, [tabs, focusTab, status, select]);

  const current = tabs.find((t) => t.targetId === selected);
  const address = draft ?? current?.url ?? '';

  // ---- input ----
  const point = (e: React.MouseEvent | React.WheelEvent) => {
    const canvas = canvasRef.current!;
    const meta = metaRef.current!;
    const r = canvas.getBoundingClientRect();
    return {
      x: ((e.clientX - r.left) / r.width) * meta.deviceWidth,
      y: ((e.clientY - r.top) / r.height) * meta.deviceHeight,
    };
  };
  const mouse = (type: string, e: React.MouseEvent, extra: object = {}) => {
    if (!metaRef.current) return;
    send({ cmd: 'mouse', params: { type, ...point(e), modifiers: modifiers(e), buttons: e.buttons, ...extra } });
  };
  const moveQueued = useRef<React.MouseEvent | null>(null);

  // Wheel events must not scroll the page around the canvas.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const meta = metaRef.current;
      if (!meta) return;
      const r = canvas.getBoundingClientRect();
      send({
        cmd: 'mouse',
        params: {
          type: 'mouseWheel',
          x: ((e.clientX - r.left) / r.width) * meta.deviceWidth,
          y: ((e.clientY - r.top) / r.height) * meta.deviceHeight,
          deltaX: e.deltaX,
          deltaY: e.deltaY,
          modifiers: modifiers(e),
          button: 'none',
        },
      });
    };
    canvas.addEventListener('wheel', onWheel, { passive: false });
    return () => canvas.removeEventListener('wheel', onWheel);
  }, [send]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    // Let the browser fire a paste event for Ctrl/Cmd+V.
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'v') return;
    e.preventDefault();
    const printable = e.key.length === 1 && !e.ctrlKey && !e.metaKey;
    const text = printable ? e.key : e.key === 'Enter' ? '\r' : undefined;
    send({
      cmd: 'key',
      params: {
        type: text ? 'keyDown' : 'rawKeyDown',
        key: e.key,
        code: e.code,
        text,
        windowsVirtualKeyCode: e.keyCode,
        nativeVirtualKeyCode: e.keyCode,
        modifiers: modifiers(e),
      },
    });
  };
  const onKeyUp = (e: React.KeyboardEvent) => {
    e.preventDefault();
    send({
      cmd: 'key',
      params: {
        type: 'keyUp',
        key: e.key,
        code: e.code,
        windowsVirtualKeyCode: e.keyCode,
        nativeVirtualKeyCode: e.keyCode,
        modifiers: modifiers(e),
      },
    });
  };

  const go = () => {
    let url = address.trim();
    if (!url) return;
    if (!/^[a-z]+:/i.test(url)) url = `https://${url}`;
    if (selected) send({ cmd: 'navigate', params: { url } });
    else send({ cmd: 'newTab', url });
    setDraft(null);
    canvasRef.current?.focus();
  };

  return (
    <div className="live-browser">
      <div className="live-tabs">
        {tabs.map((t) => (
          <div
            key={t.targetId}
            className={`live-tab ${t.targetId === selected ? 'active' : ''}`}
            onClick={() => select(t.targetId)}
            title={t.url}
          >
            <span>{t.title || t.url || 'New tab'}</span>
            <button
              className="quiet icon"
              title="Close tab"
              onClick={(e) => {
                e.stopPropagation();
                send({ cmd: 'closeTab', targetId: t.targetId });
              }}
            >
              <X size={12} />
            </button>
          </div>
        ))}
        <button className="quiet icon" title="New tab" onClick={() => send({ cmd: 'newTab', url: 'about:blank' })}>
          <Plus size={14} />
        </button>
      </div>
      <div className="live-bar">
        <button className="quiet icon" title="Back" onClick={() => send({ cmd: 'back' })} disabled={!selected}>
          <ArrowLeft size={15} />
        </button>
        <button className="quiet icon" title="Reload" onClick={() => send({ cmd: 'reload' })} disabled={!selected}>
          <RotateCw size={15} />
        </button>
        <input
          value={address}
          spellCheck={false}
          placeholder="Address"
          onFocus={() => setDraft(address)}
          onBlur={() => setDraft(null)}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && go()}
        />
        <span className={`live-status ${status}`}>
          {status === 'open' ? 'live' : status === 'connecting' ? 'connecting…' : 'reconnecting…'}
        </span>
      </div>
      {error && <p className="error small live-error">{error}</p>}
      <div className="live-stage">
        {tabs.length === 0 && status === 'open' && (
          <p className="muted live-empty">No tab open. Type an address above, for example a job site to log in to.</p>
        )}
        <canvas
          ref={canvasRef}
          tabIndex={0}
          onMouseDown={(e) => {
            canvasRef.current?.focus();
            mouse('mousePressed', e, { button: BUTTONS[e.button] ?? 'none', clickCount: e.detail || 1 });
          }}
          onMouseUp={(e) => mouse('mouseReleased', e, { button: BUTTONS[e.button] ?? 'none', clickCount: e.detail || 1 })}
          onMouseMove={(e) => {
            if (!moveQueued.current) {
              requestAnimationFrame(() => {
                if (moveQueued.current) mouse('mouseMoved', moveQueued.current, { button: 'none' });
                moveQueued.current = null;
              });
            }
            moveQueued.current = e;
          }}
          onContextMenu={(e) => e.preventDefault()}
          onKeyDown={onKeyDown}
          onKeyUp={onKeyUp}
          onPaste={(e) => {
            e.preventDefault();
            send({ cmd: 'insertText', params: { text: e.clipboardData.getData('text') } });
          }}
        />
      </div>
    </div>
  );
}
