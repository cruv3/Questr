import { Component, type ErrorInfo, type ReactNode } from 'react';
import { RotateCcw, ScrollText, TriangleAlert } from 'lucide-react';
import { reportProblem } from '../lib/report';

/**
 * A page that crashes shows this card instead of a blank screen, and the
 * crash goes to the log. `resetKey` (the path) starts over on navigation.
 */
export class ErrorBoundary extends Component<{ children: ReactNode; resetKey: string }, { error: Error | null; key: string }> {
  state = { error: null as Error | null, key: this.props.resetKey };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  static getDerivedStateFromProps(props: { resetKey: string }, state: { error: Error | null; key: string }) {
    return props.resetKey !== state.key ? { error: null, key: props.resetKey } : null;
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    reportProblem('error', `Page crashed: ${error.message}`, `${error.stack ?? ''}\n${info.componentStack ?? ''}`.trim());
  }

  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div className="crash card">
        <TriangleAlert size={22} />
        <div>
          <h2>This page ran into a problem</h2>
          <p className="muted">
            It is saved in the log, with the details needed to fix it. Reloading usually helps; the rest of Questr keeps
            running.
          </p>
          <pre className="crash-message">{this.state.error.message}</pre>
          <div className="card-actions">
            <button className="primary" onClick={() => location.reload()}>
              <RotateCcw size={14} /> Reload
            </button>
            <a className="button" href="/logs">
              <ScrollText size={14} /> Open the log
            </a>
          </div>
        </div>
      </div>
    );
  }
}
