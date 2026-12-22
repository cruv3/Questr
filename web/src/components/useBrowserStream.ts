import { useCallback, useEffect, useRef, useState } from 'react';
import type { Tab } from '../api/generated/Tab';

type Meta = { deviceWidth: number; deviceHeight: number };
type Frame = { type: 'frame'; targetId: string; data: string; metadata: Meta };
type ServerMessage =
  | { type: 'tabs'; tabs: Tab[] }
  | { type: 'tabCreated'; targetId: string }
  | Frame
  | { type: 'error'; message: string };

export function useBrowserStream(focusTab?: string | null) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const metaRef = useRef<Meta | null>(null);
  const selectedRef = useRef<string | null>(null);
  const preferred = useRef<string | null>(null);
  const focused = useRef<string | null>(null);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [status, setStatus] = useState<'connecting' | 'open' | 'closed'>('connecting');
  const [error, setError] = useState<string | null>(null);

  const send = useCallback((msg: object) => {
    const ws = wsRef.current;
    if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ targetId: selectedRef.current, ...msg }));
  }, []);

  const clear = useCallback(() => {
    metaRef.current = null;
    setReady(false);
    const canvas = canvasRef.current;
    if (canvas) canvas.getContext('2d')?.clearRect(0, 0, canvas.width, canvas.height);
  }, []);

  const select = useCallback((targetId: string | null) => {
    if (selectedRef.current === targetId) return;
    clear();
    setError(null);
    preferred.current = selectedRef.current = targetId;
    setSelected(targetId);
    if (targetId) send({ cmd: 'select', targetId });
  }, [clear, send]);

  useEffect(() => {
    let closed = false;
    let retry: number | undefined;
    const connect = () => {
      const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/browser/live`);
      wsRef.current = ws;
      // Keep at most one waiting frame while the previous JPEG decodes.
      let decoding = false;
      let waiting: Frame | null = null;
      const draw = async (frame: Frame) => {
        if (closed || ws !== wsRef.current || frame.targetId !== selectedRef.current) return;
        if (decoding) {
          waiting = frame;
          return;
        }
        decoding = true;
        try {
          const bytes = Uint8Array.from(atob(frame.data), (c) => c.charCodeAt(0));
          const image = await createImageBitmap(new Blob([bytes], { type: 'image/jpeg' }));
          const canvas = canvasRef.current;
          if (!closed && ws === wsRef.current && canvas && frame.targetId === selectedRef.current) {
            if (canvas.width !== image.width || canvas.height !== image.height) {
              canvas.width = image.width;
              canvas.height = image.height;
            }
            canvas.getContext('2d')?.drawImage(image, 0, 0);
            metaRef.current = frame.metadata;
            setReady(true);
          }
          image.close();
        } catch {
          // A corrupt frame can be replaced by the next one.
        } finally {
          decoding = false;
          const next = waiting;
          waiting = null;
          if (next) void draw(next);
        }
      };
      ws.onopen = () => {
        if (closed) return;
        setStatus('open');
        setError(null);
      };
      ws.onclose = () => {
        if (closed) return;
        wsRef.current = null;
        selectedRef.current = null;
        setSelected(null);
        setTabs([]);
        clear();
        setStatus('closed');
        retry = window.setTimeout(connect, 1500);
      };
      ws.onmessage = (e) => {
        if (closed) return;
        const msg = JSON.parse(e.data) as ServerMessage;
        if (msg.type === 'tabs') setTabs(msg.tabs);
        else if (msg.type === 'tabCreated') select(msg.targetId);
        else if (msg.type === 'frame') void draw(msg);
        else setError(msg.message);
      };
    };
    connect();
    return () => {
      closed = true;
      window.clearTimeout(retry);
      wsRef.current?.close();
    };
  }, [clear, select]);

  // A handoff is a one-time request, not a lock on the tab.
  useEffect(() => {
    if (!focusTab) focused.current = null;
    if (status !== 'open') return;
    const exists = (id: string | null) => tabs.some((tab) => tab.targetId === id);
    if (focusTab && focusTab !== focused.current && exists(focusTab)) {
      focused.current = focusTab;
      select(focusTab);
    } else if (!exists(selectedRef.current)) {
      select(exists(preferred.current) ? preferred.current : tabs.at(-1)?.targetId ?? null);
    }
  }, [tabs, focusTab, status, select]);

  return { canvasRef, metaRef, selected, status, tabs, select, ready, error, setError, send };
}
