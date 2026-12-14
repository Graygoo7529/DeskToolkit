import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";

export function moveItem(ids: string[], from: string, to: string): string[] {
  const a = ids.indexOf(from);
  const b = ids.indexOf(to);
  if (a < 0 || b < 0 || a === b) return ids;
  const next = [...ids];
  next.splice(a, 1);
  next.splice(b, 0, from);
  return next;
}

export type SortableLayout = "vertical" | "horizontal" | "grid";

interface SlotRect {
  left: number;
  top: number;
  width: number;
  height: number;
  cx: number;
  cy: number;
}

interface ActiveDrag {
  id: string;
  startX: number;
  startY: number;
  dx: number;
  dy: number;
  started: boolean;
  originOrder: string[];
  workingOrder: string[];
  slots: SlotRect[];
}

function findScrollParent(el: HTMLElement | null): HTMLElement | null {
  let current = el?.parentElement ?? null;
  while (current) {
    const style = window.getComputedStyle(current);
    if (/(auto|scroll)/.test(style.overflowY + style.overflowX)) {
      return current;
    }
    current = current.parentElement;
  }
  return null;
}

/**
 * Natural, continuous Pointer-Events + Live-Displacement FLIP sortable container.
 *
 * - Blocks ugly native OS HTML5 bitmap ghosts (`onDragStart -> preventDefault`)
 *   so Tauri native file drop (`dragDropEnabled: true`) works without conflict.
 * - Siblings glide out of the way in real time (`translate3d`) while dragging.
 * - Seamless zero-flicker FLIP settle animation on release and keyboard `Alt+Arrow` reorder.
 */
export function PointerSortable<T>({
  items,
  getKey,
  label,
  className = "",
  layout = "vertical",
  disabled = false,
  handleOnly = false,
  onReorder,
  render,
}: {
  items: T[];
  getKey?: (item: T) => string;
  label?: (item: T) => string;
  className?: string;
  layout?: SortableLayout;
  disabled?: boolean;
  handleOnly?: boolean;
  onReorder: (ids: string[]) => void;
  render: (item: T, state: { dragging: boolean }) => ReactNode;
}) {
  const resolveKey = useCallback(
    (item: T): string => {
      if (getKey) return getKey(item);
      const record = item as Record<string, unknown>;
      if (typeof record.id === "string") return record.id;
      if (typeof record.name === "string") return record.name;
      return String(record);
    },
    [getKey],
  );

  const resolveLabel = useCallback(
    (item: T): string => (label ? label(item) : resolveKey(item)),
    [label, resolveKey],
  );

  const containerRef = useRef<HTMLDivElement>(null);
  const nodes = useRef(new Map<string, HTMLDivElement>());
  const lastVisualRects = useRef(new Map<string, { left: number; top: number }>());
  const prevOrder = useRef<string[]>([]);
  const suppressClickUntil = useRef(0);
  const dragRef = useRef<ActiveDrag | null>(null);
  const itemsRef = useRef(items);
  itemsRef.current = items;
  const onReorderRef = useRef(onReorder);
  onReorderRef.current = onReorder;

  const [dragVisual, setDragVisual] = useState<{
    id: string;
    dx: number;
    dy: number;
    workingOrder: string[];
    originOrder: string[];
    slots: SlotRect[];
  } | null>(null);

  // FLIP settle animation after `items` order commits (keyboard Alt+Arrow OR pointer release)
  useLayoutEffect(() => {
    const order = items.map(resolveKey);
    const prev = prevOrder.current;
    const reordered =
      order.length === prev.length &&
      order.every((id) => prev.includes(id)) &&
      order.some((id, idx) => prev[idx] !== id);

    const reduced =
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    const currentRects = new Map<string, { left: number; top: number }>();
    nodes.current.forEach((node, id) => {
      if (!node.getClientRects().length) return;
      const rect = node.getBoundingClientRect();
      const prevRect = lastVisualRects.current.get(id);
      if (reordered && prevRect && !reduced) {
        const deltaX = prevRect.left - rect.left;
        const deltaY = prevRect.top - rect.top;
        if (Math.abs(deltaX) > 0.5 || Math.abs(deltaY) > 0.5) {
          node.animate(
            [
              { transform: `translate3d(${deltaX}px, ${deltaY}px, 0)` },
              { transform: "translate3d(0, 0, 0)" },
            ],
            { duration: 190, easing: "cubic-bezier(0.22, 1, 0.36, 1)" },
          );
        }
      }
      currentRects.set(id, { left: rect.left, top: rect.top });
    });

    if (currentRects.size) {
      lastVisualRects.current = currentRects;
    }
    prevOrder.current = order;
  }, [items, resolveKey]);

  const measureSlots = useCallback((order: string[]): SlotRect[] => {
    return order.map((id) => {
      const el = nodes.current.get(id);
      const r = el?.getBoundingClientRect();
      if (!r) return { left: 0, top: 0, width: 0, height: 0, cx: 0, cy: 0 };
      return {
        left: r.left,
        top: r.top,
        width: r.width,
        height: r.height,
        cx: r.left + r.width / 2,
        cy: r.top + r.height / 2,
      };
    });
  }, []);

  const computeNearestSlot = useCallback(
    (
      slots: SlotRect[],
      draggedOriginIdx: number,
      dx: number,
      dy: number,
      clientX: number,
      clientY: number,
    ): number => {
      const origin = slots[draggedOriginIdx];
      if (!origin) return draggedOriginIdx;

      // 1. Direct pointer hit inside a static slot (12% edge hysteresis prevents boundary jitter)
      for (let i = 0; i < slots.length; i++) {
        const s = slots[i];
        if (s.width <= 0 || s.height <= 0) continue;
        if (layout === "vertical") {
          const padY = s.height * 0.12;
          if (clientY >= s.top + padY && clientY <= s.top + s.height - padY) {
            return i;
          }
        } else if (layout === "horizontal") {
          const padX = s.width * 0.12;
          if (clientX >= s.left + padX && clientX <= s.left + s.width - padX) {
            return i;
          }
        } else {
          const padX = s.width * 0.1;
          const padY = s.height * 0.1;
          if (
            clientX >= s.left + padX &&
            clientX <= s.left + s.width - padX &&
            clientY >= s.top + padY &&
            clientY <= s.top + s.height - padY
          ) {
            return i;
          }
        }
      }

      // 2. Fallback when pointer is in gaps or outside container bounds: projected center
      const cx = origin.cx + dx;
      const cy = origin.cy + dy;

      if (layout === "vertical") {
        let target = draggedOriginIdx;
        for (let i = 0; i < slots.length; i++) {
          if (i < draggedOriginIdx && cy < slots[i].cy) {
            return i;
          }
          if (i > draggedOriginIdx && cy > slots[i].cy) {
            target = i;
          }
        }
        return target;
      }

      if (layout === "horizontal") {
        let target = draggedOriginIdx;
        for (let i = 0; i < slots.length; i++) {
          if (i < draggedOriginIdx && cx < slots[i].cx) {
            return i;
          }
          if (i > draggedOriginIdx && cx > slots[i].cx) {
            target = i;
          }
        }
        return target;
      }

      // 2D Grid: nearest slot center
      let bestIdx = draggedOriginIdx;
      let bestDist = Infinity;
      for (let i = 0; i < slots.length; i++) {
        const s = slots[i];
        const dist = (cx - s.cx) ** 2 + (cy - s.cy) ** 2;
        if (dist < bestDist) {
          bestDist = dist;
          bestIdx = i;
        }
      }
      return bestIdx;
    },
    [layout],
  );

  useEffect(() => {
    const onMove = (event: PointerEvent) => {
      const state = dragRef.current;
      if (!state) return;

      const rawDx = event.clientX - state.startX;
      const rawDy = event.clientY - state.startY;
      if (!state.started) {
        if (Math.hypot(rawDx, rawDy) < 4) return;
        state.started = true;
        state.slots = measureSlots(state.originOrder);
      }

      // Scroll container gently when dragging near edges
      const scroller = findScrollParent(containerRef.current);
      if (scroller) {
        const rect = scroller.getBoundingClientRect();
        const edge = 34;
        let scrollY = 0;
        let scrollX = 0;
        if (layout !== "horizontal") {
          if (event.clientY < rect.top + edge) scrollY = -7;
          else if (event.clientY > rect.bottom - edge) scrollY = 7;
        }
        if (layout !== "vertical") {
          if (event.clientX < rect.left + edge) scrollX = -7;
          else if (event.clientX > rect.right - edge) scrollX = 7;
        }
        if (scrollX !== 0 || scrollY !== 0) {
          const prevTop = scroller.scrollTop;
          const prevLeft = scroller.scrollLeft;
          scroller.scrollTop += scrollY;
          scroller.scrollLeft += scrollX;
          const actualDy = scroller.scrollTop - prevTop;
          const actualDx = scroller.scrollLeft - prevLeft;
          if (actualDx !== 0 || actualDy !== 0) {
            state.slots = state.slots.map((s) => ({
              ...s,
              left: s.left - actualDx,
              top: s.top - actualDy,
              cx: s.cx - actualDx,
              cy: s.cy - actualDy,
            }));
          }
        }
      }

      const dx = layout === "vertical" ? rawDx * 0.06 : rawDx;
      const dy = layout === "horizontal" ? rawDy * 0.06 : rawDy;
      state.dx = dx;
      state.dy = dy;

      const originIdx = state.originOrder.indexOf(state.id);
      const targetSlotIdx = computeNearestSlot(
        state.slots,
        originIdx,
        rawDx,
        rawDy,
        event.clientX,
        event.clientY,
      );
      const nextOrder = [...state.originOrder];
      nextOrder.splice(originIdx, 1);
      nextOrder.splice(targetSlotIdx, 0, state.id);
      state.workingOrder = nextOrder;

      setDragVisual({
        id: state.id,
        dx,
        dy,
        workingOrder: nextOrder,
        originOrder: state.originOrder,
        slots: state.slots,
      });
    };

    const finishDrag = (commitOrder: boolean) => {
      const state = dragRef.current;
      if (!state) return;
      dragRef.current = null;

      if (state.started) {
        suppressClickUntil.current = performance.now() + 220;
        // Snapshot exact visual positions right before clearing drag transform so
        // useLayoutEffect FLIP glides the released card straight from pointer to slot!
        const visualSnapshot = new Map<string, { left: number; top: number }>();
        nodes.current.forEach((node, id) => {
          if (!node.getClientRects().length) return;
          const r = node.getBoundingClientRect();
          visualSnapshot.set(id, { left: r.left, top: r.top });
        });
        lastVisualRects.current = visualSnapshot;
        setDragVisual(null);

        const changed = state.workingOrder.some(
          (id, idx) => state.originOrder[idx] !== id,
        );
        if (commitOrder && changed) {
          onReorderRef.current(state.workingOrder);
        }
      } else {
        setDragVisual(null);
      }
    };

    const onUp = () => finishDrag(true);
    const onCancel = () => finishDrag(false);
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && dragRef.current?.started) {
        event.preventDefault();
        finishDrag(false);
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [computeNearestSlot, layout, measureSlots]);

  const snapshotCurrentRects = () => {
    const snap = new Map<string, { left: number; top: number }>();
    nodes.current.forEach((node, id) => {
      if (!node.getClientRects().length) return;
      const r = node.getBoundingClientRect();
      snap.set(id, { left: r.left, top: r.top });
    });
    if (snap.size) lastVisualRects.current = snap;
  };

  return (
    <div ref={containerRef} className={`${className} sortable-list`.trim()}>
      {items.map((item, index) => {
        const id = resolveKey(item);
        const isDragging = dragVisual?.id === id;
        let itemStyle: CSSProperties | undefined;
        let displaced = false;

        if (dragVisual) {
          if (isDragging) {
            itemStyle = {
              transform: `translate3d(${dragVisual.dx}px, ${dragVisual.dy}px, 0) scale(1.016)`,
            };
          } else {
            const origIdx = dragVisual.originOrder.indexOf(id);
            const workIdx = dragVisual.workingOrder.indexOf(id);
            const origSlot = dragVisual.slots[origIdx];
            const targetSlot = dragVisual.slots[workIdx];
            displaced = true;
            if (origSlot && targetSlot && origIdx !== workIdx) {
              itemStyle = {
                transform: `translate3d(${targetSlot.left - origSlot.left}px, ${targetSlot.top - origSlot.top}px, 0)`,
              };
            } else {
              itemStyle = { transform: "translate3d(0, 0, 0)" };
            }
          }
        }

        return (
          <div
            key={id}
            ref={(node) => {
              if (node) nodes.current.set(id, node);
              else nodes.current.delete(id);
            }}
            style={itemStyle}
            className={`sortable-item${isDragging ? " dragging is-pointer-dragging" : ""}${displaced ? " is-pointer-displaced" : ""}`}
            role="group"
            aria-label={`排序 ${resolveLabel(item)}`}
            aria-grabbed={isDragging}
            aria-roledescription={disabled ? undefined : "可拖动项"}
            title={disabled ? undefined : "拖动排序，或按 Alt + 方向键调整"}
            tabIndex={disabled ? -1 : 0}
            draggable={!disabled}
            onPointerDown={(event) => {
              if (disabled || event.button !== 0) return;
              const target = event.target as HTMLElement;
              if (handleOnly && !target.closest("[data-drag-handle]")) return;
              if (!target.closest("[data-drag-handle]")) {
                const control = target.closest(
                  "button,input,textarea,select,summary,a,[data-no-drag]",
                );
                if (control && !control.hasAttribute("data-drag-surface")) {
                  return;
                }
              }
              const order = itemsRef.current.map(resolveKey);
              dragRef.current = {
                id,
                startX: event.clientX,
                startY: event.clientY,
                dx: 0,
                dy: 0,
                started: false,
                originOrder: order,
                workingOrder: order,
                slots: [],
              };
            }}
            onDragStart={(event) => {
              // Cancel native OS bitmap drag so pointer events drive live FLIP smoothly
              event.preventDefault();
            }}
            onClickCapture={(event) => {
              if (performance.now() < suppressClickUntil.current) {
                event.stopPropagation();
                event.preventDefault();
              }
            }}
            onKeyDown={(event) => {
              if (
                disabled ||
                !event.altKey ||
                !["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(
                  event.key,
                )
              ) {
                return;
              }
              event.preventDefault();
              event.stopPropagation();
              const delta = ["ArrowUp", "ArrowLeft"].includes(event.key) ? -1 : 1;
              const other = items[index + delta];
              if (other) {
                snapshotCurrentRects();
                onReorder(
                  moveItem(
                    items.map(resolveKey),
                    id,
                    resolveKey(other),
                  ),
                );
              }
            }}
          >
            {render(item, { dragging: isDragging })}
          </div>
        );
      })}
    </div>
  );
}
