export type ModelRole = "asr" | "vad" | "diarize" | "unknown";

export type DecodeMode = "greedy" | "beamSearch";

export type ExportFormat = "srt" | "vtt" | "txt" | "md" | "json";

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
  createdAt: number;
  updatedAt: number;
}

export interface ProjectDetail {
  summary: ProjectSummary;
  speakers: SpeakerMeta[];
  segments: DialogueSegment[];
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
      data: { segments: DialogueSegment[] };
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

export interface PipelineStatus {
  active: boolean;
  projectId: string | null;
  stage: string;
  percent: number;
  speedXrt: number | null;
  deviceLabel: string;
  notice: string | null;
  error: string | null;
}
