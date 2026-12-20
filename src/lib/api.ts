import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open, save } from "@tauri-apps/plugin-dialog";
import { openPath } from "@tauri-apps/plugin-opener";

import type {
  AiModelInfo,
  AiSettings,
  AppSettings,
  BootstrapState,
  ConnectionTestResult,
  DialogueSegment,
  DownloadEvent,
  ExportFormat,
  FfmpegStatus,
  HardwareSummary,
  MultiPassEvent,
  MultipassBundleInfo,
  ProjectBookmark,
  ProjectDetail,
  ProjectSummary,
  ProjectSummaryRecord,
  ScannedModel,
  SearchHit,
  SummaryEvent,
  SummaryExportFormat,
  TimedWordCorrection,
  TranscribeEvent,
  VocabEntry,
  VocabProfile,
} from "./types";
import { SUPPORTED_MEDIA_EXTENSIONS } from "./format";

export interface CudaStatus {
  configurable: boolean;
  requested: boolean;
  active: boolean;
  notice: string | null;
}

export function getCudaStatus(): Promise<CudaStatus> {
  return invoke<CudaStatus>("get_cuda_status");
}

export function setCudaEnabled(enabled: boolean): Promise<CudaStatus> {
  return invoke<CudaStatus>("set_cuda_enabled", { enabled });
}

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

export async function checkProjectRecording(
  projectId: string,
  expectedPath: string,
): Promise<boolean | null> {
  return invoke<boolean | null>("check_project_recording", { projectId, expectedPath });
}

export async function relinkProjectMedia(
  projectId: string,
  expectedPath: string,
  newPath: string,
): Promise<void> {
  return invoke<void>("relink_project_media", { projectId, expectedPath, newPath });
}

export async function deleteProject(projectId: string): Promise<void> {
  return invoke<void>("delete_project", { projectId });
}

export async function getPlaybackPosition(projectId: string): Promise<number | null> {
  return invoke<number | null>("get_playback_position", { projectId });
}

export async function savePlaybackPosition(projectId: string, positionMs: number): Promise<void> {
  return invoke<void>("save_playback_position", { projectId, positionMs });
}

export async function listProjectPins(): Promise<string[]> {
  return invoke<string[]>("list_project_pins");
}

export async function setProjectPin(projectId: string, pinned: boolean): Promise<void> {
  return invoke<void>("set_project_pin", { projectId, pinned });
}

export async function listProjectBookmarks(projectId: string): Promise<ProjectBookmark[]> {
  return invoke<ProjectBookmark[]>("list_project_bookmarks", { projectId });
}

export async function setProjectBookmark(
  projectId: string,
  positionMs: number,
  bookmarked: boolean,
): Promise<ProjectBookmark[]> {
  return invoke<ProjectBookmark[]>("set_project_bookmark", { projectId, positionMs, bookmarked });
}

export async function labelProjectBookmark(
  projectId: string,
  positionMs: number,
  label: string,
): Promise<ProjectBookmark[]> {
  return invoke<ProjectBookmark[]>("label_project_bookmark", { projectId, positionMs, label });
}

export async function renameSpeaker(
  projectId: string,
  speakerId: number,
  displayName: string,
): Promise<void> {
  return invoke<void>("rename_speaker", { projectId, speakerId, displayName });
}

export async function reassignSegmentSpeaker(
  projectId: string,
  segmentId: string,
  expectedSpeakerId: number,
  speakerId: number,
): Promise<DialogueSegment> {
  return invoke<DialogueSegment>("reassign_segment_speaker", {
    projectId, segmentId, expectedSpeakerId, speakerId,
  });
}

export async function correctTimedWord(
  projectId: string,
  correction: TimedWordCorrection,
): Promise<DialogueSegment> {
  return invoke<DialogueSegment>("correct_timed_word", { projectId, correction });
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
  speakerId?: number,
): Promise<void> {
  return invoke<void>("export_transcript", { projectId, format, destPath, speakerId });
}

export async function startTranscription(
  mediaPath: string,
  existingProjectId: string | null,
  onEvent: (event: TranscribeEvent) => void,
  newProjectTitle?: string,
): Promise<{ project: ProjectSummary }> {
  const channel = new Channel<TranscribeEvent>();
  channel.onmessage = onEvent;
  return invoke<{ project: ProjectSummary }>("start_transcription", {
    mediaPath,
    existingProjectId,
    newProjectTitle,
    channel,
  });
}

export async function cancelTranscription(): Promise<boolean> {
  return invoke<boolean>("cancel_transcription");
}

export async function getAiSettings(): Promise<AiSettings> {
  return invoke<AiSettings>("get_ai_settings");
}

export async function saveAiSettings(settings: AiSettings): Promise<AiSettings> {
  return invoke<AiSettings>("save_ai_settings", { settings });
}

export async function fetchAiModels(baseUrl: string, apiKey: string): Promise<AiModelInfo[]> {
  return invoke<AiModelInfo[]>("fetch_ai_models", { baseUrl, apiKey });
}

export async function testAiConnection(
  baseUrl: string,
  apiKey: string,
  modelName?: string | null,
): Promise<ConnectionTestResult> {
  return invoke<ConnectionTestResult>("test_ai_connection", {
    baseUrl,
    apiKey,
    modelName: modelName ?? null,
  });
}

export async function runAdditionalPasses(
  projectId: string,
  extraPasses: number,
  onEvent: (event: MultiPassEvent) => void,
  modelIds?: (string | null)[],
): Promise<void> {
  const channel = new Channel<MultiPassEvent>();
  channel.onmessage = onEvent;
  return invoke<void>("run_additional_passes", {
    projectId,
    extraPasses,
    modelIds: modelIds ?? null,
    channel,
  });
}

export async function getMultipassBundle(projectId: string): Promise<MultipassBundleInfo> {
  return invoke<MultipassBundleInfo>("get_multipass_bundle", { projectId });
}

export async function exportMultipassBundle(projectId: string, destPath: string): Promise<void> {
  return invoke<void>("export_multipass_bundle", { projectId, destPath });
}

export async function summarizeProject(
  projectId: string,
  includeExtraPasses: boolean,
  includeVocabulary: boolean,
  customInstructions: string | null,
  onEvent: (event: SummaryEvent) => void,
): Promise<ProjectSummaryRecord> {
  const channel = new Channel<SummaryEvent>();
  channel.onmessage = onEvent;
  return invoke<ProjectSummaryRecord>("summarize_project", {
    projectId,
    includeExtraPasses,
    includeVocabulary,
    customInstructions,
    channel,
  });
}

export async function cancelSummarization(): Promise<boolean> {
  return invoke<boolean>("cancel_summarization");
}

export async function editProjectSummary(
  projectId: string,
  expected: string,
  replacement: string,
): Promise<ProjectSummaryRecord> {
  return invoke<ProjectSummaryRecord>("edit_project_summary", { projectId, expected, replacement });
}

export async function exportSummary(
  projectId: string,
  format: SummaryExportFormat,
  destPath: string,
): Promise<void> {
  return invoke<void>("export_summary", { projectId, format, destPath });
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

export async function pickMediaFiles(): Promise<string[]> {
  const selected = await open({
    multiple: true,
    directory: false,
    title: "выберите записи для списка",
    filters: [{ name: "видео и аудио", extensions: SUPPORTED_MEDIA_EXTENSIONS }],
  });
  return Array.isArray(selected) ? selected : selected ? [selected] : [];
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

export async function pickMultipassExportDestination(
  defaultTitle: string,
): Promise<string | null> {
  const safeBase = defaultTitle.replace(/[\\/:*?"<>|]+/g, "_").trim() || "meetup";
  return save({
    defaultPath: `${safeBase}.multipass.md`,
    title: "экспорт мультипроходной расшифровки",
    filters: [{ name: "Markdown", extensions: ["md"] }],
  });
}

export async function pickSummaryExportDestination(
  defaultTitle: string,
  format: SummaryExportFormat,
): Promise<string | null> {
  const safeBase = defaultTitle.replace(/[\\/:*?"<>|]+/g, "_").trim() || "meetup";
  return save({
    defaultPath: `${safeBase}.summary.${format}`,
    title: `экспорт резюме в ${format}`,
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
