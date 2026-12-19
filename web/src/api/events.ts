// Live updates from the backend over Server-Sent Events (/api/events).
//
// "Something changed" events refresh the affected queries (batched, so a
// busy agent does not flood the server). Log lines and the text an agent is
// typing go to whoever listens for that step or chat.

import { useEffect } from 'react';
import { useQueryClient, type QueryClient } from '@tanstack/react-query';
import type { ChatEntry } from './generated/ChatEntry';
import type { Event } from './generated/Event';
import type { LogEntry } from './generated/LogEntry';

type Delta = { type: 'delta'; itemId: string; delta: string };
export type StepMessage = { type: 'log'; entry: LogEntry } | Delta;
export type ChatMessage = { type: 'log'; entry: ChatEntry } | Delta;

// Listeners by channel: `step:12`, `task:5`, `chat:3`.
const listeners = new Map<string, Set<(message: never) => void>>();

function subscribe(channel: string, listener: (message: never) => void): () => void {
  let set = listeners.get(channel);
  if (!set) {
    set = new Set();
    listeners.set(channel, set);
  }
  set.add(listener);
  return () => {
    set.delete(listener);
    if (set.size === 0) listeners.delete(channel);
  };
}

function emit(channel: string, message: StepMessage | ChatMessage) {
  listeners.get(channel)?.forEach((listener) => (listener as (m: typeof message) => void)(message));
}

/** Listens for live log lines of one step. Returns the unsubscribe function. */
export function subscribeStep(stepId: number, listener: (message: StepMessage) => void): () => void {
  return subscribe(`step:${stepId}`, listener);
}

/** Listens for live log lines of one source task. */
export function subscribeTask(taskId: number, listener: (message: StepMessage) => void): () => void {
  return subscribe(`task:${taskId}`, listener);
}

/** Listens for live entries of one Assistant chat. */
export function subscribeChat(chatId: number, listener: (message: ChatMessage) => void): () => void {
  return subscribe(`chat:${chatId}`, listener);
}

const FLUSH_MS = 400;

/** Connects once, in the app layout. EventSource reconnects by itself. */
export function useLiveEvents() {
  const queryClient = useQueryClient();

  useEffect(() => {
    const source = new EventSource('/api/events');
    const changedJobs = new Set<number>();
    let all = false;
    let sources = false;
    let timer: number | undefined;

    const flush = () => {
      timer = undefined;
      refresh(queryClient, all ? null : [...changedJobs]);
      if (all || sources) {
        queryClient.invalidateQueries({ queryKey: ['sources'] });
        // Sites and search terms decide whether the setup can be finished.
        queryClient.invalidateQueries({ queryKey: ['setup'] });
      }
      // Reviews are tasks too: their progress comes with sourcesChanged.
      if (all || sources) queryClient.invalidateQueries({ queryKey: ['ideas'] });
      if (all) queryClient.invalidateQueries({ queryKey: ['chat'] });
      if (all) queryClient.invalidateQueries({ queryKey: ['requests'] });
      // The inbox check is a task too.
      if (all || sources) queryClient.invalidateQueries({ queryKey: ['mail'] });
      // Jobs that wait for approval change with their runs.
      if (all || changedJobs.size > 0) queryClient.invalidateQueries({ queryKey: ['approvals'] });
      changedJobs.clear();
      all = false;
      sources = false;
    };
    const schedule = () => {
      timer ??= window.setTimeout(flush, FLUSH_MS);
    };

    source.onmessage = (message) => {
      const event = JSON.parse(message.data) as Event;
      switch (event.type) {
        case 'jobChanged':
          changedJobs.add(event.jobId);
          schedule();
          break;
        case 'stepLog':
          emit(`step:${event.stepId}`, { type: 'log', entry: event.entry });
          break;
        case 'stepDelta':
          emit(`step:${event.stepId}`, { type: 'delta', itemId: event.itemId, delta: event.delta });
          break;
        case 'profileChanged':
          queryClient.invalidateQueries({ queryKey: ['job'] });
          queryClient.invalidateQueries({ queryKey: ['profile'] });
          queryClient.invalidateQueries({ queryKey: ['setup'] });
          break;
        case 'chatLog':
          emit(`chat:${event.chatId}`, { type: 'log', entry: event.entry });
          break;
        case 'chatDelta':
          emit(`chat:${event.chatId}`, { type: 'delta', itemId: event.itemId, delta: event.delta });
          break;
        case 'chatChanged':
          queryClient.invalidateQueries({ queryKey: ['assistant'] });
          queryClient.invalidateQueries({ queryKey: ['chat', event.chatId] });
          queryClient.invalidateQueries({ queryKey: ['chats'] });
          break;
        case 'sourcesChanged':
          sources = true;
          schedule();
          break;
        case 'requestsChanged':
          queryClient.invalidateQueries({ queryKey: ['requests'] });
          break;
        case 'ideasChanged':
          queryClient.invalidateQueries({ queryKey: ['ideas'] });
          break;
        case 'mailChanged':
          queryClient.invalidateQueries({ queryKey: ['mail'] });
          queryClient.invalidateQueries({ queryKey: ['settings'] });
          break;
        case 'taskLog':
          emit(`task:${event.taskId}`, { type: 'log', entry: event.entry });
          break;
        case 'taskDelta':
          emit(`task:${event.taskId}`, { type: 'delta', itemId: event.itemId, delta: event.delta });
          break;
      }
    };
    // Missed events, or back after a lost connection: reload everything.
    const reloadAll = () => {
      all = true;
      schedule();
    };
    source.addEventListener('lagged', reloadAll);
    source.onopen = reloadAll;

    return () => {
      source.close();
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [queryClient]);
}

function refresh(queryClient: QueryClient, jobIds: number[] | null) {
  if (jobIds === null) queryClient.invalidateQueries({ queryKey: ['assistant'] });
  queryClient.invalidateQueries({ queryKey: ['activity'] });
  queryClient.invalidateQueries({ queryKey: ['jobs'] });
  queryClient.invalidateQueries({ queryKey: ['run'] });
  queryClient.invalidateQueries({ queryKey: ['setup'] });
  if (jobIds === null) {
    queryClient.invalidateQueries({ queryKey: ['job'] });
  } else {
    jobIds.forEach((id) => queryClient.invalidateQueries({ queryKey: ['job', id] }));
  }
}
