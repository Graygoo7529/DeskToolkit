import React, { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  IconArrowLeft,
  IconArrowRight,
  IconCheck,
  IconClose,
  IconGlobe,
  IconHome,
  IconMonitor,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSliders,
  IconSparkles,
} from "./Icons";
import type {
  BrowserStateSnapshot,
  BrowserTabInfo,
  OmniboxAnimEvent,
} from "./types";
import "./BrowserChrome.css";

const SEARCH_PRESETS: { label: string; short: string; tpl: string }[] = [
  {
    label: "Bing 搜索",
    short: "Bing",
    tpl: "https://www.bing.com/search?q={query}",
  },
  {
    label: "Google 搜索",
    short: "Google",
    tpl: "https://www.google.com/search?q={query}",
  },
  {
    label: "DuckDuckGo",
    short: "DDG",
    tpl: "https://duckduckgo.com/?q={query}",
  },
];

const HOME_PRESETS: { label: string; url: string }[] = [
  { label: "Bing", url: "https://www.bing.com" },
  { label: "Google", url: "https://www.google.com" },
  { label: "GitHub", url: "https://github.com" },
  { label: "Hacker News", url: "https://news.ycombinator.com" },
];

const INITIAL_BROWSER_STATE: BrowserStateSnapshot = {
  tabs: [],
  active_tab_id: 0,
  chrome_drawer_open: false,
  prefs: {
    homepage_url: "https://www.bing.com",
    search_engine_template: "https://www.bing.com/search?q={query}",
  },
};

function detectSearchShortName(tpl: string): string {
  const lower = tpl.toLowerCase();
  if (lower.includes("bing.com")) return "Bing";
  if (lower.includes("google.com")) return "Google";
  if (lower.includes("duckduckgo.com")) return "DDG";
  return "搜索";
}

function tabInitialBadge(tab: BrowserTabInfo): string {
  if (!tab.url || tab.url === "about:blank") return "✦";
  try {
    const host = new URL(tab.url).hostname.replace(/^www\./, "");
    return (host[0] || "W").toUpperCase();
  } catch {
    return "W";
  }
}

export default function BrowserChromeApp() {
  const [bState, setBState] = useState<BrowserStateSnapshot>(
    INITIAL_BROWSER_STATE,
  );
  const [omniboxText, setOmniboxText] = useState<string>("https://www.bing.com");
  const [animPhase, setAnimPhase] = useState<"idle" | "typing" | "submit">(
    "idle",
  );
  const [animNewTab, setAnimNewTab] = useState<boolean>(false);
  const [humanEnterPulse, setHumanEnterPulse] = useState<boolean>(false);
  const [chromeError, setChromeError] = useState<string | null>(null);

  const [homeDraft, setHomeDraft] = useState<string>("https://www.bing.com");
  const [searchDraft, setSearchDraft] = useState<string>(
    "https://www.bing.com/search?q={query}",
  );
  const [savedToast, setSavedToast] = useState<boolean>(false);

  const omniboxRef = useRef<HTMLInputElement | null>(null);
  const omniboxFormRef = useRef<HTMLFormElement | null>(null);
  const newTabBtnRef = useRef<HTMLButtonElement | null>(null);
  const tabsScrollRef = useRef<HTMLDivElement | null>(null);
  const prevTabCountRef = useRef<number>(0);
  const animPhaseRef = useRef<"idle" | "typing" | "submit">("idle");

  // Cross-WebView seamless comet cursor overlay inside `browser-chrome`
  const chromeCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const chromePtrRef = useRef<HTMLDivElement | null>(null);
  const chromeTagRef = useRef<HTMLDivElement | null>(null);
  const chromeRippleHostRef = useRef<HTMLDivElement | null>(null);
  const lastChromePosRef = useRef<{ x: number; y: number } | null>(null);
  const chromeRafRef = useRef<number>(0);
  const chromeFadeTimerRef = useRef<number>(0);

  const activeTab: BrowserTabInfo | undefined = useMemo(
    () =>
      bState.tabs.find((t) => t.id === bState.active_tab_id) ?? bState.tabs[0],
    [bState],
  );

  useEffect(() => {
    animPhaseRef.current = animPhase;
  }, [animPhase]);

  // Smoothly scroll tab strip to reveal newly created tabs
  useEffect(() => {
    if (bState.tabs.length > prevTabCountRef.current) {
      requestAnimationFrame(() => {
        const el = tabsScrollRef.current;
        if (el) {
          el.scrollTo({ left: el.scrollWidth, behavior: "smooth" });
        }
      });
    }
    prevTabCountRef.current = bState.tabs.length;
  }, [bState.tabs.length]);

  useEffect(() => {
    let disposed = false;
    let unlistenTabs: (() => void) | undefined;
    let unlistenAnim: (() => void) | undefined;
    let submitResetTimer: number | undefined;

    (async () => {
      try {
        const snap = await invoke<BrowserStateSnapshot>("browser_get_state");
        if (disposed) return;
        setBState(snap);
        setHomeDraft(snap.prefs.homepage_url);
        setSearchDraft(snap.prefs.search_engine_template);
        const cur =
          snap.tabs.find((t) => t.id === snap.active_tab_id) ?? snap.tabs[0];
        if (cur && cur.url !== "about:blank") {
          setOmniboxText(cur.url);
        }
      } catch (err) {
        if (!disposed) setChromeError(String(err));
      }

      const uTabs = await listen<BrowserStateSnapshot>(
        "cua://browser-tabs",
        (ev) => {
          if (disposed) return;
          setBState(ev.payload);
          const cur =
            ev.payload.tabs.find((t) => t.id === ev.payload.active_tab_id) ??
            ev.payload.tabs[0];
          if (
            cur &&
            document.activeElement !== omniboxRef.current &&
            animPhaseRef.current === "idle"
          ) {
            setOmniboxText(cur.url === "about:blank" ? "" : cur.url);
          }
        },
      );
      if (disposed) {
        uTabs();
        return;
      }
      unlistenTabs = uTabs;

      const uAnim = await listen<OmniboxAnimEvent>(
        "cua://omnibox-anim",
        (ev) => {
          if (disposed) return;
          if (submitResetTimer) window.clearTimeout(submitResetTimer);
          const p = ev.payload;
          if (p.phase === "glide_to") {
            runChromeCometGlide(
              p.target,
              p.from_u,
              p.from_bottom,
              p.duration_ms,
              p.badge,
            );
          } else if (p.phase === "typing") {
            setAnimPhase("typing");
            setAnimNewTab(p.is_new_tab);
            setOmniboxText(p.text);
            // Gently fade pointer once typing begins so it never obscures streamed characters
            if (chromePtrRef.current) {
              chromePtrRef.current.style.opacity = "0";
            }
          } else if (p.phase === "submit") {
            setAnimPhase("submit");
            setOmniboxText(p.final_url);
            submitResetTimer = window.setTimeout(() => {
              setAnimPhase("idle");
              setAnimNewTab(false);
            }, 460);
          } else {
            clearChromeComet();
            setAnimPhase("idle");
            setAnimNewTab(false);
          }
        },
      );
      if (disposed) {
        uAnim();
        return;
      }
      unlistenAnim = uAnim;
    })();

    return () => {
      disposed = true;
      if (submitResetTimer) window.clearTimeout(submitResetTimer);
      clearChromeComet();
      if (unlistenTabs) unlistenTabs();
      if (unlistenAnim) unlistenAnim();
    };
  }, []);

  function clearChromeComet() {
    if (chromeRafRef.current) cancelAnimationFrame(chromeRafRef.current);
    if (chromeFadeTimerRef.current) window.clearTimeout(chromeFadeTimerRef.current);
    if (chromePtrRef.current) chromePtrRef.current.style.opacity = "0";
    const cvs = chromeCanvasRef.current;
    if (cvs) {
      const ctx = cvs.getContext("2d");
      ctx?.clearRect(0, 0, cvs.width, cvs.height);
    }
    if (chromeRippleHostRef.current) {
      chromeRippleHostRef.current.innerHTML = "";
    }
    lastChromePosRef.current = null;
  }

  function runChromeCometGlide(
    target: "new_tab" | "omnibox",
    fromU: number,
    fromBottom: boolean,
    durationMs: number,
    badge: string,
  ) {
    const cvs = chromeCanvasRef.current;
    const ptr = chromePtrRef.current;
    const tag = chromeTagRef.current;
    if (!cvs || !ptr) return;

    if (chromeRafRef.current) cancelAnimationFrame(chromeRafRef.current);
    if (chromeFadeTimerRef.current) window.clearTimeout(chromeFadeTimerRef.current);

    const vw = Math.max(window.innerWidth || 1, 1);
    const vh = Math.max(window.innerHeight || 1, 1);
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    if (
      cvs.width !== Math.round(vw * dpr) ||
      cvs.height !== Math.round(vh * dpr)
    ) {
      cvs.width = Math.round(vw * dpr);
      cvs.height = Math.round(vh * dpr);
    }
    const ctx = cvs.getContext("2d");

    let endX = vw * 0.42;
    let endY = 60;
    if (target === "new_tab" && newTabBtnRef.current) {
      const r = newTabBtnRef.current.getBoundingClientRect();
      endX = r.left + r.width * 0.5;
      endY = r.top + r.height * 0.5;
    } else if (omniboxFormRef.current) {
      const r = omniboxFormRef.current.getBoundingClientRect();
      endX = r.left + Math.min(92, Math.max(44, r.width * 0.18));
      endY = r.top + r.height * 0.52;
    }

    const startX =
      !fromBottom && lastChromePosRef.current
        ? lastChromePosRef.current.x
        : Math.max(24, Math.min(vw - 24, fromU * vw));
    const startY =
      !fromBottom && lastChromePosRef.current
        ? lastChromePosRef.current.y
        : vh + 6;

    const dx = endX - startX;
    const dy = endY - startY;
    const dist = Math.hypot(dx, dy);
    const nx = dist > 6 ? -dy / dist : 0;
    const ny = dist > 6 ? dx / dist : 0;
    const arc = Math.min(34, Math.max(8, dist * 0.16));
    const ctrlX = startX + dx * 0.48 + nx * arc;
    const ctrlY = startY + dy * 0.48 + ny * arc;

    ptr.style.opacity = "1";
    if (tag) {
      tag.textContent = badge;
      tag.style.opacity = "1";
      tag.style.top = endY > 44 ? "-4px" : "16px";
      tag.style.left = endX > vw - 175 ? "-145px" : "22px";
    }

    const dur = Math.max(90, durationMs);
    const t0 = performance.now();
    const trail: [number, number][] = [];

    const step = (now: number) => {
      const rawT = Math.min(1, (now - t0) / dur);
      const s = rawT * rawT * rawT * (10 + rawT * (-15 + 6 * rawT));
      const inv = 1 - s;
      const cx = inv * inv * startX + 2 * inv * s * ctrlX + s * s * endX;
      const cy = inv * inv * startY + 2 * inv * s * ctrlY + s * s * endY;
      lastChromePosRef.current = { x: cx, y: cy };
      ptr.style.transform = `translate3d(${cx.toFixed(1)}px, ${cy.toFixed(1)}px, 0)`;

      trail.push([cx, cy]);
      while (trail.length > 20) trail.shift();

      if (ctx) {
        ctx.save();
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        ctx.clearRect(0, 0, vw, vh);

        if (rawT < 0.98 && dist >= 16) {
          const haloAlpha = Math.sin(rawT * Math.PI) * 0.65;
          const haloR = 9 + (1 - rawT) * 7;
          ctx.beginPath();
          ctx.arc(endX, endY, haloR, 0, Math.PI * 2);
          ctx.strokeStyle = `rgba(56, 189, 248, ${haloAlpha.toFixed(3)})`;
          ctx.lineWidth = 1.6;
          ctx.stroke();
        }

        if (trail.length >= 2) {
          for (let i = 1; i < trail.length; i++) {
            const frac = i / trail.length;
            ctx.beginPath();
            ctx.moveTo(trail[i - 1][0] + 4, trail[i - 1][1] + 3);
            ctx.lineTo(trail[i][0] + 4, trail[i][1] + 3);
            ctx.lineWidth = 1.2 + frac * 3.8;
            ctx.lineCap = "round";
            ctx.strokeStyle =
              frac > 0.55
                ? `rgba(56, 189, 248, ${(frac * 0.78).toFixed(3)})`
                : `rgba(129, 140, 248, ${(frac * 0.58).toFixed(3)})`;
            ctx.stroke();
          }
        }
        ctx.restore();
      }

      if (rawT < 1) {
        chromeRafRef.current = requestAnimationFrame(step);
      } else {
        // Dual cyan-violet click ripple on landing (`+` button or Omnibox)
        const host = chromeRippleHostRef.current;
        if (host) {
          for (const delay of [0, 90]) {
            window.setTimeout(() => {
              if (!chromeRippleHostRef.current) return;
              const ring = document.createElement("div");
              ring.className = `bchrome-click-ripple ${
                delay === 0 ? "is-cyan" : "is-violet"
              }`;
              ring.style.left = `${endX.toFixed(1)}px`;
              ring.style.top = `${endY.toFixed(1)}px`;
              chromeRippleHostRef.current.appendChild(ring);
              window.setTimeout(() => ring.remove(), 520);
            }, delay);
          }
        }

        const fade0 = performance.now();
        const dissolve = (tNow: number) => {
          const k = 1 - Math.min(1, (tNow - fade0) / 180);
          if (ctx) {
            ctx.save();
            ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
            ctx.clearRect(0, 0, vw, vh);
            if (k > 0.04 && trail.length >= 2) {
              for (let i = 1; i < trail.length; i++) {
                const frac = (i / trail.length) * k;
                ctx.beginPath();
                ctx.moveTo(trail[i - 1][0] + 4, trail[i - 1][1] + 3);
                ctx.lineTo(trail[i][0] + 4, trail[i][1] + 3);
                ctx.lineWidth = 1 + frac * 3.2;
                ctx.lineCap = "round";
                ctx.strokeStyle = `rgba(56, 189, 248, ${(frac * 0.6).toFixed(3)})`;
                ctx.stroke();
              }
              chromeRafRef.current = requestAnimationFrame(dissolve);
            }
            ctx.restore();
          }
        };
        chromeRafRef.current = requestAnimationFrame(dissolve);

        chromeFadeTimerRef.current = window.setTimeout(() => {
          if (chromePtrRef.current) chromePtrRef.current.style.opacity = "0";
        }, 420);
      }
    };

    chromeRafRef.current = requestAnimationFrame(step);
  }

  function reportError(err: unknown) {
    const msg = String(err);
    setChromeError(msg);
    setTimeout(() => {
      setChromeError((cur) => (cur === msg ? null : cur));
    }, 3200);
  }

  async function handleOmniboxSubmit(e: React.FormEvent) {
    e.preventDefault();
    const q = omniboxText.trim();
    if (!q) return;
    omniboxRef.current?.blur();
    setHumanEnterPulse(true);
    setTimeout(() => setHumanEnterPulse(false), 360);
    try {
      const snap = await invoke<BrowserStateSnapshot>("browser_navigate", {
        url: q,
      });
      setBState(snap);
    } catch (err) {
      reportError(err);
    }
  }

  async function handleOpenNewTab() {
    try {
      const snap = await invoke<BrowserStateSnapshot>("browser_open_tab", {
        url: null,
        activate: true,
      });
      setBState(snap);
    } catch (err) {
      reportError(err);
    }
  }

  async function handleSwitchTab(id: number) {
    if (id === bState.active_tab_id) return;
    try {
      const snap = await invoke<BrowserStateSnapshot>("browser_switch_tab", {
        tabId: id,
      });
      setBState(snap);
      const cur = snap.tabs.find((t) => t.id === snap.active_tab_id);
      if (cur && animPhaseRef.current === "idle") {
        setOmniboxText(cur.url === "about:blank" ? "" : cur.url);
      }
    } catch (err) {
      reportError(err);
    }
  }

  async function handleCloseTab(e: React.MouseEvent, id: number) {
    e.stopPropagation();
    try {
      const snap = await invoke<BrowserStateSnapshot>("browser_close_tab", {
        tabId: id,
      });
      setBState(snap);
    } catch (err) {
      reportError(err);
    }
  }

  async function toggleDrawer() {
    const next = !bState.chrome_drawer_open;
    if (next) {
      setHomeDraft(bState.prefs.homepage_url);
      setSearchDraft(bState.prefs.search_engine_template);
    }
    try {
      const snap = await invoke<BrowserStateSnapshot>("browser_set_drawer", {
        open: next,
      });
      setBState(snap);
    } catch (err) {
      reportError(err);
    }
  }

  async function handleSavePrefs(e: React.FormEvent) {
    e.preventDefault();
    try {
      const snap = await invoke<BrowserStateSnapshot>("browser_update_prefs", {
        homepageUrl: homeDraft,
        searchEngineTemplate: searchDraft,
      });
      setBState(snap);
      setSavedToast(true);
      setTimeout(() => setSavedToast(false), 1600);
    } catch (err) {
      reportError(err);
    }
  }

  const searchShort = detectSearchShortName(bState.prefs.search_engine_template);
  const isOmniboxAnimated = animPhase !== "idle" || humanEnterPulse;

  return (
    <div className="bchrome-shell chrome-header">
      {/* Row 1: Authentic Multi-Tab Strip */}
      <div className="bchrome-tabbar">
        <div className="bchrome-tabs-scroll" ref={tabsScrollRef}>
          {bState.tabs.map((tab) => {
            const active = tab.id === bState.active_tab_id;
            const displayTitle =
              tab.url === "about:blank"
                ? "新标签页"
                : tab.title || tab.url || "新标签页";
            return (
              <div
                key={tab.id}
                role="tab"
                aria-selected={active}
                className={`bchrome-tab ${active ? "is-active" : ""}`}
                onClick={() => handleSwitchTab(tab.id)}
                onAuxClick={(e) => {
                  if (e.button === 1) handleCloseTab(e, tab.id);
                }}
                title={`${displayTitle}\n${tab.url}`}
              >
                <span
                  className={`tab-favicon ${tab.is_loading ? "is-loading" : ""}`}
                >
                  {tab.is_loading ? (
                    <span className="tab-spinner" />
                  ) : (
                    tabInitialBadge(tab)
                  )}
                </span>
                <span className="tab-title">{displayTitle}</span>
                <button
                  type="button"
                  className="tab-close-btn"
                  title="关闭标签页"
                  onClick={(e) => handleCloseTab(e, tab.id)}
                >
                  <IconClose size={11} />
                </button>
              </div>
            );
          })}

          <button
            ref={newTabBtnRef}
            type="button"
            className="bchrome-newtab-btn"
            title={`新建标签页 (${bState.prefs.homepage_url})`}
            onClick={handleOpenNewTab}
          >
            <IconPlus size={14} />
          </button>
        </div>

        <div className="bchrome-tabbar-actions">
          {chromeError && (
            <span className="bchrome-err-pill" title={chromeError}>
              {chromeError}
            </span>
          )}
          <button
            type="button"
            className="bchrome-copilot-btn aurora-sheath-calm"
            onClick={() => invoke("summon_copilot")}
            title="唤出或展开右下角 DeskPilot 流光领航舱"
          >
            <IconSparkles size={12} />
            <span>DeskPilot</span>
          </button>
          <button
            type="button"
            className="bchrome-desktop-btn"
            onClick={() => invoke("set_layout_mode", { mode: "desktop" })}
            title="收起浏览器并丝滑切换至右下角全桌面控制模式"
          >
            <IconMonitor size={12} />
            <span>全桌面</span>
          </button>
        </div>
      </div>

      {/* Row 2: Navigation Controls & Centered Smart Omnibox with Animated Agent Typing */}
      <div className="bchrome-navbar">
        <div className="bchrome-nav-left">
          <button
            type="button"
            className="lm-icon-btn nav-btn"
            disabled={!activeTab?.can_go_back}
            onClick={() => invoke("browser_go_back")}
            title="后退"
          >
            <IconArrowLeft size={15} />
          </button>
          <button
            type="button"
            className="lm-icon-btn nav-btn"
            disabled={!activeTab?.can_go_forward}
            onClick={() => invoke("browser_go_forward")}
            title="前进"
          >
            <IconArrowRight size={15} />
          </button>
          <button
            type="button"
            className="lm-icon-btn nav-btn"
            onClick={() => invoke("browser_reload")}
            title="刷新当前页"
          >
            <IconRefresh size={14} />
          </button>
          <button
            type="button"
            className="lm-icon-btn nav-btn"
            onClick={() => invoke("browser_go_home")}
            title={`返回主页 (${bState.prefs.homepage_url})`}
          >
            <IconHome size={15} />
          </button>
        </div>

        <form
          ref={omniboxFormRef}
          className={`bchrome-omnibox ${
            animPhase === "typing" ? "is-agent-typing aurora-sheath" : ""
          } ${
            animPhase === "submit" || humanEnterPulse ? "is-enter-pulse" : ""
          }`}
          onSubmit={handleOmniboxSubmit}
        >
          <span
            className={`omnibox-lead-icon ${
              animPhase !== "idle" ? "is-agent" : ""
            }`}
          >
            {animPhase !== "idle" ? (
              <IconSparkles size={13} />
            ) : omniboxText.startsWith("http") ? (
              <IconGlobe size={13} />
            ) : (
              <IconSearch size={13} />
            )}
          </span>

          {animPhase === "typing" ? (
            <div className="omnibox-stream-display">
              <span className="stream-url-text">{omniboxText}</span>
              <span className="stream-caret" aria-hidden="true" />
            </div>
          ) : (
            <input
              ref={omniboxRef}
              type="text"
              value={omniboxText}
              onChange={(e) => setOmniboxText(e.target.value)}
              onFocus={(e) => e.currentTarget.select()}
              placeholder={`输入网址或直接搜索（默认 ${searchShort}）...`}
            />
          )}

          {animPhase === "typing" && (
            <span className="omnibox-agent-pill">
              {animNewTab ? "新标签键入中" : "领航键入中"}
            </span>
          )}

          {(animPhase === "submit" || humanEnterPulse) && (
            <span className="omnibox-enter-keycap">前往 ↵</span>
          )}

          {savedToast && (
            <span className="omnibox-saved-pill">
              <IconCheck size={11} /> 已保存配置
            </span>
          )}

          <button
            type="button"
            className="omnibox-engine-tag"
            onClick={toggleDrawer}
            title="点击配置默认主页与搜索引擎"
          >
            {searchShort}
          </button>
        </form>

        <div className="bchrome-nav-right">
          <button
            type="button"
            className={`lm-icon-btn nav-btn ${
              bState.chrome_drawer_open ? "is-active" : ""
            }`}
            onClick={toggleDrawer}
            title="配置默认浏览器主页与搜索引擎"
          >
            <IconSliders size={15} />
          </button>
        </div>
      </div>

      {/* Row 3: Expandable Inline Homepage & Search Engine Preferences Bar */}
      {bState.chrome_drawer_open && (
        <form className="bchrome-prefs-drawer" onSubmit={handleSavePrefs}>
          <div className="prefs-field">
            <label>主页</label>
            <input
              type="text"
              value={homeDraft}
              onChange={(e) => setHomeDraft(e.target.value)}
              placeholder="https://www.bing.com"
            />
            <div className="prefs-presets">
              {HOME_PRESETS.map((p) => (
                <button
                  key={p.label}
                  type="button"
                  className={homeDraft === p.url ? "is-selected" : ""}
                  onClick={() => setHomeDraft(p.url)}
                >
                  {p.label}
                </button>
              ))}
            </div>
          </div>

          <div className="prefs-field is-wide">
            <label>搜索引擎</label>
            <input
              type="text"
              value={searchDraft}
              onChange={(e) => setSearchDraft(e.target.value)}
              placeholder="https://www.bing.com/search?q={query}"
            />
            <div className="prefs-presets">
              {SEARCH_PRESETS.map((s) => (
                <button
                  key={s.short}
                  type="button"
                  className={searchDraft === s.tpl ? "is-selected" : ""}
                  onClick={() => setSearchDraft(s.tpl)}
                >
                  {s.short}
                </button>
              ))}
            </div>
          </div>

          <button
            type="submit"
            className="btn-aurora-action aurora-sheath prefs-save-btn"
          >
            保存
          </button>
        </form>
      )}

      {/* Flowing Aurora Loading Laser Bar whenever a tab is loading or animating URL entry */}
      <div
        className="stage-crest"
        data-active={
          activeTab?.is_loading || isOmniboxAnimated ? "true" : "false"
        }
      />

      {/* Cross-WebView Seamless Comet Cursor & Dual Ripple Overlay inside Browser Chrome */}
      <div className="bchrome-cursor-hud" aria-hidden="true">
        <canvas ref={chromeCanvasRef} className="bchrome-trail-canvas" />
        <div ref={chromeRippleHostRef} className="bchrome-ripple-host" />
        <div
          ref={chromePtrRef}
          className="bchrome-cursor-ptr"
          style={{ opacity: 0 }}
        >
          <svg
            width="25"
            height="25"
            viewBox="0 0 26 26"
            className="bchrome-ptr-svg"
          >
            <defs>
              <linearGradient
                id="bchrome_ptr_grad"
                x1="0"
                y1="0"
                x2="1"
                y2="1"
              >
                <stop offset="0%" stopColor="#e0f2fe" />
                <stop offset="48%" stopColor="#38bdf8" />
                <stop offset="100%" stopColor="#818cf8" />
              </linearGradient>
            </defs>
            <path
              d="M3.5 2.5L21 10.8L12.6 13.4L9.8 21.8L3.5 2.5Z"
              fill="url(#bchrome_ptr_grad)"
              stroke="#060709"
              strokeWidth="1.65"
              strokeLinejoin="round"
            />
          </svg>
          <div ref={chromeTagRef} className="bchrome-cursor-tag" />
        </div>
      </div>
    </div>
  );
}
