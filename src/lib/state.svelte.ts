import * as api from "./api";
import type {
  ActiveDownloadState,
  AppSettings,
  CatalogModel,
  DialogueSegment,
  FfmpegStatus,
  HardwareSummary,
  PipelineStatus,
  ProjectDetail,
  ProjectSummary,
  ScannedModel,
  SpeakerMeta,
  VocabProfile,
} from "./types";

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

export class MeetupStore {
  ready = $state(false);
  settings = $state<AppSettings>({ ...DEFAULT_SETTINGS });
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
  vocabProfiles = $state<VocabProfile[]>([]);

  // Active workspace project
  activeProject = $state<ProjectDetail | null>(null);

  // Video playback state
  currentTimeMs = $state(0);
  durationMs = $state(0);
  isPlaying = $state(false);
  playbackRate = $state(1);
  seekRequestMs = $state<number | null>(null);

  // Transcript UI state
  searchQuery = $state("");
  autoScroll = $state(true);

  // Modals / drawers
  settingsOpen = $state(false);
  settingsInitialTab = $state<"models" | "device" | "recognition">("models");
  vocabOpen = $state(false);
  projectsOpen = $state(false);

  // Transient toast message
  toast = $state<{ text: string; tone: "info" | "success" | "error" } | null>(null);
  private toastTimer: ReturnType<typeof setTimeout> | null = null;

  // Live transcription pipeline state
  pipeline = $state<PipelineStatus>({
    active: false,
    projectId: null,
    stage: "",
    percent: 0,
    speedXrt: null,
    deviceLabel: "",
    notice: null,
    error: null,
  });

  // Active model downloads keyed by catalog modelId
  downloads = $state<Record<string, ActiveDownloadState>>({});

  asrModels = $derived(this.models.filter((m) => m.role === "asr"));
  vadModels = $derived(this.models.filter((m) => m.role === "vad"));
  diarizeModels = $derived(this.models.filter((m) => m.role === "diarize"));

  hasAsrModel = $derived(this.asrModels.length > 0);
  needsOnboarding = $derived(!this.ffmpeg.found || !this.hasAsrModel);
  enabledVocabCount = $derived(this.vocabProfiles.filter((p) => p.enabled).length);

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

  openSettings(tab: "models" | "device" | "recognition" = "models"): void {
    this.settingsInitialTab = tab;
    this.settingsOpen = true;
  }

  closeWorkspace(): void {
    this.activeProject = null;
    this.currentTimeMs = 0;
    this.durationMs = 0;
    this.isPlaying = false;
    this.searchQuery = "";
  }

  requestSeek(ms: number): void {
    const clamped = Math.max(0, ms);
    this.currentTimeMs = clamped;
    this.seekRequestMs = clamped;
  }

  clearSeekRequest(): void {
    this.seekRequestMs = null;
  }

  async openProject(projectId: string, jumpToMs?: number): Promise<void> {
    try {
      const detail = await api.getProject(projectId);
      if (!detail) {
        this.showToast("проект не найден", "error");
        return;
      }
      this.activeProject = detail;
      this.durationMs = detail.summary.durationMs;
      this.currentTimeMs = jumpToMs ?? 0;
      this.searchQuery = "";
      this.projectsOpen = false;
      if (jumpToMs !== undefined) {
        this.seekRequestMs = jumpToMs;
      }
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async removeProject(projectId: string): Promise<void> {
    try {
      await api.deleteProject(projectId);
      this.projects = this.projects.filter((p) => p.id !== projectId);
      if (this.activeProject?.summary.id === projectId) {
        this.closeWorkspace();
      }
      this.showToast("проект удалён", "info");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async updateProjectTitle(projectId: string, title: string): Promise<void> {
    const trimmed = title.trim();
    if (!trimmed) return;
    try {
      await api.renameProject(projectId, trimmed);
      if (this.activeProject?.summary.id === projectId) {
        this.activeProject.summary.title = trimmed;
      }
      this.projects = this.projects.map((p) =>
        p.id === projectId ? { ...p, title: trimmed } : p,
      );
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async updateSpeakerName(speakerId: number, displayName: string): Promise<void> {
    if (!this.activeProject) return;
    const projectId = this.activeProject.summary.id;
    const finalName = displayName.trim() || `спикер ${speakerId}`;
    try {
      await api.renameSpeaker(projectId, speakerId, finalName);
      const existing = this.activeProject.speakers.find((s) => s.speakerId === speakerId);
      if (existing) {
        existing.displayName = finalName;
      } else {
        this.activeProject.speakers.push({
          speakerId,
          displayName: finalName,
          colorIndex: (speakerId - 1) % 6,
        });
      }
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async startMediaTranscription(mediaPath: string, existingProjectId?: string): Promise<void> {
    if (!this.ffmpeg.found) {
      this.showToast("укажите путь к ffmpeg в настройках", "error");
      this.openSettings("models");
      return;
    }
    if (!this.hasAsrModel) {
      this.showToast("скачайте модель Orukeet в настройках", "error");
      this.openSettings("models");
      return;
    }

    this.pipeline = {
      active: true,
      projectId: existingProjectId ?? null,
      stage: "extracting_audio",
      percent: 0,
      speedXrt: null,
      deviceLabel: "FFmpeg",
      notice: null,
      error: null,
    };

    try {
      const { project } = await api.startTranscription(
        mediaPath,
        existingProjectId ?? null,
        (ev) => this.handleTranscribeEvent(ev),
      );

      this.pipeline.projectId = project.id;
      // Open studio immediately so user can watch the video while transcription streams in.
      this.activeProject = {
        summary: project,
        speakers: [],
        segments: [],
      };
      this.durationMs = project.durationMs;
      this.currentTimeMs = 0;
      this.projectsOpen = false;

      // Refresh recent projects list
      this.projects = await api.listProjects();
    } catch (err) {
      const message = api.extractErrorMessage(err);
      this.pipeline.active = false;
      this.pipeline.error = message;
      this.showToast(message, "error");
    }
  }

  async stopTranscription(): Promise<void> {
    try {
      await api.cancelTranscription();
      this.showToast("останавливаем расшифровку", "info");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  private handleTranscribeEvent(ev: import("./types").TranscribeEvent): void {
    switch (ev.event) {
      case "stage":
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
        if (this.activeProject) {
          this.appendStreamedSegments(ev.data.segments);
        }
        break;

      case "completed":
        this.pipeline.active = false;
        this.pipeline.stage = "completed";
        this.pipeline.percent = 100;
        this.pipeline.speedXrt = ev.data.speedXrt;
        this.pipeline.deviceLabel = ev.data.deviceLabel;
        if (this.activeProject && this.activeProject.summary.id === ev.data.projectId) {
          this.activeProject.summary.durationMs = ev.data.durationMs;
          this.activeProject.summary.deviceLabel = ev.data.deviceLabel;
        }
        this.showToast(
          `расшифровка завершена · ${ev.data.speedXrt.toFixed(1)}xRT`,
          "success",
        );
        void api.listProjects().then((list) => {
          this.projects = list;
        });
        break;

      case "cancelled":
        this.pipeline.active = false;
        this.pipeline.stage = "";
        this.showToast("расшифровка остановлена", "info");
        break;

      case "failed":
        this.pipeline.active = false;
        this.pipeline.error = ev.data.message;
        this.showToast(ev.data.message, "error");
        break;
    }
  }

  private appendStreamedSegments(batch: DialogueSegment[]): void {
    if (!this.activeProject) return;
    for (const seg of batch) {
      this.activeProject.segments.push(seg);
      if (!this.activeProject.speakers.some((s) => s.speakerId === seg.speakerId)) {
        const meta: SpeakerMeta = {
          speakerId: seg.speakerId,
          displayName: `спикер ${seg.speakerId}`,
          colorIndex: (seg.speakerId - 1) % 6,
        };
        this.activeProject.speakers.push(meta);
      }
    }
  }

  async persistSettings(next: AppSettings): Promise<void> {
    try {
      this.settings = await api.saveSettings(next);
      this.models = await api.scanModels(this.settings.modelsDir);
      this.ffmpeg = await api.checkFfmpeg(this.settings.ffmpegPath);
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }

  async rescanModels(): Promise<void> {
    try {
      this.models = await api.scanModels(this.settings.modelsDir);
      this.showToast(`найдено моделей: ${this.models.length}`, "info");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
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

  async removeVocabProfile(profileId: string): Promise<void> {
    try {
      await api.deleteVocabProfile(profileId);
      this.vocabProfiles = this.vocabProfiles.filter((p) => p.id !== profileId);
      this.showToast("профиль удалён", "info");
    } catch (err) {
      this.showToast(api.extractErrorMessage(err), "error");
    }
  }
}

export const appStore = new MeetupStore();
