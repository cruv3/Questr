import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { Send } from 'lucide-react';
import { api } from '../api/client';
import { subscribeStep, subscribeTask } from '../api/events';
import type { LogEntry } from '../api/generated/LogEntry';
import { clock } from '../lib/format';

/** A pipeline step or a source task: both have a live log. */
type Target = { stepId: number; taskId?: undefined } | { taskId: number; stepId?: undefined };

/**
 * The live log of one step or task: what the agent says, runs and calls.
 * Mount it with a `key` per step or task so its state starts fresh.
 */
export function Terminal(target: Target) {
  const { stepId, taskId } = target;
  const log = useQuery({
    queryKey: taskId !== undefined ? ['taskLog', taskId] : ['stepLog', stepId],
    queryFn: () => (taskId !== undefined ? api.taskLog(taskId) : api.stepLog(stepId!)),
  });
  const [live, setLive] = useState<LogEntry[]>([]);
  const [typing, setTyping] = useState<{ itemId: string; text: string } | null>(null);

  useEffect(() => {
    const listener = (message: Parameters<Parameters<typeof subscribeStep>[1]>[0]) => {
        if (message.type === 'log') {
          setLive((entries) => [...entries, message.entry]);
          if (message.entry.kind === 'message') setTyping(null);
        } else {
          setTyping((t) =>
            t && t.itemId === message.itemId
              ? { itemId: t.itemId, text: t.text + message.delta }
              : { itemId: message.itemId, text: message.delta },
          );
        }
    };
    return taskId !== undefined ? subscribeTask(taskId, listener) : subscribeStep(stepId!, listener);
  }, [stepId, taskId]);

  // Stored lines plus live ones; a line can be in both while the log loads.
  const entries = useMemo(() => {
    const byId = new Map<number, LogEntry>();
    for (const e of log.data ?? []) byId.set(e.id, e);
    for (const e of live) byId.set(e.id, e);
    return [...byId.values()].sort((a, b) => a.id - b.id);
  }, [log.data, live]);

  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  useLayoutEffect(() => {
    if (stick.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [entries, typing]);
  const onScroll = () => {
    const el = box.current;
    if (el) stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
  };

  return (
    <div className="terminal" ref={box} onScroll={onScroll}>
      {log.isPending && <div className="term-line muted">Loading…</div>}
      {log.isSuccess && entries.length === 0 && !typing && <div className="term-line muted">Nothing yet.</div>}
      {entries.map((entry) => (
        <TermLine key={entry.id} entry={entry} />
      ))}
      {typing && (
        <div className="term-line message">
          <span className="term-time" />
          <span className="term-text">
            {typing.text}
            <span className="cursor" />
          </span>
        </div>
      )}
    </div>
  );
}

const PREFIX: Record<LogEntry['kind'], string> = {
  message: '',
  reasoning: '',
  command: '$ ',
  tool: 'tool call · ',
  skill: 'skill · ',
  search: 'search: ',
  user: 'you: ',
  error: '',
  info: '',
  change: 'changed: ',
  document: 'document: ',
};

function TermLine({ entry }: { entry: LogEntry }) {
  const head = (
    <>
      <span className="term-time">{clock(entry.at)}</span>
      <span className="term-text">
        {PREFIX[entry.kind]}
        {entry.text}
      </span>
    </>
  );
  if (entry.detail) {
    return (
      <details className={`term-line ${entry.kind}`}>
        <summary>{head}</summary>
        <pre className="term-detail">{entry.detail}</pre>
      </details>
    );
  }
  return <div className={`term-line ${entry.kind}`}>{head}</div>;
}

/** Sends a message into the running step or task ("steering"). */
export function SteerBox({ disabled, ...target }: Target & { disabled: boolean }) {
  const [text, setText] = useState('');
  const steer = useMutation({
    mutationFn: () =>
      target.taskId !== undefined ? api.steerTask(target.taskId, text.trim()) : api.steer(target.stepId!, text.trim()),
    onSuccess: () => setText(''),
  });

  const submit = (e?: FormEvent) => {
    e?.preventDefault();
    if (text.trim() && !steer.isPending) steer.mutate();
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  };

  return (
    <form className="steer" onSubmit={submit}>
      <textarea
        rows={2}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        disabled={disabled}
        placeholder={
          disabled ? 'You can steer a step while it runs.' : 'Tell the agent something, for example "keep it shorter"…'
        }
      />
      <button className="primary" type="submit" disabled={disabled || !text.trim() || steer.isPending}>
        <Send size={15} /> Send
      </button>
      {steer.isError && <p className="error">{steer.error.message}</p>}
    </form>
  );
}
