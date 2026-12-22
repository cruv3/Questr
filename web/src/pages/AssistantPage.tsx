import {
  Fragment,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Briefcase,
  ExternalLink,
  FileText,
  History,
  LoaderCircle,
  MessageSquarePlus,
  Paperclip,
  Send,
  Square,
  Trash2,
  Undo2,
  X,
} from 'lucide-react';
import { useSearchParams } from 'react-router';
import { api } from '../api/client';
import { subscribeChat } from '../api/events';
import type { ChatEntry } from '../api/generated/ChatEntry';
import type { ChatView } from '../api/generated/ChatView';
import { UsageLimitBanner } from '../components/UsageLimitBanner';
import { PageHeader } from '../components/Page';
import { clock, timeAgo } from '../lib/format';
import { jobTitle, shortUrl } from '../lib/labels';

export function AssistantPage() {
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const queryClient = useQueryClient();
  // null: the chat used last.
  const [chatId, setChatId] = useState<number | null>(null);
  const [showChats, setShowChats] = useState(() => localStorage.getItem('questr.chats') === '1');
  const toggleChats = () => {
    localStorage.setItem('questr.chats', showChats ? '0' : '1');
    setShowChats(!showChats);
  };
  const chat = useQuery({
    queryKey: chatId === null ? ['assistant'] : ['chat', chatId],
    queryFn: () => (chatId === null ? api.assistant() : api.chat(chatId)),
  });
  const newChat = useMutation({
    mutationFn: api.newChat,
    onSuccess: (view) => {
      queryClient.setQueryData(['assistant'], view);
      setChatId(null);
    },
  });

  return (
    <div className="assistant-page">
      <PageHeader
        title="Assistant"
        description="Ask about a job, your CV or a certificate on your profile. You can undo every profile change."
        actions={
          <>
            <button className={showChats ? 'active' : ''} onClick={toggleChats} aria-pressed={showChats}>
              <History size={15} /> Chats
            </button>
            <button
              onClick={() => newChat.mutate()}
              disabled={!chat.data || chat.data.busy || chat.data.entries.length === 0 || newChat.isPending}
            >
              <MessageSquarePlus size={15} /> New chat
            </button>
          </>
        }
      />
      {activity.data?.usageLimit && <UsageLimitBanner activity={activity.data} />}
      {chat.isError && <p className="error">{chat.error.message}</p>}
      {newChat.isError && <p className="error">{newChat.error.message}</p>}
      <div className={`assistant-body ${showChats ? 'with-chats' : ''}`}>
        {showChats && (
          <ChatList
            selected={chat.data?.id ?? null}
            onOpen={setChatId}
            onDeleted={(id) => {
              if (id === chat.data?.id) setChatId(null);
              queryClient.invalidateQueries({ queryKey: ['assistant'] });
            }}
          />
        )}
        {chat.data && <Chat key={chat.data.id} view={chat.data} />}
      </div>
    </div>
  );
}

/** Earlier chats, used last first. Opening one continues it. */
function ChatList({
  selected,
  onOpen,
  onDeleted,
}: {
  selected: number | null;
  onOpen: (id: number) => void;
  onDeleted: (id: number) => void;
}) {
  const queryClient = useQueryClient();
  const chats = useQuery({ queryKey: ['chats'], queryFn: api.chats });
  const remove = useMutation({
    mutationFn: (id: number) => api.deleteChat(id),
    onSuccess: (_, id) => {
      queryClient.invalidateQueries({ queryKey: ['chats'] });
      onDeleted(id);
    },
  });
  const list = chats.data ?? [];

  return (
    <nav className="chat-list" aria-label="Chats">
      {chats.isError && <p className="error small">{chats.error.message}</p>}
      {remove.isError && <p className="error small">{remove.error.message}</p>}
      {chats.data && list.length === 0 && <p className="muted small">No earlier chats yet.</p>}
      {list.map((c) => (
        <div key={c.id} className={`chat-list-item ${c.id === selected ? 'selected' : ''}`}>
          <button className="chat-list-open" onClick={() => onOpen(c.id)} title={c.title}>
            <span className="chat-list-title">{c.title}</span>
            <span className="muted small">
              {c.busy ? 'Answering…' : timeAgo(c.updatedAt)} · {c.messages} message{c.messages === 1 ? '' : 's'}
            </span>
          </button>
          <button
            className="quiet icon chat-list-delete"
            title="Delete this chat"
            disabled={c.busy || remove.isPending}
            onClick={() => window.confirm(`Delete the chat "${c.title}"? Changes it made to your profile stay.`) && remove.mutate(c.id)}
          >
            <Trash2 size={13} />
          </button>
        </div>
      ))}
    </nav>
  );
}

/** Entries that show what the agent did, folded into one line. */
const WORK_KINDS: ChatEntry['kind'][] = ['reasoning', 'command', 'tool', 'skill', 'search'];

type Block = { type: 'entry'; entry: ChatEntry } | { type: 'work'; entries: ChatEntry[] };

/** A chat with the Assistant: its log and the message box. */
export function Chat({
  view,
  welcome,
  placeholder,
}: {
  view: ChatView;
  /** Shown while the chat is empty. */
  welcome?: ReactNode;
  placeholder?: string;
}) {
  const [live, setLive] = useState<ChatEntry[]>([]);
  const [file, setFile] = useState<File | null>(null);
  const [dragging, setDragging] = useState(false);
  // dragenter and dragleave also fire for child elements.
  const dragDepth = useRef(0);
  const hasFiles = (e: DragEvent) => e.dataTransfer.types.includes('Files');
  const onDragEnter = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth.current += 1;
    setDragging(true);
  };
  const onDragLeave = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    dragDepth.current = Math.max(0, dragDepth.current - 1);
    if (dragDepth.current === 0) setDragging(false);
  };
  const onDrop = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth.current = 0;
    setDragging(false);
    const dropped = e.dataTransfer.files[0];
    if (dropped) setFile(dropped);
  };
  const [typing, setTyping] = useState<{ itemId: string; text: string } | null>(null);

  useEffect(
    () =>
      subscribeChat(view.id, (message) => {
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
      }),
    [view.id],
  );

  // Live entries plus stored ones; stored ones win (they know about undos).
  const blocks = useMemo(() => {
    const byId = new Map<number, ChatEntry>();
    for (const e of live) byId.set(e.id, e);
    for (const e of view.entries) byId.set(e.id, e);
    const entries = [...byId.values()].sort((a, b) => a.id - b.id);
    const out: Block[] = [];
    for (const entry of entries) {
      const last = out[out.length - 1];
      if (WORK_KINDS.includes(entry.kind)) {
        if (last?.type === 'work') last.entries.push(entry);
        else out.push({ type: 'work', entries: [entry] });
      } else {
        out.push({ type: 'entry', entry });
      }
    }
    return out;
  }, [live, view.entries]);

  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  useLayoutEffect(() => {
    if (stick.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [blocks, typing, view.busy]);
  const onScroll = () => {
    const el = box.current;
    if (el) stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
  };

  return (
    <div
      className="chat"
      onDragEnter={onDragEnter}
      onDragLeave={onDragLeave}
      onDragOver={(e) => hasFiles(e) && e.preventDefault()}
      onDrop={onDrop}
    >
      {dragging && (
        <div className="chat-drop">
          <FileText size={28} />
          Drop your CV here (PDF or text)
        </div>
      )}
      <div className="chat-log" ref={box} onScroll={onScroll}>
        {blocks.length === 0 && !view.busy && (welcome ?? <Welcome />)}
        {blocks.map((block) =>
          block.type === 'work' ? (
            <WorkLines key={`w${block.entries[0].id}`} entries={block.entries} active={view.busy} />
          ) : (
            <Entry key={block.entry.id} entry={block.entry} />
          ),
        )}
        {typing && view.busy && (
          <div className="chat-msg agent">
            <RichText text={typing.text} />
            <span className="cursor" />
          </div>
        )}
        {view.busy && !typing && (
          <div className="chat-activity muted small" role="status" aria-live="polite">
            <LoaderCircle size={14} className="spin" /> {view.activity ?? 'Working'}…
          </div>
        )}
      </div>
      <Composer
        chatId={view.id}
        busy={view.busy}
        placeholder={placeholder}
        file={file}
        setFile={setFile}
        onSent={() => (stick.current = true)}
      />
    </div>
  );
}

function Welcome() {
  return (
    <div className="chat-welcome">
      <h2>What can I do for you?</h2>
      <p className="muted">
        Drop your CV here (or use the paperclip) and I fill in your profile. No CV? Just tell me about your work, your company and your projects, and send links. Later, tell me what changes, for example:
      </p>
      <ul className="muted">
        <li>"Compare my certificates with my CV. What’s missing?"</li>
        <li>"No jobs at temp agencies."</li>
        <li>"The cover letters are too formal."</li>
      </ul>
    </div>
  );
}

function Entry({ entry }: { entry: ChatEntry }) {
  switch (entry.kind) {
    case 'user':
      return (
        <div className="chat-msg user" title={clock(entry.at)}>
          {entry.text}
        </div>
      );
    case 'message':
      return (
        <div className="chat-msg agent" title={clock(entry.at)}>
          <RichText text={entry.text} />
        </div>
      );
    case 'change':
      return <ChangeCard entry={entry} />;
    case 'document':
      return (
        <div className="chat-document">
          <FileText size={16} />
          <span>{entry.text}</span>
          {entry.link && (
            <a className="button quiet" href={entry.link} target="_blank" rel="noreferrer">
              <ExternalLink size={14} /> Open PDF
            </a>
          )}
        </div>
      );
    case 'error':
      return <div className="chat-note error">{entry.text}</div>;
    default:
      return (
        <div className="chat-note muted small">
          {entry.text.startsWith('Attached ') && <FileText size={13} />}
          {entry.text}
        </div>
      );
  }
}

function WorkLines({ entries, active }: { entries: ChatEntry[]; active: boolean }) {
  const [open, setOpen] = useState(active);
  // Folds up once the agent is done.
  const [wasActive, setWasActive] = useState(active);
  if (wasActive !== active) {
    setWasActive(active);
    if (!active) setOpen(false);
  }

  const toolCalls = entries.filter((entry) => entry.kind === 'tool').length;
  const skills = entries.filter((entry) => entry.kind === 'skill').length;
  const otherActions = entries.length - toolCalls - skills;
  return (
    <details
      className="chat-work"
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary className="muted small">
        <span>Assistant activity</span>
        {toolCalls > 0 && (
          <span className="chat-work-count">
            {toolCalls} tool {toolCalls === 1 ? 'call' : 'calls'}
          </span>
        )}
        {skills > 0 && (
          <span className="chat-work-count">
            {skills} skill{skills === 1 ? '' : 's'} loaded
          </span>
        )}
        {otherActions > 0 && (
          <span className="chat-work-count">
            {otherActions} other {otherActions === 1 ? 'step' : 'steps'}
          </span>
        )}
      </summary>
      <div className="chat-work-lines">
        {entries.map((e) => (
          <details key={e.id} className={`chat-work-line ${e.kind}`}>
            <summary>
              <span className="term-time">{clock(e.at)}</span>
              <span className="chat-work-label">{workLabel(e)}</span>
            </summary>
            {(e.detail || e.kind === 'reasoning') && <pre className="term-detail">{e.detail ?? e.text}</pre>}
          </details>
        ))}
      </div>
    </details>
  );
}

function workLabel(entry: ChatEntry): string {
  switch (entry.kind) {
    case 'reasoning':
      return 'Thought it over';
    case 'command':
      return `Ran ${entry.text.split('\n')[0].slice(0, 80)}`;
    case 'tool':
      return `Tool call · ${entry.text.replace(/^questr\./, '')}`;
    case 'skill':
      return `Loaded skill · ${entry.text}`;
    case 'search':
      return `Searched "${entry.text}"`;
    default:
      return entry.text;
  }
}

function ChangeCard({ entry }: { entry: ChatEntry }) {
  const queryClient = useQueryClient();
  const undo = useMutation({
    mutationFn: () => api.undoChange(entry.change!.id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['assistant'] });
      queryClient.invalidateQueries({ queryKey: ['chat'] });
    },
  });
  const undone = entry.change?.undone ?? false;
  return (
    <div className={`chat-change ${undone ? 'undone' : ''}`}>
      <div className="chat-change-head">
        <span className="chat-change-label">Profile changed</span>
        <span className="chat-change-summary">{entry.text}</span>
        {entry.change &&
          (undone ? (
            <span className="pill">Undone</span>
          ) : (
            <button className="quiet" onClick={() => undo.mutate()} disabled={undo.isPending}>
              <Undo2 size={14} /> Undo
            </button>
          ))}
      </div>
      {entry.detail && (
        <details>
          <summary className="muted small">Show what changed</summary>
          <pre className="term-detail">{entry.detail}</pre>
        </details>
      )}
      {undo.isError && <p className="error small">{undo.error.message}</p>}
    </div>
  );
}

/** Plain text with **bold**, `code`, [links](https://…) and bare links;
 * line breaks are kept by CSS. */
export function RichText({ text }: { text: string }) {
  const parts: ReactNode[] = [];
  const pattern = /\*\*([^*]+)\*\*|`([^`]+)`|\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s)]+[^\s).,;:!?])/g;
  let last = 0;
  for (const match of text.matchAll(pattern)) {
    parts.push(text.slice(last, match.index));
    const key = match.index;
    if (match[1] !== undefined) parts.push(<strong key={key}>{match[1]}</strong>);
    else if (match[2] !== undefined) parts.push(<code key={key}>{match[2]}</code>);
    else {
      const href = match[4] ?? match[5];
      parts.push(
        <a key={key} href={href} target="_blank" rel="noreferrer">
          {match[3] ?? shortUrl(href)}
        </a>,
      );
    }
    last = match.index + match[0].length;
  }
  parts.push(text.slice(last));
  return <>{parts.map((p, i) => (typeof p === 'string' ? <Fragment key={`t${i}`}>{p}</Fragment> : p))}</>;
}

const ACCEPT = '.pdf,.txt,.md,application/pdf,text/plain,text/markdown';

function Composer({
  chatId,
  busy,
  placeholder,
  file,
  setFile,
  onSent,
}: {
  chatId: number;
  busy: boolean;
  placeholder?: string;
  file: File | null;
  setFile: (file: File | null) => void;
  onSent: () => void;
}) {
  const [params, setParams] = useSearchParams();
  const prompt = params.get('prompt');
  const jobId = params.get('job') ? Number(params.get('job')) : null;
  const job = useQuery({ queryKey: ['job', jobId], queryFn: () => api.job(jobId!), enabled: jobId !== null });
  const clearJob = () => setParams({});

  const [text, setText] = useState(prompt ?? '');
  const fileInput = useRef<HTMLInputElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);

  // A prompt from a link replaces the text.
  const [shownPrompt, setShownPrompt] = useState(prompt);
  if (prompt && prompt !== shownPrompt) {
    setShownPrompt(prompt);
    setText(prompt);
  }
  useEffect(() => {
    if (prompt) input.current?.focus();
  }, [prompt]);

  // Grows with the text, up to a limit.
  useLayoutEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [text]);

  const send = useMutation({
    mutationFn: () => api.sendMessage(chatId, { text: text.trim(), jobId, file }),
    onSuccess: () => {
      setText('');
      setFile(null);
      if (prompt) {
        const next = new URLSearchParams(params);
        next.delete('prompt');
        setParams(next);
      }
      onSent();
    },
  });
  const stop = useMutation({ mutationFn: () => api.stopChat(chatId) });

  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const canSend = !activity.data?.usageLimit && (text.trim() !== '' || file !== null) && !send.isPending;
  const submit = (e?: FormEvent) => {
    e?.preventDefault();
    if (canSend) send.mutate();
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  };

  return (
    <form className="composer" onSubmit={submit}>
      <div className="composer-box" onClick={() => input.current?.focus()}>
        {(jobId !== null || file) && (
          <div className="composer-chips">
            {jobId !== null && (
              <span className="chip" title="The Assistant gets this job as context">
                <Briefcase size={13} /> {job.data ? jobTitle(job.data.job) : `Job ${jobId}`}
                <button type="button" className="quiet icon" onClick={clearJob} title="Remove">
                  <X size={12} />
                </button>
              </span>
            )}
            {file && (
              <span className="chip">
                <FileText size={13} /> {file.name}
                <button type="button" className="quiet icon" onClick={() => setFile(null)} title="Remove">
                  <X size={12} />
                </button>
              </span>
            )}
          </div>
        )}
        <textarea
          ref={input}
          rows={1}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder={busy ? 'Add something while it works…' : (placeholder ?? 'Write a message, or drop your CV here…')}
        />
        <div className="composer-tools">
          <button
            type="button"
            className="quiet icon"
            title="Attach your CV (PDF or text)"
            onClick={() => fileInput.current?.click()}
          >
            <Paperclip size={17} />
          </button>
          <input
            ref={fileInput}
            type="file"
            accept={ACCEPT}
            hidden
            onChange={(e) => {
              setFile(e.target.files?.[0] ?? null);
              e.target.value = '';
            }}
          />
          <span className="composer-spacer" />
          {busy && (
            <button
              type="button"
              className="quiet icon"
              onClick={() => stop.mutate()}
              disabled={stop.isPending}
              title="Stop"
            >
              <Square size={15} />
            </button>
          )}
          <button className="primary icon round" type="submit" disabled={!canSend} title="Send (Enter)">
            <Send size={15} />
          </button>
        </div>
      </div>
      {(send.error || stop.error) && <p className="error small">{(send.error ?? stop.error)?.message}</p>}
    </form>
  );
}
