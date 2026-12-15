import { useEffect, useState } from "react";

/**
 * Lightweight GPU-composited Nebula & Starlight Launch Splash (~860ms).
 * Once `ready` becomes true, the veil switches to `pointer-events: none` immediately
 * so it never delays user clicks or automated tests while smoothly dissolving into
 * the live Deep-Space Starfield canvas.
 */
export default function NebulaSplash({
  ready,
  enabled,
}: {
  ready: boolean;
  enabled: boolean;
}) {
  const [phase, setPhase] = useState<"bloom" | "dissolve" | "done">(() => {
    if (!enabled) return "done";
    if (
      typeof window !== "undefined" &&
      (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ||
        document.documentElement.dataset.backdropMotion === "off")
    ) {
      return "done";
    }
    return "bloom";
  });
  const [minElapsed, setMinElapsed] = useState(false);

  useEffect(() => {
    if (phase === "done") return;
    const timer = window.setTimeout(() => setMinElapsed(true), 560);
    return () => window.clearTimeout(timer);
  }, [phase]);

  useEffect(() => {
    if (phase !== "bloom" || !ready) return;
    const skipOnInteract = () => setPhase("dissolve");
    window.addEventListener("pointerdown", skipOnInteract, { once: true, passive: true });
    window.addEventListener("keydown", skipOnInteract, { once: true, passive: true });
    return () => {
      window.removeEventListener("pointerdown", skipOnInteract);
      window.removeEventListener("keydown", skipOnInteract);
    };
  }, [phase, ready]);

  useEffect(() => {
    if (phase === "bloom" && ready && minElapsed) {
      setPhase("dissolve");
    }
  }, [phase, ready, minElapsed]);

  useEffect(() => {
    if (phase !== "dissolve") return;
    const timer = window.setTimeout(() => setPhase("done"), 300);
    return () => window.clearTimeout(timer);
  }, [phase]);

  if (phase === "done") return null;

  return (
    <div
      aria-hidden="true"
      data-testid="nebula-launch-splash"
      data-phase={phase}
      data-ready={ready ? "true" : "false"}
      className={`nebula-splash ${phase === "dissolve" ? "is-dissolving" : ""}`}
      onClick={() => ready && setPhase("dissolve")}
    >
      <div className="nebula-splash-cloud is-indigo" />
      <div className="nebula-splash-cloud is-sky" />

      <div className="nebula-splash-core">
        <div className="nebula-orbit is-outer">
          <span className="nebula-star-glint is-a" />
          <span className="nebula-star-glint is-b" />
        </div>
        <div className="nebula-orbit is-inner">
          <span className="nebula-star-glint is-c" />
        </div>
        <div className="nebula-emblem">
          <img src="/app-icon.svg" width="46" height="46" alt="" />
        </div>
      </div>

      <div className="nebula-splash-wordmark">
        <strong className="nebula-shine-title">DESKTODO</strong>
        <span>随手记 · 慢慢做</span>
      </div>
    </div>
  );
}
