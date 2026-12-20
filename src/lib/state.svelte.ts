import * as api from "./api";
import { isSupportedMediaPath, pluralizePasses } from "./format";
import type {
  ActiveDownloadState,
  AiModelInfo,
  AiSettings,
  AppSettings,
  CatalogModel,
  ConnectionTestResult,
  DialogueSegment,
  FfmpegStatus,
  HardwareSummary,
  MultiPassEvent,
  PipelineStatus,
  ProjectDetail,
  ProjectSummary,
  ProjectSummaryRecord,
  RightPaneView,
  ScannedModel,
  SettingsTab,
  SpeakerMeta,
  SummaryEvent,
  SummaryExportFormat,
  TimedWordCorrection,
  TranscribeEvent,
  VocabEntry,
  VocabProfile,
} from "./types";

type TranscriptionRun = {
  projectId: string | null;
  owner: ProjectDetail | null;
  done: boolean;
  succeeded: boolean;
  listRefresh: number;
  stoppable: boolean;
  stopRequested: boolean;
  stopSent: boolean;
};

type SummaryRun = { projectId: string; terminal: boolean };
type StagedRecording = { path: string; name: string };

const DEFAULT_AI_SETTINGS: AiSettings = {
  baseUrl: "http://127.0.0.1:11434/v1",
  apiKey: "",
  modelName: "",
  systemPromptPreset: "meetup_standard",
  temperature: 0.25,
};

const DEFAULT_SETTINGS: AppSettings = {
  modelsDir: "",
  activeAsrModel: null,
  activeVadModel: null,
  activeDiarizeModel: null,
  ffmpegPath: null,
  diarizationEnabled: true,
  speakerCountHint: null,
  devicePreference: { mode: "auto" },
  cpuThreads: 4,
  unloadVramAfterRun: true,
  language: "auto",
  vadThreshold: 0.48,
  decodeMode: "greedy",
  vocabBoostStrength: 0.65,
};

const IDLE_PIPELINE: PipelineStatus = {
  active: false,
  mode: "transcribe",
  projectId: null,
  stage: "",
  percent: 0,
  speedXrt: null,
  deviceLabel: "",
  notice: null,
  error: null,
  passNumber: null,
  totalPasses: null,
  passLabel: null,
};

export class MeetupStore {
  ready = $state(false);
  settings = $state<AppSettings>({ ...DEFAULT_SETTINGS });
  private pendingSettings = $state.raw<Partial<AppSettings>>({});
  private savingSettings = $state.raw<Partial<AppSettings>>({});
  private settingsWrite: Promise<void> | null = null;
  private modelProbe = 0;
  private ffmpegProbe = 0;

  settingsPreview = $derived({ ...this.settings, ...this.savingSettings, ...this.pendingSettings });
  aiSettings = $state<AiSettings>({ ...DEFAULT_AI_SETTINGS });
  hardware = $state<HardwareSummary | null>(null);
  ffmpeg = $state<FfmpegStatus>({
    found: false,
    ffmpegPath: null,
    ffprobePath: null,
    version: null,
  });
  models = $state<ScannedModel[]>([]);
  catalog = $state<CatalogModel[]>([]);
  projects = $state<ProjectSummary[]>([]);
  stagedRecordings = $state.raw<StagedRecording[]>([]);
  projectTitlesSaving = $state.raw<Set<string>>(new Set());
  vocabProfiles = $state<VocabProfile[]>([]);

  // Active workspace project
  activeProject = $state<ProjectDetail | null>(null);
  private pendingProjectOpen: { projectId: string; savedSummary: ProjectSummaryRecord | null } | null = null;
  private workspaceChoice = 0;
  private transcriptionRun: TranscriptionRun | null = null;
  rightPaneView = $state<RightPaneView>("transcript");

  // Video playback state
  currentTimeMs = $state(0);
  durationMs = $state(0);
  isPlaying = $state(false);
  playbackRate = $state(1);
  seekRequestMs = $state<number | null>(null);
  private beforePendingSeekMs: number | null = null;
  referenceOrigin = $state.raw<{ projectId: string; positionMs: number } | null>(null);
  segmentLoop = $state.raw<{
    projectId: string;
    segmentId: string;
    startMs: number;
    endMs: number;
  } | null>(null);

  // Transcript UI state
  searchQuery = $state("");
  autoScroll = $state(true);

  // Post-transcription multi-pass controls
  extraPassesEnabled = $state(false);
  extraPassCount = $state(2);
  private passPlan = $state.raw<{ projectId: string; models: (string | null)[] } | null>(null);
  private passGeneration = 0;
  private passStop: "waiting" | "requested" | "ready" | "sent" = "waiting";

  get plannedPassModels(): (string | null)[] {
    const models = this.passPlan?.projectId === this.activeProject?.summary.id ? this.passPlan?.models : null;
    return Array.from({ length: this.extraPassCount }, (_, index) => models?.[index] ?? null);
  }

  setPassModel(index: number, modelId: string | null): void {
    const projectId = this.activeProject?.summary.id;
    if (!projectId || !Number.isInteger(index) || index < 0 || index >= this.extraPassCount || this.pipeline.active) return;
    const models = this.plannedPassModels;
    models[index] = modelId;
    this.passPlan = { projectId, models };
  }
  lastBundlePath = $state<string | null>(null);

  // AI Provider discovery & connection status
  aiModels = $state<AiModelInfo[]>([]);
  aiModelsLoading = $state(false);
  aiTesting = $state(false);
  aiConnectionStatus = $state<{
    ok: boolean;
    message: string;
    latencyMs?: number;
  } | null>(null);

  // AI Summary workflow state
  summaryIncludeVocab = $state(true);
  summaryIncludeExtraPasses = $state(true);
  summaryFocusHint = $state("");
  summaryStreaming = $state(false);
  summaryStreamingProjectId = $state<string | null>(null);
  summaryStreamText = $state("");
  summaryStreamModel = $state<string | null>(null);
  summaryFailure = $state.raw<{ projectId: string; message: string } | null>(null);
  private summaryRun: SummaryRun | null = null;
  private summaryEdits = new Set<string>();

  // Modals / drawers
  settingsOpen = $state(false);
  settingsInitialTab = $state<SettingsTab>("models");
  vocabOpen = $state(false);
  vocabSuggestion = $state.raw<VocabEntry | null>(null);
  projectsOpen = $state(false);

  // Transient toast message
  toast = $state<{ text: string; tone: "info" | "success" | "error" } | null>(null);
  private toastTimer: ReturnType<typeof setTimeout> | null = null;

  // Live transcription / multi-pass pipeline state
  pipeline = $state<PipelineStatus>({ ...IDLE_PIPELINE });

  // Active model downloads keyed by catalog modelId
  downloads = $state<Record<string, ActiveDownloadState>>({});

  asrModels = $derived(this.models.filter((m) => m.role === "asr"));
  vadModels = $derived(this.models.filter((m) => m.role === "vad"));
  diarizeModels = $derived(this.models.filter((m) => m.role === "diarize"));

  hasAsrModel = $derived(this.asrModels.length > 0);
  needsOnboarding = $derived(!this.ffmpeg.found || !this.hasAsrModel);
  enabledVocabCount = $derived(this.vocabProfiles.filter((p) => p.enabled).length);
  activeVocabTermsCount = $derived.by(() => {
    let total = 0;
    for (const prof of this.vocabProfiles) {
      if (prof.enabled) total += prof.entries.length;
    }
    return total;
  });

  /** Total completed STT passes for the active project (Pass 1 primary + N extra passes). */
  completedPassCount = $derived.by(() => {
    if (!this.activeProject || this.activeProject.segments.length === 0) return 0;
    return 1 + this.activeProject.passes.length;
  });

  isAiConfigured = $derived(
    this.aiSettings.baseUrl.trim().length > 0 && this.aiSettings.modelName.trim().length > 0,
  );

  speakerNameMap = $derived.by(() => {
    const map = new Map<number, string>();
    if (this.activeProject) {
      for (const spk of this.activeProject.speakers) {
        map.set(spk.speakerId, spk.displayName);
      }
    }
    return map;
  });

  async init(): Promise<void> {
    try {
      const boot = await api.getBootstrapState();
      this.settings = boot.settings;
      this.aiSettings = boot.aiSettings;
      this.hardware = boot.hardware;
      this.ffmpeg = boot.ffmpeg;
      this.models = boot.models;
      this.catalog = boot.catalog;
      this.projects = boot.projects;
      this.vocabProfiles = boot.vocabProfiles;
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    } finally {
      this.ready = true;
    }
  }

  showToast(text: string, tone: "info" | "success" | "error" = "info"): void {
    this.toast = { text, tone };
    if (this.toastTimer) clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => {
      this.toast = null;
    }, 3600);
  }

  openSettings(tab: SettingsTab = "models"): void {
    this.settingsInitialTab = tab;
    this.settingsOpen = true;
  }

  closeWorkspace(): void {
    this.pendingProjectOpen = null;
    this.resetWorkspace();
  }

  private resetWorkspace(): void {
    this.workspaceChoice += 1;
    this.activeProject = null;
    this.rightPaneView = "transcript";
    this.currentTimeMs = 0;
    this.durationMs = 0;
    this.isPlaying = false;
    this.clearSeekRequest();
    this.referenceOrigin = null;
    this.clearSegmentLoop();
    this.searchQuery = "";
    this.lastBundlePath = null;
  }

  toggleSegmentLoop(segment: DialogueSegment): void {
    const projectId = this.activeProject?.summary.id;
    if (!projectId) return;
    if (this.segmentLoop?.projectId === projectId && this.segmentLoop.segmentId === segment.id) {
      this.clearSegmentLoop();
      return;
    }

    const startMs = Math.max(0, segment.startMs);
    const endMs = this.durationMs > 0 ? Math.min(segment.endMs, this.durationMs) : segment.endMs;
    if (!Number.isFinite(segment.startMs) || !Number.isFinite(segment.endMs) || endMs <= startMs) return;

    this.segmentLoop = { projectId, segmentId: segment.id, startMs, endMs };
    this.requestSeek(startMs);
  }

  clearSegmentLoop(): void {
    this.segmentLoop = null;
  }

  seekFromReference(ms: number): void {
    const id = this.activeProject?.summary.id;
    if (!id || !Number.isFinite(ms) || !Number.isFinite(this.currentTimeMs)) return;
    const target = Math.max(0, ms);
    if (target === this.currentTimeMs) return;

    // During rapid clicks, keep the position from before the first unapplied seek.
    this.referenceOrigin = { projectId: id, positionMs: this.beforePendingSeekMs ?? this.currentTimeMs };
    this.requestSeek(target);
  }

  returnToReferenceOrigin(): void {
    const origin = this.referenceOrigin;
    this.referenceOrigin = null;
    if (origin && this.activeProject?.summary.id === origin.projectId) {
      this.requestSeek(origin.positionMs);
    }
  }

  requestSeek(ms: number): void {
    const clamped = Math.max(0, ms);
    const loop = this.segmentLoop;
    if (loop && (clamped < loop.startMs || clamped >= loop.endMs)) this.clearSegmentLoop();
    if (this.seekRequestMs === null) this.beforePendingSeekMs = this.currentTimeMs;
    this.currentTimeMs = clamped;
    this.seekRequestMs = clamped;
  }

  clearSeekRequest(): void {
    this.seekRequestMs = null;
    this.beforePendingSeekMs = null;
  }

  async openProject(projectId: string, jumpToMs?: number): Promise<void> {
    this.workspaceChoice += 1;
    const request: NonNullable<typeof this.pendingProjectOpen> = { projectId, savedSummary: null };
    this.pendingProjectOpen = request;
    try {
      const run = this.transcriptionRun;
      const savedBeforeRead = run?.succeeded;
      let detail = await api.getProject(projectId);
      if (this.pendingProjectOpen !== request) return;
      if (run && this.transcriptionRun === run && run.projectId === projectId && run.succeeded && !savedBeforeRead) {
        detail = await api.getProject(projectId);
        if (this.pendingProjectOpen !== request) return;
      }
      if (!detail) {
        this.showToast("проект не найден", "error");
        return;
      }
      if (request.savedSummary) {
        detail.aiSummary = request.savedSummary;
        detail.summary.hasAiSummary = true;
      }
      this.clearSegmentLoop();
      this.referenceOrigin = null;
      this.activeProject = detail;
      this.rightPaneView = "transcript";
      this.durationMs = detail.summary.durationMs;
      this.currentTimeMs = jumpToMs ?? 0;
      this.searchQuery = "";
      this.projectsOpen = false;
      this.lastBundlePath = null;
      if (detail.passes.length > 0) {
        this.extraPassesEnabled = true;
        this.summaryIncludeExtraPasses = true;
      }
      this.beforePendingSeekMs = null;
      this.seekRequestMs = jumpToMs ?? null;
    } catch (err) {
      if (this.pendingProjectOpen === request) {
        this.showToast(api.extractErrorMessage(err), "error");
      }
    } finally {
      if (this.pendingProjectOpen === request) this.pendingProjectOpen = null;
    }
  }

  async removeProject(projectId: string): Promise<void> {
    try {
      await api.deleteProject(projectId);
      this.projects = this.projects.filter((p) => p.id !== projectId);
      if (this.pendingProjectOpen?.projectId === projectId) {
        this.pendingProjectOpen = null;
      }
      if (this.activeProject?.summary.id === projectId) {
        this.resetWorkspace();
      }
      this.showToast("проект удалён", "info");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async pickRelocatedRecording(projectId: string, expectedPath: string): Promise<boolean> {
    const isCurrent = () =>
      this.activeProject?.summary.id === projectId && this.activeProject.summary.mediaPath === expectedPath;
    if (!isCurrent() || this.pipeline.active) return false;

    try {
      const nextPath = await api.pickMediaFile();
      if (!nextPath || !isCurrent() || this.pipeline.active) return false;
      await api.relinkProjectMedia(projectId, expectedPath, nextPath);
      this.projects = this.projects.map((project) =>
        project.id === projectId && project.mediaPath === expectedPath
          ? { ...project, mediaPath: nextPath }
          : project,
      );
      const active = this.activeProject;
      if (active?.summary.id !== projectId || active.summary.mediaPath !== expectedPath) return false;
      this.clearSegmentLoop();
      this.referenceOrigin = null;
      this.clearSeekRequest();
      this.currentTimeMs = 0;
      this.isPlaying = false;
      active.summary.mediaPath = nextPath;
      this.showToast("файл записи указан", "success");
      return true;
    } catch (error) {
      if (isCurrent()) this.showToast(api.extractErrorMessage(error), "error");
      return false;
    }
  }

  async updateProjectTitle(projectId: string, title: string): Promise<void> {
    const trimmed = title.trim();
    if (!trimmed || this.activeProject?.summary.id !== projectId || this.projectTitlesSaving.has(projectId)) return;
    this.projectTitlesSaving = new Set(this.projectTitlesSaving).add(projectId);
    try {
      await api.renameProject(projectId, trimmed);
      if (this.activeProject?.summary.id === projectId) {
        this.activeProject.summary.title = trimmed;
      }
      this.projects = this.projects.map((p) =>
        p.id === projectId ? { ...p, title: trimmed } : p,
      );
    } catch (err) {
      if (this.activeProject?.summary.id === projectId) this.showToast(api.extractErrorMessage(err), "error");
    } finally {
      const remaining = new Set(this.projectTitlesSaving);
      remaining.delete(projectId);
      this.projectTitlesSaving = remaining;
    }
  }

  async updateSpeakerName(projectId: string, speakerId: number, displayName: string): Promise<void> {
    if (this.activeProject?.summary.id !== projectId) return;
    const finalName = displayName.trim() || `спикер ${speakerId}`;
    try {
      await api.renameSpeaker(projectId, speakerId, finalName);
      const project = this.activeProject;
      if (project?.summary.id !== projectId) return;
      const existing = project.speakers.find((s) => s.speakerId === speakerId);
      if (existing) {
        existing.displayName = finalName;
      } else {
        project.speakers.push({
          speakerId,
          displayName: finalName,
          colorIndex: (speakerId - 1) % 6,
        });
      }
    } catch (err) {
      if (this.activeProject?.summary.id === projectId) {
        this.showToast(api.extractErrorMessage(err), "error");
      }
    }
  }

  async reassignSegmentSpeaker(
    projectId: string,
    segmentId: string,
    expectedSpeakerId: number,
    speakerId: number,
  ): Promise<boolean> {
    if (this.activeProject?.summary.id !== projectId || this.pipeline.active) return false;
    try {
      const updated = await api.reassignSegmentSpeaker(projectId, segmentId, expectedSpeakerId, speakerId);
      const project = this.activeProject;
      if (project?.summary.id !== projectId) return false;
      const segment = project.segments.find((candidate) => candidate.id === segmentId);
      if (segment?.speakerId === expectedSpeakerId) {
        segment.speakerId = updated.speakerId;
        for (const word of segment.words) word.speakerId = updated.speakerId;
        this.showToast("спикер реплики изменён", "success");
      }
      return true;
    } catch (error) {
      if (this.activeProject?.summary.id === projectId) {
        this.showToast(api.extractErrorMessage(error), "error");
      }
      return false;
    }
  }

  async correctTimedWord(projectId: string, correction: TimedWordCorrection): Promise<boolean> {
    if (this.activeProject?.summary.id !== projectId || this.pipeline.active) return false;
    try {
      const updated = await api.correctTimedWord(projectId, correction);
      const project = this.activeProject;
      if (project?.summary.id !== projectId) return false;
      const segment = project.segments.find((candidate) => candidate.id === updated.id);
      if (segment?.text === correction.expectedText) {
        // This edit only changes text; keep newer speaker assignments in memory.
        segment.text = updated.text;
        if (segment.words[correction.wordIndex]) {
          segment.words[correction.wordIndex].text = correction.replacement.trim();
        }
        this.showToast("слово исправлено", "success");
      }
      return true;
    } catch (error) {
      if (this.activeProject?.summary.id === projectId) {
        this.showToast(api.extractErrorMessage(error), "error");
      }
      return false;
    }
  }

  stageRecordings(paths: readonly string[], windows: boolean): number {
    const key = (path: string) => windows ? path.replace(/\\/g, "/").toLowerCase() : path;
    const seen = new Set(this.stagedRecordings.map(({ path }) => key(path)));
    const added: StagedRecording[] = [];
    for (const path of paths) {
      if (!isSupportedMediaPath(path) || seen.has(key(path))) continue;
      const name = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
      if (!name) continue;
      added.push({ path, name });
      seen.add(key(path));
    }
    if (added.length > 0) this.stagedRecordings = [...this.stagedRecordings, ...added];
    return added.length;
  }

  removeStagedRecording(recording: StagedRecording): void {
    this.stagedRecordings = this.stagedRecordings.filter((item) => item !== recording);
  }

  clearStagedRecordings(): void {
    this.stagedRecordings = [];
  }

  async startStagedRecording(recording: StagedRecording): Promise<void> {
    if (this.pipeline.active || !this.stagedRecordings.includes(recording)) return;
    if (await this.startMediaTranscription(recording.path)) this.removeStagedRecording(recording);
  }

  async startMediaTranscription(
    mediaPath: string,
    existingProjectId?: string,
    newProjectTitle?: string,
  ): Promise<boolean> {
    if (this.pipeline.active) return false;
    if (!this.ffmpeg.found) {
      this.showToast("укажите путь к ffmpeg в настройках", "error");
      this.openSettings("models");
      return false;
    }
    if (!this.hasAsrModel) {
      this.showToast("скачайте модель Orukeet в настройках", "error");
      this.openSettings("models");
      return false;
    }

    const run: TranscriptionRun = {
      projectId: null, owner: null, done: false, succeeded: false, listRefresh: 0,
      stoppable: false, stopRequested: false, stopSent: false,
    };
    const pendingEvents: TranscribeEvent[] = [];
    this.transcriptionRun = run;
    this.pendingProjectOpen = null;
    const choice = ++this.workspaceChoice;

    this.pipeline = {
      ...IDLE_PIPELINE,
      active: true,
      mode: "transcribe",
      projectId: existingProjectId ?? null,
      stage: "preparing_audio",
      deviceLabel: "FFmpeg",
    };

    try {
      const { project } = await api.startTranscription(
        mediaPath,
        existingProjectId ?? null,
        (event) => {
          if (this.transcriptionRun !== run || run.done) return;
          if (run.projectId === null && "projectId" in event.data) pendingEvents.push(event);
          else this.handleTranscribeEvent(run, event);
        },
        existingProjectId ? undefined : newProjectTitle,
      );
      if (this.transcriptionRun !== run) return false;

      run.projectId = project.id;
      run.stoppable = true;
      if (run.stopRequested) void this.sendPrimaryStop(run);
      this.pipeline.projectId = project.id;
      if (this.workspaceChoice === choice) {
        this.rightPaneView = "transcript";
        this.lastBundlePath = null;
        this.clearSegmentLoop();
        this.referenceOrigin = null;
        this.clearSeekRequest();
        const previous = this.activeProject?.summary.id === project.id ? this.activeProject : null;
        this.activeProject = {
          summary: project,
          speakers: previous ? [...previous.speakers] : [],
          segments: [],
          passes: previous?.passes ?? [],
          aiSummary: previous?.aiSummary ?? null,
        };
        run.owner = this.activeProject;
        this.durationMs = project.durationMs;
        this.currentTimeMs = 0;
        this.projectsOpen = false;
      }

      for (const event of pendingEvents) this.handleTranscribeEvent(run, event);
      pendingEvents.length = 0;
      if (!run.done) this.refreshProjectsAfterTranscription(run);
      return !run.done || run.succeeded;
    } catch (err) {
      if (this.transcriptionRun !== run) return false;
      pendingEvents.length = 0;
      run.done = true;
      run.owner = null;
      const message = api.extractErrorMessage(err);
      this.pipeline.active = false;
      if (err && typeof err === "object" && "code" in err && err.code === "cancelled") {
        this.pipeline.stage = "";
        this.showToast("расшифровка остановлена", "info");
      } else {
        this.pipeline.error = message;
        this.showToast(message, "error");
      }
      return false;
    }
  }

  async stopTranscription(): Promise<void> {
    const run = this.transcriptionRun;
    if (this.pipeline.mode === "transcribe" && run) {
      if (!this.pipeline.active || run.done || run.stopRequested) return;
      run.stopRequested = true;
      if (run.stoppable) await this.sendPrimaryStop(run);
      else this.showToast("остановка запрошена", "info");
      return;
    }
    if (!this.pipeline.active || this.pipeline.mode !== "multipass") return;
    if (this.passStop === "waiting") {
      this.passStop = "requested";
      this.showToast("остановка запрошена", "info");
    } else if (this.passStop === "ready") {
      await this.sendPassStop(this.passGeneration);
    }
  }

  private async sendPassStop(generation: number): Promise<void> {
    this.passStop = "sent";
    try {
      if (!await api.cancelTranscription()) throw new Error("не удалось остановить дополнительные прогоны");
    } catch (error) {
      if (generation === this.passGeneration && this.pipeline.active && this.pipeline.mode === "multipass") {
        this.passStop = "ready";
        this.showToast(api.extractErrorMessage(error), "error");
      }
    }
  }

  private async sendPrimaryStop(run: TranscriptionRun): Promise<void> {
    if (this.transcriptionRun !== run || run.done || !run.stoppable || run.stopSent) return;
    run.stopSent = true;
    try {
      const sent = await api.cancelTranscription();
      if (this.transcriptionRun !== run || run.done) return;
      if (!sent) {
        run.stopSent = false;
        run.stopRequested = false;
        this.showToast("не удалось остановить расшифровку", "error");
      }
    } catch (error) {
      if (this.transcriptionRun === run && !run.done) {
        run.stopSent = false;
        run.stopRequested = false;
        this.showToast(api.extractErrorMessage(error), "error");
      }
    }
  }

  private handleTranscribeEvent(run: TranscriptionRun, ev: TranscribeEvent): void {
    if (run.done || this.transcriptionRun !== run) return;
    if ("projectId" in ev.data && ev.data.projectId !== run.projectId) return;

    switch (ev.event) {
      case "stage":
        if (ev.data.stage === "preparing_audio") {
          run.stoppable = true;
          if (run.stopRequested) void this.sendPrimaryStop(run);
        }
        this.pipeline.stage = ev.data.stage;
        this.pipeline.deviceLabel = ev.data.deviceLabel;
        if (ev.data.notice) {
          this.pipeline.notice = ev.data.notice;
        }
        break;

      case "progress":
        this.pipeline.stage = ev.data.stage;
        this.pipeline.percent = ev.data.percent;
        this.pipeline.speedXrt = ev.data.speedXrt;
        this.pipeline.deviceLabel = ev.data.deviceLabel;
        break;

      case "segmentBatch":
        if (run.owner && this.activeProject === run.owner) {
          this.appendStreamedSegments(run.owner, ev.data.segments);
        }
        break;

      case "completed": {
        run.done = true;
        run.succeeded = true;
        this.pipeline.stage = "completed";
        this.pipeline.percent = 100;
        this.pipeline.speedXrt = ev.data.speedXrt;
        this.pipeline.deviceLabel = ev.data.deviceLabel;
        const view = this.activeProject;
        if (view?.summary.id === ev.data.projectId) {
          view.summary.durationMs = ev.data.durationMs;
          view.summary.deviceLabel = ev.data.deviceLabel;
          view.summary.segmentCount = ev.data.totalSegments;
        }
        this.settleDisplayedTranscript(run, true);
        this.showToast(
          `расшифровка завершена · ${ev.data.speedXrt.toFixed(1)}xRT`,
          "success",
        );
        this.refreshProjectsAfterTranscription(run);
        break;
      }

      case "cancelled":
        run.done = true;
        this.settleDisplayedTranscript(run, false);
        this.pipeline.stage = "";
        this.showToast("расшифровка остановлена", "info");
        break;

      case "failed":
        run.done = true;
        this.settleDisplayedTranscript(run, false);
        this.pipeline.error = ev.data.message;
        this.showToast(ev.data.message, "error");
        break;
    }
  }

  private refreshProjectsAfterTranscription(run: TranscriptionRun): void {
    const refresh = ++run.listRefresh;
    void api.listProjects().then((list) => {
      if (this.transcriptionRun === run && run.listRefresh === refresh) this.projects = list;
    }).catch(() => undefined);
  }

  private settleDisplayedTranscript(run: TranscriptionRun, succeeded: boolean): void {
    const view = this.activeProject;
    const owner = run.owner;
    run.owner = null;
    if (view && view.summary.id === run.projectId && (succeeded || view === owner)) {
      void this.refreshPersistedTranscript(run, view);
    } else {
      this.pipeline.active = false;
    }
  }

  private async refreshPersistedTranscript(run: TranscriptionRun, view: ProjectDetail): Promise<void> {
    const priorSummary = view.aiSummary;
    try {
      const detail = await api.getProject(view.summary.id);
      if (!detail || this.transcriptionRun !== run || this.activeProject !== view) return;
      view.segments = detail.segments;
      view.speakers = detail.speakers;
      view.passes = detail.passes;
      view.summary.segmentCount = detail.summary.segmentCount;
      view.summary.speakerCount = detail.summary.speakerCount;
      view.summary.extraPassCount = detail.summary.extraPassCount;
      if (view.aiSummary === priorSummary) {
        view.aiSummary = detail.aiSummary;
        view.summary.hasAiSummary = detail.summary.hasAiSummary;
      }
    } catch {
      if (this.transcriptionRun === run && this.activeProject === view) {
        this.showToast("откройте проект снова, чтобы загрузить сохранённую расшифровку", "info");
      }
    } finally {
      if (this.transcriptionRun === run) this.pipeline.active = false;
    }
  }

  private appendStreamedSegments(project: ProjectDetail, batch: DialogueSegment[]): void {
    for (const seg of batch) {
      project.segments.push(seg);
      if (!project.speakers.some((s) => s.speakerId === seg.speakerId)) {
        const meta: SpeakerMeta = {
          speakerId: seg.speakerId,
          displayName: `спикер ${seg.speakerId}`,
          colorIndex: (seg.speakerId - 1) % 6,
        };
        project.speakers.push(meta);
      }
    }
  }

  // --- Additional STT Passes (Multi-Pass) ---

  setExtraPassCount(next: number): void {
    this.extraPassCount = Math.min(5, Math.max(1, Math.round(next)));
  }

  async startAdditionalPasses(): Promise<void> {
    if (!this.activeProject || this.activeProject.segments.length === 0) {
      this.showToast("сначала выполните основную расшифровку", "info");
      return;
    }
    if (this.pipeline.active) {
      this.showToast("дождитесь завершения текущей обработки", "info");
      return;
    }

    const modelIds = this.plannedPassModels;
    const generation = ++this.passGeneration;
    this.passStop = "waiting";
    const extra = modelIds.length;
    const projectId = this.activeProject.summary.id;
    const totalPasses = 1 + extra;

    this.extraPassesEnabled = true;
    this.pipeline = {
      ...IDLE_PIPELINE,
      active: true,
      mode: "multipass",
      projectId,
      stage: "multipass",
      percent: 0,
      passNumber: 2,
      totalPasses,
      passLabel: `подготовка ${pluralizePasses(extra)}`,
    };

    try {
      await api.runAdditionalPasses(projectId, extra, (ev) => {
        if (generation === this.passGeneration && ev.data.projectId === projectId &&
            this.pipeline.active && this.pipeline.mode === "multipass" && this.pipeline.projectId === projectId) {
          this.handleMultiPassEvent(ev, generation);
        }
      }, modelIds);
    } catch (err) {
      if (generation !== this.passGeneration || !this.pipeline.active || this.pipeline.mode !== "multipass" || this.pipeline.projectId !== projectId) return;
      this.pipeline.active = false;
      if (err && typeof err === "object" && "code" in err && err.code === "cancelled") {
        this.pipeline.stage = "";
        this.showToast("дополнительные прогоны остановлены", "info");
      } else {
        const message = api.extractErrorMessage(err);
        this.pipeline.error = message;
        this.showToast(message, "error");
      }
    }
  }

  private handleMultiPassEvent(ev: MultiPassEvent, generation: number): void {
    switch (ev.event) {
      case "stage":
        if (this.passStop === "requested") void this.sendPassStop(generation);
        else if (this.passStop === "waiting") this.passStop = "ready";
        this.pipeline.stage = ev.data.stage;
        this.pipeline.passNumber = ev.data.passNumber;
        this.pipeline.totalPasses = ev.data.totalPasses;
        this.pipeline.passLabel = ev.data.label;
        this.pipeline.deviceLabel = ev.data.deviceLabel;
        if (ev.data.notice) {
          this.pipeline.notice = ev.data.notice;
        }
        break;

      case "progress":
        this.pipeline.stage = "multipass";
        this.pipeline.passNumber = ev.data.passNumber;
        this.pipeline.totalPasses = ev.data.totalPasses;
        this.pipeline.percent = ev.data.percent;
        this.pipeline.speedXrt = ev.data.speedXrt;
        this.pipeline.passLabel = ev.data.label;
        this.pipeline.deviceLabel = ev.data.deviceLabel;
        break;

      case "passCompleted":
        if (this.activeProject && this.activeProject.summary.id === ev.data.projectId) {
          const incoming = ev.data.pass;
          const rest = this.activeProject.passes.filter(
            (p) => p.passNumber !== incoming.passNumber,
          );
          const merged = [...rest, incoming].sort((a, b) => a.passNumber - b.passNumber);
          this.activeProject.passes = merged;
          this.activeProject.summary.extraPassCount = merged.length;
        }
        break;

      case "completed":
        this.pipeline.active = false;
        this.pipeline.stage = "completed";
        this.pipeline.percent = 100;
        this.lastBundlePath = ev.data.bundlePath;
        this.summaryIncludeExtraPasses = true;
        this.showToast(
          ev.data.warning || `готово · всего ${pluralizePasses(ev.data.totalPasses)}`,
          ev.data.warning ? "info" : "success",
        );
        // Reload fresh passes list for active project and sidebar summary
        if (this.activeProject && this.activeProject.summary.id === ev.data.projectId) {
          void api.getProject(ev.data.projectId).then((fresh) => {
            if (generation === this.passGeneration && fresh && this.activeProject?.summary.id === fresh.summary.id) {
              this.activeProject.passes = fresh.passes;
              this.activeProject.summary.extraPassCount = fresh.summary.extraPassCount;
            }
          });
        }
        void api.listProjects().then((list) => {
          if (generation === this.passGeneration) this.projects = list;
        });
        break;

      case "cancelled":
        this.pipeline.active = false;
        this.pipeline.stage = "";
        this.showToast("дополнительные прогоны остановлены", "info");
        break;

      case "failed":
        this.pipeline.active = false;
        this.pipeline.error = ev.data.message;
        this.showToast(ev.data.message, "error");
        break;
    }
  }

  async exportMultipassFile(): Promise<void> {
    const project = this.activeProject;
    if (!project || project.segments.length === 0) return;
    const { id, title } = project.summary;
    try {
      const dest = await api.pickMultipassExportDestination(title);
      if (!dest) return;
      await api.exportMultipassBundle(id, dest);
      this.showToast("общий файл прогонов сохранён", "success");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  // --- AI Provider & Streaming Summary ---

  async persistAiSettings(next: AiSettings): Promise<void> {
    try {
      this.aiSettings = await api.saveAiSettings(next);
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async refreshAiModels(
    baseUrlOverride?: string,
    apiKeyOverride?: string,
  ): Promise<AiModelInfo[]> {
    const baseUrl = (baseUrlOverride ?? this.aiSettings.baseUrl).trim();
    const apiKey = apiKeyOverride ?? this.aiSettings.apiKey;
    if (!baseUrl) {
      this.aiConnectionStatus = { ok: false, message: "укажите адрес api (base url)" };
      return [];
    }

    this.aiModelsLoading = true;
    try {
      const list = await api.fetchAiModels(baseUrl, apiKey);
      this.aiModels = list;
      if (!this.aiSettings.modelName.trim() && list.length > 0) {
        await this.persistAiSettings({ ...this.aiSettings, baseUrl, apiKey, modelName: list[0].id });
      }
      this.aiConnectionStatus = {
        ok: true,
        message:
          list.length > 0
            ? `список обновлён · моделей: ${list.length}`
            : "подключено · сервер вернул пустой список моделей",
      };
      return list;
    } catch (err) {
      const msg = api.extractErrorMessage(err);
      this.aiConnectionStatus = { ok: false, message: msg };
      this.showToast(msg, "error");
      return [];
    } finally {
      this.aiModelsLoading = false;
    }
  }

  async checkAiConnection(
    baseUrlOverride?: string,
    apiKeyOverride?: string,
    modelNameOverride?: string,
  ): Promise<ConnectionTestResult | null> {
    const baseUrl = (baseUrlOverride ?? this.aiSettings.baseUrl).trim();
    const apiKey = apiKeyOverride ?? this.aiSettings.apiKey;
    const modelName = (modelNameOverride ?? this.aiSettings.modelName).trim();

    this.aiTesting = true;
    try {
      const res = await api.testAiConnection(baseUrl, apiKey, modelName || null);
      this.aiModels = res.models;
      this.aiConnectionStatus = {
        ok: res.ok,
        message: res.message,
        latencyMs: res.latencyMs,
      };
      if (!modelName && res.models.length > 0) {
        await this.persistAiSettings({
          ...this.aiSettings,
          baseUrl,
          apiKey,
          modelName: res.models[0].id,
        });
      }
      return res;
    } catch (err) {
      const msg = api.extractErrorMessage(err);
      this.aiConnectionStatus = { ok: false, message: msg };
      return null;
    } finally {
      this.aiTesting = false;
    }
  }

  async startSummarization(): Promise<void> {
    if (!this.activeProject || this.activeProject.segments.length === 0) {
      this.showToast("сначала выполните расшифровку митапа", "info");
      return;
    }
    if (!this.isAiConfigured) {
      this.showToast("укажите адрес api и модель в настройках ии", "info");
      this.openSettings("ai");
      return;
    }
    if (this.summaryRun || this.summaryEdits.has(this.activeProject.summary.id)) return;
    if (this.pipeline.active && (this.pipeline.mode === "transcribe" || this.summaryIncludeExtraPasses) &&
        this.pipeline.projectId === this.activeProject.summary.id) return;

    const projectId = this.activeProject.summary.id;
    const run: SummaryRun = { projectId, terminal: false };
    this.summaryRun = run;
    const useExtraPasses =
      this.summaryIncludeExtraPasses && this.activeProject.passes.length > 0;
    const hint = this.summaryFocusHint.trim() || null;

    this.rightPaneView = "summary";
    this.summaryStreaming = true;
    this.summaryStreamingProjectId = projectId;
    this.summaryStreamText = "";
    this.summaryStreamModel = this.aiSettings.modelName.trim();
    this.summaryFailure = null;

    try {
      const record = await api.summarizeProject(
        projectId,
        useExtraPasses,
        this.summaryIncludeVocab,
        hint,
        (event) => this.handleSummaryEvent(run, event),
      );
      if (this.summaryRun === run && !run.terminal && record.projectId === projectId) {
        this.applySummaryResult(record);
      }
    } catch (err) {
      if (this.summaryRun !== run || run.terminal) return;
      const msg = api.extractErrorMessage(err);
      if (!msg.includes("остановлен") && !msg.includes("отменен")) {
        this.summaryFailure = { projectId, message: msg };
        if (this.activeProject?.summary.id === projectId) this.showToast(msg, "error");
      }
    } finally {
      if (this.summaryRun === run) {
        this.summaryRun = null;
        this.summaryStreaming = false;
        this.summaryStreamingProjectId = null;
        this.summaryStreamText = "";
        this.summaryStreamModel = "";
      }
    }
  }

  async stopSummarization(): Promise<void> {
    const run = this.summaryRun;
    if (!run || run.terminal || this.activeProject?.summary.id !== run.projectId) return;
    try {
      await api.cancelSummarization();
    } catch (error) {
      if (this.summaryRun === run && !run.terminal && this.activeProject?.summary.id === run.projectId) {
        this.showToast(api.extractErrorMessage(error), "error");
      }
    }
  }

  async editSavedSummary(projectId: string, expected: string, replacement: string): Promise<boolean> {
    if (this.activeProject?.summary.id !== projectId || this.summaryStreamingProjectId === projectId || this.summaryEdits.has(projectId)) return false;
    this.summaryEdits.add(projectId);
    try {
      const record = await api.editProjectSummary(projectId, expected, replacement);
      this.applySummaryResult(record, "саммари сохранено");
      return true;
    } catch (error) {
      if (this.activeProject?.summary.id === projectId) this.showToast(api.extractErrorMessage(error), "error");
      return false;
    } finally {
      this.summaryEdits.delete(projectId);
    }
  }

  private applySummaryResult(record: ProjectSummaryRecord, message = "саммари готово"): void {
    const id = record.projectId;
    if (this.pendingProjectOpen?.projectId === id) this.pendingProjectOpen.savedSummary = record;
    if (this.activeProject?.summary.id === id) {
      this.activeProject.aiSummary = record;
      this.activeProject.summary.hasAiSummary = true;
      this.showToast(message, "success");
    }
    this.projects = this.projects.map((project) =>
      project.id === id ? { ...project, hasAiSummary: true } : project,
    );
  }

  private handleSummaryEvent(run: SummaryRun, ev: SummaryEvent): void {
    if (this.summaryRun !== run || run.terminal || ev.data.projectId !== run.projectId) return;

    switch (ev.event) {
      case "started":
        this.summaryStreamModel = ev.data.modelName;
        break;

      case "delta":
        this.summaryStreamText += ev.data.chunk;
        break;

      case "completed":
        if (ev.data.summary.projectId !== run.projectId) return;
        run.terminal = true;
        this.applySummaryResult(ev.data.summary);
        break;

      case "cancelled":
        run.terminal = true;
        if (this.activeProject?.summary.id === run.projectId) {
          this.showToast("создание саммари остановлено", "info");
        }
        break;

      case "failed":
        run.terminal = true;
        this.summaryFailure = { projectId: run.projectId, message: ev.data.message };
        break;
    }
  }

  async exportProjectSummary(format: SummaryExportFormat): Promise<void> {
    const project = this.activeProject;
    if (!project?.aiSummary) return;
    const { id, title } = project.summary;
    try {
      const dest = await api.pickSummaryExportDestination(title, format);
      if (!dest) return;
      await api.exportSummary(id, format, dest);
      this.showToast(`саммари сохранено в .${format}`, "success");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  // --- Settings, Models & Vocabulary ---

  persistSettings(patch: Partial<AppSettings>): Promise<void> {
    if (Object.keys(patch).length === 0) return Promise.resolve();
    this.pendingSettings = { ...this.pendingSettings, ...patch };
    this.settingsWrite ??= this.flushSettings();
    return this.settingsWrite;
  }

  private async flushSettings(): Promise<void> {
    try {
      while (Object.keys(this.pendingSettings).length > 0) {
        const patch = this.pendingSettings;
        this.savingSettings = patch;
        this.pendingSettings = {};
        const previous = this.settings;
        try {
          const saved = await api.saveSettings({ ...previous, ...patch });
          this.settings = saved;
          if (saved.modelsDir !== previous.modelsDir) void this.scanCurrentSettingsModels(false);
          if (saved.ffmpegPath !== previous.ffmpegPath) void this.checkCurrentSettingsFfmpeg();
        } catch (error) {
          this.showToast(api.extractErrorMessage(error), "error");
        } finally {
          this.savingSettings = {};
        }
      }
    } finally {
      this.settingsWrite = null;
    }
  }

  async rescanModels(): Promise<void> {
    await this.scanCurrentSettingsModels(true);
  }

  private async scanCurrentSettingsModels(showCount: boolean): Promise<void> {
    const directory = this.settings.modelsDir;
    const probe = ++this.modelProbe;
    try {
      const models = await api.scanModels(directory);
      if (this.modelProbe !== probe || this.settings.modelsDir !== directory) return;
      this.models = models;
      if (showCount) this.showToast(`найдено моделей: ${models.length}`, "info");
    } catch (error) {
      if (this.modelProbe === probe && this.settings.modelsDir === directory) {
        this.showToast(api.extractErrorMessage(error), "error");
      }
    }
  }

  private async checkCurrentSettingsFfmpeg(): Promise<void> {
    const path = this.settings.ffmpegPath;
    const probe = ++this.ffmpegProbe;
    try {
      const ffmpeg = await api.checkFfmpeg(path);
      if (this.ffmpegProbe === probe && this.settings.ffmpegPath === path) this.ffmpeg = ffmpeg;
    } catch (error) {
      if (this.ffmpegProbe === probe && this.settings.ffmpegPath === path) {
        this.showToast(api.extractErrorMessage(error), "error");
      }
    }
  }

  async rescanHardware(): Promise<void> {
    try {
      this.hardware = await api.refreshHardware();
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async startModelDownload(modelId: string): Promise<void> {
    if (this.downloads[modelId]) return;
    const cat = this.catalog.find((c) => c.id === modelId);
    this.downloads[modelId] = {
      modelId,
      phase: "downloading",
      downloadedBytes: 0,
      totalBytes: cat?.sizeBytes ?? 0,
      speedBytesPerSec: 0,
    };

    try {
      await api.downloadModel(modelId, (ev) => {
        switch (ev.event) {
          case "started":
            this.downloads[modelId] = {
              modelId,
              phase: "downloading",
              downloadedBytes: 0,
              totalBytes: ev.data.totalBytes,
              speedBytesPerSec: 0,
            };
            break;
          case "progress":
            this.downloads[modelId] = {
              modelId,
              phase: "downloading",
              downloadedBytes: ev.data.downloadedBytes,
              totalBytes: ev.data.totalBytes,
              speedBytesPerSec: ev.data.speedBytesPerSec,
            };
            break;
          case "verifying":
            if (this.downloads[modelId]) {
              this.downloads[modelId] = {
                ...this.downloads[modelId],
                phase: "verifying",
              };
            }
            break;
          case "completed":
            delete this.downloads[modelId];
            void this.rescanModels();
            this.showToast("модель загружена и проверена", "success");
            break;
          case "cancelled":
            delete this.downloads[modelId];
            this.showToast("загрузка отменена", "info");
            break;
          case "failed":
            delete this.downloads[modelId];
            this.showToast(ev.data.message, "error");
            break;
        }
      });
    } catch (err) {
      delete this.downloads[modelId];
      const msg = api.extractErrorMessage(err);
      if (!msg.includes("остановлена")) {
        this.showToast(msg, "error");
      }
    }
  }

  async stopModelDownload(modelId: string): Promise<void> {
    await api.cancelDownload(modelId);
  }

  async saveVocabProfile(profile: VocabProfile): Promise<VocabProfile | null> {
    try {
      const saved = await api.upsertVocabProfile(profile);
      const exists = this.vocabProfiles.some((p) => p.id === saved.id);
      if (exists) {
        this.vocabProfiles = this.vocabProfiles.map((p) => (p.id === saved.id ? saved : p));
      } else {
        this.vocabProfiles = [saved, ...this.vocabProfiles];
      }
      return saved;
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
      return null;
    }
  }

  async removeVocabProfile(profileId: string): Promise<boolean> {
    try {
      await api.deleteVocabProfile(profileId);
      this.vocabProfiles = this.vocabProfiles.filter((p) => p.id !== profileId);
      this.showToast("профиль удалён", "info");
      return true;
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
      return false;
    }
  }
}

export const appStore = new MeetupStore();
