import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";

export interface HorizontalScrollStripProps {
  children: ReactNode;
  activeKey?: string | number;
  itemCount?: number;
  onOverflowChange?: (overflowing: boolean) => void;
  className?: string;
}

/**
 * Smooth horizontal scroll strip with hidden native scrollbar, damped wheel-to-horizontal
 * inertia, dynamic edge feather masks, and animated left/right glide chevrons.
 * Arrow buttons live outside `children` so child list/nav selectors remain untouched.
 */
export function HorizontalScrollStrip({
  children,
  activeKey,
  itemCount,
  onOverflowChange,
  className = "",
}: HorizontalScrollStripProps) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const targetRef = useRef<number | null>(null);
  const rafRef = useRef<number | null>(null);
  const [canLeft, setCanLeft] = useState(false);
  const [canRight, setCanRight] = useState(false);

  const measure = useCallback(() => {
    const el = viewportRef.current;
    if (!el) return;
    const maxScroll = Math.max(0, el.scrollWidth - el.clientWidth);
    const overflowing = maxScroll > 3;
    setCanLeft(overflowing && el.scrollLeft > 3);
    setCanRight(overflowing && el.scrollLeft < maxScroll - 3);
    onOverflowChange?.(overflowing);
  }, [onOverflowChange]);

  const stopAnimation = useCallback(() => {
    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    targetRef.current = null;
  }, []);

  const animateTo = useCallback(
    (nextTarget: number) => {
      const el = viewportRef.current;
      if (!el) return;
      const maxScroll = Math.max(0, el.scrollWidth - el.clientWidth);
      const clamped = Math.max(0, Math.min(maxScroll, nextTarget));
      if (
        typeof window !== "undefined" &&
        window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
      ) {
        stopAnimation();
        el.scrollLeft = clamped;
        measure();
        return;
      }
      targetRef.current = clamped;
      if (rafRef.current !== null) return;

      const step = () => {
        const node = viewportRef.current;
        const goal = targetRef.current;
        if (!node || goal === null) {
          rafRef.current = null;
          return;
        }
        const diff = goal - node.scrollLeft;
        if (Math.abs(diff) < 0.75) {
          node.scrollLeft = goal;
          targetRef.current = null;
          rafRef.current = null;
          measure();
          return;
        }
        node.scrollLeft += diff * 0.24;
        measure();
        rafRef.current = window.requestAnimationFrame(step);
      };
      rafRef.current = window.requestAnimationFrame(step);
    },
    [measure, stopAnimation],
  );

  const glideBy = useCallback(
    (direction: -1 | 1) => {
      const el = viewportRef.current;
      if (!el) return;
      const base = targetRef.current ?? el.scrollLeft;
      const span = Math.max(180, Math.round(el.clientWidth * 0.62));
      animateTo(base + direction * span);
    },
    [animateTo],
  );

  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;

    const onWheel = (event: WheelEvent) => {
      const maxScroll = el.scrollWidth - el.clientWidth;
      if (maxScroll <= 3) return;
      const rawDelta =
        Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      if (rawDelta === 0) return;
      const factor = event.deltaMode === 1 ? 28 : event.deltaMode === 2 ? el.clientWidth * 0.8 : 1;
      const delta = rawDelta * factor * 1.12;
      const base = targetRef.current ?? el.scrollLeft;
      event.preventDefault();
      animateTo(base + delta);
    };

    el.addEventListener("wheel", onWheel, { passive: false });
    let ro: ResizeObserver | undefined;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(() => measure());
      ro.observe(el);
      if (el.firstElementChild) ro.observe(el.firstElementChild);
    }
    measure();
    window.addEventListener("resize", measure);
    return () => {
      el.removeEventListener("wheel", onWheel);
      ro?.disconnect();
      window.removeEventListener("resize", measure);
      stopAnimation();
    };
  }, [animateTo, measure, stopAnimation, itemCount]);

  // Smoothly reveal the newly selected item whenever activeKey changes
  useEffect(() => {
    const el = viewportRef.current;
    if (!el || activeKey === undefined) return;
    const frame = window.requestAnimationFrame(() => {
      measure();
      const active = el.querySelector<HTMLElement>(
        '[aria-current="page"], .selected, .is-active',
      );
      if (!active) return;
      const vpRect = el.getBoundingClientRect();
      const actRect = active.getBoundingClientRect();
      const margin = 36;
      if (actRect.left < vpRect.left + margin) {
        animateTo(el.scrollLeft - (vpRect.left + margin - actRect.left));
      } else if (actRect.right > vpRect.right - margin) {
        animateTo(el.scrollLeft + (actRect.right - (vpRect.right - margin)));
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [activeKey, itemCount, animateTo, measure]);

  return (
    <div
      className={`lm-hstrip ${canLeft ? "has-left" : ""} ${canRight ? "has-right" : ""} ${className}`.trim()}
    >
      {canLeft && (
        <button
          type="button"
          className="lm-hstrip-arrow is-left aurora-sheath-hover"
          aria-label="向左滚动便签栏"
          title="向左平滑滚动"
          onClick={() => glideBy(-1)}
        >
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M10 3.5L5.5 8 10 12.5" />
          </svg>
        </button>
      )}
      <div ref={viewportRef} className="lm-hstrip-viewport" onScroll={measure}>
        {children}
      </div>
      {canRight && (
        <button
          type="button"
          className="lm-hstrip-arrow is-right aurora-sheath-hover"
          aria-label="向右滚动便签栏"
          title="向右平滑滚动"
          onClick={() => glideBy(1)}
        >
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M6 3.5L10.5 8 6 12.5" />
          </svg>
        </button>
      )}
    </div>
  );
}
