import { invoke } from "@tauri-apps/api/core";
import { LiveBatches } from "./LiveBatch.ts";
import type {
  LiveCoworkFrame,
  LiveDuplexSnapshot,
  SpeechEagerness,
  WebRtcSessionHandshake,
} from "./types";

/**
 * Conservative BPE token estimator & Head+Tail budget clamp for OpenAI GPT-Live
 * `session.{thinking,commentary,instructions}.append` events (hard server limit: 500 tokens).
 * Keeps worst-case CJK / code / path / symbol payloads strictly below 500 tokens while
 * preserving both opening metadata/context and trailing conclusions.
 */
export function estimateConservativeLiveTokens(text: string): number {
  let tokens = 0;
  for (const ch of Array.from(text)) {
    const cp = ch.codePointAt(0) ?? 0;
    if (
      (cp >= 0x41 && cp <= 0x5a) ||
      (cp >= 0x61 && cp <= 0x7a) ||
      cp === 0x20
    ) {
      tokens += 0.4;
    } else if (cp <= 0x7f) {
      tokens += 1.0;
    } else if (cp <= 0xffff) {
      tokens += 1.65;
    } else {
      tokens += 2.6;
    }
  }
  return Math.ceil(tokens);
}

export function clampToLiveAppendBudget(
  raw: string,
  maxTokens = 360,
): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  const chars = Array.from(trimmed);
  const weightOf = (ch: string): number => {
    const cp = ch.codePointAt(0) ?? 0;
    if (
      (cp >= 0x41 && cp <= 0x5a) ||
      (cp >= 0x61 && cp <= 0x7a) ||
      cp === 0x20
    ) {
      return 0.4;
    }
    if (cp <= 0x7f) return 1.0;
    if (cp <= 0xffff) return 1.65;
    return 2.6;
  };
  let total = 0;
  for (const ch of chars) total += weightOf(ch);
  if (total <= maxTokens) return trimmed;

  const ellipsisCost = 4;
  const usable = Math.max(24, maxTokens - ellipsisCost);
  const headBudget = usable * 0.72;
  const tailBudget = usable - headBudget;

  let headUsed = 0;
  let headEnd = 0;
  while (headEnd < chars.length) {
    const w = weightOf(chars[headEnd]);
    if (headUsed + w > headBudget) break;
    headUsed += w;
    headEnd += 1;
  }

  let tailUsed = 0;
  let tailStart = chars.length;
  while (tailStart > headEnd) {
    const w = weightOf(chars[tailStart - 1]);
    if (tailUsed + w > tailBudget) break;
    tailUsed += w;
    tailStart -= 1;
  }

  if (tailStart <= headEnd) {
    return chars.slice(0, headEnd).join("");
  }
  return `${chars.slice(0, headEnd).join("")} … ${chars.slice(tailStart).join("")}`;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

function base64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

function downsampleFloat32(
  input: Float32Array,
  inRate: number,
  outRate: number,
): Float32Array {
  if (inRate === outRate || input.length === 0) {
    return input;
  }
  const ratio = inRate / outRate;
  const outLen = Math.max(1, Math.round(input.length / ratio));
  const out = new Float32Array(outLen);
  for (let i = 0; i < outLen; i++) {
    const srcIdx = i * ratio;
    const i0 = Math.min(input.length - 1, Math.floor(srcIdx));
    const i1 = Math.min(input.length - 1, i0 + 1);
    const frac = srcIdx - i0;
    out[i] = input[i0] * (1 - frac) + input[i1] * frac;
  }
  return out;
}

function float32ToPcm16Bytes(samples: Float32Array): Uint8Array {
  const buf = new ArrayBuffer(samples.length * 2);
  const view = new DataView(buf);
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i]));
    const val = s < 0 ? Math.round(s * 0x8000) : Math.round(s * 0x7fff);
    view.setInt16(i * 2, val, true);
  }
  return new Uint8Array(buf);
}

function encodeMonoPcm16Wav(
  pcmBytes: Uint8Array,
  sampleRate: number,
): Uint8Array {
  const header = new ArrayBuffer(44);
  const view = new DataView(header);
  const writeAscii = (offset: number, str: string) => {
    for (let i = 0; i < str.length; i++) {
      view.setUint8(offset + i, str.charCodeAt(i));
    }
  };
  writeAscii(0, "RIFF");
  view.setUint32(4, 36 + pcmBytes.length, true);
  writeAscii(8, "WAVE");
  writeAscii(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeAscii(36, "data");
  view.setUint32(40, pcmBytes.length, true);

  const wav = new Uint8Array(44 + pcmBytes.length);
  wav.set(new Uint8Array(header), 0);
  wav.set(pcmBytes, 44);
  return wav;
}

const INLINE_PCM_CAPTURE_WORKLET_JS = `
class CuaPcmCaptureProcessor extends AudioWorkletProcessor {
  process(inputs) {
    const ch = inputs && inputs[0] && inputs[0][0];
    if (ch && ch.length > 0) {
      const copy = new Float32Array(ch.length);
      copy.set(ch);
      this.port.postMessage(copy, [copy.buffer]);
    }
    return true;
  }
}
registerProcessor("cua-pcm-capture", CuaPcmCaptureProcessor);
`;

async function attachAudioWorkletOrFallback(
  ctx: AudioContext,
  source: MediaStreamAudioSourceNode,
  bufferSize: number,
  onFloatChunk: (samples: Float32Array) => void,
): Promise<() => void> {
  if (
    typeof AudioWorkletNode !== "undefined" &&
    ctx.audioWorklet &&
    typeof Blob !== "undefined" &&
    typeof URL !== "undefined" &&
    typeof URL.createObjectURL === "function"
  ) {
    let blobUrl = "";
    try {
      blobUrl = URL.createObjectURL(
        new Blob([INLINE_PCM_CAPTURE_WORKLET_JS], {
          type: "application/javascript",
        }),
      );
      await ctx.audioWorklet.addModule(blobUrl);
      URL.revokeObjectURL(blobUrl);
      blobUrl = "";

      const node = new AudioWorkletNode(ctx, "cua-pcm-capture");
      node.port.onmessage = (ev) => {
        const samples = ev.data;
        if (samples instanceof Float32Array && samples.length > 0) {
          onFloatChunk(samples);
        }
      };
      source.connect(node);
      return () => {
        node.port.onmessage = null;
        try {
          node.disconnect();
        } catch {}
      };
    } catch {
      if (blobUrl) {
        try {
          URL.revokeObjectURL(blobUrl);
        } catch {}
      }
    }
  }

  // Fallback for mocked/legacy environments without AudioWorklet
  const proc = ctx.createScriptProcessor(bufferSize, 1, 1);
  proc.onaudioprocess = (ev) => {
    const input = ev.inputBuffer.getChannelData(0);
    const copy = new Float32Array(input.length);
    copy.set(input);
    onFloatChunk(copy);
  };
  source.connect(proc);
  proc.connect(ctx.destination);
  return () => {
    proc.onaudioprocess = null;
    try {
      proc.disconnect();
    } catch {}
  };
}

const RECENT_MIC_RING_RATE = 16000;
const RECENT_MIC_RING_MAX_SAMPLES = RECENT_MIC_RING_RATE * 12; // 12s rolling acoustic buffer

class RollingMicRingBuffer {
  private ring = new Float32Array(RECENT_MIC_RING_MAX_SAMPLES);
  private writePos = 0;
  private filled = 0;

  push(samples: Float32Array, inRate: number): void {
    const down = downsampleFloat32(samples, inRate, RECENT_MIC_RING_RATE);
    for (let i = 0; i < down.length; i++) {
      this.ring[this.writePos] = down[i];
      this.writePos = (this.writePos + 1) % RECENT_MIC_RING_MAX_SAMPLES;
      if (this.filled < RECENT_MIC_RING_MAX_SAMPLES) {
        this.filled += 1;
      }
    }
  }

  clear(): void {
    this.writePos = 0;
    this.filled = 0;
  }

  exportWavB64(minDurationSecs = 0.5): string | null {
    if (this.filled < Math.round(RECENT_MIC_RING_RATE * minDurationSecs)) {
      return null;
    }
    const ordered = new Float32Array(this.filled);
    if (this.filled < RECENT_MIC_RING_MAX_SAMPLES) {
      ordered.set(this.ring.subarray(0, this.filled));
    } else {
      const firstLen = RECENT_MIC_RING_MAX_SAMPLES - this.writePos;
      ordered.set(this.ring.subarray(this.writePos), 0);
      if (this.writePos > 0) {
        ordered.set(this.ring.subarray(0, this.writePos), firstLen);
      }
    }
    const pcm16 = float32ToPcm16Bytes(ordered);
    const wav = encodeMonoPcm16Wav(pcm16, RECENT_MIC_RING_RATE);
    return bytesToBase64(wav);
  }
}

/**
 * Push-to-Talk (`Alt+Space` / Mic button) 16 kHz mono WAV recorder using AudioWorklet + WebRTC AEC.
 */
export class VoicePttRecorder {
  private stream: MediaStream | null = null;
  private ctx: AudioContext | null = null;
  private detachCapture: (() => void) | null = null;
  private source: MediaStreamAudioSourceNode | null = null;
  private chunks: Float32Array[] = [];
  private nativeRate = 48000;

  async start(onLevel?: (rms: number) => void): Promise<void> {
    this.cleanup();
    this.stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    });
    this.ctx = new AudioContext();
    this.nativeRate = this.ctx.sampleRate;
    this.source = this.ctx.createMediaStreamSource(this.stream);
    this.chunks = [];

    this.detachCapture = await attachAudioWorkletOrFallback(
      this.ctx,
      this.source,
      2048,
      (input) => {
        this.chunks.push(input);
        if (onLevel) {
          let sumSq = 0;
          for (let i = 0; i < input.length; i++) {
            sumSq += input[i] * input[i];
          }
          const rms = Math.min(
            1,
            Math.sqrt(sumSq / Math.max(1, input.length)) * 4.2,
          );
          onLevel(rms);
        }
      },
    );
  }

  stopAndEncodeWavB64(): string {
    const totalLen = this.chunks.reduce((acc, c) => acc + c.length, 0);
    const merged = new Float32Array(totalLen);
    let offset = 0;
    for (const c of this.chunks) {
      merged.set(c, offset);
      offset += c.length;
    }
    const inRate = this.nativeRate;
    this.cleanup();

    const targetRate = 16000;
    const resampled = downsampleFloat32(merged, inRate, targetRate);
    const pcm16 = float32ToPcm16Bytes(resampled);
    const wav = encodeMonoPcm16Wav(pcm16, targetRate);
    return bytesToBase64(wav);
  }

  cleanup(): void {
    if (this.detachCapture) {
      this.detachCapture();
      this.detachCapture = null;
    }
    if (this.source) {
      try {
        this.source.disconnect();
      } catch {}
      this.source = null;
    }
    if (this.stream) {
      for (const track of this.stream.getTracks()) {
        track.stop();
      }
      this.stream = null;
    }
    if (this.ctx) {
      this.ctx.close().catch(() => {});
      this.ctx = null;
    }
    this.chunks = [];
  }
}

const SHALLOW_MAX_PLAYBACK_LEAD_SECS = 0.28;

/**
 * Full-Duplex AudioWorklet engine for WebSocket-backed sessions (`gemini-live-duplex-1`, `gemini-live-1` & OpenAI WS)
 * with `~240ms` shallow playback jitter buffer and 12s rolling raw audio ring for Astra acoustic inspection (`WP79`).
 */
export class LiveDuplexAudioEngine {
  private micStream: MediaStream | null = null;
  private micCtx: AudioContext | null = null;
  private micSource: MediaStreamAudioSourceNode | null = null;
  private detachCapture: (() => void) | null = null;
  private recentRing = new RollingMicRingBuffer();
  private isMuted = false;

  private playCtx: AudioContext | null = null;
  private nextPlayTime = 0;
  private activeSources = new Set<AudioBufferSourceNode>();

  async startMicPump(
    targetSampleRate: number,
    onPcmChunkB64: (pcmB64: string) => void,
    onLevel?: (rms: number) => void,
    muted = false,
  ): Promise<void> {
    this.stopMicPump();
    this.micStream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    });
    this.isMuted = muted;
    this.setMuted(muted);
    this.micCtx = new AudioContext();
    const inRate = this.micCtx.sampleRate;
    this.micSource = this.micCtx.createMediaStreamSource(this.micStream);

    const frameSamples = Math.max(320, Math.round(targetSampleRate * 0.1));
    let carry = new Float32Array(0);

    this.detachCapture = await attachAudioWorkletOrFallback(
      this.micCtx,
      this.micSource,
      4096,
      (input) => {
        if (onLevel) {
          let sumSq = 0;
          for (let i = 0; i < input.length; i++) sumSq += input[i] * input[i];
          onLevel(
            this.isMuted
              ? 0
              : Math.min(1, Math.sqrt(sumSq / Math.max(1, input.length)) * 4.0),
          );
        }
        if (!this.isMuted) {
          this.recentRing.push(input, inRate);
        }

        const down = downsampleFloat32(input, inRate, targetSampleRate);
        const joined = new Float32Array(carry.length + down.length);
        joined.set(carry, 0);
        joined.set(down, carry.length);

        let ptr = 0;
        while (joined.length - ptr >= frameSamples) {
          const slice = joined.subarray(ptr, ptr + frameSamples);
          ptr += frameSamples;
          const pcmBytes = float32ToPcm16Bytes(slice);
          onPcmChunkB64(bytesToBase64(pcmBytes));
        }
        carry = joined.slice(ptr);
      },
    );

    if (!this.playCtx) {
      this.playCtx = new AudioContext({ sampleRate: 24000 });
      this.nextPlayTime = 0;
    }
  }

  enqueueOutputPcm16(pcmB64: string, sampleRate = 24000): void {
    if (!pcmB64) return;
    if (!this.playCtx) {
      this.playCtx = new AudioContext({ sampleRate });
      this.nextPlayTime = 0;
    }
    if (this.playCtx.state === "suspended") {
      this.playCtx.resume().catch(() => {});
    }

    const bytes = base64ToBytes(pcmB64);
    const sampleCount = Math.floor(bytes.byteLength / 2);
    if (sampleCount <= 0) return;

    // Check if incoming chunk is pure digital silence (Gemini Live Duplex 1 streams continuous 0x00 when quiet!)
    const view = new DataView(bytes.buffer, bytes.byteOffset, sampleCount * 2);
    let peakAbs = 0;
    for (let i = 0; i < sampleCount; i += 4) {
      const a = Math.abs(view.getInt16(i * 2, true));
      if (a > peakAbs) peakAbs = a;
    }
    const now = this.playCtx.currentTime;
    // Shallow buffer discipline (`~240ms` cap): if silence arrives while lead > 280ms, trim silent backlog!
    if (peakAbs <= 6 && this.nextPlayTime - now > SHALLOW_MAX_PLAYBACK_LEAD_SECS) {
      return;
    }

    const audioBuf = this.playCtx.createBuffer(1, sampleCount, sampleRate);
    const ch = audioBuf.getChannelData(0);
    for (let i = 0; i < sampleCount; i++) {
      ch[i] = view.getInt16(i * 2, true) / 32768.0;
    }

    const src = this.playCtx.createBufferSource();
    src.buffer = audioBuf;
    src.connect(this.playCtx.destination);

    // Prevent runaway multi-second drift if OS audio device briefly suspended
    if (this.nextPlayTime - now > 1.8) {
      this.clearPlaybackForBargeIn();
    }
    const startAt = Math.max(now + 0.015, this.nextPlayTime);
    src.start(startAt);
    this.nextPlayTime = startAt + audioBuf.duration;

    this.activeSources.add(src);
    src.onended = () => {
      this.activeSources.delete(src);
    };
  }

  exportRecentVoiceClipWavB64(): string | null {
    return this.recentRing.exportWavB64();
  }

  clearPlaybackForBargeIn(): void {
    for (const src of this.activeSources) {
      try {
        src.stop();
        src.disconnect();
      } catch {}
    }
    this.activeSources.clear();
    this.nextPlayTime = 0;
  }

  setMuted(muted: boolean): void {
    this.isMuted = muted;
    if (muted) {
      this.recentRing.clear();
    }
    for (const t of this.micStream?.getAudioTracks() ?? []) t.enabled = !muted;
  }

  stopMicPump(): void {
    this.recentRing.clear();
    if (this.detachCapture) {
      this.detachCapture();
      this.detachCapture = null;
    }
    if (this.micSource) {
      try {
        this.micSource.disconnect();
      } catch {}
      this.micSource = null;
    }
    if (this.micStream) {
      for (const t of this.micStream.getTracks()) t.stop();
      this.micStream = null;
    }
    if (this.micCtx) {
      this.micCtx.close().catch(() => {});
      this.micCtx = null;
    }
  }

  stopAll(): void {
    this.stopMicPump();
    this.clearPlaybackForBargeIn();
    if (this.playCtx) {
      this.playCtx.close().catch(() => {});
      this.playCtx = null;
    }
  }
}

const AUTO_STANDBY_IDLE_MS = 180_000; // 3 minutes of silence & stationary screen -> pause video billing
const AUTO_STANDBY_MUTED_IDLE_MS = 75_000; // 75s when mic is muted & screen stationary -> fast-save video billing

/**
 * OpenAI `gpt-live-1.2` Native WebRTC Audio + Offscreen `<canvas>.captureStream()` Screen Co-Work Session!
 * - Zero OS screen-picker popup (`canvas.captureStream(2)` fed by Rust masked HUD + cyan cursor beacon);
 * - Mid-call instant `👁 看屏` hot-swap (`sender.replaceTrack(track | null)` toggling `$0.07/min <-> $0.05/min`);
 * - 180s stationary auto-standby cost guard with automatic voice wake;
 * - Automatic `WEBRTC_CONNECT_TIMEOUT` detection so caller can seamlessly fall back to Proxied Rust WebSocket.
 */
export class OpenAiWebRtcCoWorkSession {
  private pc: RTCPeerConnection | null = null;
  private dc: RTCDataChannel | null = null;
  private micStream: MediaStream | null = null;
  private meterCtx: AudioContext | null = null;
  private detachMicRing: (() => void) | null = null;
  private recentRing = new RollingMicRingBuffer();
  private meterTimer: number | null = null;
  private audioEl: HTMLAudioElement | null = null;
  private videoTransceiver: RTCRtpTransceiver | null = null;

  private canvas: HTMLCanvasElement | null = null;
  private canvasTrack: MediaStreamTrack | null = null;
  private frameTimer: number | null = null;
  private pumpingFrame = false;

  private screenSharing = false;
  private autoStandby = false;
  private muted = false;
  private onLevelCb?: (rms: number) => void;
  private onSnapshotCb?: (snap: LiveDuplexSnapshot) => void;
  private lastActivityAt = Date.now();
  private lastSceneHash = 0;
  private lastSelectedText = "";
  private lastContextLine = "";
  private ready = false;
  private closing = false;
  private userTurnSeq = 1;
  private asstTurnSeq = 1;
  private lastSpeaker: "user" | "assistant" | null = null;
  private lastUserDeltaAt = 0;
  private lastAsstDeltaAt = 0;
  private userVoiceReported = false;
  private userVoiceHotTicks = 0;
  private userVoiceHoldUntil = 0;
  private evtSeq = 1;
  private closedResolver: (() => void) | null = null;

  liveId = 0;
  private executing = 0;
  private closeConfirmed = false;
  private frameEpoch = 0;
  private batches = new LiveBatches(error => {
    void this.syncBackendState({error, status:this.isDelegating() ? "delegating" : "listening"});
  });

  isDelegating(): boolean {
    return this.executing > 0 || this.batches.busy;
  }

  async start(
    voice: string,
    initialScreenWatch: boolean,
    onLevel?: (rms: number) => void,
    resumeContext = false,
    onSnapshot?: (snap: LiveDuplexSnapshot) => void,
    startMuted = false,
  ): Promise<void> {
    this.forceCleanup();
    this.closing = false;
    this.ready = false;
    this.muted = startMuted;
    this.closeConfirmed = false;
    this.onLevelCb = onLevel;
    this.onSnapshotCb = onSnapshot;
    this.lastActivityAt = Date.now();
    this.lastSelectedText = "";
    this.lastContextLine = "";

    const mic = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    });
    this.micStream = mic;
    for (const track of mic.getAudioTracks()) track.enabled = !startMuted;
    this.attachMicLevelMeter(mic, onLevel);

    const pc = new RTCPeerConnection();
    this.pc = pc;

    const audio = document.createElement("audio");
    audio.autoplay = true;
    this.audioEl = audio;
    pc.addEventListener("track", (ev) => {
      audio.srcObject = new MediaStream([ev.track]);
      audio.play().catch(() => {});
    });

    for (const track of mic.getAudioTracks()) {
      pc.addTrack(track, mic);
    }

    // Negotiate H.264 video transceiver upfront so `replaceTrack` can toggle screen sharing mid-call!
    this.videoTransceiver = pc.addTransceiver("video", {
      direction: "sendonly",
    });

    const dc = pc.createDataChannel("oai-events");
    this.dc = dc;

    const startedPromise = new Promise<void>((resolve, reject) => {
      const watchdog = window.setTimeout(() => {
        reject(new Error("WEBRTC_CONNECT_TIMEOUT"));
      }, 6200);

      dc.addEventListener("message", (ev) => {
        this.handleDataChannelMessage(String(ev.data || ""), () => {
          window.clearTimeout(watchdog);
          resolve();
        });
      });

      dc.addEventListener("close", () => {
        window.clearTimeout(watchdog);
        if (!this.ready) {
          reject(new Error("WEBRTC_DATACHANNEL_CLOSED"));
        } else {
          if (this.closedResolver) {
            this.closedResolver();
            this.closedResolver = null;
          }
          if (!this.closing) void this.syncBackendState({ status: "closed", closeConfirmed:this.closeConfirmed });
          this.forceCleanup();
        }
      });
    });

    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);

    // Wait up to 2.5s for ICE candidates so slow STUN servers never stall session startup
    if (pc.iceGatheringState !== "complete") {
      await new Promise<void>((resolve) => {
        const timer = window.setTimeout(() => {
          pc.removeEventListener("icegatheringstatechange", check);
          resolve();
        }, 2500);
        const check = () => {
          if (pc.iceGatheringState === "complete") {
            window.clearTimeout(timer);
            pc.removeEventListener("icegatheringstatechange", check);
            resolve();
          }
        };
        pc.addEventListener("icegatheringstatechange", check);
      });
    }

    const offerSdp = pc.localDescription?.sdp;
    if (!offerSdp) {
      this.forceCleanup();
      throw new Error("生成本地 WebRTC SDP Offer 失败");
    }

    let handshake: WebRtcSessionHandshake;
    try {
      handshake = await invoke<WebRtcSessionHandshake>(
        "live_webrtc_create_session",
        {
          sdpOffer: offerSdp,
          voice,
          screenEnabled: initialScreenWatch,
          resumeContext,
          muted:startMuted,
        },
      );
      this.liveId=handshake.live_id;
    } catch (err) {
      this.forceCleanup();
      throw err;
    }

    await pc.setRemoteDescription({
      type: "answer",
      sdp: handshake.answer_sdp,
    });

    try {
      await startedPromise;
    } catch (err) {
      this.forceCleanup();
      throw err;
    }

    if (startMuted) await this.setMuted(true);
    if (initialScreenWatch) {
      await this.setScreenWatch(true, false);
    }
  }

  private nextEventId(prefix: string): string {
    this.evtSeq += 1;
    return `${prefix}_${Date.now()}_${this.evtSeq}`;
  }

  private sendDcJson(payload: unknown): void {
    if (this.dc && this.dc.readyState === "open") {
      this.dc.send(JSON.stringify(payload));
    }
  }

  private async syncBackendState(
    payload: Record<string, unknown>,
  ): Promise<void> {
    try {
      const snap = await invoke<LiveDuplexSnapshot>(
        "live_webrtc_sync_state",
        { update: { ...payload, liveId: this.liveId } },
      );
      if (!this.closing && snap.live_id === this.liveId) this.onSnapshotCb?.(snap);
    } catch {}
  }

  sendSubconsciousStep(note: string): void {
    if (!this.ready || this.closing || !note.trim()) return;
    const bounded = clampToLiveAppendBudget(note, 360);
    if (!bounded) return;
    this.sendDcJson({
      type: "session.thinking.append",
      event_id: this.nextEventId("step"),
      delegation_id: null,
      content: bounded,
    });
  }

  sendCommentary(content: string): void {
    if (!this.ready || this.closing || !content.trim()) return;
    const bounded = clampToLiveAppendBudget(content, 320);
    if (!bounded) return;
    this.sendDcJson({
      type: "session.commentary.append",
      event_id: this.nextEventId("cmt"),
      delegation_id: null,
      content: bounded,
    });
  }

  async setMuted(muted: boolean): Promise<void> {
    this.muted = muted;
    if (this.micStream) {
      for (const track of this.micStream.getAudioTracks()) {
        track.enabled = !muted;
      }
    }
    // Also notify server via official GPT-Live `session.input_audio.mute` / `unmute`
    if (this.ready && !this.closing) {
      this.sendDcJson({
        type: muted ? "session.input_audio.mute" : "session.input_audio.unmute",
        event_id: this.nextEventId(muted ? "mute" : "unmute"),
      });
    }
    if (muted) {
      this.onLevelCb?.(0);
      this.userVoiceHotTicks = 0;
      if (this.userVoiceReported) {
        this.userVoiceReported = false;
      }
      await this.syncBackendState({ muted, userSpeaking: false });
      return;
    } else {
      this.lastActivityAt = Date.now();
      // Waking mic from mute also wakes 3-minute stationary screen standby immediately!
      if (this.autoStandby && !this.screenSharing) {
        await this.setScreenWatch(true, false);
      }
    }
    await this.syncBackendState({ muted });
  }

  /** Gracefully close the live connection and park into Zero-Cost Sleep (`$0.00/min`) preserving history. */
  async parkForZeroCostSleep(): Promise<void> {
    await this.stop(true);
  }

  /** Fast non-blocking `session.close` packet fired during application window shutdown (`cua://app-shutting-down`). */
  immediateShutdownClose(): void {
    if (this.closing) return;
    this.closing = true;
    this.sendDcJson({ type: "session.close" });
    this.forceCleanup();
  }

  async setScreenWatch(
    enable: boolean,
    isAutoStandby = false,
  ): Promise<void> {
    const epoch=++this.frameEpoch;
    if (!this.videoTransceiver || !this.ready) {
      this.screenSharing = enable;
      return;
    }

    if (!enable) {
      this.stopFramePumpOnly();
      this.lastSelectedText = "";
      this.lastContextLine = "";
      this.canvas = null;
      try {
        await this.videoTransceiver.sender.replaceTrack(null);
      } catch {}
      this.screenSharing = false;
      this.autoStandby = isAutoStandby;
      this.sendDcJson({
        type: "session.instructions.append",
        event_id: this.nextEventId("vid_off"),
        delegation_id: null,
        content:
          "Screen sharing is off. Earlier frames are history. Do not inspect or attach the screen until sharing resumes.",
      });
      await this.syncBackendState({
        screenSharing: false,
        autoStandby: isAutoStandby,
      });
      return;
    }

    // Enable offscreen `<canvas>.captureStream(2)` video track!
    this.lastActivityAt = Date.now();
    this.autoStandby = false;
    if (!this.canvas) {
      this.canvas = document.createElement("canvas");
      this.canvas.width = 1280;
      this.canvas.height = 720;
    }

    // Draw initial frame before attaching track so encoder starts with crisp content
    await this.syncBackendState({screenSharing:true,autoStandby:false});
    await this.pumpOneCoworkFrame();
    if (this.closing || epoch!==this.frameEpoch || !this.canvas) return;
    if (!this.canvasTrack || this.canvasTrack.readyState === "ended") {
      const stream = this.canvas.captureStream(2);
      this.canvasTrack = stream.getVideoTracks()[0] ?? null;
    }
    if (this.canvasTrack) {
      await this.videoTransceiver.sender.replaceTrack(this.canvasTrack);
    }
    this.screenSharing = true;

    if (this.frameTimer !== null) {
      window.clearInterval(this.frameTimer);
    }
    this.frameTimer = window.setInterval(() => {
      void this.pumpOneCoworkFrame();
    }, 950);

    this.sendDcJson({
      type: "session.instructions.append",
      event_id: this.nextEventId("vid_on"),
      delegation_id: null,
      content:
        "Live screen sharing is active. A bright cyan-white double ring marks the user's real mouse cursor. Use new frames to discuss what the user is looking at. Don't announce this change.",
    });
    await this.syncBackendState({
      screenSharing: true,
      autoStandby: false,
    });
  }

  private async pumpOneCoworkFrame(): Promise<void> {
    if (this.pumpingFrame || this.closing || !this.canvas) return;
    this.pumpingFrame = true;
    const epoch=this.frameEpoch;
    try {
      const frame = await invoke<LiveCoworkFrame>("live_capture_cowork_frame");
      if (epoch!==this.frameEpoch || this.closing || !this.canvas) return;
      // Zero-latency subconscious push whenever user newly highlights webpage text or switches tab/window!
      const sel = (frame.selected_text || "").trim();
      if (sel && sel !== this.lastSelectedText) {
        this.lastSelectedText = sel;
        this.lastActivityAt = Date.now();
        this.sendSubconsciousStep(
          `[User Highlighted on Screen (${frame.context_line})]: "${Array.from(sel).slice(0, 280).join("")}"`,
        );
      } else if (!sel) {
        this.lastSelectedText = "";
      }
      if (frame.context_line && frame.context_line !== this.lastContextLine) {
        this.lastContextLine = frame.context_line;
        this.sendSubconsciousStep(`[Active Screen Focus]: ${frame.context_line}`);
      }

      if (frame.scene_hash !== this.lastSceneHash) {
        this.lastSceneHash = frame.scene_hash;
        this.lastActivityAt = Date.now();
      } else if (
        this.screenSharing &&
        Date.now() - this.lastActivityAt >
          (this.muted ? AUTO_STANDBY_MUTED_IDLE_MS : AUTO_STANDBY_IDLE_MS)
      ) {
        // Stationary screen while idle (75s if muted, 180s if open-mic) -> auto-pause video billing!
        this.pumpingFrame = false;
        await this.setScreenWatch(false, true);
        return;
      }

      if (
        this.canvas.width !== frame.width ||
        this.canvas.height !== frame.height
      ) {
        this.canvas.width = Math.max(320, frame.width);
        this.canvas.height = Math.max(200, frame.height);
      }
      const ctx = this.canvas.getContext("2d");
      if (!ctx) return;

      await new Promise<void>((resolve) => {
        const img = new Image();
        img.onload = () => {
          if (epoch!==this.frameEpoch || this.closing) return resolve();
          ctx.drawImage(
            img,
            0,
            0,
            this.canvas?.width ?? frame.width,
            this.canvas?.height ?? frame.height,
          );
          resolve();
        };
        img.onerror = () => resolve();
        img.src = `data:image/jpeg;base64,${frame.jpeg_b64}`;
      });
    } catch {
      // Ignore transient capture error during tab transition
    } finally {
      this.pumpingFrame = false;
    }
  }

  private handleDataChannelMessage(
    raw: string,
    onFirstStarted: () => void,
  ): void {
    let evt: Record<string, any>;
    try {
      evt = JSON.parse(raw);
    } catch {
      return;
    }
    const etype = String(evt.type || "");
    if (this.closing && etype !== "session.closed") return;
    if (etype === "session.started") {
      this.ready = true;
      onFirstStarted();
      void this.syncBackendState({ status: "listening" });
      return;
    }

    if (etype === "session.input_transcript.delta") {
      const delta = String(evt.delta || "");
      if (delta.trim()) {
        const now = Date.now();
        this.lastActivityAt = now;
        if (this.lastSpeaker !== "user" || now - this.lastUserDeltaAt > 2600) {
          this.userTurnSeq += 1;
        }
        this.lastSpeaker = "user";
        this.lastUserDeltaAt = now;
        this.userVoiceHoldUntil = Math.max(this.userVoiceHoldUntil, now + 1350);
        this.userVoiceReported = true;
        // Auto-resume screen watch if user speaks while in 3-minute auto-standby!
        if (this.autoStandby && !this.screenSharing) {
          void this.setScreenWatch(true, false);
        }
        const uid = String(evt.item_id || `usr_${this.userTurnSeq}`);
        void this.syncBackendState({
          status: this.isDelegating() ? "delegating" : "listening",
          userSpeaking: true,
          captionId: uid,
          captionSpeaker: "user",
          captionDelta: delta,
        });
      }
      return;
    }

    if (etype === "session.output_transcript.delta") {
      const delta = String(evt.delta || "");
      if (delta) {
        const now = Date.now();
        this.lastActivityAt = now;
        if (
          this.lastSpeaker !== "assistant" ||
          now - this.lastAsstDeltaAt > 2600
        ) {
          this.asstTurnSeq += 1;
        }
        this.lastSpeaker = "assistant";
        this.lastAsstDeltaAt = now;
        const cid = String(evt.item_id || `asst_${this.asstTurnSeq}`);
        void this.syncBackendState({
          status: this.isDelegating() ? "delegating" : "speaking",
          captionId: cid,
          captionSpeaker: "assistant",
          captionDelta: delta,
        });
      }
      return;
    }

    if (etype === "session.usage.updated") {
      const secs = Number(evt.usage?.seconds ?? 0);
      if (Number.isFinite(secs) && secs >= 0) {
        void this.syncBackendState({
          billedSeconds: Math.round(secs),
        });
      }
      return;
    }

    if (etype === "response.event") {
      const inner = evt.event || {};
      const delegId = String(evt.delegation_id || "default");
      const wasBusy = this.isDelegating();
      const calls = this.batches.accept(delegId, inner);
      if (calls.length) void this.flushBatch(calls);
      if (wasBusy !== this.isDelegating()) {
        void this.syncBackendState({status: this.isDelegating() ? "delegating" : "listening"});
      }
      return;
    }

    if (etype === "session.closed") {
      this.closeConfirmed=true;
      if (this.closedResolver) {
        this.closedResolver();
        this.closedResolver = null;
      }
      if (!this.closing) void this.syncBackendState({ status: "closed",closeConfirmed:true,billedSeconds:evt.usage?.seconds });
      this.forceCleanup();
      return;
    }

    if (etype === "error") {
      const msg = String(evt.error?.message || "GPT-Live WebRTC error");
      void this.syncBackendState({ error: msg });
    }
  }

  /**
   * Batch Barrier (`WP29`): wait until `response.completed` AND every `function_call` in that
   * response turn has finished, submit ALL `response.item.create` outputs, then send ONE `response.create`!
   */
  private async flushBatch(calls: ReturnType<LiveBatches["accept"]>): Promise<void> {
    this.executing++;
    try {
      for (const item of calls) {
        if (!this.ready || this.closing) return;
        let output: unknown;
        try {
          output = await invoke("live_execute_delegated_tool", {
            liveId:this.liveId,name:item.name,args:JSON.parse(item.arguments || "{}"),
          });
        } catch (err) {
          output = { ok:false,error:String(err) };
        }
        if (!this.ready || this.closing) return;
        this.sendDcJson({
          type: "response.item.create",
          event_id: this.nextEventId("tool_out"),
          item: {
            type: "function_call_output",
            call_id: item.call_id,
            output: JSON.stringify(output),
          },
        });
      }
      this.sendDcJson({
        type: "response.create",
        event_id: this.nextEventId("cont"),
      });
    } finally {
      this.executing--;
      if (this.ready && !this.closing && !this.isDelegating()) {
        await this.syncBackendState({ status: "listening" });
      }
    }
  }

  async stop(forZeroCostSleep = false): Promise<void> {
    if (this.closing) return;
    this.closing = true;
    this.stopFramePumpOnly();
    for (const track of this.micStream?.getTracks() ?? []) track.stop();
    const closing = this.syncBackendState({status:"closing"});
    try {
      await this.videoTransceiver?.sender.replaceTrack(null);
    } catch {}

    if (this.dc && this.dc.readyState === "open") {
      const waitClosed = new Promise<void>((resolve) => {
        const timeout = window.setTimeout(resolve, 1100);
        this.closedResolver = () => {
          window.clearTimeout(timeout);
          resolve();
        };
      });
      this.sendDcJson({ type: "session.close" });
      await waitClosed;
    }

    this.forceCleanup();
    await closing;
    await this.syncBackendState({ status: "closed",closeConfirmed:this.closeConfirmed });
    if (forZeroCostSleep) {
      const snap = await invoke<LiveDuplexSnapshot>("live_enter_zero_cost_sleep",{liveId:this.liveId});
      this.onSnapshotCb?.(snap);
    }
  }

  sendSpeechEagerness(eagerness: SpeechEagerness): void {
    if (!this.ready || this.closing) return;
    this.sendDcJson({
      type: "session.update",
      event_id: this.nextEventId("eag"),
      session: {
        speech_eagerness: eagerness,
      },
    });
  }

  private flushRecentAcousticClip(): void {
    if (this.muted || !this.liveId) return;
    const wavB64 = this.recentRing.exportWavB64(0.6);
    if (wavB64) {
      void invoke("live_push_recent_voice_clip", {
        liveId: this.liveId,
        wavB64,
      }).catch(() => {});
    }
  }

  private attachMicLevelMeter(
    stream: MediaStream,
    onLevel?: (rms: number) => void,
  ): void {
    try {
      const ctx = new AudioContext();
      this.meterCtx = ctx;
      const src = ctx.createMediaStreamSource(stream);
      const inRate = ctx.sampleRate || 48000;
      void attachAudioWorkletOrFallback(ctx, src, 2048, (samples) => {
        if (!this.muted) {
          this.recentRing.push(samples, inRate);
        }
      }).then((detach) => {
        if (!this.meterCtx) {
          detach();
        } else {
          this.detachMicRing = detach;
        }
      });
      const analyser = ctx.createAnalyser();
      analyser.fftSize = 256;
      src.connect(analyser);
      const buf = new Float32Array(analyser.fftSize);
      this.meterTimer = window.setInterval(() => {
        if (this.muted) {
          onLevel?.(0);
          return;
        }
        analyser.getFloatTimeDomainData(buf);
        let sum = 0;
        for (let i = 0; i < buf.length; i++) sum += buf[i] * buf[i];
        const rms = Math.min(1, Math.sqrt(sum / buf.length) * 4.2);
        onLevel?.(rms);

        const now = Date.now();
        if (rms >= 0.085) {
          this.userVoiceHotTicks = Math.min(6, this.userVoiceHotTicks + 1);
          if (this.userVoiceHotTicks >= 2) {
            this.userVoiceHoldUntil = now + 950;
            if (!this.userVoiceReported && this.ready && !this.closing) {
              this.userVoiceReported = true;
              void this.syncBackendState({ userSpeaking: true });
            }
          }
        } else {
          this.userVoiceHotTicks = 0;
          if (
            this.userVoiceReported &&
            now > this.userVoiceHoldUntil &&
            this.ready &&
            !this.closing
          ) {
            this.userVoiceReported = false;
            this.flushRecentAcousticClip();
            void this.syncBackendState({ userSpeaking: false });
          }
        }
      }, 95);
    } catch {}
  }

  private stopFramePumpOnly(): void {
    if (this.frameTimer !== null) {
      window.clearInterval(this.frameTimer);
      this.frameTimer = null;
    }
    if (this.canvasTrack) {
      try {
        this.canvasTrack.stop();
      } catch {}
      this.canvasTrack = null;
    }
  }

  forceCleanup(): void {
    this.stopFramePumpOnly();
    this.ready = false;
    this.screenSharing = false;
    this.autoStandby = false;
    this.muted = false;
    this.lastSelectedText = "";
    this.lastContextLine = "";
    this.lastSpeaker = null;
    this.batches.clear();
    this.frameEpoch++;

    this.recentRing.clear();
    if (this.detachMicRing) {
      this.detachMicRing();
      this.detachMicRing = null;
    }
    if (this.meterTimer !== null) {
      window.clearInterval(this.meterTimer);
      this.meterTimer = null;
    }
    if (this.meterCtx) {
      this.meterCtx.close().catch(() => {});
      this.meterCtx = null;
    }
    if (this.micStream) {
      for (const t of this.micStream.getTracks()) t.stop();
      this.micStream = null;
    }
    if (this.dc) {
      try {
        this.dc.close();
      } catch {}
      this.dc = null;
    }
    if (this.pc) {
      try {
        this.pc.close();
      } catch {}
      this.pc = null;
    }
    if (this.audioEl) {
      this.audioEl.srcObject = null;
      this.audioEl = null;
    }
    this.videoTransceiver = null;
    this.canvas = null;
  }
}
