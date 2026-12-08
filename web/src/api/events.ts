// Live updates from the backend over Server-Sent Events (/api/events).
//
// "Something changed" events refresh the affected queries (batched, so a
// busy agent does not flood the server). Step log lines and the text an
// agent is typing go to whoever listens for that step.

import { useEffect } from 'react';
import { useQueryClient, type QueryClient } from '@tanstack/react-query';
import type { Event } from './generated/Event';
import type { LogEntry } from './generated/LogEntry';

export type StepMessage =
  | { type: 'log'; entry: LogEntry }
  | { type: 'delta'; itemId: string; delta: string };

type Listener = (message: StepMessage) => void;
const stepListeners = new Map<number, Set<Listener>>();

/** Listens for live log lines of one step. Returns the unsubscribe function. */
export function subscribeStep(stepId: number, listener: Listener): () => void {
  let set = stepListeners.get(stepId);
  if (!set) {
    set = new Set();
    stepListeners.set(stepId, set);
  }
  set.add(listener);
  return () => {
    set.delete(listener);
    if (set.size === 0) stepListeners.delete(stepId);
  };
}

function emit(stepId: number, message: StepMessage) {
  stepListeners.get(stepId)?.forEach((listener) => listener(message));
}

const FLUSH_MS = 400;

/** Connects once, in the app layout. EventSource reconnects by itself. */
export function useLiveEvents() {
  const queryClient = useQueryClient();

  useEffect(() => {
    const source = new EventSource('/api/events');
    const changedJobs = new Set<number>();
    let all = false;
    let timer: number | undefined;

    const flush = () => {
      timer = undefined;
      refresh(queryClient, all ? null : [...changedJobs]);
      changedJobs.clear();
      all = false;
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
          emit(event.stepId, { type: 'log', entry: event.entry });
          break;
        case 'stepDelta':
          emit(event.stepId, { type: 'delta', itemId: event.itemId, delta: event.delta });
          break;
        case 'profileChanged':
          queryClient.invalidateQueries({ queryKey: ['profile'] });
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
  queryClient.invalidateQueries({ queryKey: ['activity'] });
  queryClient.invalidateQueries({ queryKey: ['jobs'] });
  queryClient.invalidateQueries({ queryKey: ['run'] });
  if (jobIds === null) {
    queryClient.invalidateQueries({ queryKey: ['job'] });
  } else {
    jobIds.forEach((id) => queryClient.invalidateQueries({ queryKey: ['job', id] }));
  }
}
