import { strict as assert } from "node:assert";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import { LiveBatches } from "../src/LiveBatch.ts";
import {
  parseSafeSvgAst,
  renderLatexToSafeHtml,
  splitCurrencySafeInlineMath,
} from "../src/chalkboardFormat.ts";
import {
  OpenAiWebRtcCoWorkSession,
  clampToLiveAppendBudget,
  estimateConservativeLiveTokens,
} from "../src/VoiceDuplexController.ts";

const tool = (response_id, call_id) => ({
  type: "response.output_item.done",
  response_id,
  item: { type: "function_call", call_id, name: "describe_screen_state", arguments: "{}" },
});
const done = id => ({ type: "response.completed", response: { id } });

test("batches wait for completion, isolate interleaved responses and ignore replays", t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const errors = [];
  const batches = new LiveBatches(message => errors.push(message));
  assert.deepEqual(batches.accept("a", tool("1", "A")), []);
  t.mock.timers.tick(500);
  batches.accept("b", tool("2", "C"));
  batches.accept("a", tool("1", "A"));
  batches.accept("a", tool("1", "B"));
  assert.deepEqual(batches.accept("a", done("1")).map(c => c.call_id), ["A", "B"]);
  assert.deepEqual(batches.accept("a", done("1")), []);
  assert.equal(batches.busy, true);
  t.mock.timers.tick(15000);
  assert.equal(errors.length, 1);
  assert.deepEqual(batches.accept("b", done("2")), []);
  assert.equal(batches.busy, false);
});

test("cancelled responses cannot execute their tools", () => {
  const batches = new LiveBatches(assert.fail);
  batches.accept("d", tool("1", "X"));
  batches.accept("d", { type: "response.cancelled", response_id: "1" });
  assert.deepEqual(batches.accept("d", done("1")), []);
  assert.equal(batches.busy, false);
});

test("observation stays resilient to smooth scroll and hash updates, exposes normalized fallback on node replacement, and revokes on cross-path navigation", () => {
  const script = readFileSync(new URL("../src-tauri/src/observation.js", import.meta.url), "utf8");
  const button = innerText => ({
    innerText, tagName: "BUTTON", isConnected: true, disabled: false,
    getAttribute: () => null, contains(el) { return this === el; },
    getBoundingClientRect: () => ({ left: 100, top: 80, width: 120, height: 40 }),
  });
  const a = button("保存"), b = button("返回");
  const env = {
    location: { href: "https://example.test/page" }, innerWidth: 640, innerHeight: 480,
    scrollX: 0, scrollY: 0, window: {}, document: { visibilityState: "visible" },
  };
  const observe = vm.runInNewContext(script, env);
  const first = observe([a, b], "1");
  assert.equal(first.get("e1"), a);

  // Smooth scrolling and hash/query updates on the same origin+path stay valid
  env.scrollY = 500;
  assert.equal(first.get("e1"), a);
  env.location.href = "https://example.test/page#section-2";
  assert.equal(first.get("e1"), a);

  // A new observation supersedes the previous observation table
  const next = observe([b], "2");
  assert.equal(first.get("e1"), null);
  assert.equal(next.get("e1"), b);

  // Dynamic SPA button text updates stay valid while connected & enabled
  b.innerText = "发布";
  assert.equal(next.get("e1"), b);

  // If SPA replaces/disconnects the node, get() returns null while fallback() supplies normalized coordinates
  b.isConnected = false;
  assert.equal(next.get("e1"), null);
  const fb = next.fallback("e1");
  assert.ok(fb && Math.abs(fb.u - 160 / 640) < 1e-6 && Math.abs(fb.v - 100 / 480) < 1e-6);

  // Navigating to a different pathname revokes both get() and fallback()
  env.location.href = "https://example.test/other";
  assert.equal(next.get("e1"), null);
  assert.equal(next.fallback("e1"), null);
});

test("eye-only wake mutes before negotiation; close requires a server receipt", async t => {
  const events = [];
  const track = { enabled: true, stop() { this.enabled = false; } };
  const mic = { getAudioTracks: () => [track], getTracks: () => [track] };
  const channel = {
    readyState: "open",
    addEventListener(type, cb) { this[type] = cb; },
    send(raw) {
      const packet = JSON.parse(raw);
      events.push(packet);
      if (packet.type === "session.close") this.message({data:'{"type":"session.closed"}'});
    },
    close() {},
  };
  const fake = {
    window: {
      setTimeout, clearTimeout, setInterval, clearInterval,
      __TAURI_INTERNALS__: { invoke: async (cmd, args) => {
        events.push({cmd, args});
        return { live_id: 7, answer_sdp: "fixture" };
      } },
    },
    document: { createElement: () => ({}) },
    navigator: { mediaDevices: { getUserMedia: async () => mic } },
    RTCPeerConnection: class {
      iceGatheringState = "complete";
      addTrack(t) { assert.equal(t.enabled, false); }
      addEventListener() {}
      addTransceiver() { return {sender:{replaceTrack:async () => {}}}; }
      createDataChannel() { return channel; }
      createOffer() { return { sdp:"mock" }; }
      setLocalDescription(offer) { this.localDescription = offer; }
      setRemoteDescription() {
        assert.equal(track.enabled, false);
        channel.message({data:'{"type":"session.started"}'});
      }
      close() {}
    },
  };
  for (const [key,value] of Object.entries(fake)) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, {configurable: true, value});
    t.after(() => previous ? Object.defineProperty(globalThis, key, previous) : delete globalThis[key]);
  }
  const rtc = new OpenAiWebRtcCoWorkSession();
  rtc.setScreenWatch = async () => assert.equal(track.enabled, false);
  await rtc.start("mock", true, undefined, true, undefined, true);
  rtc.sendSubconsciousStep("中".repeat(2399) + "尾");
  assert(events.some(e => e.content?.endsWith("尾")));
  channel.message({ data: '{"type":"session.input_transcript.delta","delta":"先别动鼠标"}' });
  await new Promise(resolve => setTimeout(resolve, 0));
  assert(events.some(e => e.args?.update?.userSpeaking === true));
  await rtc.setMuted(true);
  assert(events.some(e => e.args?.update?.userSpeaking === false));
  await rtc.parkForZeroCostSleep();
  const closed = events.findIndex(e => e.args?.update?.closeConfirmed);
  assert(closed > events.findIndex(e => e.type === "session.close"));
  assert(events.findIndex(e => e.cmd === "live_enter_zero_cost_sleep") > closed);
  assert.equal(events[closed].args.update.liveId, 7);
});

test("muted stationary screen enters power-saving auto-standby after 75s while open-mic waits 180s", async t => {
  let nowMs = 1_000_000;
  const origNow = Date.now;
  Date.now = () => nowMs;
  t.after(() => { Date.now = origNow; });

  const invokeCalls = [];
  const fakeWindow = {
    setTimeout, clearTimeout, setInterval, clearInterval,
    __TAURI_INTERNALS__: {
      invoke: async (cmd, args) => {
        invokeCalls.push({ cmd, args });
        if (cmd === "live_capture_cowork_frame") {
          return { scene_hash: "static_scene_1", width: 640, height: 360, jpeg_b64: "", selected_text: "", context_line: "Browser: test" };
        }
        return {};
      },
    },
  };
  const prevWin = Object.getOwnPropertyDescriptor(globalThis, "window");
  Object.defineProperty(globalThis, "window", { configurable: true, value: fakeWindow });
  t.after(() => prevWin ? Object.defineProperty(globalThis, "window", prevWin) : delete globalThis.window);

  const rtc = new OpenAiWebRtcCoWorkSession();
  rtc.ready = true;
  rtc.screenSharing = true;
  rtc.muted = true;
  rtc.canvas = { width: 640, height: 360, getContext: () => null };
  rtc.videoTransceiver = { sender: { replaceTrack: async () => {} } };
  rtc.dc = { readyState: "open", send() {} };

  // Seed initial scene hash at t = 1_000_000
  await rtc.pumpOneCoworkFrame();
  assert.equal(rtc.screenSharing, true);

  // At +60s while muted: still sharing (< 75s)
  nowMs += 60_000;
  await rtc.pumpOneCoworkFrame();
  assert.equal(rtc.screenSharing, true);

  // At +76s while muted: enters autoStandby (> 75s)
  nowMs += 16_000;
  await rtc.pumpOneCoworkFrame();
  assert.equal(rtc.screenSharing, false);
  assert.equal(rtc.autoStandby, true);

  // Unmuted session at +100s stationary: stays active (< 180s)
  const rtcOpen = new OpenAiWebRtcCoWorkSession();
  rtcOpen.ready = true;
  rtcOpen.screenSharing = true;
  rtcOpen.muted = false;
  rtcOpen.canvas = { width: 640, height: 360, getContext: () => null };
  rtcOpen.videoTransceiver = { sender: { replaceTrack: async () => {} } };
  rtcOpen.dc = { readyState: "open", send() {} };
  await rtcOpen.pumpOneCoworkFrame();
  nowMs += 100_000;
  await rtcOpen.pumpOneCoworkFrame();
  assert.equal(rtcOpen.screenSharing, true);
});

test("clampToLiveAppendBudget keeps mixed CJK/code/path appends strictly under 500 tokens while preserving head and tail", () => {
  const dense =
    "[ACP 调研索引 · 项目=WorkspaceDocs · session_id=acp_12 · turn_id=turn_9]: " +
    "路径 C:\\Workspaces\\Docs\\notes\\smith2026.md | 规则: `category: papers` / $x_i + y_j$ / ①⇢②⇢③ 🚀 ".repeat(40) +
    "最终结论：采用三段式自然推进。";
  const clampedThk = clampToLiveAppendBudget(dense, 360);
  const clampedCmt = clampToLiveAppendBudget(dense, 320);

  assert(estimateConservativeLiveTokens(clampedThk) <= 360);
  assert(estimateConservativeLiveTokens(clampedCmt) <= 320);
  assert(clampedThk.startsWith("[ACP 调研索引"));
  assert(clampedThk.endsWith("最终结论：采用三段式自然推进。"));
});

test("parseSafeSvgAst whitelists clean chalkboard vector geometry while stripping scripts, foreignObject, event handlers, and external URLs", () => {
  const maliciousSvg = `
    <svg viewBox="0 0 360 180" width="360" height="180" onload="alert(1)">
      <script>alert('xss')</script>
      <foreignObject width="100" height="100"><div>bad html</div></foreignObject>
      <rect x="16" y="20" width="120" height="56" rx="8" fill="#0f172a" stroke="#38bdf8" onclick="steal()" />
      <line x1="136" y1="48" x2="210" y2="48" stroke="#2dd4bf" stroke-width="2" />
      <a href="javascript:alert(2)"><circle cx="240" cy="48" r="24" fill="url(https://evil.example/payload)" /></a>
      <text x="32" y="52" fill="#e2e8f0" font-size="13">ACP ⇢ CUA</text>
    </svg>
  `;
  const ast = parseSafeSvgAst(maliciousSvg);
  assert.ok(ast, "valid <svg> root should parse into SafeSvgNode AST");
  assert.equal(ast.tag, "svg");
  assert.equal(ast.attrs.viewBox, "0 0 360 180");
  assert.equal(ast.attrs.onload, undefined);

  const walkTags = node => [node.tag, ...node.children.flatMap(walkTags)];
  const allTags = walkTags(ast);
  assert.ok(!allTags.includes("script"), "must strip <script>");
  assert.ok(!allTags.includes("foreignObject"), "must strip <foreignObject>");
  assert.ok(!allTags.includes("a"), "must strip <a> link wrapper");
  assert.ok(allTags.includes("rect"));
  assert.ok(allTags.includes("line"));
  assert.ok(allTags.includes("text"));

  const rectNode = ast.children.find(c => c.tag === "rect");
  assert.equal(rectNode.attrs.onclick, undefined);
  assert.equal(rectNode.attrs.stroke, "#38bdf8");
});

test("splitCurrencySafeInlineMath and renderLatexToSafeHtml preserve $0.07 currency prose while rendering offline KaTeX formulas", () => {
  const currencyLine = "Video billing drops from $0.07/min to $0.05/min (saving \\$12), while $\\alpha_1 + \\beta_2 = 1$ holds.";
  const tokens = splitCurrencySafeInlineMath(currencyLine);
  const mathTokens = tokens.filter(t => t.kind === "math");
  const textJoined = tokens.filter(t => t.kind === "text").map(t => t.value).join("");

  assert.equal(mathTokens.length, 1, "currency $0.07 and $0.05 must NOT be misparsed as inline LaTeX");
  assert.equal(mathTokens[0].tex, "\\alpha_1 + \\beta_2 = 1");
  assert.ok(textJoined.includes("$0.07/min to $0.05/min"));
  assert.ok(textJoined.includes("$12"), "escaped \\$12 should unescape cleanly to literal $12");

  const html = renderLatexToSafeHtml("\\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}", true);
  assert.ok(html && html.includes("katex"), "offline KaTeX should render formula HTML");
  assert.ok(!html.includes("<script"), "KaTeX trust:false output must never contain <script>");
});
