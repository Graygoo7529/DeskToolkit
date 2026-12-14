import { useState } from "react";
import {
  AuroraButton,
  LuminousSwitch,
  PointerSortable,
  Segmented,
  StageBackdropFx,
  StageCrest,
  StatusPill,
  TopBar,
  initLuminousTheme,
  useLuminousPrefs,
} from "../src";
import "../src/styles/luminous.css";

initLuminousTheme("indigo");

export function LuminousShowcase() {
  const [prefs, setPrefs] = useLuminousPrefs();
  const [crestActive, setCrestActive] = useState(true);
  const [query, setQuery] = useState("");
  const [accent, setAccent] = useState<"indigo" | "sky" | "jade">("indigo");
  const [cards, setCards] = useState([
    { id: "1", title: "深空星辰四层互质背景", tag: "Starfield · 180° 反相恒光通量" },
    { id: "2", title: "镂空 1px 极光流光描边按钮", tag: "AuroraButton · CSS Mask Exclude" },
    { id: "3", title: "顶脊微光毛玻璃悬浮输入舱", tag: "luminous-float-box · Focus Sheath" },
    { id: "4", title: "Pointer Events 实时让位拖拽", tag: "PointerSortable · Live FLIP" },
  ]);

  const switchAccent = (next: "indigo" | "sky" | "jade") => {
    setAccent(next);
    document.documentElement.dataset.appAccent = next;
  };

  return (
    <div
      className="luminous-stage"
      style={{
        minHeight: "100vh",
        display: "flex",
        flexDirection: "column",
        color: "var(--lm-fg)",
        fontFamily: "var(--lm-font-sans)",
      }}
    >
      <StageBackdropFx />
      <TopBar
        title="Luminous UI"
        subtitle="DeskToolkit 共享深空微晶视觉与交互组件画廊"
        showProseFontOption
        badge={<StatusPill tone={crestActive ? "pending" : "ok"} label={crestActive ? "流光运行态" : "静谧待命"} />}
        actions={
          <Segmented
            ariaLabel="主题光谱"
            value={accent}
            onChange={switchAccent}
            options={[
              { value: "indigo", label: "星云靛" },
              { value: "sky", label: "冷雾青" },
              { value: "jade", label: "温润玉" },
            ]}
          />
        }
      />
      <StageCrest active={crestActive} />

      <main
        className="lm-awaken"
        style={{
          position: "relative",
          zIndex: 1,
          maxWidth: 920,
          width: "100%",
          margin: "0 auto",
          padding: "28px 24px 56px",
          display: "grid",
          gap: 22,
        }}
      >
        <section
          className="luminous-float-box"
          style={{ borderRadius: 14, padding: "18px 20px", display: "grid", gap: 14 }}
        >
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
            <div>
              <strong style={{ fontSize: 15 }}>流光悬浮输入舱（.luminous-float-box）</strong>
              <p style={{ margin: "4px 0 0", fontSize: 12.5, color: "var(--lm-fg-muted)" }}>
                静置呈顶脊微光细线，悬停唤醒微晶外框，聚焦输入时点亮完整 1px 空心流光极光边。
              </p>
            </div>
            <label style={{ display: "inline-flex", alignItems: "center", gap: 8, fontSize: 12, color: "var(--lm-fg-muted)" }}>
              <span>顶栏极光流动</span>
              <LuminousSwitch checked={crestActive} onChange={setCrestActive} label="顶栏极光流动" />
            </label>
          </div>
          <div style={{ display: "flex", gap: 10 }}>
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="点击此处聚焦，观察外框顶脊向四周流光描边的唤醒过渡…"
              style={{
                flex: 1,
                height: 36,
                borderRadius: 9,
                border: "1px solid var(--lm-line)",
                background: "var(--lm-bg-sunken)",
                color: "var(--lm-fg)",
                padding: "0 12px",
                outline: "none",
                fontSize: 13,
              }}
            />
            <AuroraButton style={{ height: 36, padding: "0 16px", borderRadius: 9, fontSize: 13, fontWeight: 550, cursor: "pointer" }}>
              ✦ 流光主行动
            </AuroraButton>
          </div>
        </section>

        <section style={{ display: "grid", gap: 10 }}>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
            <strong style={{ fontSize: 13.5, color: "var(--lm-fg-muted)" }}>
              实时位移让位拖拽演示（直接按住卡片上下拖动，或聚焦按 Alt + ↑/↓）
            </strong>
            <span style={{ fontSize: 12, color: "var(--lm-fg-faint)" }}>
              画布：{prefs.backdrop} · 动感：{prefs.motion} · 排版：{prefs.proseFont}
            </span>
          </div>
          <PointerSortable
            items={cards}
            label={(c) => c.title}
            onReorder={(ids) => {
              const map = new Map(cards.map((c) => [c.id, c]));
              setCards(ids.map((id) => map.get(id)!).filter(Boolean));
            }}
            render={(card) => (
              <div
                data-drag-surface
                className="aurora-sheath-hover"
                style={{
                  marginBottom: 8,
                  padding: "13px 16px",
                  borderRadius: 11,
                  border: "1px solid var(--lm-line)",
                  background: "var(--lm-bg-elev)",
                  boxShadow: "var(--lm-shadow-card)",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  cursor: "grab",
                }}
              >
                <span style={{ fontSize: 13.5, fontWeight: 540 }}>{card.title}</span>
                <code
                  style={{
                    fontFamily: "var(--lm-font-mono)",
                    fontSize: 11.5,
                    color: "var(--lm-accent)",
                    background: "rgba(255,255,255,0.04)",
                    padding: "2px 8px",
                    borderRadius: 6,
                  }}
                >
                  {card.tag}
                </code>
              </div>
            )}
          />
        </section>

        <section
          className="luminous-reading-veil"
          style={{
            borderRadius: 14,
            border: "1px solid var(--lm-line)",
            padding: "22px 28px",
            fontFamily: "var(--lm-font-prose)",
            color: "var(--lm-prose-fg)",
            lineHeight: 1.72,
            fontSize: 15,
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 8 }}>
            <h3 style={{ margin: 0, color: "var(--lm-prose-heading)", fontSize: 17 }}>
              护眼阅读墨色与双层字体（无衬线 / 思源衬线）
            </h3>
            <Segmented
              value={prefs.proseFont}
              onChange={(proseFont) => setPrefs({ proseFont })}
              options={[
                { value: "sans", label: "现代无衬线" },
                { value: "serif", label: "思源衬线" },
              ]}
            />
          </div>
          <p style={{ margin: 0 }}>
            在近纯黑 <code>#060709</code> 深空基底之上，长文采用分层银墨（正文 <code>#d1d6df</code>、
            <strong style={{ color: "var(--lm-prose-strong)", fontWeight: 550 }}>温润半粗强调文本</strong> 与章节标题解耦），
            配合边缘羽化的曜石阅读柔幕，既消除刺眼光渗，又让两侧深空星光自然呼吸。
          </p>
        </section>
      </main>
    </div>
  );
}
