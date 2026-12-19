import { parseTimestampToMs } from "./format";

export type InlineToken =
  | { kind: "text"; text: string }
  | { kind: "bold"; text: string }
  | { kind: "italic"; text: string }
  | { kind: "code"; text: string }
  | { kind: "timestamp"; label: string; ms: number };

export type SummaryTask = { sourceLine: number; checked: boolean };

export type MarkdownBlock =
  | { kind: "heading"; level: 1 | 2 | 3 | 4; sourceLine: number; tokens: InlineToken[] }
  | { kind: "paragraph"; tokens: InlineToken[] }
  | { kind: "list"; ordered: boolean; items: InlineToken[][]; tasks?: (SummaryTask | null)[] }
  | { kind: "quote"; tokens: InlineToken[] }
  | { kind: "code"; lang: string; text: string }
  | { kind: "divider" };

/**
 * Parse inline Markdown formatting plus clickable `[MM:SS]` / `[HH:MM:SS]` timestamps
 * into structured tokens without using unsafe HTML injection.
 */
export function parseInlineTokens(source: string): InlineToken[] {
  const tokens: InlineToken[] = [];
  // Matches: [MM:SS] / [HH:MM:SS], `code`, **bold**, __bold__, *italic*
  const pattern =
    /\[(\d{1,2}:\d{2}(?::\d{2})?)\]|`([^`\n]+)`|\*\*([^*\n]+?)\*\*|__([^_\n]+?)__|\*([^*\n]+?)\*/g;

  let cursor = 0;
  let match: RegExpExecArray | null;

  while ((match = pattern.exec(source)) !== null) {
    if (match.index > cursor) {
      tokens.push({ kind: "text", text: source.slice(cursor, match.index) });
    }

    if (match[1] !== undefined) {
      const ms = parseTimestampToMs(match[1]);
      if (ms !== null) {
        tokens.push({ kind: "timestamp", label: match[1], ms });
      } else {
        tokens.push({ kind: "text", text: match[0] });
      }
    } else if (match[2] !== undefined) {
      tokens.push({ kind: "code", text: match[2] });
    } else if (match[3] !== undefined) {
      tokens.push({ kind: "bold", text: match[3] });
    } else if (match[4] !== undefined) {
      tokens.push({ kind: "bold", text: match[4] });
    } else if (match[5] !== undefined) {
      tokens.push({ kind: "italic", text: match[5] });
    }

    cursor = match.index + match[0].length;
  }

  if (cursor < source.length) {
    tokens.push({ kind: "text", text: source.slice(cursor) });
  }

  return tokens;
}

function renderedText(tokens: readonly InlineToken[]): string {
  return tokens.map((token) => token.kind === "timestamp" ? token.label : token.text).join("");
}

export function findSummaryMatches(blocks: readonly MarkdownBlock[], query: string): number[] {
  const lower = (text: string) => text.normalize().toLocaleLowerCase("ru-RU");
  const needle = lower(query.trim());
  if (!needle) return [];
  const matches: number[] = [];
  for (const [index, block] of blocks.entries()) {
    if (
      block.kind === "list" ? block.items.some((tokens) => lower(renderedText(tokens)).includes(needle))
        : block.kind === "code" ? lower(block.text).includes(needle)
        : block.kind !== "divider" && lower(renderedText(block.tokens)).includes(needle)
    ) matches.push(index);
  }
  return matches;
}

export function getMarkdownHeadings(blocks: readonly MarkdownBlock[]) {
  const headings: { index: number; level: number; title: string }[] = [];
  for (const [index, block] of blocks.entries()) {
    if (block.kind !== "heading") continue;
    const title = renderedText(block.tokens).trim();
    if (title) headings.push({ index, level: block.level, title });
  }
  return headings;
}

export function getMarkdownSection(
  markdown: string,
  blocks: readonly MarkdownBlock[],
  index: number,
): string | null {
  const heading = blocks[index];
  if (heading?.kind !== "heading") return null;
  let endLine: number | undefined;
  for (let nextIndex = index + 1; nextIndex < blocks.length; nextIndex += 1) {
    const next = blocks[nextIndex];
    if (next.kind === "heading" && next.level <= heading.level) {
      endLine = next.sourceLine;
      break;
    }
  }
  return markdown.replace(/\r\n/g, "\n").split("\n").slice(heading.sourceLine, endLine).join("\n");
}

export function getSummaryChecklist(markdown: string, blocks: readonly MarkdownBlock[]) {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  let total = 0;
  const openLines: string[] = [];
  for (const block of blocks) {
    if (block.kind !== "list" || !block.tasks) continue;
    for (const task of block.tasks) {
      if (!task) continue;
      const line = lines[task.sourceLine];
      if (!line) continue;
      total += 1;
      if (!task.checked) openLines.push(line.trimStart());
    }
  }
  return { total, remaining: openLines.length, markdown: openLines.join("\n") };
}

function taskMarker(line: string): RegExpExecArray | null {
  return /^(\s*[-*]\s+\[)([ xX])(\]\s+)(\S.*)$/.exec(line);
}

export function toggleSavedSummaryTask(markdown: string, task: SummaryTask): string | null {
  // A stale line number must not turn a literal checkbox inside a code block into a task.
  const current = parseMarkdownBlocks(markdown).some((block) =>
    block.kind === "list" && block.tasks?.some(
      (candidate) => candidate?.sourceLine === task.sourceLine && candidate.checked === task.checked,
    ),
  );
  if (!current) return null;
  const lines = markdown.split(/(\r?\n)/);
  const index = task.sourceLine * 2;
  const marker = taskMarker(lines[index]);
  if (!marker) return null;
  const offset = marker[1].length;
  lines[index] = lines[index].slice(0, offset) + (task.checked ? " " : "x") + lines[index].slice(offset + 1);
  return lines.join("");
}

/**
 * Streaming-safe Markdown block parser for Russian AI meeting summaries.
 */
export function parseMarkdownBlocks(markdown: string): MarkdownBlock[] {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const raw = lines[i];
    const trimmed = raw.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    // A code fence ends only at an equal-or-longer closing marker on its own line.
    const fence = /^`{3,}/.exec(trimmed)?.[0];
    if (fence) {
      const lang = trimmed.slice(fence.length).trim();
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length) {
        const candidate = lines[i].trim();
        if (candidate.startsWith(fence) && /^`+$/.test(candidate)) {
          i += 1;
          break;
        }
        codeLines.push(lines[i]);
        i += 1;
      }
      blocks.push({ kind: "code", lang, text: codeLines.join("\n") });
      continue;
    }

    // Horizontal divider
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push({ kind: "divider" });
      i += 1;
      continue;
    }

    // Headings (# .. ####)
    const headingMatch = /^(#{1,4})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      const level = Math.min(4, headingMatch[1].length) as 1 | 2 | 3 | 4;
      blocks.push({
        kind: "heading",
        level,
        sourceLine: i,
        tokens: parseInlineTokens(headingMatch[2].trim()),
      });
      i += 1;
      continue;
    }

    // Blockquote
    if (trimmed.startsWith(">")) {
      const quoteLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        quoteLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i += 1;
      }
      blocks.push({
        kind: "quote",
        tokens: parseInlineTokens(quoteLines.join(" ")),
      });
      continue;
    }

    // Unordered list
    if (/^[-*•]\s+/.test(trimmed)) {
      const items: InlineToken[][] = [];
      const tasks: (SummaryTask | null)[] = [];
      while (i < lines.length) {
        const cur = lines[i].trim();
        const itemMatch = /^[-*•]\s+(.+)$/.exec(cur);
        if (!itemMatch) break;
        const marker = taskMarker(lines[i]);
        tasks.push(marker ? { sourceLine: i, checked: marker[2].toLowerCase() === "x" } : null);
        items.push(parseInlineTokens((marker?.[4] ?? itemMatch[1]).trim()));
        i += 1;
      }
      blocks.push({ kind: "list", ordered: false, items, ...(tasks.some(Boolean) ? { tasks } : {}) });
      continue;
    }

    // Ordered list
    if (/^\d+[.)]\s+/.test(trimmed)) {
      const items: InlineToken[][] = [];
      while (i < lines.length) {
        const cur = lines[i].trim();
        const itemMatch = /^\d+[.)]\s+(.+)$/.exec(cur);
        if (!itemMatch) break;
        items.push(parseInlineTokens(itemMatch[1].trim()));
        i += 1;
      }
      blocks.push({ kind: "list", ordered: true, items });
      continue;
    }

    // Paragraph (coalesce contiguous non-special lines)
    const paraLines: string[] = [trimmed];
    i += 1;
    while (i < lines.length) {
      const next = lines[i].trim();
      if (
        !next ||
        next.startsWith("#") ||
        next.startsWith("```") ||
        next.startsWith(">") ||
        /^[-*•]\s+/.test(next) ||
        /^\d+[.)]\s+/.test(next) ||
        /^(-{3,}|\*{3,}|_{3,})$/.test(next)
      ) {
        break;
      }
      paraLines.push(next);
      i += 1;
    }
    blocks.push({
      kind: "paragraph",
      tokens: parseInlineTokens(paraLines.join(" ")),
    });
  }

  return blocks;
}
