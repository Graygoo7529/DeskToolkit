# DeskToolkit 全面视觉重塑、交互打磨与模块演进执行计划

> 状态：已完成全部实施、构建、单测、E2E 测试与渲染截图巡检打磨（2026-12）
> 范围：跨应用共享视觉与交互组件库（`ui/` · `@desktoolkit/ui`）、`DeskTodo`（含 `/launch` 轻量启动块集成）、`DeskAPI`（原 `APIConfig`）、`DeskAuth`（保留 `DeskFinger` 与 `2FAuth` 既有子项目不动）。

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
