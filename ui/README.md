# `@desktoolkit/ui` · Luminous 深空微晶视觉与交互组件库

`@desktoolkit/ui` 是为 **DeskToolkit**（`DeskTodo`、`DeskAPI`、`DeskAuth`）提炼并沉淀的零业务耦合前端视觉与交互原语库，吸收了 TinySoul「Luminous · 纯黑通透工作台」的设计理念，可直接复用于任何 React + Vite / Tauri 桌面与 Web 项目。

## 核心设计特征

1. **四档中性黑曜表面极性（`6 → 10 → 19`）**：
   - `--lm-bg` (`#060709`) 主画布、`--lm-bg-sidebar` (`#0a0c10`) 烟熏黑晶侧栏与顶栏、`--lm-bg-sunken` (`#030406`) 内凹槽、`--lm-bg-elev` (`#13151b`) 抬升卡片与 `rgba(255,255,255,0.078)` 半透微晶 hairline 细边。
2. **深空星辰动态画布与银星磨砂外框**：
   - `<StageBackdropFx />`：4 层互质尺寸 SVG 星群按两组互质周期（`11.6s` / `16.6s`）的 **`180°` 反相恒光通量曲线** 配合斜向微视差漂移运行，纯 GPU `translate3d + opacity` 合成，零拍频全暗空窗、零 CPU 轮询。
   - `.chrome-sidebar` / `.chrome-header`：负 Z 轴 `~78.5%` 密度银星漂移磨砂框；`.luminous-reading-veil` 边缘羽化护眼柔幕保证正文零星点噪点。
3. **三级 `1px` 镂空极光流光描边与悬浮舱**：
   - `.aurora-sheath` + `<AuroraButton />`（`.btn-aurora-action`）：通过 CSS `mask-composite: exclude` 实现纯粹的 `1px` 空心流动极光描边与半透黑晶内核（参考 TinySoul 工作区编辑按钮）。
   - `.luminous-float-box`：静置呈现中心渐隐的 `1px` 顶脊镜面微光，悬停浮现微晶细框，`:focus-within` / `.is-active` 时平滑点燃完整空心流光边框与柔光晕（参考 TinySoul 对话输入框）。
4. **一体化 `40px` 无边框 `<TopBar />` 与 `<StageCrest />`**：
   - 集成 `data-tauri-drag-region`、双击最大化、右上角「界面外观（画布/动感/衬线字体）」速调浮层及桌面窗口三键（直接关闭不托管后台），底缘配 `1px` 极光运行态切线。
5. **自然连贯的实时让位拖拽 `<PointerSortable />`**：
   - 基于 Pointer Events + Live-Displacement FLIP，支持 `vertical`、`horizontal`、`grid` 三种布局；拖拽途中相邻元素实时平滑滑开让出真实槽位，松手零闪烁归位，同时彻底避免 HTML5 原生拖拽在 Windows WebView2 下与 Tauri 外部文件拖放冲突。

## 在任意 Vite + TypeScript 项目中接入

1. 在 `tsconfig.json` 中映射路径：
   ```json
   {
     "compilerOptions": {
       "paths": {
         "@desktoolkit/ui": ["../ui/src/index.ts"],
         "@desktoolkit/ui/*": ["../ui/src/*"]
       }
     }
   }
   ```
2. 在 `vite.config.ts` 中添加 alias：
   ```ts
   resolve: {
     alias: { "@desktoolkit/ui": path.resolve(__dirname, "../ui/src") }
   }
   ```
3. 在入口引入样式与主题初始化：
   ```tsx
   import "@desktoolkit/ui/styles/luminous.css";
   import { initLuminousTheme, TopBar, StageBackdropFx, StageCrest } from "@desktoolkit/ui";

   initLuminousTheme("indigo"); // "indigo" | "sky" | "jade"
   ```
