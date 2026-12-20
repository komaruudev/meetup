export type ModelRole = "asr" | "vad" | "diarize" | "unknown";

export type DecodeMode = "greedy" | "beamSearch";

export type ExportFormat = "srt" | "vtt" | "txt" | "md" | "json";

export type SummaryExportFormat = "md" | "txt";

export interface AiSettings {
  baseUrl: string;
  apiKey: string;
  modelName: string;
  systemPromptPreset: string;
  temperature: number;
}

export interface AiModelInfo {
  id: string;
  ownedBy: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  latencyMs: number;
  modelsCount: number;
  models: AiModelInfo[];
  message: string;
}

export interface TranscriptPass {
  id: string;
  projectId: string;
  passNumber: number;
  label: string;
  paramsSummary: string;
  segments: DialogueSegment[];
  createdAt: number;
}

export interface ProjectSummaryRecord {
  projectId: string;
  modelName: string;
  preset: string;
  includeExtraPasses: boolean;
  customInstructions: string | null;
  contentMd: string;
  createdAt: number;
  updatedAt: number;
}

export interface MultipassBundleInfo {
  bundlePath: string;
  content: string;
}

export type DevicePreference =
  | { mode: "auto" }
  | { mode: "cpu" }
  | { mode: "device"; deviceId: string };

export interface ComputeDevice {
  id: string;
  name: string;
  description: string;
  backendKind: string;
  isDiscrete: boolean;
  isGpu: boolean;
  vramTotalBytes: number;
  vramFreeBytes: number;
  registryIndex: number | null;
}

export interface HardwareSummary {
  devices: ComputeDevice[];
  logicalCores: number;
  physicalCoresEstimate: number;
  hasAvx2: boolean;
  vulkanAvailable: boolean;
  cudaAvailable: boolean;
  metalAvailable: boolean;
  recommendedThreads: number;
}

export interface FfmpegStatus {
  found: boolean;
  ffmpegPath: string | null;
  ffprobePath: string | null;
  version: string | null;
}

export interface ScannedModel {
  id: string;
  fileName: string;
  path: string;
  sizeBytes: number;
  architecture: string;
  variant: string | null;
  quantization: string;
  tensorCount: number;
  role: ModelRole;
  displayName: string;
}

export interface CatalogModel {
  id: string;
  title: string;
  subtitle: string;
  fileName: string;
  url: string;
  sizeBytes: number;
  sha256: string;
  quantization: string;
  role: ModelRole;
  recommended: boolean;
}

export interface AppSettings {
  modelsDir: string;
  activeAsrModel: string | null;
  activeVadModel: string | null;
  activeDiarizeModel: string | null;
  ffmpegPath: string | null;
  diarizationEnabled: boolean;
  speakerCountHint: number | null;
  devicePreference: DevicePreference;
  cpuThreads: number;
  unloadVramAfterRun: boolean;
  language: string;
  vadThreshold: number;
  decodeMode: DecodeMode;
  vocabBoostStrength: number;
}

export interface TimedWord {
  text: string;
  startMs: number;
  endMs: number;
  speakerId: number;
}

export interface TimedWordCorrection {
  segmentId: string;
  expectedText: string;
  wordIndex: number;
  expectedWord: string;
  replacement: string;
}

export interface DialogueSegment {
  id: string;
  speakerId: number;
  startMs: number;
  endMs: number;
  text: string;
  words: TimedWord[];
}

export interface SpeakerMeta {
  speakerId: number;
  displayName: string;
  colorIndex: number;
}

export interface ProjectBookmark {
  positionMs: number;
  label: string | null;
}

export interface ProjectSummary {
  id: string;
  title: string;
  mediaPath: string;
  durationMs: number;
  language: string | null;
  modelName: string | null;
  deviceLabel: string | null;
  segmentCount: number;
  speakerCount: number;
  extraPassCount: number;
  hasAiSummary: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface ProjectDetail {
  summary: ProjectSummary;
  speakers: SpeakerMeta[];
  segments: DialogueSegment[];
  passes: TranscriptPass[];
  aiSummary: ProjectSummaryRecord | null;
}

export interface SearchHit {
  projectId: string;
  projectTitle: string;
  segmentId: string;
  speakerId: number;
  startMs: number;
  snippet: string;
}

export interface VocabEntry {
  canonical: string;
  aliases: string[];
}

export interface VocabProfile {
  id: string;
  name: string;
  enabled: boolean;
  entries: VocabEntry[];
  updatedAt: number;
}

export interface BootstrapState {
  settings: AppSettings;
  aiSettings: AiSettings;
  hardware: HardwareSummary;
  ffmpeg: FfmpegStatus;
  models: ScannedModel[];
  catalog: CatalogModel[];
  projects: ProjectSummary[];
  vocabProfiles: VocabProfile[];
}

export type TranscribeEvent =
  | {
      event: "stage";
      data: { stage: string; deviceLabel: string; notice: string | null };
    }
  | {
      event: "progress";
      data: {
        stage: string;
        percent: number;
        speedXrt: number | null;
        deviceLabel: string;
      };
    }
  | {
      event: "segmentBatch";
      data: { projectId: string; segments: DialogueSegment[] };
    }
  | {
      event: "completed";
      data: {
        projectId: string;
        totalSegments: number;
        durationMs: number;
        speedXrt: number;
        deviceLabel: string;
      };
    }
  | {
      event: "cancelled";
      data: { projectId: string };
    }
  | {
      event: "failed";
      data: { projectId: string; message: string };
    };

export type DownloadEvent =
  | {
      event: "started";
      data: { modelId: string; totalBytes: number };
    }
  | {
      event: "progress";
      data: {
        modelId: string;
        downloadedBytes: number;
        totalBytes: number;
        speedBytesPerSec: number;
      };
    }
  | {
      event: "verifying";
      data: { modelId: string };
    }
  | {
      event: "completed";
      data: { modelId: string; path: string };
    }
  | {
      event: "cancelled";
      data: { modelId: string };
    }
  | {
      event: "failed";
      data: { modelId: string; message: string };
    };

export interface ActiveDownloadState {
  modelId: string;
  phase: "downloading" | "verifying";
  downloadedBytes: number;
  totalBytes: number;
  speedBytesPerSec: number;
}

export type SettingsTab = "models" | "device" | "recognition" | "ai";

export type RightPaneView = "transcript" | "summary";

export interface PipelineStatus {
  active: boolean;
  mode: "transcribe" | "multipass";
  projectId: string | null;
  stage: string;
  percent: number;
  speedXrt: number | null;
  deviceLabel: string;
  notice: string | null;
  error: string | null;
  passNumber: number | null;
  totalPasses: number | null;
  passLabel: string | null;
}

export type MultiPassEvent =
  | {
      event: "stage";
      data: {
        projectId: string;
        passNumber: number;
        totalPasses: number;
        stage: string;
        label: string;
        deviceLabel: string;
        notice: string | null;
      };
    }
  | {
      event: "progress";
      data: {
        projectId: string;
        passNumber: number;
        totalPasses: number;
        percent: number;
        speedXrt: number | null;
        label: string;
        deviceLabel: string;
      };
    }
  | {
      event: "passCompleted";
      data: { projectId: string; pass: TranscriptPass };
    }
  | {
      event: "completed";
      data: { projectId: string; totalPasses: number; bundlePath: string | null; warning?: string | null };
    }
  | {
      event: "cancelled";
      data: { projectId: string };
    }
  | {
      event: "failed";
      data: { projectId: string; message: string };
    };

export type SummaryEvent =
  | {
      event: "started";
      data: { projectId: string; modelName: string };
    }
  | {
      event: "delta";
      data: { projectId: string; chunk: string };
    }
  | {
      event: "completed";
      data: { projectId: string; summary: ProjectSummaryRecord };
    }
  | {
      event: "cancelled";
      data: { projectId: string };
    }
  | {
      event: "failed";
      data: { projectId: string; message: string };
    };
