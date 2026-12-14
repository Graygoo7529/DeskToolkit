import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useLuminousPrefs } from "../prefs";
import { Segmented } from "./Primitives";

export interface TopBarProps {
  icon?: ReactNode;
  title: string;
  subtitle?: ReactNode;
  badge?: ReactNode;
  center?: ReactNode;
  actions?: ReactNode;
  showAppearance?: boolean;
  showProseFontOption?: boolean;
  className?: string;
}

export function TopBar({
  icon,
  title,
  subtitle,
  badge,
  center,
  actions,
  showAppearance = true,
  showProseFontOption = false,
  className = "",
}: TopBarProps) {
  const desktop = isTauri();
  const [maximized, setMaximized] = useState(false);
  const [appearanceOpen, setAppearanceOpen] = useState(false);
  const [popPos, setPopPos] = useState({ top: 44, right: 12 });
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popRef = useRef<HTMLDivElement>(null);
  const [prefs, setPrefs] = useLuminousPrefs();

  useEffect(() => {
    if (!desktop) return;
    let unlisten: (() => void) | undefined;
    let disposed = false;
    try {
      const win = getCurrentWindow();
      const sync = () => {
        void win.isMaximized().then(setMaximized).catch(() => undefined);
      };
      sync();
      void win
        .onResized(() => sync())
        .then((fn) => {
          if (disposed) fn();
          else unlisten = fn;
        })
        .catch(() => undefined);
    } catch {
      /* Ignore in mock environments without full window API */
    }
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [desktop]);

  useEffect(() => {
    if (!appearanceOpen) return;
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      if (triggerRef.current?.contains(target) || popRef.current?.contains(target)) return;
      setAppearanceOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setAppearanceOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [appearanceOpen]);

  const handleToggleMaximize = useCallback(() => {
    if (!desktop) return;
    try {
      const win = getCurrentWindow();
      void win
        .toggleMaximize()
        .then(() => win.isMaximized().then(setMaximized))
        .catch(() => undefined);
    } catch {
      /* noop */
    }
  }, [desktop]);

  const handleMinimize = useCallback(() => {
    if (!desktop) return;
    try {
      void getCurrentWindow().minimize().catch(() => undefined);
    } catch {
      /* noop */
    }
  }, [desktop]);

  const handleClose = useCallback(() => {
    if (!desktop) return;
    try {
      void getCurrentWindow().close().catch(() => undefined);
    } catch {
      /* noop */
    }
  }, [desktop]);

  const toggleAppearance = () => {
    if (!appearanceOpen && triggerRef.current) {
      const rect = triggerRef.current.getBoundingClientRect();
      setPopPos({
        top: Math.round(rect.bottom + 6),
        right: Math.max(10, Math.round(window.innerWidth - rect.right)),
      });
    }
    setAppearanceOpen((v) => !v);
  };

  return (
    <header className={`topbar lm-topbar chrome-header ${className}`.trim()}>
      <div
        data-tauri-drag-region
        onDoubleClick={desktop ? handleToggleMaximize : undefined}
        className="lm-topbar-drag"
      >
        <div data-tauri-drag-region className="lm-brand brand">
          {icon && (
            <span data-tauri-drag-region className="lm-brand-icon">
              {icon}
            </span>
          )}
          <strong data-tauri-drag-region className="lm-brand-title">
            {title}
          </strong>
          {badge}
          {subtitle && (
            <span data-tauri-drag-region className="lm-brand-sub">
              {subtitle}
            </span>
          )}
        </div>
      </div>

      {center && <div className="lm-topbar-center">{center}</div>}

      <div
        data-tauri-drag-region
        onDoubleClick={desktop ? handleToggleMaximize : undefined}
        style={{ flex: center ? 1 : 0, height: "100%", minWidth: center ? 12 : 0 }}
      />

      <div className="lm-topbar-right topbar-right">
        {actions}

        {showAppearance && (
          <button
            ref={triggerRef}
            type="button"
            className={`lm-icon-btn ${appearanceOpen ? "is-active aurora-sheath-calm" : ""}`.trim()}
            aria-label="界面外观"
            title="界面外观（星辰画布与排版）"
            onClick={toggleAppearance}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3z" />
              <path d="M19 16l.8 2.2L22 19l-2.2.8L19 22l-.8-2.2L16 19l2.2-.8L19 16z" />
            </svg>
          </button>
        )}

        {desktop && (
          <>
            <span aria-hidden="true" className="lm-topbar-sep" />
            <div className="lm-win-controls" role="group" aria-label="窗口控制">
              <button
                type="button"
                className="lm-win-btn"
                aria-label="最小化窗口"
                title="最小化"
                onClick={handleMinimize}
              >
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                  <path d="M3.5 8h9" />
                </svg>
              </button>
              <button
                type="button"
                className="lm-win-btn"
                aria-label={maximized ? "还原窗口" : "最大化窗口"}
                title={maximized ? "向下还原" : "最大化"}
                onClick={handleToggleMaximize}
              >
                {maximized ? (
                  <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinejoin="round" aria-hidden="true">
                    <rect x="3" y="5" width="8" height="8" rx="1.2" />
                    <path d="M5.5 5V3.8c0-.44.36-.8.8-.8h5.9c.44 0 .8.36.8.8v5.9c0 .44-.36.8-.8.8H11" />
                  </svg>
                ) : (
                  <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.45" aria-hidden="true">
                    <rect x="3.2" y="3.2" width="9.6" height="9.6" rx="1.4" />
                  </svg>
                )}
              </button>
              <button
                type="button"
                className="lm-win-btn is-close"
                aria-label="关闭窗口"
                title="关闭"
                onClick={handleClose}
              >
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                  <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
                </svg>
              </button>
            </div>
          </>
        )}
      </div>

      {appearanceOpen &&
        createPortal(
          <div
            ref={popRef}
            role="dialog"
            aria-label="界面外观设置"
            style={{ top: popPos.top, right: popPos.right }}
            className="lm-appearance-pop glass-elev luminous-float-box"
          >
            <div className="lm-appearance-group">
              <span className="lm-appearance-label">深空画布</span>
              <Segmented
                ariaLabel="深空画布风格"
                value={prefs.backdrop}
                onChange={(backdrop) => setPrefs({ backdrop })}
                options={[
                  { value: "starfield", label: "深空星辰" },
                  { value: "aurora", label: "极光琉璃" },
                  { value: "plain", label: "纯净黑曜" },
                ]}
              />
            </div>
            <div className="lm-appearance-group">
              <span className="lm-appearance-label">星辰呼吸动感</span>
              <Segmented
                ariaLabel="星辰动效强度"
                value={prefs.motion}
                onChange={(motion) => setPrefs({ motion })}
                options={[
                  { value: "subtle", label: "微动" },
                  { value: "vivid", label: "灵动" },
                  { value: "off", label: "静止" },
                ]}
              />
            </div>
            {showProseFontOption && (
              <div className="lm-appearance-group">
                <span className="lm-appearance-label">文档阅读字体</span>
                <Segmented
                  ariaLabel="文档阅读字体"
                  value={prefs.proseFont}
                  onChange={(proseFont) => setPrefs({ proseFont })}
                  options={[
                    { value: "sans", label: "现代无衬线" },
                    { value: "serif", label: "思源衬线" },
                  ]}
                />
              </div>
            )}
          </div>,
          document.body,
        )}
    </header>
  );
}
