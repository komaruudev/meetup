import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open, save } from "@tauri-apps/plugin-dialog";
import { openPath } from "@tauri-apps/plugin-opener";

import type {
  AppSettings,
  BootstrapState,
  DownloadEvent,
  ExportFormat,
  FfmpegStatus,
  HardwareSummary,
  ProjectDetail,
  ProjectSummary,
  ScannedModel,
  SearchHit,
  TranscribeEvent,
  VocabEntry,
  VocabProfile,
} from "./types";
import { SUPPORTED_MEDIA_EXTENSIONS } from "./format";

export function mediaAssetUrl(localPath: string): string {
  return convertFileSrc(localPath);
}

export async function getBootstrapState(): Promise<BootstrapState> {
  return invoke<BootstrapState>("get_bootstrap_state");
}

export async function refreshHardware(): Promise<HardwareSummary> {
  return invoke<HardwareSummary>("refresh_hardware");
}

export async function checkFfmpeg(customPath: string | null): Promise<FfmpegStatus> {
  return invoke<FfmpegStatus>("check_ffmpeg", { customPath });
}

export async function scanModels(dirOverride?: string): Promise<ScannedModel[]> {
  return invoke<ScannedModel[]>("scan_models", { dirOverride: dirOverride ?? null });
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke<AppSettings>("save_settings", { settings });
}

export async function unloadModels(): Promise<void> {
  return invoke<void>("unload_models");
}

export async function downloadModel(
  modelId: string,
  onEvent: (event: DownloadEvent) => void,
): Promise<string> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke<string>("download_model", { modelId, channel });
}

export async function cancelDownload(modelId: string): Promise<boolean> {
  return invoke<boolean>("cancel_download", { modelId });
}

export async function listProjects(): Promise<ProjectSummary[]> {
  return invoke<ProjectSummary[]>("list_projects");
}

export async function getProject(projectId: string): Promise<ProjectDetail | null> {
  return invoke<ProjectDetail | null>("get_project", { projectId });
}

export async function renameProject(projectId: string, title: string): Promise<void> {
  return invoke<void>("rename_project", { projectId, title });
}

export async function deleteProject(projectId: string): Promise<void> {
  return invoke<void>("delete_project", { projectId });
}

export async function renameSpeaker(
  projectId: string,
  speakerId: number,
  displayName: string,
): Promise<void> {
  return invoke<void>("rename_speaker", { projectId, speakerId, displayName });
}

export async function searchTranscripts(query: string): Promise<SearchHit[]> {
  return invoke<SearchHit[]>("search_transcripts", { query });
}

export async function listVocabProfiles(): Promise<VocabProfile[]> {
  return invoke<VocabProfile[]>("list_vocab_profiles");
}

export async function upsertVocabProfile(profile: VocabProfile): Promise<VocabProfile> {
  return invoke<VocabProfile>("upsert_vocab_profile", { profile });
}

export async function deleteVocabProfile(profileId: string): Promise<void> {
  return invoke<void>("delete_vocab_profile", { profileId });
}

export async function importVocabFile(path: string): Promise<VocabEntry[]> {
  return invoke<VocabEntry[]>("import_vocab_file", { path });
}

export async function exportVocabFile(profileId: string, destPath: string): Promise<void> {
  return invoke<void>("export_vocab_file", { profileId, destPath });
}

export async function exportTranscript(
  projectId: string,
  format: ExportFormat,
  destPath: string,
): Promise<void> {
  return invoke<void>("export_transcript", { projectId, format, destPath });
}

export async function startTranscription(
  mediaPath: string,
  existingProjectId: string | null,
  onEvent: (event: TranscribeEvent) => void,
): Promise<{ project: ProjectSummary }> {
  const channel = new Channel<TranscribeEvent>();
  channel.onmessage = onEvent;
  return invoke<{ project: ProjectSummary }>("start_transcription", {
    mediaPath,
    existingProjectId,
    channel,
  });
}

export async function cancelTranscription(): Promise<boolean> {
  return invoke<boolean>("cancel_transcription");
}

export async function pickMediaFile(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: false,
    title: "выбрать видео или аудио митапа",
    filters: [
      {
        name: "видео и аудио",
        extensions: SUPPORTED_MEDIA_EXTENSIONS,
      },
    ],
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickModelsDirectory(defaultPath?: string): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: true,
    defaultPath,
    title: "выбрать папку с моделями GGUF",
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickFfmpegBinary(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: false,
    title: "указать исполняемый файл ffmpeg",
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickVocabImportFile(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: false,
    title: "импорт словаря терминов",
    filters: [{ name: "словарь", extensions: ["txt", "json"] }],
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickVocabExportFile(defaultName: string): Promise<string | null> {
  return save({
    defaultPath: `${defaultName}.txt`,
    title: "экспорт словаря терминов",
    filters: [
      { name: "текстовый список", extensions: ["txt"] },
      { name: "JSON", extensions: ["json"] },
    ],
  });
}

export async function pickExportDestination(
  defaultTitle: string,
  format: ExportFormat,
): Promise<string | null> {
  const safeBase = defaultTitle.replace(/[\\/:*?"<>|]+/g, "_").trim() || "meetup";
  return save({
    defaultPath: `${safeBase}.${format}`,
    title: `экспорт в ${format}`,
    filters: [{ name: format.toUpperCase(), extensions: [format] }],
  });
}

export async function openFolderInExplorer(path: string): Promise<void> {
  await openPath(path);
}

export async function windowMinimize(): Promise<void> {
  await getCurrentWindow().minimize();
}

export async function windowToggleMaximize(): Promise<void> {
  await getCurrentWindow().toggleMaximize();
}

export async function windowClose(): Promise<void> {
  await getCurrentWindow().close();
}

export function extractErrorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object" && "message" in err) {
    const msg = (err as { message?: unknown }).message;
    if (typeof msg === "string") return msg;
  }
  return "непредвиденная ошибка";
}
