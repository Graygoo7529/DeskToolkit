import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  DEFAULT_TYPOGRAPHY_PREFS,
  isDefaultTypographyPrefs,
  useLuminousPrefs,
} from "../prefs";
import { Segmented } from "./Primitives";

function RangeStepper({
  label,
  valueText,
  value,
  min,
  max,
  step,
  defaultValue,
  onChange,
}: {
  label: string;
  valueText: string;
  value: number;
  min: number;
  max: number;
  step: number;
  defaultValue: number;
  onChange: (next: number) => void;
}) {
  const pct = Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100));
  const roundStep = (raw: number) => {
    const clamped = Math.min(max, Math.max(min, raw));
    return Math.round(clamped * 1000) / 1000;
  };
  const isModified = Math.abs(value - defaultValue) > step * 0.25;

  return (
    <div className="lm-appearance-group lm-range-group">
      <div className="lm-appearance-row">
        <span className="lm-appearance-label">{label}</span>
        <button
          type="button"
          className={`lm-appearance-val-btn tabular-nums${isModified ? " is-modified" : ""}`}
          title={isModified ? `点击复位默认 (${defaultValue})` : "当前为默认值"}
          onClick={() => onChange(defaultValue)}
        >
          {valueText}
        </button>
      </div>
      <div className="lm-range-track-row">
        <button
          type="button"
          className="lm-step-btn"
          aria-label={`减小${label}`}
          disabled={value <= min + step * 0.1}
          onClick={() => onChange(roundStep(value - step))}
        >
          −
        </button>
        <input
          type="range"
          className="lm-range-input"
          aria-label={label}
          min={min}
          max={max}
          step={step}
          value={value}
          style={{ "--fill-pct": `${pct.toFixed(1)}%` } as CSSProperties}
          onChange={(e) => onChange(roundStep(Number(e.target.value)))}
        />
        <button
          type="button"
          className="lm-step-btn"
          aria-label={`增大${label}`}
          disabled={value >= max - step * 0.1}
          onClick={() => onChange(roundStep(value + step))}
        >
          +
        </button>
      </div>
    </div>
  );
}

export interface TopBarProps {
  icon?: ReactNode;
  title: string;
  subtitle?: ReactNode;
  badge?: ReactNode;
  brandExtra?: ReactNode;
  center?: ReactNode;
  actions?: ReactNode;
  showAppearance?: boolean;
  showProseFontOption?: boolean;
  showTypographyOptions?: boolean;
  appearanceExtras?: ReactNode;
  closeTitle?: string;
  className?: string;
}

export function TopBar({
  icon,
  title,
  subtitle,
  badge,
  brandExtra,
  center,
  actions,
  showAppearance = true,
  showProseFontOption = false,
  showTypographyOptions = false,
  appearanceExtras,
  closeTitle,
  className = "",
}: TopBarProps) {
  const desktop = isTauri();
  const [maximized, setMaximized] = useState(false);
  const [appearanceOpen, setAppearanceOpen] = useState(false);
  const [popPos, setPopPos] = useState({ top: 58, right: 12 });
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popRef = useRef<HTMLDivElement>(null);
  const [prefs, setPrefs] = useLuminousPrefs();

  const isStudioPopover = showTypographyOptions || Boolean(appearanceExtras);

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
      if (event.key === "Escape" && !(event.target as HTMLElement | null)?.dataset?.shortcutRecording) {
        setAppearanceOpen(false);
      }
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
        top: Math.round(rect.bottom + 7),
        right: Math.max(12, Math.round(window.innerWidth - rect.right)),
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
        {brandExtra && (
          <div
            className="lm-brand-extra"
            onDoubleClick={(e) => e.stopPropagation()}
          >
            {brandExtra}
          </div>
        )}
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
            title="界面外观与偏好设置"
            onClick={toggleAppearance}
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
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
                title={closeTitle ?? "关闭"}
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
            className={`lm-appearance-pop ${isStudioPopover ? "is-studio" : ""} glass-elev luminous-float-box`.trim()}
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

            {showTypographyOptions && (
              <div className="lm-appearance-group">
                <span className="lm-appearance-label">阅读画布形态</span>
                <Segmented
                  ariaLabel="阅读画布形态"
                  value={prefs.canvasMode}
                  onChange={(canvasMode) => setPrefs({ canvasMode })}
                  options={[
                    { value: "starveil", label: "星幕无界" },
                    { value: "sheet", label: "微晶纸页" },
                  ]}
                />
              </div>
            )}

            {(showProseFontOption || showTypographyOptions) && (
              <div className="lm-appearance-group lm-typo-section">
                <div className="lm-appearance-row">
                  <span className="lm-appearance-label">字体风格</span>
                  {showTypographyOptions && !isDefaultTypographyPrefs(prefs) && (
                    <button
                      type="button"
                      className="lm-typo-reset-btn"
                      onClick={() => setPrefs({ ...DEFAULT_TYPOGRAPHY_PREFS })}
                    >
                      重置排版
                    </button>
                  )}
                </div>
                <Segmented
                  ariaLabel="文档阅读字体"
                  value={prefs.proseFont}
                  onChange={(proseFont) => setPrefs({ proseFont })}
                  options={[
                    { value: "sans", label: "现代无衬线" },
                    { value: "serif", label: "思源宋体" },
                    { value: "noto_all", label: "全局思源宋" },
                  ]}
                />
              </div>
            )}

            {showTypographyOptions && (
              <>
                <RangeStepper
                  label="正文字号"
                  value={prefs.proseSize}
                  valueText={`${prefs.proseSize}px`}
                  min={12}
                  max={24}
                  step={1}
                  defaultValue={DEFAULT_TYPOGRAPHY_PREFS.proseSize}
                  onChange={(proseSize) => setPrefs({ proseSize })}
                />

                <RangeStepper
                  label="代码块字号"
                  value={prefs.codeSize}
                  valueText={`${prefs.codeSize}px`}
                  min={11}
                  max={20}
                  step={1}
                  defaultValue={DEFAULT_TYPOGRAPHY_PREFS.codeSize}
                  onChange={(codeSize) => setPrefs({ codeSize })}
                />

                <RangeStepper
                  label="正文行距"
                  value={prefs.proseLineHeight}
                  valueText={`${prefs.proseLineHeight.toFixed(2)}×`}
                  min={1.45}
                  max={2.2}
                  step={0.05}
                  defaultValue={DEFAULT_TYPOGRAPHY_PREFS.proseLineHeight}
                  onChange={(proseLineHeight) => setPrefs({ proseLineHeight })}
                />

                <RangeStepper
                  label="字间距"
                  value={prefs.proseTracking}
                  valueText={
                    Math.abs(prefs.proseTracking) < 0.001
                      ? "标准 0em"
                      : `${prefs.proseTracking > 0 ? "+" : ""}${prefs.proseTracking.toFixed(3)}em`
                  }
                  min={-0.02}
                  max={0.1}
                  step={0.005}
                  defaultValue={DEFAULT_TYPOGRAPHY_PREFS.proseTracking}
                  onChange={(proseTracking) => setPrefs({ proseTracking })}
                />
              </>
            )}

            {appearanceExtras && (
              <div className="lm-appearance-extras">{appearanceExtras}</div>
            )}
          </div>,
          document.body,
        )}
    </header>
  );
}
