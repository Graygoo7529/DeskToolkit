# DeskToolkit 全面视觉重塑、交互打磨与模块演进执行计划

> 状态：第一轮与第二轮全部设计、实施、构建、单测（84/84）、E2E 测试（57/57）、渲染截图巡检及 `release/*.exe` 产物打包均已完成并核对一致（2026-12）
> 范围：跨应用共享视觉与交互组件库（`ui/` · `@desktoolkit/ui`）、`DeskTodo`（含 `/launch` 启动块、星云启动动画、快捷键配置与可配置后台托盘托管）、`DeskAPI`（原 `APIConfig`）、`DeskAuth`（保留 `DeskFinger` 与 `2FAuth` 既有子项目不动）。

---

## 一、设计目标与核心原则

1. **本地文件契约优先**：
   - `DeskTodo` 所有新块（`/launch`、可折叠 `/todo`、`$$` 公式）仍以人类可读的纯文本 Markdown 保存于独立 `.md` 文件中；
   - `DeskAPI` 新增的 Provider 代理策略使用 `#[serde(default)]` 向后兼容既有 `codex.toml`、`claude.toml`、`apis.toml`，保留 `com.codexconfig.panel` 配置目录标识避免用户数据断层；
   - `DeskAuth` 的「最近使用时间戳」与「前端 PIN 界面锁」严格分层保存在前端本地持久状态（按 `dataDir` 隔离），不向 `accounts/*.json` 注入非标字段，遵守 `#[serde(deny_unknown_fields)]` 与备份纯净性。
2. **Luminous · 纯黑通透深空视觉与流光微晶交互**：
   - 吸收 TinySoul 的四档黑曜明度阶梯（`#060709` 主舞台 / `#0a0c10` 烟熏黑晶顶栏与侧栏 / `#030406` 内凹槽 / `#13151b` 悬浮抬升卡）、互质周期 `180°` 反相恒光通量星辰画布与银星磨砂外框；
   - 提炼并沉淀为**可独立复用、零业务耦合的个人风格前端组件与视觉底座 `ui/`（`@desktoolkit/ui`）**，重点还原 TinySoul 极具辨识度的**镂空 `1px` 极光流光描边按钮（`.btn-aurora-action .aurora-sheath`）**与**顶脊微光 + 悬停/聚焦唤醒完整流光边框的毛玻璃悬浮舱（`.luminous-float-box`）**；
   - 用对齐几何（`40px` 一体化无边框顶栏与单像素水平对齐基准线）、语义微点（`StatusPill`）、`tabular-nums` 等宽数字、双层字体配置（界面字体与护眼阅读墨色分离，支持无衬线与思源宋体切换）引导轻便直觉的交互。
3. **自然连贯的物理手感与极速冷启动**：
   - 统一使用基于 **Pointer Events + 实时位移让位（Live-Displacement FLIP）** 的 `<PointerSortable>` 取代生硬的 HTML5 原生拖拽，同时打通 Tauri 原生外部文件拖放；
   - 通过原生窗口黑曜底色 `#060709`、HTML 首屏骨架内联、首屏 IPC 前置并行与 `180ms` 顶脊微光点亮入场，实现零白闪的干脆启动体验。

---

## 二、阶段一：跨应用共享组件与视觉底座（`ui/` · `@desktoolkit/ui`）

### 2.1 目录组织与跨项目接入方式

为保证各子项目既能独立执行 `pnpm install --frozen-lockfile && pnpm build && pnpm test`（完全兼容现有 CI 与独立打包），又能使 `ui/` 成为一套任何 React + Vite/Tauri 项目均可直接引用的个人风格组件库，建立如下结构：

- `ui/`
  - `package.json`：声明 `@desktoolkit/ui`、`peerDependencies`（`react`、`react-dom`、可选 `@tauri-apps/api`）及独立交互示例预览脚本（`vite` 打开组件画廊）。
  - `README.md`：设计哲学、CSS Token 速查表、流光原语与组件接入说明。
  - `src/styles/luminous.css`：完整 Luminous 视觉系统样式表（CSS 变量、四档黑晶表面、深空星辰/极光/纯净画布与侧栏伪元素星层、三级镂空 `1px` 极光描边 `.aurora-sheath` / `.aurora-sheath-calm` / `.aurora-sheath-hover`、流光主操作按钮 `.btn-aurora-action`、流光悬浮输入/浮层框 `.luminous-float-box`、护眼阅读排版、双层字体栈与减动效媒体查询）。
  - `src/prefs.ts`：跨应用统一的轻量界面偏好管理（正文字体 `sans | serif`、星辰背景动效 `subtle | vivid | off`），持久化于 `localStorage` 并实时同步至 `<html class="dark" data-backdrop="starfield" ...>`。
  - `src/components/StageBackdrop.tsx`：`<StageBackdropFx />`（4 层互质 GPU 合成星层）与 `<StageCrest active={boolean} />`（顶栏下沿 `1px` 晶面切线，繁忙时呈现平缓极光流动）。
  - `src/components/TopBar.tsx`：`40px` 一体化无边框顶栏（集成 `data-tauri-drag-region` 拖拽区、双击最大化/还原、品牌槽、中部导航/状态槽、右侧工具槽、轻量「外观微调（字体/星辰动效）」浮层开关，以及桌面端最小化/最大化/直接关闭窗口按钮，关闭时不转入后台托管）。
  - `src/components/PointerSortable.tsx`：统一拖拽排序组件，支持 `vertical`、`horizontal`、`grid` 三种几何，实现：
    - `pointerdown`（`4px` 激活阈值，零点击延迟）+ `onDragStart` 阻止原生系统位图幽灵；
    - 拖拽中浮卡跟手（`translate3d` + 微抬升阴影 + `.aurora-sheath-calm` 细框），兄弟节点**实时计算位移并经 CSS `transform` 平滑滑开让出落槽**；
    - 容器边缘自动平滑滚屏、松手平滑落位、`Alt + 方向键` 键盘无障碍排序，并保持 `.sortable-item` 与 `draggable={!disabled}` 属性契约。
  - `src/components/Primitives.tsx`：通用微点状态签 `<StatusPill />`、流光按钮 `<AuroraButton />`、微光分段器 `<Segmented />`、固定像素几何开关 `<Switch />`、带顶脊微光的毛玻璃弹窗/抽屉 `<LuminousModal />`。
  - `index.html` & `demo/`：独立的 **Luminous UI 视觉与交互组件示例画廊**，集中展示星辰画布、流光描边按钮、流光悬浮对话框、状态胶囊、排版对比与实时拖拽排序示例，方便未来其他项目直接参考复用。

### 2.2 三应用工程配置接入

- 在 `DeskTodo`、`APIConfig`、`DeskAuth` 的 `tsconfig.json`（`paths`）与 `vite.config.ts`（`resolve.alias` + `server.fs.allow`）中映射 `@desktoolkit/ui` → `../ui/src`；
- 在三应用的 `src-tauri/tauri.conf.json` 中统一配置：
  - `"decorations": false`
  - `"backgroundColor": "#060709"`
  - `DeskTodo` 额外开启 `"dragDropEnabled": true` 以支持从资源管理器直接向 `/launch` 启动块拖入文件夹、程序与文档；
- 在三应用的 `src-tauri/capabilities/default.json` 中补齐无边框窗口所需权限：`core:window:allow-minimize`、`core:window:allow-maximize`、`core:window:allow-unmaximize`、`core:window:allow-toggle-maximize`、`core:window:allow-is-maximized`、`core:window:allow-close`、`core:window:allow-start-dragging`；
- 在三应用的 `index.html` 中预置 `<html lang="zh-CN" class="dark" data-ui-style="luminous" data-backdrop="starfield" data-backdrop-motion="subtle" data-chrome-style="starfield">` 与内联 `#060709` 首屏背景，消除冷启动白闪，并在 `main.tsx` 模块加载期提前发起首屏状态读取。

---

## 三、阶段二：`DeskTodo` 全面打磨与 `/launch` 启动块集成

### 3.1 中文输入法（IME）体验与光标稳定性根治

- **事件隔离**：在 `DeskTodo/src/editor/blocks.tsx` 的 `ReactNodeViewRenderer(BlockView, { stopEvent })` 中增加事件屏障——凡起源于块内输入控件（`input`、`textarea`、`select`、`button`）的 DOM 与组合输入事件（除显式拦截转发的 `Ctrl/Cmd+Z/Y` 外），`stopEvent` 统一返回 `true`，彻底阻止外层 ProseMirror `EditorView` 抢夺焦点、选区或打断 IME 组合态。
- **组合门控行编辑器（`<ImeSafeTextarea>`）**：
  - 维护组件内本地文本缓冲与 `composingRef` 锁；
  - `onCompositionStart` 至 `onCompositionEnd` 期间**完全交由浏览器原生维护输入值与光标选区，不向 ProseMirror 派发 `replace` 事务**，彻底消除拼音未上屏时被同步 `dispatch` 打断导致的 `'` 音节符混入，以及输入中文成对括号 `（）`/`【】` 时光标无法停留在括号中间或连出双括号的问题；
  - `onCompositionEnd`（兼容 Chromium 下 `input` 与 `compositionend` 事件顺序）及非组合态编辑时一次性向 ProseMirror 提交新文本；外部撤销/重做触发更新时，仅当外部文本与最近提交快照不一致时才同步 DOM 值并恢复光标偏移。
- **稳定行身份与顶层渲染减负**：
  - `TodoPaper` 在内存解析层为每行维护稳定 `rowId`（序列化仍为标准 `- [ ] text`），避免回车插行、退格删行和拖拽换序时因 `key={index}` 引发焦点错乱；
  - `NoteEditor.tsx` 在 `editor.view.composing` 期间暂缓全文 `ed.getMarkdown()` 序列化，于 `compositionend` 补齐；`App.tsx` 去掉每次 `transaction` 无差别触发的 `setEditorTick`，改为仅在 `canUndo` / `canRedo` 状态变化时局部更新工具栏。

### 3.2 待办块（`TodoPaper`）：拖动排序、自动换行、折叠/展开

- **自动换行**：待办行输入控件由单行 `<input>` 升级为自适应内容高度的多行折行 `<textarea rows={1}>`（`aria-label="待办内容 N"` 保持不变），长文本自然折行不截断；`Enter` 在下方插入新待办行，粘贴多行文本自动拆分为多条待办。
- **拖动排序**：每行左侧悬停显现六点微晶拖柄，接入 `<PointerSortable axis="vertical">`，拖拽时相邻待办实时平滑滑开让位，松手写入单步可撤销历史；同时支持在待办输入框内按 `Alt + ↑/↓` 快速上下移动当前行。
- **双层折叠/展开**：
  - **块级折叠**：待办纸顶栏左侧提供折叠按钮，收起后仅保留紧凑顶栏（标题、完成计数 `done / total` 与细线进度条），折叠标记轻量持久化于围栏语言串（如 ```` ```todo collapsed ````），标准 Markdown 阅读器完全兼容；
  - **已完成分组折叠**：当块内已完成事项 ≥ 2 条且未处于块折叠态时，可在顶栏切换「收起已完成 / 展开已完成」，在不删除历史记录的前提下保持待办列表聚焦清爽。

### 3.3 网页链接详情浮层（点击/悬浮 → 复制或外部打开）

- 在 `NoteEditor` 中支持**单击正文链接或悬停 `260ms`** 时，通过 Portal 在链接旁弹出 `.luminous-float-box` 微晶链接详情卡：
  - 展示主域名徽标与完整 URL（等宽字体）；
  - 提供 **`[复制链接]`**（即时切换 `✓ 已复制` 状态）与 **`[外部打开 ↗]`** 两个直观按钮；
  - 继续保留 `Ctrl/Cmd + 单击` 直接由系统默认浏览器打开链接；
- 待办块行内若识别到 `https://...` 链接，行尾自动附带一枚小巧的 `[🔗 域名]` 胶囊按钮，点击同样唤出该链接详情浮卡或打开网页。

### 3.4 全局搜索与当前夹搜索切换（标题优先）

- 将工作区顶栏搜索框升级为 `.luminous-float-box` 流光搜索舱，内嵌 **`[此夹 | 全局]`** 范围切换按钮（支持 `Ctrl+K` 快速聚焦搜索框）：
  - **`此夹` 模式**：即时过滤当前夹标签栏，并在有搜索词时按标题优先排序；
  - **`全局` 模式**：检索内存中全部 Note 夹与便签，按 **标题精确/前缀命中 → 标题包含命中 → 章节标题/待办行命中 → 正文全文命中** 四级权重排序，弹出 `.glass-elev` 结果浮层（显示所属夹色点名称、高亮标题与命中正文摘录），支持 `↑/↓` 与 `Enter` 一键跨夹跳转定位。

### 3.5 按标题段复制 + 轻量可收起悬浮大纲

- **按标题段复制（Section Copy）**：
  - 精确切分 Markdown 章节（跳过代码块内部 `#` 注释）：对任意 `H_k` 标题，提取从该标题行起至下一个 `level <= k` 标题前（或文末）的完整 Markdown 段落（含子标题、待办块、公式块、启动块与代码块）；
  - **双入口**：① 编辑器正文内鼠标悬停任意 `H1–H6` 标题时，右侧轻盈浮现「复制本段」微光图标按钮；② 悬浮大纲面板内悬停任意标题行，行尾浮现复制按钮一键复制该段。
- **轻量可收起悬浮大纲（Floating Outline）**：
  - 默认在便签滚动区右侧边缘呈现极简的**无字微晶刻度轨**（按 `H1–H4` 区分线条长短，Scroll-Spy 实时点亮当前阅读章节刻度，零遮挡正文）；
  - 鼠标移入刻度轨或点击工具栏「大纲」按钮固定（Pin）后，展开 `.luminous-float-box` 磨砂大纲卡：支持点击平滑滚动定位（即时编辑态与 Markdown 源码态均支持跳转）及章节段一键复制。

### 3.6 `/launch` 轻量启动块（集成 DeskFinger 核心能力，路线 A）

- **轻量定位**：不包含繁琐的“一键批量启动流水线”与“旧项目导入器”，专注**块内单项一键启动、外部资源直接拖入、拖拽排序、折叠收起与可视化增删改**；原 `DeskFinger` 子目录原样保留。
- **人类可读的 Markdown 围栏语法（`language = "launch"`）**：
  ````markdown
  ```launch
  - folder | 实验仓库 | D:\project\dsp-lab
  - app | VS Code | C:\Program Files\Microsoft VS Code\Code.exe | D:\project\dsp-lab
  - file | 实验报告提纲 | D:\project\dsp-lab\reports\outline.md
  - web | 课程主页 | https://example.edu/dsp
  - command | 启动实验环境 | conda activate dsp\npython preview.py | powershell,keep
  ```
  ````
  （支持块折叠标记 ```` ```launch collapsed ```` 与列表/网格视图标记 `list` / `grid`；字段中的竖线与多行命令安全转义编码，外部编辑器打开依然一目了然。）
- **交互细节**：
  - 在空段落键入 `/` 打开流光斜杠菜单，选择 **「启动台」** 即可插入；
  - 支持将本地文件夹、`.exe` / `.lnk` 应用程序、各类文档直接从 Windows 资源管理器拖入启动块（通过 Tauri `onDragDropEvent` 的物理/逻辑坐标命中对应启动块，若页面仅有一个启动块则可直接投递），自动识别类型并生成卡片；
  - 每张启动卡采用 `.aurora-sheath-hover` 微晶卡片风格：**单击卡片主体即刻启动对应资源/网页/终端命令**；悬停时右上角显现紧凑的 `[编辑]` 与 `[删除]` 按钮，左侧支持 `<PointerSortable>` 丝滑拖拽换序；顶栏支持 `[网格 | 列表]` 切换、`[+ 添加]`（内置五类资源表单与文件/目录浏览按钮）及块折叠/展开。
- **Rust 执行后端**：在 `DeskTodo/src-tauri/src/lib.rs` 新增 `launch_item` 与 `path_kind` 命令——文件夹/文档/`.lnk` 快捷方式/网页经 `tauri_plugin_opener` 打开；可执行程序支持附带参数拉起；Windows 终端命令通过生成临时脚本（PowerShell 使用带 UTF-8 BOM 的 `.ps1`，CMD 自动补齐 `call ` 并使用 Win32 `WideCharToMultiByte(CP_ACP)` 本地代码页编码 `.cmd`，彻底解决中文乱码与管道闪退，且无需新增第三方 crate 依赖）。

### 3.7 代码块星雾语法高亮与 `$$` 公式原样往返

- 普通代码块顶栏增加紧凑的语言选择下拉框与一键复制代码按钮，通过轻量无依赖的多语言词法装饰器（ProseMirror `Decoration.inline`）实时渲染 TinySoul **Muted Mist（星雾）** 低饱和语法色板（覆盖 JS/TS、Python、Rust、Go、C/C++、Shell/PowerShell、JSON、TOML、YAML、SQL、HTML/CSS、Markdown）；
- `DollarMath` 解析 `$$ ... $$` 时记录 `fenceStyle: "dollar"` 属性，序列化回 Markdown 时原样输出 `$$\n...\n$$`（通过 `/math` 插入仍保持兼容）。

---

## 四、阶段三：`DeskAPI`（原 `APIConfig`）更名、修复与探测增强

1. **构建产物与品牌统一为 `DeskAPI`**：
   - `APIConfig/src-tauri/tauri.conf.json` 更新 `"productName": "DeskAPI"`、`"mainBinaryName": "DeskAPI"`、窗口 `"title": "DeskAPI"`，保留 `"identifier": "com.codexconfig.panel"` 以 100% 兼容既有本地配置目录；
   - `APIConfig/src-tauri/Cargo.toml` 增加 `[[bin]] name = "DeskAPI" path = "src/main.rs"`（保留 `[package] name = "apiconfig"` 确保 `Cargo.lock --locked` 无缝通过）；
   - 前端顶栏、页面标题与提示文案统一升级为 `DeskAPI`。
2. **修复 Codex / Claude 页面编辑 Provider 时无法显示已配置 API Key 的问题**：
   - 在 `APIConfig/src-tauri/src/lib.rs` 新增并注册 `get_provider_key(app: AppHandle, scene: Scene, name: String) -> Result<String, String>` 命令；
   - 在 `Modals.tsx`（`ProviderModal`）与 `ClaudeModals.tsx`（`ClaudeProviderModal`）编辑已有 Provider 时自动异步读取真实 Key 填入输入框（初始 `type="password"` 遮挡，不再显示空白），点击 `[显示]` 即可直接查看或编辑已配置的 Key，并附带一键 `[复制]` 按钮。
3. **Provider 与 API Probe 账号级独立地区代理配置 + 纯净直连修复**：
   - 在 `network.rs` 定义 `ProxyMode`（`global` 跟随全局 [默认] / `on` 启用代理 / `off` 强制直连），提供 `ProxySettings::resolve(ProxyMode)`；并在 `network::client` 未启用代理时显式调用 `.no_proxy()`，防止 Windows 系统环境变量/系统代理隐式劫持直连请求；
   - 在 `Provider` 与 `ApiAccount` 数据结构中以 `#[serde(default)]` 增加 `proxy_mode: ProxyMode` 字段，贯穿 `ProviderModal`、`ClaudeProviderModal`、`ApiAccountModal`（提供 `[跟随全局 | 启用代理 | 强制直连]` 三态分段选择器）及 `inspect_provider`、`probe_api_account`、`check_api_model` 所有探测链路；当某项显式设为 `启用代理` 或 `强制直连` 时在卡片上展示低调的微点胶囊提示。
4. **可用模型查询体验增强**：
   - **API Probe 页**：点击可用模型行时，**在触发该模型可用性探测的同时自动将 remote `model.id` 复制到剪贴板**，给出轻量状态提示与行内已复制微光反馈；
   - **Codex / Claude 详情抽屉模型发现列表**：点击任意模型项即可一键复制该 remote `model.id`（空闲态不插入多余可见文字，保持干净排版与既有测试契约）。
5. **Luminous 视觉与交互全面对齐**：
   - 换装一体化 `40px` `TopBar`、深空星辰舞台与烟熏黑晶面板；顶部 `[Codex | Claude | API Probe]` 采用微光分段胶囊；主要操作按钮（如 `应用`、`刷新`）采用 `.btn-aurora-action .aurora-sheath` 流光描边风格，搜索框与待应用提示卡采用 `.luminous-float-box` 顶脊微光风格；列表排序全面接入 `<PointerSortable>`。

---

## 五、阶段四：`DeskAuth` 交互升级、默认最近排序与前端 PIN 锁

1. **查看密码时顺带复制密码**：
   - 在 `AccountDetail.tsx` 中，当密码处于隐藏状态（`password === null`）点击「显示密码」按钮时：读取并展示明文密码的同时，**顺带调用剪贴板复制该密码**，将下方 `[复制密码]` 按钮同步点亮为 `已复制` 状态并弹出轻量通知（若剪贴板写入偶发失败不影响密码正常显示；再次点击隐藏密码时不重复写剪贴板）。
2. **新增并默认启用「按最近排序」**：
   - 在 `search.ts` 的 `accountSorts` 首项新增 `{ value: 'recent', label: '最近使用' }`，并将应用初始默认排序设为 `'recent'`；
   - 在前端本地持久层（`localStorage` 的 `deskauth.recent.v1`，按 `dataDir` 隔离）记录账户最近一次发生**快速复制密码、查看（并复制）密码、点击复制密码、或点击复制 2FA 动态验证码**的时间戳；
   - 排序比较器优先按最近使用时间戳降序排列，尚未产生使用记录的账户自然回退至按平台名称/用户名稳定排序；操作当前选中账户时自动锁定 `selected` ID，确保详情面板绝不因列表重排而意外切走。
3. **前端 PIN 输入解锁（长期未打开/重启验证 + 错误暂时锁定）**：
   - 新增独立的前端安全模块 `pinLock.ts` 与 `<PinLockScreen />`、`<PinSettingsModal />`（不加密后端 `accounts/*.json` 明文存储）：
     - 配置与锁定状态持久化于 `localStorage`（`deskauth.pin.v1`：含 `enabled`、随机 `salt`、SHA-256 `pinHash`、`pinLength` [4~6 位]、`idleMinutes` [`5 / 15 / 30 / 60 分钟 / 仅重启时`]、`failedAttempts`、`lockedUntil`、`lastActiveAt`），当前会话解锁凭证存于 `sessionStorage`；
     - **触发验证场景**：① 开启 PIN 后每次重新启动应用；② 窗口隐藏/失焦或无操作超过 `idleMinutes` 后重新回到前台；③ 用户点击顶栏 `🔒` 按钮一键手动锁定；
     - **防爆破暂时锁定**：输错 PIN 时触发柔和横向抖动反馈；连续错误达 **5 次暂时锁定界面 60 秒**（8 次锁 5 分钟，10 次锁 15 分钟），`lockedUntil` 持久化于 `localStorage`，刷新页面无法绕过倒计时；
     - **视觉呈现**：锁屏界面采用深空星辰全幅画布 + 居中 `.luminous-float-box` 毛玻璃微晶解锁舱 + 圆点指示槽与微晶数字键帽（同时支持实体键盘直接输入，输满位数自动校验解锁）。
4. **Luminous 视觉全面打磨**：
   - 换装一体化 `40px` `TopBar`（集成时间状态、锁屏设置/一键锁屏、关联查询、数据管理与窗口控制键）、烟熏黑晶账户侧栏、流光描边主操作按钮及 `tabular-nums` 大字号 TOTP 动态验证码倒计时环。

---

## 六、验证、核对与界面巡检清单

- [x] **共享底座 `ui/`（`@desktoolkit/ui`）**：TypeScript 严格类型校验零告警，内置 `index.html` + `demo/Showcase.tsx` 组件画廊示例页面与完整 `README.md` 说明，支持跨项目独立复用。
- [x] **`DeskTodo` 验证**：
  - [x] `pnpm build`（`tsc && vite build`，含 `katex` / `tiptap` 独立代码分包优化冷启动）通过；
  - [x] `cargo fmt` 与 `cargo test --manifest-path src-tauri/Cargo.toml --locked`（**17 / 17** 项单测，含参数解析与路径类型推断）全部通过；
  - [x] Playwright 端到端测试 **14 / 14** 全部通过：涵盖全部既有交互与外部冲突存储测试，以及新增的待办行内中文 IME 组合输入（防 `'` 混入、连打双括号移入内部拼音上屏光标零跳尾）、待办拖拽/自动换行/已完成收起与整块折叠、网页链接详情浮层复制/打开、全局/此夹标题优先搜索与跨夹跳转、按标题段复制与悬浮大纲、`/launch` 启动块五类资源增删改与排序持久化测试；
  - [x] 截图巡检主编辑区、待办块、`/launch` 启动块、全局搜索浮层、代码块 Muted Mist 星雾高亮与悬浮大纲，修复了全局搜索浮层层叠透印与悬浮大纲标尺热区包裹细节。
- [x] **`DeskAPI`（原 `APIConfig`）验证**：
  - [x] `pnpm build` 通过，Tauri 产物与 Cargo `[[bin]]` 目标统一命名为 `DeskAPI`（`DeskAPI.exe`），保留 `com.codexconfig.panel` 本地配置目录向后兼容；
  - [x] `cargo fmt` 与 `cargo test --manifest-path src-tauri/Cargo.toml --locked`（**45 / 45** 项单测，含分来源 `ProxyMode` 覆盖全局开关及 `.no_proxy()` 直连保障）全部通过；
  - [x] Playwright 端到端测试 **24 / 24** 全部通过：涵盖全部既有回归与额度方案测试，以及新增的 Codex/Claude 编辑 Provider 自动回显已配置密钥、分来源地区代理三态策略、点击模型行检测可用性的同时自动顺带复制远程模型 ID 测试；
  - [x] 截图巡检 Codex/Claude 配置页、Provider 编辑弹窗与 API Probe 页，校准了共享状态微点色阶令牌。
- [x] **`DeskAuth` 验证**：
  - [x] `pnpm build`、`cargo fmt --check`、`cargo test --manifest-path src-tauri/Cargo.toml --locked`（**21 / 21** 项单测）全部通过；
  - [x] Playwright 端到端测试 **18 / 18** 全部通过：涵盖全部既有账户、备份、联网校时与 TOTP 测试，以及新增的「查看密码顺带自动复制」、「默认按最近使用排序且保持当前查看账户不跳变」、「前端 PIN 界面锁（重启重新验证、闲置超时锁定与连续 5 次输错冷却暂时锁定且刷新不可绕过）」测试；
  - [x] 截图巡检账户主界面、2FA 动态验证码圆环卡片与深空星辰 PIN 解锁幕布，打磨了解锁舱提示文案与辅助键对比度。

---

## 七、实施核对与关键工程记录

1. **输入法组合与光标选区稳定性**：通过 `<ImeSafeTextarea>` 本地缓冲 + `composingRef` 门控隔离 ProseMirror 同步事务，同时移除了会在同一 `16ms` 动画帧覆盖方向键或输入法成对括号回退光标的延迟 `requestAnimationFrame(setSelectionRange)`，配合 TipTap 原生 `NodeView.ignoreMutation` 与自定义 `stopEvent` 事件屏障，确保块内中文连续拼音与成对括号输入顺滑无闪烁。
2. **自然拖拽与外部文件拖放共存**：`<PointerSortable>` 在 `onDragStart` 中取消原生系统位图幽灵拖拽（避免与 Tauri `dragDropEnabled: true` 外部文件拖入事件冲突），改用 Pointer Events 驱动静态槽位 `12%` 边缘迟滞命中与兄弟节点实时 `translate3d` 让位动画，兼容鼠标拖拽与 `Alt + 方向键` 无障碍排序。
3. **非侵入式本地数据契约**：`DeskTodo` 的 `/launch`、折叠态与 `$$` 公式完全序列化为人类可读的标准 Markdown 围栏；`DeskAPI` 的 `proxy_mode` 采用 `#[serde(default)]` 无损读取旧 TOML；`DeskAuth` 的最近使用记录与前端 PIN 锁严格保存在前端隔离存储，零污染 `accounts/*.json`；`DeskFinger` 与 `2FAuth` 既有子项目按约定保持原样未改动。


---

## 八、第二轮精细化空间呼吸、深空星幕、流光色系与交互增强执行计划（Round 2）

### 8.1 共享底座升级（`ui/` · `@desktoolkit/ui`）

1. **一体化无边框顶栏加高（`40px → 46px`）与扩展插槽**：
   - 将 `ui/src/styles/luminous.css` 中 `--lm-topbar-h` 升级为 **`46px`**（水平内边距 `12px → 16px`）；
   - 顶栏内部图标按钮、分段胶囊高度升至 `30px–32px`，品牌徽标升至 `24px`，右上角最小化/最大化/关闭按钮热区升至 `34px × 30px`；
   - `TopBar` 新增 `showTypographyOptions?: boolean`（开启完整排版参数面板）、`appearanceExtras?: ReactNode`（允许宿主应用在外观与偏好浮层注入如「快捷键配置」、「启动动画开关」、「关闭后后台托管开关」等轻量扩展项）及 `closeTitle?: string`（后台托管开启时动态提示“隐藏到系统托盘”）。
2. **深空星辰画布 2.0 与全局微晶滚动条**：
   - 提升 `.luminous-stage` 与 `.chrome-sidebar` / `.chrome-header` 的底层星点清晰度层次（底星半径提升至 `0.72px–1.05px`、不透明度提升至 `0.34–0.52`，配合 4 层互质星芒、十字四角星辉 `4-point star glint` 与顶底双角低饱和靛青星云晕染），使 `subtle` 微动模式下在常规桌面显示器上即可清晰感知深邃星幕；
   - 统一设计 `5px` 悬浮微晶胶囊滚动条：常态极淡（`rgba(255, 255, 255, 0.07)`），容器悬停浮现微晶光泽（`0.18`），拖拽激活透出淡靛紫光晕。
3. **跨应用水平滑轨组件 `<HorizontalScrollStrip />`**：
   - 彻底隐藏原生横向滚动条（`scrollbar-width: none`），拦截垂直滚轮（`wheel` 事件 `deltaY`）并经 `requestAnimationFrame` 阻尼插值映射为**丝滑水平惯性滚动动效**；
   - 基于 `ResizeObserver` 与 `scroll` 实时检测左右溢出，动态施加左右边缘 `mask-image` 渐隐羽化遮罩，并在容器外侧浮现流光滑行箭头 **`‹` / `›`**（点击平滑滑行可视宽度的 `62%`）；支持激活子项变化时自动平滑滚入可视区。
4. **精细排版偏好令牌（`prefs.ts`）**：
   - `LuminousPrefs` 扩展并持久化：
     - `proseSize`: `13 | 14 | 15 | 16 | 17`（默认 `15` px，绑定 `--lm-prose-size`）
     - `proseLeading`: `"compact" | "comfort" | "airy"`（映射 `1.56 | 1.76 | 1.94`，默认 `"comfort"`，绑定 `--lm-prose-leading`）
     - `codeSize`: `12 | 13 | 14 | 15`（默认 `13` px，绑定 `--lm-code-size`）
     - `canvasMode`: `"starveil" | "sheet"`（默认 `"starveil"` 星幕无界，可选 `"sheet"` 微晶纸页，同步至 `<html data-canvas-mode="...">`）。

### 8.2 `DeskTodo` 空间重构、星幕无界画布、快捷键配置、星云启动动画与后台托盘托管

1. **`/launch` 启动台单行空态提示**：
   - 将 `LaunchBlock.tsx` 空态说明浓缩为紧凑单行提示：`⚡ 拖入文件夹、应用、文档或点击上方「＋ 添加」，亦支持网页与终端命令一键启动`。
2. **移除二级夹名行（`.workspace-head`），操作全面上移至 `46px` 顶栏**：
   - 删除 `.workspace-head`，释放纵向空间；
   - **顶栏中部/左中槽**：呈现当前 Note 夹色点胶囊与 `<FolderMenu />`（`⋯` 触发按钮保持 `aria-label="便签夹选项"`；下拉菜单通过 `createPortal(..., document.body)` 渲染，避免被 `.chrome-header` 的 `overflow: hidden` 裁切）；
   - **顶栏右侧工具槽**：提供紧凑的 **`🔍` 搜索图标按钮**（`aria-label="搜索便签"`，当存在激活过滤词时高亮提示），点击或按搜索快捷键向下弹出 Portal `.luminous-float-box` **悬浮搜索舱**（保留 `aria-label="搜索当前 note 夹"` 输入框、`[此夹 | 全局]` 切换胶囊及标题优先实时结果列表，`Escape` 或点击外部收起）。
3. **便签标签栏水平滚动组件与溢出速览**：
   - 将 `<nav class="note-tabs">` 置入 `<HorizontalScrollStrip />` 中，滚轮即可带缓动动效平滑左右巡航便签；
   - 左右滑行箭头 `‹` / `›` 与溢出便签速览菜单按钮（`▾ N`，当便签发生横向溢出时自动显现，点击弹出当前夹全部便签列表一键直达）置于 `<nav class="note-tabs">` 外部同级槽位，既保证交互优雅又 100% 兼容 `.note-tabs button` 语义选择器。
4. **「星幕无界」阅读画布与无框悬浮笔记头**：
   - 默认 `data-canvas-mode="starveil"`：取消铺满右侧的厚重 `.note-sheet` 暗盒遮挡，采用借鉴 TinySoul 的**中央水平羽化黑曜阅读轻纱**（两侧 `0% → 16%` 渐隐全透明直露深空星辰，中央 `840px` 阅读列柔黑托底保证极高文字对比度），配合融合式无框悬浮笔记工具头，让深空星辰从顶栏贯通至正文左右留白；
   - 正文与代码块接入 `--lm-prose-size`、`--lm-prose-leading`、`--lm-code-size` 动态排版变量。
5. **习惯快捷键支持与缩略快捷键配置面板**：
   - 默认内置用户习惯快捷键：
     - **向前切换便签**：`Shift+Escape`
     - **向后切换便签**：`Ctrl+Tab`
     - **唤出顶栏搜索**：`Ctrl+K`
   - 新增轻量快捷键模块 `shortcuts.ts`（持久化于 `localStorage` `desktodo.shortcuts.v1`）：在顶栏偏好浮层内提供**缩略快捷键录制行**（点击键帽进入「按键录制…」，按下任意组合键即刻绑定，附一键恢复默认按钮）。
6. **深空星云轻量启动动画（`<NebulaLaunchSplash />`）**：
   - 冷启动时呈现约 `880ms` 的 GPU 合成星云绽放动画：双轨极光星环旋转聚拢、四角星芒点亮品牌晶徽与流光字标；
   - 一旦首屏数据读取完成（`starting === false`），遮罩立即置为 `pointer-events: none`（绝不阻塞用户即时点击或自动化测试交互）并以微放大星雾消散过渡融入主舞台深空星辰；可在顶栏偏好中开关启动动画。
7. **可配置关闭后后台系统托盘托管（`配置后支持后台托管`）**：
   - `DeskTodo/src-tauri/Cargo.toml` 启用 `tauri = { version = "2", features = ["tray-icon"] }`（复用 `Cargo.lock` 既有离线依赖）；
   - `DeskTodo/src-tauri/src/lib.rs` 扩展 `Config` 增加 `#[serde(default)] close_to_tray: bool`（默认 `false`，完全向后兼容既有 `desktodo-config.json`），新增 `set_close_to_tray`、`hide_to_tray`、`exit_app` 命令与动态系统托盘 `TrayIconBuilder`（左键单击唤出并聚焦主窗口，右键菜单提供「显示 DeskTodo」与「退出 DeskTodo」）；
   - 当用户开启「关闭按钮最小化到系统托盘（后台托管）」后：点击顶栏 `×` 或按 `Alt+F4` 时自动保存视图与未落盘编辑并隐藏至系统托盘，不销毁进程；从托盘右键点击「退出 DeskTodo」时安全落盘并彻底退出进程。

### 8.3 `DeskAuth` 正统流光统一、纯净解锁舱、深空透光与炫酷右侧密码舱 HUD

1. **纯净 PIN 解锁界面**：移除 `PinLockScreen.tsx` 中 `"支持键盘数字键直接输入 · 本地前端保护"` 提示文案，将解锁徽标与圆点槽统一切换为正统靛紫天青流光风格。
2. **全面切换正统 Indigo-Violet-Sky 流光描边体系**：
   - `DeskAuth/src/main.tsx` 由 `initLuminousTheme('jade')` 切换为正统 `initLuminousTheme('indigo')`；
   - 将侧栏微光、主操作按钮、激活态分段胶囊与悬停描边全面收敛至 `#818cf8 → #a78bfa → #38bdf8` 正统流光描边（仅在“已复制”瞬态确认与安全校时正常点上保留语义翠绿）。
3. **深空星辰透出增强与右侧「炫酷密码舱 HUD」重塑**：
   - 左右主面板调整为轻透烟晶（`rgba(9, 11, 16, 0.50)` + 轻度背景模糊与 `1px` 镜面高光边），让深空星辰在画布背景与面板微透间清晰可见；
   - **星云身份头栏（Hero Identity Header）**：融合账户专属色 `--account-color` 与靛紫极光的角落星云辉光 + 顶脊流光切线 + 立体刻面徽章；
   - **分格发光 2FA 动态令牌舱（`TotpCard.tsx`）**：将 6/8 位动态验证码渲染为**独立发光微晶数字格（Segmented Lumen Digits）**（DOM 文本仍严格保持 `'123 456'` / `'0065 4321'` 空格分组契约），配双轨渐变发光倒计时圆环（末 5 秒琥珀绯红脉冲预警）与悬停流光描边；
   - **密码明文光谱着色（`AccountDetail.tsx`）**：揭示密码时按字符类别着色（字母清亮银白、数字天青 `#7dd3fc`、符号淡紫 `#c4b5fd`），既具科技美感又便于分辨 `0/O`、`1/l/I`（DOM 连续文本保持不变）。

### 8.4 `DeskAPI` 流光色彩协调、轻透星幕布局与探测仪表盘精修

1. **正统流光色系统一**：
   - 取消 Provider 卡片整圈高饱和红/绿/黄边框染色，改为统一的微晶细边 + `.aurora-sheath-hover` 正统流光悬停描边，连通健康度统一交由发光微点（`health-dot`）与低饱和语义微签承载；
   - 顶栏 `[Codex | Claude | API Probe]` 场景胶囊与全局代理开关统一对齐 Indigo-Violet-Sky 流光微晶视觉。
2. **轻透星幕布局与仪表盘质感提升**：
   - 降低 `.provider-pane`、`.target-pane`、`.api-accounts`、`.api-detail` 的遮光不透明度与过度模糊，提升深空星辰与四角星芒的画布透出度；
   - 优化待应用引导舱（`.apply-context`）、订阅额度圆环（增加细腻径向辉光与镜面内环）以及可用模型双列探测网格的间距与复制流光反馈。

### 8.5 第二轮实施核对清单（Round 2 Verification Checklist）

- [x] `ui/`：`46px` 顶栏、深空星辰 2.0、微晶滚动条、`<HorizontalScrollStrip />`（隐藏原生横向滚动条、滚轮阻尼水平滑行、左右边缘渐隐与流光箭头）及精细排版偏好令牌（`proseSize`、`proseLeading`、`codeSize`、`canvasMode`）全部落地并通过三应用严格 TypeScript 编译；
- [x] `DeskTodo`：单行 `/launch` 空态提示、彻底移除 `.workspace-head`（当前夹胶囊 + Portal 级 `FolderMenu` 与点击/快捷键展开的 `.luminous-float-box` 悬浮搜索舱全面上移至 `46px` 顶栏）、标签水平滚轮动效滑轨与溢出便签速览菜单、星幕无界阅读画布（两侧直露深空星辰 + 中央水平羽化黑曜阅读轻纱 + 融合无框笔记头，可选切换微晶纸页）、字号/行距/代码字号实时配置、`Shift+Escape`（向前）/`Ctrl+Tab`（向后）/`Ctrl+K`（搜索）快捷键与点击键帽录制面板、非阻塞 `<NebulaSplash />` 深空星云轻量启动动画、以及基于 Tauri v2 `tray-icon` 的可配置关闭后后台系统托盘托管全部落地——通过 `pnpm build`、`cargo test --locked`（**18 / 18**）与 Playwright 全量 E2E（**15 / 15**）；
- [x] `DeskAuth`：去掉 PIN 解锁界面前端保护说明、全面由 `jade` 绿光切换为正统 Indigo-Violet-Sky 流光描边体系、轻透烟晶面板提升深空星辰透出度、右侧升级为星云身份头栏 + 分格发光 2FA 动态令牌舱（Segmented Lumen Digits + 渐变倒计时圆环）+ 密码明文光谱字符着色（字母/数字/符号区分色，严守 DOM 连续文本契约）——通过 `pnpm build`、`cargo test --locked`（**21 / 21**）与 Playwright 全量 E2E（**18 / 18**）；
- [x] `DeskAPI`：色彩架构全面对齐正统 Indigo-Violet-Sky 流光（取消整圈高饱和红绿黄卡片边框，改由发光微点与低饱和微签承载）、轻透烟晶双栏布局大幅增强深空星辰画布透出率、升级 `46px` 顶栏胶囊与探测仪表盘质感——通过 `pnpm build`、`cargo test --locked`（**45 / 45**）与 Playwright 全量 E2E（**24 / 24**）；
- [x] 渲染截图巡检三应用第二轮界面效果（并据此精修了顶栏夹选项图标对比度与仅在「此夹」过滤态展示顶栏筛选胶囊的交互细节），重新编译 `DeskTodo.exe`、`DeskAPI.exe`、`DeskAuth.exe` 并更新至 `D:\project\DeskToolkit\release\`。

---

## 9. 第三轮细节打磨与能力扩展（Round 3 Detail Refinements & Vault Expansion）

围绕用户第三轮反馈，对跨应用共享顶栏热区与弹窗合成稳定性，以及 `DeskTodo`、`DeskAuth`、`DeskAPI` 的视觉细节与实用能力进行精细收口：

### 9.1 跨应用共享 UI 底座（`ui/`）

1. **`52px` 一体化顶栏与宽幅窗口控制热区**：
   - 将 `--lm-topbar-h` 由 `46px` 进一步提升至 **`52px`**，顶栏右侧内边距收窄至 `5px`、工具图标升至 `34×34px`；
   - 右上角最小化 / 最大化 / 关闭按钮（`.lm-win-btn`）点击热区显著扩大至 **`46px × 42px`**，消除边缘点击盲区；同步将顶栏外观设置浮层锚点调整至 `top: 58px`。
2. **彻底消除弹窗输入框打字时外框边缘闪烁**：
   - 根因定位：`.modal` / `.drawer` 同时叠加 `overflow: auto`、`backdrop-filter: blur(...)` 与 `.luminous-float-box:focus-within::before`（`inset: -1px` + `mask-composite: exclude` 伪元素蒙版），导致在 Chromium / WebView2 下每次按键输入都会触发外层蒙版边框重合成闪烁（见于 `DeskTodo`「新建 note 夹」与 `DeskAPI`「添加目标」）；
   - 修复方案：在 `ui/src/styles/luminous.css` 中对 `.modal.luminous-float-box` 与 `.drawer.luminous-float-box` 关闭 `:focus-within` 下的 `inset: -1px` `mask-composite` 动态伪元素及边框过渡，改用静态高透微晶细边 + 顶脊内嵌流光高光切线（`::after`），保留聚焦质感的同时彻底消除打字闪烁。

### 9.2 `DeskTodo` 启动呼吸感、检索默认全局、单行斜杠注释与流光待办纸

1. **启动动画最小时长与智能早退**：
   - `<NebulaSplash />` 绽放最小时长由 `460ms` 提升至 **`1080ms`**（配 `480ms` 星雾消散，提供约 `1.56s` 从容的深空视觉间隙）；
   - 同时支持首屏就绪后的**首次点击或按键即刻触发平滑消散**，兼顾静赏呼吸感与零等待速记。
2. **侧栏悬浮轻量描边与极简顶栏布局**：
   - 左侧 Note 夹列表项（`.folder`）与底部数据目录按钮（`.storage-button`）接入 `.aurora-sheath-hover` 与淡靛紫悬停描边（`rgba(165, 180, 252, 0.20)`）；
   - 移除顶栏中央重复展示的当前夹名胶囊，将 `⋯`（`<FolderMenu />`）移至顶栏右侧工具区并增强 `more` 三点图标笔触清晰度，悬浮下拉菜单改为右对齐 Portal 锚定。
3. **检索默认全局 + `/` 斜杠菜单启动台单行注释 + 流光待办质感**：
   - 顶栏搜索默认作用域改为 **全局（`global`）**，开箱即可跨夹按标题优先检索；
   - 按 `/` 唤出的插入菜单宽度优化至 `308px` 且描述行强制单行不折行，启动台说明精炼为单行 `"文件夹、应用、文档、网页与命令一键启动"`；
   - 待办纸（`.todo-paper`）与 GFM 任务列表彻底告别刺眼翠绿：进度条（`.paper-progress i`）、题头徽记及复选框（`.paper-row input[type="checkbox"]`）全面换装与流光描边按钮同源的 **Indigo-Violet-Sky 渐变微晶质感、镜面内高光与银白勾选符**。

### 9.3 `DeskAuth` 冷静配色隔离、流光 `Tab` 自动补齐与聚焦登录/2FA 的紧凑布局

1. **去除右侧顶光、限定平台专属色仅作用于头像**：
   - 移除右侧详情舱顶部的刺眼径向亮光（`.detail-pane::before`）；
   - `--account-color` 严格保留在左右两侧的平台头像徽标（`.avatar` / `.avatar.large`）以维持平台辨识度，左侧激活行与右侧详情头栏不再叠加头像背景染色，统一采用纯净 Indigo-Violet 微晶边框。
2. **统一流光描边自动补齐浮层（`<AutocompleteInput />`）与检索快捷键**：
   - 新增通用 Portal `.luminous-float-box` 自动补齐组件 `AutocompleteInput.tsx`，全面替换原有的原生浏览器 `<datalist>`（侧栏「检索平台」、表单「平台」与「分组」）；支持 **`Tab` 键直接采纳高亮建议**、`↑`/`↓` 切换、`Escape` 收起；
   - 新增 **`Ctrl+P`** 与非输入态 **`/`** 快捷键一键展开并聚焦左侧「检索平台」（输入框内附 `Ctrl+P` 键帽提示）。
3. **右侧面板聚焦「登录信息 + 2FA」并收紧底部留白**：
   - 放大核心的「登录信息」与「账户 2FA 认证」双主卡字号、内边距与视觉权重；
   - 将平台主页链接与标签整合为紧凑的单行快捷胶条（`.detail-quick-strip`）；
   - 移除底部稀疏占位的三列宽表，将 `创建 · 更新 · 密钥更新` 时间戳浓缩为左下角单行微晶胶囊（`.detail-timestamps-inline`），与右下角「删除账户」同处紧凑底栏（`.detail-footer-bar`）。

### 9.4 `DeskAPI` 启动时密码锁与非探测「密钥备忘」专页

1. **可选启动时密码锁（`startupLock.ts` + `StartupLock.tsx`）**：
   - 支持配置 `4–64` 位任意字符启动密码（Web Crypto 随机盐 + SHA-256 本地校验摘要）与可选闲置重锁时长（仅启动验证 / 15 分钟 / 30 分钟 / 60 分钟），连续 5 次输错触发 60 秒冷却保护；
   - 锁定时在挂载业务面板前以深空星辰流光密码舱拦截，未解锁前绝不加载 Provider 列表或发起任何后台网络探测；顶栏右侧提供「启动锁」配置与一键锁定入口。
2. **专用于静态记录的「✦ 密钥备忘」页面（`VaultPanel.tsx` + `vault.toml`）**：
   - 顶栏新增第四个主页面 **`✦ 密钥备忘`**，持久化于数据目录 `vault.toml`（纳入 `directory_report` 有效目录识别，与 `panel.toml` / `probe.toml` 同级共存），**全程零网络探测**，专用于收纳各类无需/不便在线探测的服务端点（如 Tavily、Serper、OSS、Webhook、向量库等）；
   - 支持记录**名称、使用场景分类（内置常用场景流光补齐建议，顶部自动汇总场景筛选胶囊）、接口 URL（支持空 URL 纯 Key 记录）、API Key / Token 及多行使用场景与环境变量详细注释**；
   - 左侧支持关键词/场景复合筛选与指针拖拽排序，右侧提供明文光谱着色查看（自动顺带复制 Key）、一键复制 URL、一键复制 Key 及**一键复制 `.env` 环境变量注释片段**。

### 9.5 第三轮实施核对清单（Round 3 Verification Checklist）

- [x] `ui/`：`52px` 顶栏、`46×42px` 宽幅最小化/最大化/关闭热区，以及 `.modal` / `.drawer` 输入框打字防边缘闪烁修复全部落地；
- [x] `DeskTodo`：`1080ms + 480ms` 星云启动动画最小时长（兼支持交互早退）、侧栏悬浮轻量描边、移除顶栏夹名并将清晰化 `⋯` 移至右侧、检索默认全局、`/` 斜杠菜单启动台单行注释、以及流光描边按钮质感的待办进度条与勾选框全部落地——通过 `pnpm build` 与 Playwright 全量 E2E（**15 / 15**）；
- [x] `DeskAuth`：去除右侧顶部亮光、头像专属色与选中/头栏背景解耦、`<AutocompleteInput />` 流光描边建议浮层（`Tab` 应用 + `Ctrl+P` / `/` 快捷键）、以及聚焦登录/2FA + 单行紧凑底部时间戳布局全部落地——通过 `pnpm build` 与 Playwright 全量 E2E（**18 / 18**）；
- [x] `DeskAPI`：添加目标弹窗输入防闪烁、可选启动时密码锁（含启动拦截与冷却保护）、以及零网络探测的 `vault.toml`「✦ 密钥备忘」页面（URL + Key + 使用场景分类与详细注释 + `.env` 片段复制 + 拖拽排序）全部落地——通过 `pnpm build`、`cargo test --locked`（**46 / 46**）与 Playwright 全量 E2E（**25 / 25**）；
- [x] 全套渲染截图视觉巡检通过，并重新编译 `DeskTodo.exe`、`DeskAPI.exe`、`DeskAuth.exe` 同步至 `D:\project\DeskToolkit\release\`。

---

## 10. 第四轮精雕细琢：离线可变字体家族、星环免回车解锁、视觉焦点与极速交互（Round 4 Final Polish）

### 10.1 全套离线可变字体内嵌（`Inter Variable` + `JetBrains Mono Variable` + `思源宋体 Noto Serif SC`）

1. **跨应用离线字体底座（`@desktoolkit/ui`）**：
   - 在 `ui/src/styles/fonts/` 内嵌 `inter-latin-wght-normal.woff2`（`48 KB`）与 `jetbrains-mono-latin-wght-normal.woff2`（`40 KB`），由 Vite 自动哈希打包进三个应用产物，确保任意 Windows 机器开箱即享统一的现代无衬线与等宽数字/代码字形；
   - 在 `DeskTodo/public/fonts/` 内嵌 TinySoul 同款 **`NotoSerifSC-VariableFont_wght.ttf`（思源宋体可变字体，`200–900` 字重）** 及 `OFL.txt`，彻底避免未安装思源字体的 Windows 回退到锯齿感较强的旧版 `SimSun`（中易宋体）。
2. **「思源宋体 / 全局思源宋」三级排版切换与光学字重校准**：
   - 外观面板「字体风格」升级为 **`[现代无衬线 | 思源宋体 | 全局思源宋]`**（兼容原 `sans` / `serif` 并新增 `noto_all`）：可选仅正文启用思源宋体，或像 TinySoul 默认那样将界面与正文统一设为温润人文的思源宋体；
   - 同步 TinySoul 光学可变字重参数：全局思源宋 UI 字重 `445`，正文 `438`（`letter-spacing: 0.006em`），标题 `h1–h4` `605`，强调 `strong/th` `545`。

### 10.2 双应用统一「星环微晶密码舱」与免回车即时解锁（`DeskAuth` & `DeskAPI`）

1. **视觉升级（`lm-vault-lock-card` + `lm-orbital-crest`）**：
   - 解锁卡片背后铺设呼吸态双色星云背光（`.lm-lock-nebula-halo`），顶部配备双轨反向微旋星环、双星芒光点与立体微晶锁具核心（`.lm-orbital-crest`）及顶脊流光高光切线；
   - `DeskAuth` 将原有的 `12px` 小圆点升级为 **`36×42px` 微晶符文凹槽（`.pin-slot`）**：当前待输入位亮起靛青底光标，已输入位绽放径向星芒光核。
2. **免回车毫秒级自动解锁与中文输入法防拦截**：
   - `DeskAuth` 新增自动聚焦的隐藏 `type="password"` 输入护盾（强制 Windows 中文输入法保持英文数字直通态，避免候选框吞键需按回车上屏）+ `Digit0–9` / `Numpad0–9` 物理键码双通道捕获 + `isPinQuickMatch` 无损比对，输完最后一位正确 PIN **即时流光解锁，无需按回车**；
   - `DeskAPI` 启动密码锁同步接入 `isStartupPasswordQuickMatch` 静默摘要比对（输入途中前缀不扣尝试次数），打完最后一个正确字符同样**免回车自动解锁**（输错后按回车或点击按钮才计次提示）。

### 10.3 `DeskAuth` 核心板块黄金视觉焦点下沉与纯键盘极速查码流

1. **核心板块（密码 + 2FA）下沉至黄金焦点带**：
   - 将平台主页 URL 与标签上移收拢进顶部 `.detail-header`，使账户身份信息一处闭环；
   - 在头栏与「登录信息 + 账户 2FA 认证」双主卡之间引入 **`0.42 : 1` 弹性光学留白（`.detail-focal-cushion`）**，使密码与 2FA 自然下沉落入面板 `35%–52%` 的黄金视觉焦点区，内容较多时自动收紧并顺畅滚动。
2. **纯键盘极速查码流**：
   - 非输入框焦点下支持 **`↑` / `↓` 切换左侧账户**、**`Ctrl+C`（无选中文本时）直接复制当前账户 2FA 验证码（无 2FA 则自动复制密码）**、**`Ctrl+Shift+C` 直接复制密码**，配合 `Ctrl+P` 检索 + `Tab` 补齐实现全程免鼠操作。

### 10.4 `DeskTodo` 干脆启动时长与代码块一键复制 & `DeskAPI` 备忘环境变量名

1. **`DeskTodo`**：
   - `<NebulaSplash />` 默认时长由 `1080ms + 480ms` 精简至 **`560ms + 300ms`（合计约 `0.86s`）**，兼具星云点亮呼吸感与干脆利落的启动节奏；
   - 普通 Markdown 代码块右上角升级为带文字反馈的流光描边 **「复制 / ✓ 已复制」** 微钮（`.code-copy-btn`）。
2. **`DeskAPI`**：
   - 「✦ 密钥备忘」（`vault.toml`）新增可选字段 **`env_key`（环境变量名，如 `TAVILY_API_KEY`）**：详情头栏以天青等宽微签展示，点击「复制 `.env`」时直接输出项目真实使用的 `TAVILY_BASE_URL="..."` 与 `TAVILY_API_KEY="..."`（留空则按名称自动推断）。

### 10.5 第四轮实施核对清单（Round 4 Verification Checklist）

- [x] `ui/` & 字体资产：离线内嵌 `Inter Variable`、`JetBrains Mono Variable` 与 `Noto Serif SC`（思源宋体可变字体），支持 `[现代无衬线 | 思源宋体 | 全局思源宋]` 切换与光学字重校准，以及共享星环微晶密码舱视觉体系；
- [x] `DeskTodo`：`560ms + 300ms` 轻快星云启动时长、真实思源宋体渲染、普通代码块悬停流光「复制 / ✓ 已复制」微钮全部落地——通过 `pnpm build` 与 Playwright 全量 E2E（**15 / 15**）；
- [x] `DeskAuth`：密码与 2FA 核心双卡下沉至黄金视觉焦点、星环微晶凹槽 PIN 锁界面美化、中文输入法防拦截 + 免回车即时自动解锁、以及 `↑`/`↓` + `Ctrl+C` + `Ctrl+Shift+C` 纯键盘查码流全部落地——通过 `pnpm build` 与 Playwright 全量 E2E（**18 / 18**）；
- [x] `DeskAPI`：星环微晶启动锁美化与免回车即时自动解锁、`vault.toml` 可选环境变量名（`env_key`）与精准 `.env` 片段复制全部落地——通过 `pnpm build`、`cargo test --locked`（**46 / 46**）与 Playwright 全量 E2E（**25 / 25**）；
- [x] 全套渲染截图巡检通过，并重新编译最新 `DeskTodo.exe`、`DeskAPI.exe`、`DeskAuth.exe` 同步至 `D:\project\DeskToolkit\release\`。

---

## 11. 第五轮打磨：零位移基准锚定、侧栏冒泡动效、宽幅字号/字间距滑轨与外部链接修复（Round 5 Horizon & Typography Polish）

### 11.1 `DeskAuth` 右侧「零位移水平基准线」与左侧轻便「冒泡」重排动画

1. **右侧面板彻底消除切换跳跃（`ΔY = 0px`）**：
   - **恒定头栏高度（`86px`）**：将网址微胶囊与标签单行内联融入头栏副标题行（`.detail-sub-row`），使 `.detail-header` 不再随有无网址/标签伸缩高度；
   - **固定黄金焦点高度**：将头栏下方的动态 `flex-grow` 留白改为固定 `36px` 黄金焦点顶距，切断下方联系方式/备注多寡对上方核心板块位置的反向推挤；
   - **双主卡等高锁定（`min-height: 249px`）与圆环平滑衔接**：统一锁定「登录信息」与「账户 2FA 认证（含空态与 6/8 位态）」高度，并对 2FA 倒计时 `<circle>` 按账户生命周期独立锚定、将切换加载态占位统一为等宽圆点，使切换任意账户时头栏、核心双卡与下方关联联系方式起始 Y 轴 **`ΔY = 0px` 纹丝不动**。
2. **左侧列表轻便 FLIP「冒泡」上浮动画**：
   - 当显示密码、复制密码或复制 2FA 验证码刷新「最近使用」顺序时，基于 `useLayoutEffect` + Web Animations API 计算位移差：目标账户带微晶天青描边（`.is-bubbling`）轻盈上浮冒泡至列表顶部，相邻条目同步丝滑避让。

### 11.2 宽范围流光滑轨排版组（`12–24px` 字号 + 可调字间距）与 `DeskTodo` 专注阅读

1. **微晶流光滑轨 + `− / +` 步进排版组（`@desktoolkit/ui`）**：
   - 将正文字号扩展至 **`12px – 24px`**（`1px` 连续步进）、代码块字号扩展至 **`11px – 20px`**、正文行距扩展至 **`1.45× – 2.20×`**；
   - 新增可调 **「字间距（`--lm-prose-tracking`）」**（**`-0.020em` ~ `+0.100em`**，`0.005em` 精度，思源宋体下自动叠加 `+0.006em` 光学微距）；点击任意单行数值可复位该项默认，右上角提供一键 **「重置排版」**；
   - **代码与公式严格字距隔离**：对 `pre`、`code`、`.ordinary-code`、`.markdown-source`、`.katex` 强制 `letter-spacing: 0 !important`，确保大字距下代码缩进对齐与数学公式毫不变形。
2. **`DeskTodo` 沉浸专注模式（`Ctrl+\`）与底栏待办摘要**：
   - 顶栏品牌旁新增侧栏折叠微钮及快捷键 **`Ctrl+\`**，一键平滑收起左侧 Note 夹栏；
   - 底部状态栏自动汇总当前便签内待办进度（如 `即时编辑 · 173 字符 · 待办 1/3`，全部完成时泛起翠绿高亮）。
3. **修复 `DeskTodo` 网页链接外部浏览器打开问题**：
   - 根因定位：Tauri v2 `tauri-plugin-opener` 中仅声明 `"opener:allow-open-url"` 时前端 JS 默认 URL 允许域为空（`allow: []`），导致前端直接调用 `openUrl(url)` 被 ACL 拦截；
   - 修复方案：在 `DeskTodo/src-tauri/src/lib.rs` 新增经协议白名单（`http://`、`https://`、`mailto:`）校验的原生命令 `open_external_url` 直接调用 `app.opener().open_url(...)`，同时在 `capabilities/default.json` 补齐 `"opener:default"` 与 `"opener:allow-default-urls"`，并在悬浮框与 `Ctrl+Click` 上做好默认导航拦截，彻底打通正文链接与待办行内链接的外部浏览器唤起。

### 11.3 `DeskAPI` 四个主标签页外框与双栏分割线统一对齐

- 消除 `API Probe` 与 `密钥备忘` 外层多余边距，使 `Codex / Claude / API Probe / 密钥备忘` 四个主页面的外框顶底左右四边 100% 像素级对齐，并统一 `API Probe` 与 `密钥备忘` 的 `minmax(268px, .30fr) minmax(0, .70fr)` 双栏分割基准线，切换主标签时加入 `130ms` 无位移纯透明度微过渡。

### 11.4 第五轮实施核对清单（Round 5 Verification Checklist）

- [x] `ui/`：`12–24px` 正文字号、`11–20px` 代码字号、`1.45–2.20×` 行距与 `-0.02~+0.10em` 字间距流光滑轨步进器及一键重置排版全部落地；
- [x] `DeskTodo`：代码/公式字距隔离、`Ctrl+\` 侧栏一键收起专注模式、底栏待办进度摘要、以及 Rust `open_external_url` 外部浏览器唤起修复全部落地——通过 Rust 单测（**19 / 19**）与 Playwright 全量 E2E（**15 / 15**）；
- [x] `DeskAuth`：右侧恒定 `86px` 头栏 + 固定黄金焦点高度 + `249px` 等高核心双卡（实测跨账户切换 **`ΔY = 0px`** 零跳动）与左侧列表 FLIP 轻便冒泡动画全部落地——通过 Playwright 全量 E2E（**18 / 18**）；
- [x] `DeskAPI`：四主标签外框与分栏分割线对齐及无位移平滑切换全部落地——通过 Playwright 全量 E2E（**25 / 25**）；
- [x] 渲染截图巡检通过，并重新编译最新 `DeskTodo.exe`、`DeskAPI.exe`、`DeskAuth.exe` 同步至 `D:\project\DeskToolkit\release\`。
