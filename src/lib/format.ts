import type { DialogueSegment, ProjectBookmark, VocabEntry } from "./types";

export const SPEAKER_PALETTE = [
  { text: "#A8C7FA", bg: "rgba(168, 199, 250, 0.13)", border: "rgba(168, 199, 250, 0.26)", dot: "#A8C7FA" },
  { text: "#81C995", bg: "rgba(129, 201, 149, 0.13)", border: "rgba(129, 201, 149, 0.26)", dot: "#81C995" },
  { text: "#FDD663", bg: "rgba(253, 214, 99, 0.13)", border: "rgba(253, 214, 99, 0.26)", dot: "#FDD663" },
  { text: "#78D9EC", bg: "rgba(120, 217, 236, 0.13)", border: "rgba(120, 217, 236, 0.26)", dot: "#78D9EC" },
  { text: "#D7AEFB", bg: "rgba(215, 174, 251, 0.13)", border: "rgba(215, 174, 251, 0.26)", dot: "#D7AEFB" },
  { text: "#F28B82", bg: "rgba(242, 139, 130, 0.13)", border: "rgba(242, 139, 130, 0.26)", dot: "#F28B82" },
] as const;

export function speakerTheme(speakerId: number) {
  const idx = ((speakerId - 1) % SPEAKER_PALETTE.length + SPEAKER_PALETTE.length) % SPEAKER_PALETTE.length;
  return SPEAKER_PALETTE[idx];
}

export function formatTimestamp(ms: number): string {
  const safe = Math.max(0, Math.floor(ms));
  const totalSec = Math.floor(safe / 1000);
  const hours = Math.floor(totalSec / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;

  const pad = (n: number) => String(n).padStart(2, "0");
  if (hours > 0) {
    return `${pad(hours)}:${pad(minutes)}:${pad(seconds)}`;
  }
  return `${pad(minutes)}:${pad(seconds)}`;
}

export function formatTranscriptQuote(
  segment: Pick<DialogueSegment, "startMs" | "text">,
  speaker: string,
): string {
  return `[${formatTimestamp(segment.startMs)}] ${speaker}: ${segment.text}`;
}

export function formatTranscriptQuotes(
  segments: readonly Pick<DialogueSegment, "startMs" | "speakerId" | "text">[],
  speakerLabel: (id: number) => string,
): string {
  return segments.map((segment) => formatTranscriptQuote(segment, speakerLabel(segment.speakerId))).join("\n\n");
}

export function formatBookmarkTime(positionMs: number): string {
  return `${formatTimestamp(positionMs)}.${String(positionMs % 1000).padStart(3, "0")}`;
}

export function findBookmarks(
  bookmarks: readonly ProjectBookmark[],
  query: string,
): readonly ProjectBookmark[] {
  const lower = (text: string) => text.normalize().toLocaleLowerCase("ru-RU");
  const needle = lower(query.trim());
  if (!needle) return bookmarks;
  return bookmarks.filter(({ positionMs, label }) =>
    formatBookmarkTime(positionMs).includes(needle) || (label !== null && lower(label).includes(needle)),
  );
}

export function formatBookmarkList(bookmarks: readonly ProjectBookmark[]): string {
  return bookmarks.map(({ positionMs, label }) => {
    const time = formatBookmarkTime(positionMs);
    const singleLine = label?.replace(/[\r\n\u0085\u2028\u2029]+/g, " ").trim();
    return singleLine ? `${time} — ${singleLine}` : time;
  }).join("\n");
}

/** Parse a `MM:SS` or `HH:MM:SS` timestamp with an optional fractional second. */
export function parseTimestampToMs(raw: string): number | null {
  const trimmed = raw.trim();
  const wrapped = (trimmed.startsWith("[") && trimmed.endsWith("]")) ||
    (trimmed.startsWith("(") && trimmed.endsWith(")"));
  const value = wrapped ? trimmed.slice(1, -1) : trimmed;
  if (!/^\d+:\d{1,2}(?::\d{1,2})?(?:\.\d{1,3})?$/.test(value)) return null;

  const [clock, fraction = ""] = value.split(".");
  const [first, second, third] = clock.split(":").map(Number);
  const seconds = third === undefined ? second : third;
  if (seconds >= 60 || (third !== undefined && second >= 60)) return null;
  const wholeSeconds = third === undefined ? first * 60 + seconds : first * 3600 + second * 60 + seconds;
  const ms = wholeSeconds * 1000 + Number(fraction.padEnd(3, "0"));
  return Number.isSafeInteger(ms) ? ms : null;
}

export function pluralizeRu(count: number, one: string, few: string, many: string): string {
  const abs = Math.abs(count) % 100;
  const last = abs % 10;
  if (abs >= 11 && abs <= 19) return `${count} ${many}`;
  if (last === 1) return `${count} ${one}`;
  if (last >= 2 && last <= 4) return `${count} ${few}`;
  return `${count} ${many}`;
}

export function pluralizePasses(count: number): string {
  return pluralizeRu(count, "прогон", "прогона", "прогонов");
}

export function pluralizeTerms(count: number): string {
  return pluralizeRu(count, "термин", "термина", "терминов");
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 Б";
  const units = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const digits = idx >= 3 ? 2 : idx >= 2 ? 1 : 0;
  return `${value.toFixed(digits)} ${units[idx]}`;
}

export function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return "—";
  return `${formatBytes(bytesPerSec)}/с`;
}

export function formatRelativeDate(unixSec: number): string {
  if (!unixSec) return "";
  const date = new Date(unixSec * 1000);
  return date
    .toLocaleDateString("ru-RU", {
      day: "numeric",
      month: "short",
      hour: "2-digit",
      minute: "2-digit",
    })
    .toLowerCase();
}

export function stageLabel(stage: string): string {
  switch (stage) {
    case "preparing_audio":
      return "подготовка записи";
    case "extracting_audio":
      return "извлечение звука";
    case "loading_model":
      return "загрузка модели";
    case "diarizing":
      return "разделение спикеров";
    case "transcribing":
      return "распознавание речи";
    case "multipass":
      return "дополнительный прогон";
    case "saving_bundle":
      return "сборка общего файла";
    case "completed":
      return "готово";
    default:
      return "подготовка";
  }
}

export function mediaExtension(path: string): string {
  const dot = path.lastIndexOf(".");
  if (dot < 0) return "";
  return path.slice(dot + 1).toLowerCase();
}

export function parseVocabText(text: string): VocabEntry[] {
  const entries: VocabEntry[] = [];
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#") || line.startsWith("//")) continue;
    const pipeIdx = line.indexOf("|");
    if (pipeIdx >= 0) {
      const canonical = line.slice(0, pipeIdx).trim();
      if (!canonical) continue;
      const aliases = line
        .slice(pipeIdx + 1)
        .split(/[,;]/)
        .map((s) => s.trim())
        .filter(Boolean);
      entries.push({ canonical, aliases });
    } else {
      entries.push({ canonical: line, aliases: [] });
    }
  }
  return entries;
}

export function formatVocabText(entries: VocabEntry[]): string {
  return entries
    .map((e) => (e.aliases.length > 0 ? `${e.canonical} | ${e.aliases.join(", ")}` : e.canonical))
    .join("\n");
}

function vocabKey(term: string): string {
  return term.normalize().toLocaleLowerCase("ru-RU");
}

export function findVocabularyConflicts(entries: readonly VocabEntry[]): { term: string; canonicals: string[] }[] {
  const tokens = new Map<string, { term: string; owners: Map<string, string>; usedAsAlias: boolean }>();
  function record(term: string, canonical: string, alias: boolean) {
    const cleaned = term.trim();
    if (!cleaned) return;
    const key = vocabKey(cleaned);
    const owner = vocabKey(canonical);
    const item = tokens.get(key) ?? { term: cleaned, owners: new Map<string, string>(), usedAsAlias: false };
    if (!item.owners.has(owner)) item.owners.set(owner, canonical);
    item.usedAsAlias ||= alias;
    tokens.set(key, item);
  }
  for (const entry of entries) {
    const canonical = entry.canonical.trim();
    if (!canonical) continue;
    record(canonical, canonical, false);
    for (const alias of entry.aliases) record(alias, canonical, true);
  }
  const conflicts: { term: string; canonicals: string[] }[] = [];
  for (const item of tokens.values()) {
    if (item.usedAsAlias && item.owners.size > 1) {
      conflicts.push({ term: item.term, canonicals: [...item.owners.values()] });
    }
  }
  return conflicts;
}

function safeVocabSuggestionTerm(term: string): boolean {
  return Boolean(term) && !term.startsWith("#") && !term.startsWith("//") &&
    !/[|,;\u0000-\u001f\u007f\u2028\u2029]/.test(term);
}

export function makeVocabularySuggestion(canonical: string, original: string): VocabEntry | null {
  const name = canonical.trim();
  const alias = original.trim();
  if (!safeVocabSuggestionTerm(name)) return null;
  return {
    canonical: name,
    aliases: safeVocabSuggestionTerm(alias) && vocabKey(alias) !== vocabKey(name) ? [alias] : [],
  };
}

export function addVocabularySuggestion(
  draft: string,
  suggestion: VocabEntry,
): { status: "added" | "present" | "conflict"; text: string } {
  const name = vocabKey(suggestion.canonical);
  const alias = suggestion.aliases[0];
  const aliasKey = alias ? vocabKey(alias) : null;
  let existing: { end: number; separator: string } | null = null;
  for (const match of draft.matchAll(/[^\r\n]+/g)) {
    const [line] = match;
    const [entry] = parseVocabText(line);
    if (!entry) continue;
    const entryKey = vocabKey(entry.canonical);
    const aliases = entry.aliases.map(vocabKey);
    if (entryKey === name) {
      if (!aliasKey || aliases.includes(aliasKey)) return { status: "present", text: draft };
      existing ??= {
        end: (match.index ?? 0) + line.trimEnd().length,
        separator: line.includes("|") ? entry.aliases.length > 0 ? ", " : " " : " | ",
      };
    } else if (aliases.includes(name) || (aliasKey && (entryKey === aliasKey || aliases.includes(aliasKey)))) {
      return { status: "conflict", text: draft };
    }
  }

  if (existing && alias) {
    return {
      status: "added",
      text: draft.slice(0, existing.end) + existing.separator + alias + draft.slice(existing.end),
    };
  }
  const separator = !draft || draft.endsWith("\n") ? "" : draft.includes("\r\n") ? "\r\n" : "\n";
  return { status: "added", text: draft + separator + formatVocabText([suggestion]) };
}

const VIDEO_MEDIA_EXTENSIONS = ["mp4", "mkv", "mov", "webm", "avi", "m4v"];
const AUDIO_MEDIA_EXTENSIONS = ["mp3", "wav", "m4a", "flac", "ogg", "opus"];
export const SUPPORTED_MEDIA_EXTENSIONS = [...VIDEO_MEDIA_EXTENSIONS, ...AUDIO_MEDIA_EXTENSIONS];

export type RecordingKind = "audio" | "video" | "unknown";

export function recordingKind(path: string): RecordingKind {
  const name = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
  if (name.lastIndexOf(".") <= 0) return "unknown";
  const extension = mediaExtension(name);
  if (AUDIO_MEDIA_EXTENSIONS.includes(extension)) return "audio";
  if (VIDEO_MEDIA_EXTENSIONS.includes(extension)) return "video";
  return "unknown";
}

export function isSupportedMediaPath(path: string): boolean {
  return SUPPORTED_MEDIA_EXTENSIONS.includes(mediaExtension(path));
}
