import type { VocabEntry } from "./types";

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

/** Parse `MM:SS` or `HH:MM:SS` timestamp string into milliseconds. */
export function parseTimestampToMs(raw: string): number | null {
  const cleaned = raw.trim().replace(/^[[(]+|[\])]+$/g, "");
  const parts = cleaned.split(":");
  if (parts.length !== 2 && parts.length !== 3) return null;
  const nums = parts.map((p) => Number(p));
  if (nums.some((n) => !Number.isInteger(n) || n < 0)) return null;

  if (nums.length === 2) {
    const [m, s] = nums;
    if (s >= 60) return null;
    return (m * 60 + s) * 1000;
  }
  const [h, m, s] = nums;
  if (m >= 60 || s >= 60) return null;
  return (h * 3600 + m * 60 + s) * 1000;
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

export const SUPPORTED_MEDIA_EXTENSIONS = [
  "mp4",
  "mkv",
  "mov",
  "webm",
  "avi",
  "m4v",
  "mp3",
  "wav",
  "m4a",
  "flac",
  "ogg",
  "opus",
];

export function isSupportedMediaPath(path: string): boolean {
  return SUPPORTED_MEDIA_EXTENSIONS.includes(mediaExtension(path));
}
