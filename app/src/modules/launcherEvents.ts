import type { GameExited, InstallProgress } from '../types.ts';

type Release = () => void | Promise<void>;

async function releaseListener(release: Release) {
  // The native event channel may already have closed during window teardown.
  try { await release(); } catch { /* callbacks are invalidated by generation */ }
}
interface EventAdapter {
  listen<T>(name: string, handler: (event: { payload: T }) => void): Promise<Release>;
  setInterval(handler: () => void, milliseconds: number): number;
  clearInterval(id: number): void;
}
interface EventHandlers {
  installProgress(progress: InstallProgress): void;
  gameExited(result: GameExited): void;
  reconcile(): Promise<void>;
  error?(error: unknown): void;
}

/** Owns subscriptions and polling, including registrations that finish after stop. */
export function createLauncherEvents(adapter: EventAdapter, handlers: EventHandlers) {
  let generation = 0;
  let active = false;
  let starting: Promise<void> | null = null;
  let releases: Release[] = [];
  let timer: number | null = null;

  function stop() {
    active = false;
    generation++;
    starting = null;
    if (timer !== null) adapter.clearInterval(timer);
    timer = null;
    for (const release of releases.splice(0)) void releaseListener(release);
  }

  function start(): Promise<void> {
    if (starting) return starting;
    if (active) return Promise.resolve();
    active = true;
    const current = ++generation;
    const isCurrent = () => active && generation === current;
    const register = async <T>(name: string, handler: (payload: T) => void) => {
      try {
        const release = await adapter.listen<T>(name, event => {
          if (isCurrent()) handler(event.payload);
        });
        if (isCurrent()) releases.push(release);
        else await releaseListener(release);
      } catch (error) {
        // One unavailable channel must not disable the other channel or exit polling.
        if (isCurrent()) handlers.error?.(error);
      }
    };
    starting = Promise.all([
      register('install-progress', handlers.installProgress),
      register('game-exited', handlers.gameExited),
    ]).then(() => {});
    let polling = false;
    try {
      timer = adapter.setInterval(async () => {
        if (!isCurrent() || polling) return;
        polling = true;
        try {
          await handlers.reconcile();
        } catch (error) {
          if (isCurrent()) handlers.error?.(error);
        } finally {
          polling = false;
        }
      }, 1500);
    } catch (error) {
      if (isCurrent()) handlers.error?.(error);
    }
    return starting;
  }

  return { start, stop };
}
