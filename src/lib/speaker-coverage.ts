import type { DialogueSegment } from "./types";

export interface SpeakerCoverage {
  speakerId: number;
  speechMs: number;
}

export function estimateSpeakerCoverage(
  segments: readonly Pick<DialogueSegment, "speakerId" | "startMs" | "endMs">[],
): SpeakerCoverage[] {
  const intervals = new Map<number, [number, number][]>();
  for (const { speakerId, startMs, endMs } of segments) {
    const start = Math.max(0, startMs);
    if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || endMs <= start) continue;

    const speakerIntervals = intervals.get(speakerId);
    if (speakerIntervals) speakerIntervals.push([start, endMs]);
    else intervals.set(speakerId, [[start, endMs]]);
  }

  const coverage: SpeakerCoverage[] = [];
  for (const [speakerId, ranges] of intervals) {
    ranges.sort((a, b) => a[0] - b[0]);
    let speechMs = 0;
    let coveredUntil = 0;
    for (const [start, end] of ranges) {
      speechMs += Math.max(0, end - Math.max(start, coveredUntil));
      coveredUntil = Math.max(coveredUntil, end);
    }
    coverage.push({ speakerId, speechMs });
  }
  return coverage.sort((a, b) => b.speechMs - a.speechMs || a.speakerId - b.speakerId);
}
