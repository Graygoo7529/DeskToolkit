# DeskPilot

基于 **Tauri 2 + React + TypeScript + Rust + WebView2** 构建的 Windows 双模（内置多标签浏览器 + 全桌面）智能副驾与全双工看屏语音共创工具，原生支持 **OpenAI** 与 **Google Gemini** 双引擎直连协同。

---

## 核心能力

### 1. 三窗口协同架构（内置多标签浏览器 + 右下悬浮领航舱 + 全桌面极光叠加层）
- **内置真实多标签页浏览器（`browser-main`）**：支持独立持久登录态（`browser-profile/`）、可配置主页与搜索引擎、后台 CDP 跨标签页静默通读对比（零切页闪烁）、以及平滑的离线 SoM / A11y 语义与视觉融合感知。
- **跨模式流光悬浮舱（`copilot-pod`，Pod ↔ Orb）**：在「浏览器」与「全桌面」两种舞台间一键切换，平时可折叠为 `64×64` 星辰悬浮球；默认采用录屏与远程桌面友好的离屏矩形遮罩策略（OBS 录屏与远程桌面全程可见无闪烁，亦可切换为 Win32 DWM 硬件隐身）。
- **全桌面穿透叠加层（`desktop-fx`）**：全屏 `WS_EX_TRANSPARENT | WS_EX_LAYERED` 零焦点抢占透明画布，承载平滑贝塞尔彗星鼠标轨迹、多步细粒度荧光划线/光环批注（`①..⑧`）以及可贴屏对照的板书卡片。

### 2. 全双工看屏语音共创（Live Screen Co-Work）与可擦除公式/示意图板书
- **边看边聊、指哪讲哪**：开启实时共创后，低开销共享当前浏览器或全桌面画面（携带鼠标位置与 Win32 UIA / 网页选中文本摘要），支持 `Alt+M` 短按开关麦或长按对讲（PTT），闭麦与关看屏同时生效时自动进入零计费休眠。
- **细粒度流光引导与常亮保活**：副驾开口讲解期间，屏幕上的荧光划线与编号光环自动常亮保活，支持小字光标处 1:1 原生像素高清局部放大核查。
- **可擦除荧光板书（Chalkboard）**：内置离线 KaTeX 数学公式渲染与白名单 `<svg>` 矢量示意图渲染，支持分步追加推导、一键复制代码/公式及投影至屏幕角落对照阅读（`Esc` 快速收回）。

### 3. 四方职责解耦（Human ↔ Live 副驾 ↔ ACP 本地子智能体 ↔ Computer-Use）
- **ACP v1 本地 CLI 子智能体工作台**：支持接入符合 ACP v1 协议的本地命令行智能体，按项目工作区隔离（默认只读调研策略，预置零本地仓库暴露的 `web_research` 公网快查沙箱，用户可按需通过目录选择器挂载本地项目）。
- **动作前独立安全护栏与可控接管**：对提交、删除、支付、系统设置修改等高风险动作自动触发独立判别护栏弹窗审批；运行中支持 `Ctrl+Shift+Space` 全局急停、一键暂停接管、步数预算动态调整与执行轨迹视觉复盘。
- **白盒站点与软件记忆手册（Playbooks）**：以本地 Markdown（`<数据目录>/playbooks/*.md`）沉淀可复用的网站与软件导航经验，支持随时查看、编辑、锁定（Pin）与删除。
- **可选本地 Agent / MCP 回环桥**：默认绑定本机回环 `127.0.0.1:17635`（未设置 `CUA_BRIDGE_TOKEN` 时自动拒绝一切外部写控制请求），供本机其它桌面工具或 MCP 客户端按需桥接。

详细的设计理念与四方协同介绍见 [DeskPilot 介绍文章](../assets/DeskPilot-introduction.md)，实时看屏共创操作说明见 [docs/live-cowork-guide.md](docs/live-cowork-guide.md)。

---

## 配置与本地数据目录

DeskPilot 直接调用 OpenAI 与 Google Gemini 官方原生接口（含 Responses `computer` 循环、Realtime WebSocket / WebRTC 及 Gemini `computer_use` / Live Interactions），无需额外部署中间服务端：

1. **API Key 配置**：启动后点击领航舱右上角 **设置图标**，填入 `OPENAI_API_KEY` 与/或 `GEMINI_API_KEY` 并保存即可即时生效；若启动终端已导出同名环境变量（或项目目录下存在 `.env`），应用也会自动识别继承。
2. **终端代理自动继承**：若当前终端环境配置了 `HTTPS_PROXY`、`HTTP_PROXY` 或 `ALL_PROXY`，Rust 网络层、全双工 WebSocket 与内置 WebView2 会自动沿用该代理（并在本地端口未启动时自动安全回退直连，回环地址始终豁免代理）。
3. **本地数据存放**：默认位于 `%LOCALAPPDATA%\com.desktoolkit.deskpilot`，可在设置面板中一键打开或切换至其他本地目录：
   - `credentials.json`：本地保存的 API Key（明文 JSON，请存放于可信磁盘位置）
   - `browser-prefs.json`：浏览器主页、搜索引擎、安全护栏档位与默认步数预算
   - `browser-profile/` 与 `ui-webview/`：隔离的内置浏览器登录态与界面 WebView2 缓存
   - `playbooks/`：站点与软件操作记忆 Markdown 手册
   - `acp/`：本地 ACP 工作区配置与会话历史

---

## 开发、测试与构建

环境要求：Windows 10/11、Node.js 22+、`pnpm` 10+、Rust stable (`x86_64-pc-windows-msvc`)、Visual Studio C++ Build Tools、WebView2 Runtime。

```powershell
cd DeskPilot
pnpm install --frozen-lockfile

# 运行前端单元测试与生产构建检查
pnpm run test:unit
pnpm build

# 运行 Rust 格式、静态检查与离线单元测试
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib

# 启动桌面开发调试（固定前端端口 1426）
pnpm tauri dev

# 构建 Windows 发布版与安装包
pnpm tauri build
```
