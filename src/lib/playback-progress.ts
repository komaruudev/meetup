import { getPlaybackPosition, savePlaybackPosition } from "./api";

type PendingProgress = { next: number | null; settled: Promise<void> };
const pending = new Map<string, PendingProgress>();

export async function readPlaybackProgress(projectId: string): Promise<number | null> {
  // A remount of the same recording must observe its preceding pause write.
  await pending.get(projectId)?.settled;
  return getPlaybackPosition(projectId);
}

async function flushProgress(projectId: string, entry: PendingProgress): Promise<void> {
  try {
    while (entry.next !== null) {
      const latest = entry.next;
      entry.next = null;
      try {
        await savePlaybackPosition(projectId, latest);
      } catch {
        // Progress is best-effort; do not interrupt playback or discard later samples.
      }
    }
  } finally {
    if (pending.get(projectId) === entry) pending.delete(projectId);
  }
}

export function forgetPlaybackProgress(projectId: string): Promise<void> {
  const prior = pending.get(projectId);
  // Discard any unstarted samples from before the explicit clear, not later playback.
  if (prior) prior.next = null;
  const entry: PendingProgress = { next: null, settled: Promise.resolve() };
  pending.set(projectId, entry);
  const clear = (async () => {
    await prior?.settled;
    await savePlaybackPosition(projectId, 0);
  })();
  entry.settled = clear.catch(() => undefined).then(() => flushProgress(projectId, entry));
  return clear;
}

export function recordPlaybackProgress(projectId: string, positionMs: number): void {
  const previous = pending.get(projectId);
  if (previous) {
    previous.next = positionMs;
    return;
  }
  const entry: PendingProgress = { next: positionMs, settled: Promise.resolve() };
  pending.set(projectId, entry);
  entry.settled = flushProgress(projectId, entry);
}
