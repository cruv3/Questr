// The live view of Questr's Chrome: tabs, an address bar and the page as a
// canvas. Clicks, keys and pasted text go to the page. Frames come over a
// WebSocket (/api/browser/live) as JPEGs; see backend/src/browser/live.rs.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ArrowUpRight, Globe, Keyboard, Maximize, Minimize, Minus, Plus, RotateCw, X } from 'lucide-react';
import { TabLogin } from './SiteLogins';
import { useBrowserStream } from './useBrowserStream';

const ZOOM = [1, 1.25, 1.5, 2, 3, 4];
const BUTTONS = ['left', 'middle', 'right'];

const modifiers = (e: { altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }) =>
  (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);

/** `focusTab`: select this tab once it exists (for example a login page the agent waits on). */
export function LiveBrowser({ focusTab }: { focusTab?: string | null }) {
  const { canvasRef, metaRef, selected, status, tabs, select, ready, error, setError, send } = useBrowserStream(focusTab);
  const [draft, setDraft] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [keyboard, setKeyboard] = useState(false);
  const [zoom, setZoom] = useState(0);
  const zoomCenter = useRef<{ x: number; y: number } | null>(null);
  const addressRef = useRef<HTMLInputElement>(null);
  const activeTab = useRef<HTMLDivElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const moveQueued = useRef<React.MouseEvent | null>(null);
  const current = tabs.find((t) => t.targetId === selected);
  const address = draft ?? (current?.url === 'about:blank' ? '' : current?.url ?? '');
  const connected = status === 'open';
  const empty = connected && (!current || current.url === 'about:blank');

  useEffect(() => {
    moveQueued.current = null;
    stage.current?.scrollTo(0, 0);
    activeTab.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }, [selected]);

  useEffect(() => {
    if (!expanded) return;
    const escape = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setExpanded(false);
      }
    };
    document.addEventListener('keydown', escape, true);
    return () => document.removeEventListener('keydown', escape, true);
  }, [expanded]);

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
  // Pan a zoomed image first, then scroll the remote page.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const onWheel = (e: WheelEvent) => {
      const meta = metaRef.current;
      if (!meta || e.ctrlKey || e.metaKey) return;
      const panel = stage.current;
      if (panel && ((e.deltaY > 0 && panel.scrollTop + panel.clientHeight < panel.scrollHeight - 1)
        || (e.deltaY < 0 && panel.scrollTop > 0) || (e.deltaX && panel.scrollWidth > panel.clientWidth))) return;
      e.preventDefault();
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
  }, [send, canvasRef, metaRef]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!metaRef.current) return;
    if (e.key === 'Escape' && e.shiftKey) {
      canvasRef.current?.blur();
      return;
    }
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
    if (!metaRef.current) return;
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
    if (!url || !connected) return;
    try {
      if (!url.includes('://') && url !== 'about:blank') {
        if (/^[a-z][a-z0-9+.-]*:(?![0-9])/i.test(url)) throw new Error();
        url = `https://${url}`;
      }
      const parsed = new URL(url);
      if (url !== 'about:blank' && !['https:', 'http:'].includes(parsed.protocol)) throw new Error();
      url = parsed.href;
    } catch {
      setError('Enter a valid website address.');
      return;
    }
    setError(null);
    if (selected) send({ cmd: 'navigate', params: { url } });
    else send({ cmd: 'newTab', url });
    setDraft(null);
    addressRef.current?.blur();
  };

  const changeZoom = (level: number) => {
    const panel = stage.current;
    if (panel) {
      zoomCenter.current = {
        x: (panel.scrollLeft + panel.clientWidth / 2) / panel.scrollWidth,
        y: (panel.scrollTop + panel.clientHeight / 2) / panel.scrollHeight,
      };
    }
    setZoom(level);
  };

  useLayoutEffect(() => {
    const panel = stage.current;
    const center = zoomCenter.current;
    if (!panel || !center) return;
    panel.scrollTo(center.x * panel.scrollWidth - panel.clientWidth / 2, center.y * panel.scrollHeight - panel.clientHeight / 2);
    zoomCenter.current = null;
  }, [zoom]);

  const lastTouch = useRef<number | null>(null);
  const scrollPage = (deltaY: number) => {
    const meta = metaRef.current;
    if (meta) send({ cmd: 'mouse', params: { type: 'mouseWheel', x: meta.deviceWidth / 2, y: meta.deviceHeight / 2, deltaX: 0, deltaY } });
  };

  return (
    <div className={`live-browser${expanded ? ' expanded' : ''}`}>
      <div className="live-tabs">
        <div className="live-tab-strip">
          {tabs.map((t) => (
            <div key={t.targetId} ref={t.targetId === selected ? activeTab : null}
              className={`live-tab${t.targetId === selected ? ' active' : ''}`}>
              <button className="quiet live-tab-title" title={t.url} aria-pressed={t.targetId === selected}
                onClick={() => select(t.targetId)}>
                <Globe size={14} />
                <span>{t.url === 'about:blank' ? 'New tab' : t.title || t.url}</span>
              </button>
              <button className="quiet icon" title="Close tab" onClick={() => send({ cmd: 'closeTab', targetId: t.targetId })}>
                <X size={14} />
              </button>
            </div>
          ))}
        </div>
        <button className="quiet icon" title="New tab" disabled={!connected} onClick={() => {
          send({ cmd: 'newTab', url: 'about:blank' });
          addressRef.current?.focus();
          setDraft('');
        }}><Plus size={16} /></button>
        <span className={`live-status ${status}`} role="status">
          <span className={`dot${connected ? ' ok' : ''}`} />
          {connected ? 'Live' : status === 'connecting' ? 'Connecting…' : 'Reconnecting…'}
        </span>
        <button className="quiet icon" title={expanded ? 'Exit expanded view (Esc)' : 'Expand browser'}
          onClick={() => setExpanded(!expanded)}>{expanded ? <Minimize size={16} /> : <Maximize size={16} />}</button>
      </div>
      <div className="live-bar">
        <button className="quiet icon" title="Back" onClick={() => send({ cmd: 'back' })} disabled={!selected}>
          <ArrowLeft size={16} />
        </button>
        <button className="quiet icon" title="Forward" onClick={() => send({ cmd: 'forward' })} disabled={!selected}>
          <ArrowRight size={16} />
        </button>
        <button className="quiet icon" title="Reload" onClick={() => { setError(null); send({ cmd: 'reload' }); }} disabled={!selected}>
          <RotateCw size={15} />
        </button>
        <form className="live-address" onSubmit={(e) => { e.preventDefault(); go(); }}
          onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) setDraft(null); }}>
          <input ref={addressRef} value={address} aria-label="Address" placeholder="Enter a website address"
            inputMode="url" enterKeyHint="go" autoCapitalize="none" spellCheck={false} autoComplete="off"
            onFocus={(e) => { setDraft(address); e.target.select(); }}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Escape') e.currentTarget.blur(); }} />
          <button type="submit" className="quiet icon" title="Go" disabled={!connected || !address.trim()}
            onMouseDown={(e) => e.preventDefault()}><ArrowUpRight size={16} /></button>
        </form>
        <div className="live-tools">
          <button className="quiet icon" title="Zoom out" disabled={!zoom} onClick={() => changeZoom(zoom - 1)}><Minus size={15} /></button>
          <button className="quiet" title="Fit to window" onClick={() => changeZoom(0)}>{zoom ? ZOOM[zoom] * 100 + '%' : 'Fit'}</button>
          <button className="quiet icon" title="Zoom in" disabled={!ready || empty || zoom === ZOOM.length - 1} onClick={() => changeZoom(zoom + 1)}><Plus size={15} /></button>
          <button className="quiet icon" title="Type into the page" disabled={!ready || empty} aria-pressed={keyboard}
            onClick={() => setKeyboard(!keyboard)}><Keyboard size={17} /></button>
        </div>
      </div>
      {focusTab && selected !== focusTab && tabs.some((t) => t.targetId === focusTab) && (
        <div className="tab-login">
          <button className="small-button" onClick={() => select(focusTab)}>Return to requested tab</button>
        </div>
      )}
      {connected && current && <TabLogin tab={current} />}
      {zoom > 0 && ready && !empty && (
        <div className="live-pan">
          <span>Drag to pan</span>
          <button className="quiet" onClick={() => scrollPage(-360)}><ArrowUp size={15} /> Scroll up</button>
          <button className="quiet" onClick={() => scrollPage(360)}><ArrowDown size={15} /> Scroll down</button>
        </div>
      )}
      {keyboard && ready && !empty && (
        <form className="live-type" key={selected + (current?.url ?? '')} onSubmit={(e) => {
          e.preventDefault();
          const input = e.currentTarget.elements.namedItem('entry') as HTMLInputElement;
          if (input.value && metaRef.current) send({ cmd: 'insertText', params: { text: input.value } });
          input.value = '';
          input.focus();
        }}>
          <input autoFocus type="password" autoComplete="off" name="entry" aria-label="Text for the selected field"
            placeholder="Select a field on the page, then type here" />
          <button type="submit">Insert</button>
          <button type="button" className="quiet icon" title="Close typing bar" onClick={() => setKeyboard(false)}><X size={15} /></button>
        </form>
      )}
      {error && <p role="alert" className="error small live-error">{error}</p>}
      <div className="live-stage" ref={stage}>
        {(empty || !ready) && (
          <div className="live-empty">
            <Globe size={26} />
            <strong>{!connected ? 'Connecting to the browser…' : empty ? 'Open a job site' : 'Loading the tab…'}</strong>
            {empty && <span>Enter an address above to sign in or browse.</span>}
          </div>
        )}
        <canvas
          ref={canvasRef}
          className={zoom === 0 ? 'fit' : undefined}
          aria-label="Live web page"
          tabIndex={ready && !empty ? 0 : -1}
          style={{ display: ready && !empty ? 'block' : 'none', width: `${ZOOM[zoom] * 100}%`, touchAction: zoom ? 'auto' : 'none' }}
          onTouchStart={(e) => { lastTouch.current = !zoom && e.touches.length === 1 ? e.touches[0].clientY : null; }}
          onTouchMove={(e) => {
            if (lastTouch.current === null || e.touches.length !== 1) return;
            const y = e.touches[0].clientY;
            scrollPage((lastTouch.current - y) * (metaRef.current?.deviceHeight ?? 1) / e.currentTarget.clientHeight);
            lastTouch.current = y;
          }}
          onMouseDown={(e) => {
            canvasRef.current?.focus({ preventScroll: true });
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
            if (metaRef.current) send({ cmd: 'insertText', params: { text: e.clipboardData.getData('text') } });
          }}
        />
      </div>
    </div>
  );
}
