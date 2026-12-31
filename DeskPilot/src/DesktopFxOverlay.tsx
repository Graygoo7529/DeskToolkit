import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import MarkdownView from "./MarkdownView";
import type {
  ChalkboardSnapshot,
  DesktopFxEvent,
  SpotlightStep,
  SpotlightTone,
} from "./types";

interface ActiveGlide {
  from: [number, number];
  to: [number, number];
  startMs: number;
  durationMs: number;
  badge: string;
  willClick: boolean;
  isDrag: boolean;
}

interface ActiveRipple {
  point: [number, number];
  startMs: number;
  durationMs: number;
  color: string;
  double: boolean;
}

interface ActiveScroll {
  point: [number, number];
  deltaY: number;
  startMs: number;
  durationMs: number;
}

interface ActiveToast {
  label: string;
  startMs: number;
  durationMs: number;
}

interface ActiveSpotlightWalkthrough {
  steps: SpotlightStep[];
  startMs: number;
  holdUntilMs: number;
  maxEndMs: number;
  dismissAtMs: number | null;
  pinnedForGate: boolean;
}

interface PlacedRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface TonePalette {
  strokeRgb: string;
  band0Rgb: string;
  band1Rgb: string;
  accentRgb: string;
  glow: string;
  pillBorder: string;
  pillText: string;
}

const TONE_PALETTES: Record<SpotlightTone, TonePalette> = {
  info: {
    strokeRgb: "94, 234, 212",
    band0Rgb: "45, 212, 191",
    band1Rgb: "56, 189, 248",
    accentRgb: "129, 140, 248",
    glow: "rgba(45, 212, 191, 0.88)",
    pillBorder: "rgba(94, 234, 212, 0.72)",
    pillText: "#ecfeff",
  },
  warn: {
    strokeRgb: "252, 211, 77",
    band0Rgb: "245, 158, 11",
    band1Rgb: "251, 191, 36",
    accentRgb: "253, 224, 71",
    glow: "rgba(245, 158, 11, 0.88)",
    pillBorder: "rgba(251, 191, 36, 0.80)",
    pillText: "#fef3c7",
  },
  error: {
    strokeRgb: "253, 164, 175",
    band0Rgb: "244, 63, 94",
    band1Rgb: "251, 113, 133",
    accentRgb: "251, 146, 60",
    glow: "rgba(244, 63, 94, 0.88)",
    pillBorder: "rgba(251, 113, 133, 0.78)",
    pillText: "#ffe4e6",
  },
  ok: {
    strokeRgb: "110, 231, 183",
    band0Rgb: "16, 185, 129",
    band1Rgb: "52, 211, 153",
    accentRgb: "56, 189, 248",
    glow: "rgba(16, 185, 129, 0.86)",
    pillBorder: "rgba(52, 211, 153, 0.76)",
    pillText: "#d1fae5",
  },
};

function rectOverlapArea(a: PlacedRect, b: PlacedRect): number {
  const ox = Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x));
  const oy = Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));
  return ox * oy;
}

interface ActiveLensShutter {
  point: [number, number];
  startMs: number;
  durationMs: number;
}

/// Exact same Minimum-Jerk quintic (`10t^3 - 15t^4 + 6t^5`) + perpendicular Bezier arc
/// used by `desktop_host.rs` so the glowing aurora comet rides directly with the physical cursor!
function sampleMinimumJerkPoint(
  from: [number, number],
  to: [number, number],
  tauRaw: number,
): [number, number] {
  const tau = Math.max(0, Math.min(1, tauRaw));
  const du = to[0] - from[0];
  const dv = to[1] - from[1];
  const dist = Math.hypot(du, dv);
  const [nu, nv] = dist > 0.015 ? [-dv / dist, du / dist] : [0, 0];
  const arcAmp = Math.min(0.044, 0.036 * dist);
  const s = tau * tau * tau * (10 + tau * (-15 + 6 * tau));
  const bell = 4 * s * (1 - s);
  return [
    Math.max(0, Math.min(1, from[0] + du * s + nu * arcAmp * bell)),
    Math.max(0, Math.min(1, from[1] + dv * s + nv * arcAmp * bell)),
  ];
}

export default function DesktopFxOverlay() {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [projectedBoard, setProjectedBoard] =
    useState<ChalkboardSnapshot | null>(null);

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";

    let glide: ActiveGlide | null = null;
    const ripples: ActiveRipple[] = [];
    const scrolls: ActiveScroll[] = [];
    let toast: ActiveToast | null = null;
    let spotlight: ActiveSpotlightWalkthrough | null = null;
    let shutter: ActiveLensShutter | null = null;
    let rafId = 0;

    function syncCanvasSize() {
      const cvs = canvasRef.current;
      if (!cvs) return;
      const dpr = window.devicePixelRatio || 1;
      const w = window.innerWidth;
      const h = window.innerHeight;
      if (cvs.width !== Math.round(w * dpr) || cvs.height !== Math.round(h * dpr)) {
        cvs.width = Math.round(w * dpr);
        cvs.height = Math.round(h * dpr);
      }
    }

    function ensureLoop() {
      if (rafId !== 0) return;
      rafId = requestAnimationFrame(renderFrame);
    }

    function renderFrame(now: number) {
      rafId = 0;
      const cvs = canvasRef.current;
      if (!cvs) return;
      syncCanvasSize();
      const ctx = cvs.getContext("2d");
      if (!ctx) return;

      const dpr = window.devicePixelRatio || 1;
      const W = cvs.width / dpr;
      const H = cvs.height / dpr;

      ctx.save();
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, W, H);

      let keepRunning = false;

      // 1. Aurora Comet Glide / Drag Trail + Predictive Target Bullseye
      if (glide) {
        const elapsed = now - glide.startMs;
        const tailHoldMs = 340;
        if (elapsed <= glide.durationMs + tailHoldMs) {
          keepRunning = true;
          const headT = Math.min(1, elapsed / Math.max(1, glide.durationMs));
          const tailFade =
            elapsed <= glide.durationMs
              ? 1
              : Math.max(0, 1 - (elapsed - glide.durationMs) / tailHoldMs);

          const tx = glide.to[0] * W;
          const ty = glide.to[1] * H;

          // Target predictive breathing ring
          if (glide.willClick || glide.isDrag) {
            ctx.save();
            const pulse = 1 + 0.14 * Math.sin(now * 0.014);
            ctx.strokeStyle = `rgba(129, 140, 248, ${0.65 * tailFade})`;
            ctx.lineWidth = 1.8;
            ctx.beginPath();
            ctx.arc(tx, ty, 13 * pulse, 0, Math.PI * 2);
            ctx.stroke();

            ctx.fillStyle = `rgba(56, 189, 248, ${0.22 * tailFade})`;
            ctx.beginPath();
            ctx.arc(tx, ty, 4.5, 0, Math.PI * 2);
            ctx.fill();
            ctx.restore();
          }

          // Multi-segment tapered aurora comet wake
          const segments = 26;
          const spanT = 0.42;
          const tStart = Math.max(0, headT - spanT * tailFade);

          for (let i = 0; i < segments; i++) {
            const a0 = tStart + ((headT - tStart) * i) / segments;
            const a1 = tStart + ((headT - tStart) * (i + 1)) / segments;
            if (a1 <= a0) continue;
            const p0 = sampleMinimumJerkPoint(glide.from, glide.to, a0);
            const p1 = sampleMinimumJerkPoint(glide.from, glide.to, a1);
            const frac = (i + 1) / segments;

            ctx.save();
            ctx.lineCap = "round";
            ctx.lineWidth = 1.5 + frac * 6.5;
            const r = Math.round(129 + (56 - 129) * frac);
            const g = Math.round(140 + (189 - 140) * frac);
            const b = Math.round(248 + (248 - 248) * frac);
            ctx.strokeStyle = `rgba(${r}, ${g}, ${b}, ${0.78 * frac * frac * tailFade})`;
            ctx.shadowColor = "rgba(129, 140, 248, 0.7)";
            ctx.shadowBlur = 12 * frac;
            ctx.beginPath();
            ctx.moveTo(p0[0] * W, p0[1] * H);
            ctx.lineTo(p1[0] * W, p1[1] * H);
            ctx.stroke();
            ctx.restore();
          }

          // Luminous Comet Core Orb + Floating Action Pill near cursor
          const headPt = sampleMinimumJerkPoint(glide.from, glide.to, headT);
          const hx = headPt[0] * W;
          const hy = headPt[1] * H;

          ctx.save();
          const grad = ctx.createRadialGradient(hx, hy, 1, hx, hy, 14);
          grad.addColorStop(0, `rgba(255, 255, 255, ${0.95 * tailFade})`);
          grad.addColorStop(0.35, `rgba(56, 189, 248, ${0.82 * tailFade})`);
          grad.addColorStop(0.7, `rgba(167, 139, 250, ${0.38 * tailFade})`);
          grad.addColorStop(1, "rgba(129, 140, 248, 0)");
          ctx.fillStyle = grad;
          ctx.beginPath();
          ctx.arc(hx, hy, 14, 0, Math.PI * 2);
          ctx.fill();
          ctx.restore();

          if (glide.badge && tailFade > 0.12) {
            drawFloatingBadge(ctx, hx + 18, hy + 18, W, H, glide.badge, tailFade);
          }
        } else {
          glide = null;
        }
      }

      // 2. Dual-Ring Landing Shockwave Ripples
      for (let i = ripples.length - 1; i >= 0; i--) {
        const rp = ripples[i];
        const elapsed = now - rp.startMs;
        if (elapsed > rp.durationMs) {
          ripples.splice(i, 1);
          continue;
        }
        keepRunning = true;
        const t = elapsed / rp.durationMs;
        const ease = 1 - Math.pow(1 - t, 3);
        const alpha = Math.max(0, 1 - t);
        const rx = rp.point[0] * W;
        const ry = rp.point[1] * H;

        ctx.save();
        ctx.strokeStyle = rp.color.replace("{a}", (0.88 * alpha).toFixed(3));
        ctx.lineWidth = 2.4 * (1 - 0.5 * t);
        ctx.shadowColor = "rgba(56, 189, 248, 0.7)";
        ctx.shadowBlur = 12;
        ctx.beginPath();
        ctx.arc(rx, ry, 6 + ease * 32, 0, Math.PI * 2);
        ctx.stroke();

        // Inner secondary ring
        if (t > 0.12) {
          const t2 = (t - 0.12) / 0.88;
          const e2 = 1 - Math.pow(1 - t2, 3);
          ctx.strokeStyle = `rgba(167, 139, 250, ${(0.72 * (1 - t2)).toFixed(3)})`;
          ctx.lineWidth = 1.6;
          ctx.beginPath();
          ctx.arc(rx, ry, 4 + e2 * (rp.double ? 44 : 21), 0, Math.PI * 2);
          ctx.stroke();
        }
        ctx.restore();
      }

      // 3. Directional Scroll Wave Indicators
      for (let i = scrolls.length - 1; i >= 0; i--) {
        const sc = scrolls[i];
        const elapsed = now - sc.startMs;
        if (elapsed > sc.durationMs) {
          scrolls.splice(i, 1);
          continue;
        }
        keepRunning = true;
        const t = elapsed / sc.durationMs;
        const alpha = Math.sin(Math.PI * t) * 0.85;
        const sx = sc.point[0] * W;
        const sy = sc.point[1] * H + (sc.deltaY >= 0 ? 1 : -1) * (t * 26 - 13);

        ctx.save();
        ctx.strokeStyle = `rgba(56, 189, 248, ${alpha.toFixed(3)})`;
        ctx.lineWidth = 2.2;
        ctx.lineCap = "round";
        const dir = sc.deltaY >= 0 ? 1 : -1;
        for (const offset of [-8, 2]) {
          ctx.beginPath();
          ctx.moveTo(sx - 9, sy + offset - dir * 5);
          ctx.lineTo(sx, sy + offset + dir * 4);
          ctx.lineTo(sx + 9, sy + offset - dir * 5);
          ctx.stroke();
        }
        ctx.restore();
      }

      // 4. Keyboard / Shortcut Toast Pill (Top-Center subtle HUD)
      if (toast) {
        const elapsed = now - toast.startMs;
        if (elapsed <= toast.durationMs) {
          keepRunning = true;
          const fadeIn = Math.min(1, elapsed / 110);
          const fadeOut = Math.min(1, (toast.durationMs - elapsed) / 220);
          const alpha = Math.max(0, Math.min(fadeIn, fadeOut));
          drawCenteredKeyToast(ctx, W, toast.label, alpha);
        } else {
          toast = null;
        }
      }

      // 5. Non-Clicking Fine-Grained Aurora Spotlight Guidance ("指给我看，别替我点" · ①..⑧ + 4 Tones + Anti-Occlusion)
      if (spotlight && spotlight.steps.length > 0) {
        const elapsed = now - spotlight.startMs;
        const effectiveEndMs =
          spotlight.dismissAtMs !== null
            ? spotlight.dismissAtMs + 220
            : Math.min(spotlight.maxEndMs, spotlight.holdUntilMs);
        if (now <= effectiveEndMs) {
          keepRunning = true;
          const fadeIn = Math.min(1, elapsed / 180);
          const fadeOut =
            spotlight.dismissAtMs !== null
              ? Math.max(0, 1 - (now - spotlight.dismissAtMs) / 220)
              : Math.min(1, (effectiveEndMs - now) / 450);
          const baseAlpha = Math.max(0, Math.min(fadeIn, fadeOut));
          const pulse = 1 + 0.12 * Math.sin(elapsed * 0.008);
          const circled = ["①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧"];

          // Compute per-step staggered reveal timing (`240ms/step` for newly revealed steps; 0ms delay for `pre_revealed`)
          let newSeq = 0;
          const stepLocalElapsed: number[] = spotlight.steps.map((s) => {
            if (s.pre_revealed) return elapsed + 2400;
            const delay = newSeq * 240;
            newSeq += 1;
            return elapsed - delay;
          });

          // Helper to compute visual center of any annotation shape (`ring` | `underline` | `box`)
          const stepAnchor = (s: SpotlightStep): [number, number] => {
            if (s.end_point && (s.style === "underline" || s.style === "box")) {
              return [
                ((s.point[0] + s.end_point[0]) * 0.5) * W,
                ((s.point[1] + s.end_point[1]) * 0.5) * H,
              ];
            }
            return [s.point[0] * W, s.point[1] * H];
          };

          // Pre-register thin annotation shape footprints so callout pills avoid covering sibling underlined text!
          const occupiedRects: PlacedRect[] = [];
          spotlight.steps.forEach((st, idx) => {
            if (stepLocalElapsed[idx] < 0) return;
            const stStyle = st.style || "ring";
            if (stStyle === "underline") {
              const rx0 = st.point[0] * W;
              const rx1 = (st.end_point ? st.end_point[0] : Math.min(0.95, st.point[0] + 0.22)) * W;
              const yB = st.point[1] * H;
              occupiedRects.push({
                x: Math.min(rx0, rx1) - 4,
                y: yB - 18,
                w: Math.max(40, Math.abs(rx1 - rx0) + 8),
                h: 22,
              });
            } else if (stStyle === "box") {
              const rx0 = st.point[0] * W;
              const ry0 = st.point[1] * H;
              const rx1 = (st.end_point ? st.end_point[0] : Math.min(0.95, st.point[0] + 0.24)) * W;
              const ry1 = (st.end_point ? st.end_point[1] : Math.min(0.93, st.point[1] + 0.12)) * H;
              occupiedRects.push({
                x: Math.min(rx0, rx1),
                y: Math.min(ry0, ry1),
                w: Math.abs(rx1 - rx0),
                h: Math.abs(ry1 - ry0),
              });
            } else {
              occupiedRects.push({
                x: st.point[0] * W - 22,
                y: st.point[1] * H - 22,
                w: 44,
                h: 44,
              });
            }
          });

          // Flowing dashed guide curves connecting revealed steps `① ⇢ ② ⇢ ③ ...`
          if (spotlight.steps.length >= 2) {
            for (let i = 0; i < spotlight.steps.length - 1; i++) {
              if (stepLocalElapsed[i + 1] <= 40) continue;
              const linkReveal = Math.min(1, (stepLocalElapsed[i + 1] - 40) / 260);
              const [x0, y0] = stepAnchor(spotlight.steps[i]);
              const [x1, y1] = stepAnchor(spotlight.steps[i + 1]);
              const mx = (x0 + x1) * 0.5 - (y1 - y0) * 0.11;
              const my = (y0 + y1) * 0.5 + (x1 - x0) * 0.11;
              const pal = TONE_PALETTES[spotlight.steps[i + 1].tone || "info"] || TONE_PALETTES.info;
              ctx.save();
              ctx.setLineDash([8, 6]);
              ctx.lineDashOffset = -elapsed * 0.038;
              ctx.strokeStyle = `rgba(${pal.band1Rgb}, ${(0.66 * baseAlpha * linkReveal).toFixed(3)})`;
              ctx.lineWidth = 1.9;
              ctx.beginPath();
              ctx.moveTo(x0, y0);
              ctx.quadraticCurveTo(mx, my, x1, y1);
              ctx.stroke();
              ctx.restore();
            }
          }

          const nSteps = spotlight.steps.length;
          const focusPhase = nSteps >= 2 ? ((elapsed * 0.00068) % nSteps) : 0;

          spotlight.steps.forEach((st, idx) => {
            const locElapsed = stepLocalElapsed[idx];
            if (locElapsed < 0) return;

            const stepFade = Math.min(1, locElapsed / 220);
            const sweep = 1 - Math.pow(1 - Math.min(1, locElapsed / 360), 3);
            // Gentle travelling focus wave across `① -> ② -> ③...`
            let focusBoost = 1.0;
            if (nSteps >= 2) {
              const rawDist = Math.abs(focusPhase - idx);
              const circDist = Math.min(rawDist, nSteps - rawDist);
              const wave = Math.max(0, 1 - circDist / 1.15);
              focusBoost = 0.80 + 0.20 * wave;
            }
            const alpha = baseAlpha * stepFade * focusBoost;
            const toneKey: SpotlightTone = st.tone || "info";
            const pal = TONE_PALETTES[toneKey] || TONE_PALETTES.info;
            const style = st.style || "ring";
            const stepPrefix =
              spotlight!.steps.length > 1 || st.step_num
                ? `${circled[(st.step_num ? st.step_num - 1 : idx)] || `${idx + 1}.`} `
                : spotlight!.pinnedForGate
                  ? "⚠ "
                  : style === "underline"
                    ? "✎ "
                    : style === "box"
                      ? "▣ "
                      : "✦ ";
            const rawLbl = (st.label || "重点标注").replace(/^[✦✎▣⚠]\s*/, "");
            const lbl = `${stepPrefix}${rawLbl}`;

            if (style === "underline") {
              const rawX0 = st.point[0] * W;
              const rawY0 = st.point[1] * H;
              const rawX1 = (st.end_point ? st.end_point[0] : Math.min(0.95, st.point[0] + 0.22)) * W;
              const rawY1 = (st.end_point ? st.end_point[1] : st.point[1]) * H;
              const x0 = Math.max(14, Math.min(rawX0, rawX1));
              const x1 = Math.min(W - 14, Math.max(x0 + 42, Math.max(rawX0, rawX1)));
              const yBase = Math.max(22, Math.min(H - 16, (rawY0 + rawY1) * 0.5));
              const curX1 = x0 + (x1 - x0) * sweep;

              ctx.save();
              const hlGrad = ctx.createLinearGradient(x0, yBase - 18, curX1, yBase);
              hlGrad.addColorStop(0, `rgba(${pal.band0Rgb}, ${(0.22 * alpha).toFixed(3)})`);
              hlGrad.addColorStop(0.6, `rgba(${pal.band1Rgb}, ${(0.18 * alpha).toFixed(3)})`);
              hlGrad.addColorStop(1, `rgba(${pal.accentRgb}, ${(0.13 * alpha).toFixed(3)})`);
              ctx.fillStyle = hlGrad;
              ctx.beginPath();
              ctx.roundRect(x0 - 3, yBase - 17, Math.max(8, curX1 - x0 + 6), 18, 5);
              ctx.fill();

              ctx.strokeStyle = `rgba(${pal.strokeRgb}, ${(0.96 * alpha).toFixed(3)})`;
              ctx.lineWidth = 3.0;
              ctx.lineCap = "round";
              ctx.shadowColor = pal.glow;
              ctx.shadowBlur = 13;
              ctx.beginPath();
              ctx.moveTo(x0, yBase + 1.5);
              const midX = (x0 + curX1) * 0.5;
              ctx.quadraticCurveTo(
                midX,
                yBase + 1.5 + Math.sin(elapsed * 0.007 + idx) * 1.3,
                curX1,
                yBase + 1.5,
              );
              ctx.stroke();

              ctx.fillStyle = `rgba(240, 249, 255, ${(0.95 * alpha).toFixed(3)})`;
              ctx.beginPath();
              ctx.arc(curX1, yBase + 1.5, 3.2 * pulse, 0, Math.PI * 2);
              ctx.fill();
              ctx.restore();

              const prefY = yBase > 64 ? yBase - 46 : yBase + 11;
              drawSmartCalloutBadge(
                ctx,
                (x0 + x1) * 0.5,
                prefY,
                (x0 + x1) * 0.5,
                yBase - 6,
                x0,
                x1,
                W,
                H,
                lbl,
                alpha,
                pal,
                occupiedRects,
              );
            } else if (style === "box") {
              const rx0 = st.point[0] * W;
              const ry0 = st.point[1] * H;
              const rx1 = (st.end_point ? st.end_point[0] : Math.min(0.95, st.point[0] + 0.24)) * W;
              const ry1 = (st.end_point ? st.end_point[1] : Math.min(0.93, st.point[1] + 0.12)) * H;
              const bx = Math.max(10, Math.min(rx0, rx1) - 6);
              const by = Math.max(10, Math.min(ry0, ry1) - 5);
              const bw = Math.min(W - bx - 10, Math.max(56, Math.abs(rx1 - rx0) + 12));
              const bh = Math.min(H - by - 10, Math.max(30, Math.abs(ry1 - ry0) + 10));

              ctx.save();
              ctx.fillStyle = `rgba(${pal.band1Rgb}, ${(0.085 * alpha).toFixed(3)})`;
              ctx.strokeStyle = `rgba(${pal.strokeRgb}, ${(0.88 * alpha).toFixed(3)})`;
              ctx.lineWidth = 2.0;
              ctx.shadowColor = pal.glow;
              ctx.shadowBlur = 14;
              ctx.beginPath();
              ctx.roundRect(bx, by, bw, bh, 9);
              ctx.fill();
              ctx.stroke();

              ctx.shadowBlur = 0;
              ctx.setLineDash([7, 5]);
              ctx.lineDashOffset = -elapsed * 0.03;
              ctx.strokeStyle = `rgba(${pal.accentRgb}, ${(0.60 * alpha).toFixed(3)})`;
              ctx.lineWidth = 1.2;
              ctx.beginPath();
              ctx.roundRect(bx + 2, by + 2, Math.max(8, bw - 4), Math.max(8, bh - 4), 7);
              ctx.stroke();
              ctx.restore();

              const badgeY = by > 42 ? by - 31 : by + bh + 7;
              drawSmartCalloutBadge(
                ctx,
                bx + Math.min(bw * 0.5, 90),
                badgeY,
                bx + Math.min(36, bw * 0.35),
                by > 42 ? by : by + bh,
                bx,
                bx + bw,
                W,
                H,
                lbl,
                alpha,
                pal,
                occupiedRects,
              );
            } else {
              const tx = st.point[0] * W;
              const ty = st.point[1] * H;
              ctx.save();
              const grad = ctx.createRadialGradient(tx, ty, 4, tx, ty, 54 * pulse);
              grad.addColorStop(0, `rgba(${pal.band0Rgb}, ${(0.30 * alpha).toFixed(3)})`);
              grad.addColorStop(0.55, `rgba(${pal.band1Rgb}, ${(0.14 * alpha).toFixed(3)})`);
              grad.addColorStop(1, `rgba(${pal.band1Rgb}, 0)`);
              ctx.fillStyle = grad;
              ctx.beginPath();
              ctx.arc(tx, ty, 56 * pulse, 0, Math.PI * 2);
              ctx.fill();

              ctx.strokeStyle = `rgba(${pal.strokeRgb}, ${(0.95 * alpha).toFixed(3)})`;
              ctx.lineWidth = 2.4;
              ctx.shadowColor = pal.glow;
              ctx.shadowBlur = 15;
              ctx.beginPath();
              ctx.arc(tx, ty, 19 * pulse, 0, Math.PI * 2);
              ctx.stroke();

              ctx.save();
              ctx.translate(tx, ty);
              ctx.rotate(elapsed * 0.0016 + idx * 0.7);
              ctx.setLineDash([7, 5]);
              ctx.strokeStyle = `rgba(${pal.band1Rgb}, ${(0.82 * alpha).toFixed(3)})`;
              ctx.lineWidth = 1.7;
              ctx.beginPath();
              ctx.arc(0, 0, 31 * pulse, 0, Math.PI * 2);
              ctx.stroke();
              ctx.restore();
              ctx.restore();

              const by = ty > 76 ? ty - 64 : ty + 38;
              drawSmartCalloutBadge(
                ctx,
                tx,
                by,
                tx,
                ty > 76 ? ty - 20 : ty + 20,
                tx - 26,
                tx + 26,
                W,
                H,
                lbl,
                alpha,
                pal,
                occupiedRects,
              );
            }
          });
        } else {
          spotlight = null;
        }
      }

      // 5. 1:1 Micro-Lens Viewfinder Shutter Feedback (`LensShutter`)
      if (shutter) {
        const elapsed = now - shutter.startMs;
        if (elapsed <= shutter.durationMs) {
          keepRunning = true;
          const t = Math.min(1, elapsed / Math.max(1, shutter.durationMs));
          const snap = 1 - Math.pow(1 - Math.min(1, elapsed / 240), 3);
          const fade = t < 0.58 ? 1 : Math.max(0, 1 - (t - 0.58) / 0.42);
          const cx = shutter.point[0] * W;
          const cy = shutter.point[1] * H;
          const hw = 44 - 14 * snap;
          const hh = 30 - 9 * snap;
          const arm = 10;

          ctx.save();
          ctx.strokeStyle = `rgba(56, 189, 248, ${(0.95 * fade).toFixed(3)})`;
          ctx.lineWidth = 2.2;
          ctx.shadowColor = "rgba(56, 189, 248, 0.85)";
          ctx.shadowBlur = 11;
          for (const [sx, sy] of [
            [-1, -1],
            [1, -1],
            [-1, 1],
            [1, 1],
          ] as const) {
            const x = cx + sx * hw;
            const y = cy + sy * hh;
            ctx.beginPath();
            ctx.moveTo(x - sx * arm, y);
            ctx.lineTo(x, y);
            ctx.lineTo(x, y - sy * arm);
            ctx.stroke();
          }
          ctx.restore();

          const by = cy > 62 ? cy - hh - 30 : cy + hh + 8;
          drawFloatingBadge(ctx, cx - 50, by, W, H, "🔍 1:1 微距取景", fade);
        } else {
          shutter = null;
        }
      }

      ctx.restore();

      if (keepRunning) {
        rafId = requestAnimationFrame(renderFrame);
      }
    }

    function drawFloatingBadge(
      ctx: CanvasRenderingContext2D,
      x: number,
      y: number,
      W: number,
      H: number,
      text: string,
      alpha: number,
    ) {
      ctx.save();
      ctx.font = '500 12px "Segoe UI", "PingFang SC", system-ui, sans-serif';
      const label = text.length > 32 ? `${text.slice(0, 31)}…` : text;
      const metrics = ctx.measureText(label);
      const pw = metrics.width + 20;
      const ph = 25;
      const bx = Math.min(W - pw - 12, Math.max(12, x));
      const by = Math.min(H - ph - 16, Math.max(12, y));

      ctx.globalAlpha = alpha * 0.94;
      ctx.fillStyle = "rgba(10, 12, 18, 0.88)";
      ctx.strokeStyle = "rgba(129, 140, 248, 0.52)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.roundRect(bx, by, pw, ph, 8);
      ctx.fill();
      ctx.stroke();

      ctx.fillStyle = "#eef2ff";
      ctx.textBaseline = "middle";
      ctx.fillText(label, bx + 10, by + ph / 2 + 0.5);
      ctx.restore();
    }

    function drawSmartCalloutBadge(
      ctx: CanvasRenderingContext2D,
      prefCenterX: number,
      prefTopY: number,
      anchorX: number,
      anchorY: number,
      shapeLeft: number,
      shapeRight: number,
      W: number,
      H: number,
      text: string,
      alpha: number,
      pal: TonePalette,
      occupied: PlacedRect[],
    ) {
      ctx.save();
      ctx.font = '600 12px "Segoe UI", "PingFang SC", system-ui, sans-serif';
      const label = text.length > 34 ? `${text.slice(0, 33)}…` : text;
      const pw = ctx.measureText(label).width + 22;
      const ph = 26;
      const clampX = (x: number) => Math.min(W - pw - 12, Math.max(12, x));
      const clampY = (y: number) => Math.min(H - ph - 14, Math.max(10, y));

      const candidates: Array<[number, number]> = [
        [clampX(prefCenterX - pw * 0.5), clampY(prefTopY)],
        [clampX(shapeRight + 12), clampY(anchorY - ph * 0.5)],
        [clampX(shapeLeft - pw - 12), clampY(anchorY - ph * 0.5)],
        [clampX(prefCenterX - pw * 0.5), clampY(anchorY + 18)],
        [clampX(prefCenterX - pw * 0.5), clampY(prefTopY - 30)],
        [clampX(prefCenterX - pw * 0.5), clampY(prefTopY + 32)],
      ];

      let best = { x: candidates[0][0], y: candidates[0][1], w: pw, h: ph };
      let bestOverlap = Infinity;
      for (const [cx, cy] of candidates) {
        const rect = { x: cx, y: cy, w: pw, h: ph };
        let overlap = 0;
        for (const occ of occupied) {
          overlap += rectOverlapArea(rect, occ);
        }
        if (overlap <= 1) {
          best = rect;
          bestOverlap = 0;
          break;
        }
        if (overlap < bestOverlap) {
          bestOverlap = overlap;
          best = rect;
        }
      }
      occupied.push({
        x: best.x - 3,
        y: best.y - 3,
        w: best.w + 6,
        h: best.h + 6,
      });

      // Draw crisp `1px` dashed leader line back to shape anchor whenever displaced to avoid occlusion!
      const nearX = Math.max(best.x, Math.min(best.x + best.w, anchorX));
      const nearY = Math.max(best.y, Math.min(best.y + best.h, anchorY));
      const dist = Math.hypot(nearX - anchorX, nearY - anchorY);
      if (dist > 20) {
        ctx.save();
        ctx.setLineDash([4, 3]);
        ctx.strokeStyle = `rgba(${pal.strokeRgb}, ${(0.56 * alpha).toFixed(3)})`;
        ctx.lineWidth = 1.1;
        ctx.beginPath();
        ctx.moveTo(nearX, nearY);
        ctx.lineTo(anchorX, anchorY);
        ctx.stroke();
        ctx.fillStyle = `rgba(${pal.strokeRgb}, ${(0.82 * alpha).toFixed(3)})`;
        ctx.beginPath();
        ctx.arc(anchorX, anchorY, 2.2, 0, Math.PI * 2);
        ctx.fill();
        ctx.restore();
      }

      ctx.globalAlpha = alpha * 0.96;
      ctx.fillStyle = "rgba(8, 13, 22, 0.93)";
      ctx.strokeStyle = pal.pillBorder;
      ctx.lineWidth = 1.25;
      ctx.beginPath();
      ctx.roundRect(best.x, best.y, best.w, best.h, 8);
      ctx.fill();
      ctx.stroke();

      ctx.fillStyle = pal.pillText;
      ctx.textBaseline = "middle";
      ctx.fillText(label, best.x + 11, best.y + best.h / 2 + 0.5);
      ctx.restore();
    }

    function drawCenteredKeyToast(
      ctx: CanvasRenderingContext2D,
      W: number,
      text: string,
      alpha: number,
    ) {
      ctx.save();
      ctx.font = '600 13px "Segoe UI", "PingFang SC", system-ui, sans-serif';
      const pw = ctx.measureText(text).width + 30;
      const ph = 32;
      const bx = (W - pw) / 2;
      const by = 46;

      ctx.globalAlpha = alpha;
      ctx.fillStyle = "rgba(10, 12, 18, 0.90)";
      ctx.strokeStyle = "rgba(56, 189, 248, 0.55)";
      ctx.lineWidth = 1.2;
      ctx.shadowColor = "rgba(129, 140, 248, 0.35)";
      ctx.shadowBlur = 18;
      ctx.beginPath();
      ctx.roundRect(bx, by, pw, ph, 10);
      ctx.fill();
      ctx.stroke();

      ctx.shadowBlur = 0;
      ctx.fillStyle = "#f1f5f9";
      ctx.textBaseline = "middle";
      ctx.fillText(text, bx + 15, by + ph / 2 + 0.5);
      ctx.restore();
    }

    let disposed = false;
    let unlisten: (() => void) | undefined;
    (async () => {
      const u = await listen<DesktopFxEvent>("cua://desktop-fx", (ev) => {
        if (disposed) return;
        const now = performance.now();
        const p = ev.payload;
        switch (p.kind) {
          case "glide":
            glide = {
              from: p.from,
              to: p.to,
              startMs: now,
              durationMs: Math.max(80, p.duration_ms),
              badge: p.badge,
              willClick: p.will_click,
              isDrag: false,
            };
            ensureLoop();
            break;
          case "drag":
            glide = {
              from: p.from,
              to: p.to,
              startMs: now,
              durationMs: Math.max(120, p.duration_ms),
              badge: p.badge,
              willClick: true,
              isDrag: true,
            };
            ensureLoop();
            break;
          case "ripple":
            ripples.push({
              point: p.point,
              startMs: now,
              durationMs: p.double ? 620 : 480,
              color:
                p.button === "right"
                  ? "rgba(167, 139, 250, {a})"
                  : "rgba(56, 189, 248, {a})",
              double: p.double,
            });
            ensureLoop();
            break;
          case "scroll":
            scrolls.push({
              point: p.point,
              deltaY: p.delta_y,
              startMs: now,
              durationMs: 520,
            });
            ensureLoop();
            break;
          case "key_toast":
            toast = {
              label: p.label,
              startMs: now,
              durationMs: 1150,
            };
            ensureLoop();
            break;
          case "spotlight": {
            const dur = Math.max(1500, p.duration_ms);
            spotlight = {
              steps: [{ point: p.point, label: p.label }],
              startMs: now,
              holdUntilMs: now + dur,
              maxEndMs: now + Math.max(dur, 45000),
              dismissAtMs: null,
              pinnedForGate: false,
            };
            ensureLoop();
            break;
          }
          case "spotlight_steps": {
            const pinned = Boolean(p.pinned_for_gate);
            const dur = Math.max(1500, p.duration_ms);
            spotlight = {
              steps: p.steps,
              startMs: now,
              holdUntilMs: now + dur,
              maxEndMs: now + (pinned ? 180000 : Math.max(dur, 45000)),
              dismissAtMs: null,
              pinnedForGate: pinned,
            };
            ensureLoop();
            break;
          }
          case "spotlight_hold":
            if (spotlight && spotlight.dismissAtMs === null) {
              spotlight.holdUntilMs = Math.min(
                spotlight.maxEndMs,
                Math.max(spotlight.holdUntilMs, now + Math.max(1500, p.hold_ms)),
              );
              ensureLoop();
            }
            break;
          case "spotlight_dismiss":
            if (spotlight && spotlight.dismissAtMs === null) {
              spotlight.dismissAtMs = now;
              ensureLoop();
            }
            break;
          case "lens_shutter":
            shutter = {
              point: p.point,
              startMs: now,
              durationMs: Math.max(380, p.duration_ms),
            };
            ensureLoop();
            break;
          case "chalkboard":
            setProjectedBoard(
              p.board && p.board.visible && p.board.pinned_to_screen
                ? p.board
                : null,
            );
            break;
          case "clear":
            glide = null;
            ripples.length = 0;
            scrolls.length = 0;
            toast = null;
            spotlight = null;
            shutter = null;
            ensureLoop();
            break;
        }
      });
      if (disposed) {
        u();
        return;
      }
      unlisten = u;
    })();

    window.addEventListener("resize", syncCanvasSize);
    return () => {
      disposed = true;
      window.removeEventListener("resize", syncCanvasSize);
      if (unlisten) unlisten();
      if (rafId !== 0) cancelAnimationFrame(rafId);
    };
  }, []);

  return (
    <>
      <canvas
        ref={canvasRef}
        style={{
          position: "fixed",
          inset: 0,
          width: "100vw",
          height: "100vh",
          pointerEvents: "none",
          background: "transparent",
        }}
      />
      {projectedBoard &&
        projectedBoard.visible &&
        projectedBoard.pinned_to_screen && (
          <aside
            className={`screen-chalkboard-hud anchor-${projectedBoard.screen_anchor || "top_left"}`}
          >
            <div className="screen-chalkboard-head">
              <span className="screen-chalkboard-title">
                ✦ {projectedBoard.title || "副驾板书"}
                <span className="screen-chalkboard-rev">
                  v{projectedBoard.revision}
                </span>
              </span>
              <span className="screen-chalkboard-hint">
                Esc 或领航舱一键擦除
              </span>
            </div>
            <div className="screen-chalkboard-body">
              {projectedBoard.items.map((item, idx) => (
                <div key={item.id} className="screen-chalkboard-step">
                  {item.heading && (
                    <div className="screen-chalkboard-step-head">
                      <span className="screen-chalkboard-idx">{idx + 1}</span>
                      <span>{item.heading}</span>
                    </div>
                  )}
                  <MarkdownView content={item.markdown} />
                </div>
              ))}
            </div>
          </aside>
        )}
    </>
  );
}
