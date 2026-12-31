import { test, expect, type Page } from "@playwright/test";

async function start(page: Page) {
  await page.goto("/");
  await page.getByRole("button", { name: "开始使用", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "便签正文", exact: true })).toBeVisible();
  await expect(page.getByTestId("nebula-launch-splash")).toHaveCount(0);
}
async function setMarkdown(page: Page, content: string) {
  await page.getByRole("button", { name: "查看 Markdown", exact: true }).click();
  await page.getByRole("textbox", { name: "Markdown 源码", exact: true }).fill(content);
  await page.getByRole("button", { name: "返回即时编辑", exact: true }).click();
}
async function raw(page: Page) {
  await page.getByRole("button", { name: "查看 Markdown", exact: true }).click();
  const value = await page.getByRole("textbox", { name: "Markdown 源码", exact: true }).inputValue();
  await page.getByRole("button", { name: "返回即时编辑", exact: true }).click();
  return value;
}

test("first launch is one inbox and paper with a compact reading surface", async ({ page }, testInfo) => {
  const errors: string[] = [];
  page.on("pageerror", e => errors.push(e.message));
  await start(page);
  await expect(page.locator(".folder")).toHaveCount(1);
  await expect(page.locator(".note-tabs button")).toHaveCount(1);
  await expect(page.getByRole("region", { name: "待办纸", exact: true })).toHaveCount(1);
  expect(await page.locator(".note-document").evaluate(el => parseFloat(getComputedStyle(el).fontSize))).toBe(15);
  await expect(page.getByText("保持流动")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "复制 note", exact: true })).toHaveCount(0);
  await page.screenshot({ path: testInfo.outputPath("desktodo-main.png") });
  expect(errors).toEqual([]);
});

test("last note and reading position restore after reopening", async ({ page }) => {
  await start(page);
  await page.getByRole("button", { name: "新建便签", exact: true }).click();
  await page.getByRole("textbox", { name: "便签标题", exact: true }).fill("恢复页面");
  const lines = Array.from({ length: 90 }, (_, index) => `第 ${index + 1} 行内容`).join("\n\n");
  await setMarkdown(page, `# 恢复页面\n\n${lines}`);
  const scroll = page.locator(".document-scroll");
  await scroll.evaluate(el => {
    el.scrollTop = el.scrollHeight;
    el.dispatchEvent(new Event("scroll", { bubbles: true }));
  });
  await page.waitForTimeout(250);
  const savedTop = await scroll.evaluate(el => el.scrollTop);
  expect(savedTop).toBeGreaterThan(0);
  await page.reload();
  await expect(page.getByRole("textbox", { name: "便签标题", exact: true })).toHaveValue("恢复页面");
  await expect.poll(() => scroll.evaluate(el => el.scrollTop), { timeout: 5000 }).toBeGreaterThan(0);
});

test("markdown input becomes formatted and stays editable with undo, IME and refresh", async ({ page }) => {
  await start(page);
  await page.getByRole("button", { name: "新建便签", exact: true }).click();
  const body = page.getByRole("textbox", { name: "便签正文", exact: true });
  await body.click();
  await page.keyboard.type("# A heading");
  await expect(body.locator("h1")).toHaveText("A heading");
  await page.keyboard.press("Enter");
  await page.keyboard.type("**bold** ");
  await expect(body.locator("strong")).toHaveText("bold");
  // Insert a composed Chinese phrase; input rules must not intercept IME confirmation.
  await body.dispatchEvent("compositionstart", { data: "" });
  await page.keyboard.insertText("中文输入");
  await body.dispatchEvent("compositionend", { data: "中文输入" });
  await expect(body).toContainText("中文输入");
  await page.getByRole("button", { name: "撤销", exact: true }).click();
  await page.getByRole("button", { name: "重做", exact: true }).click();
  await expect(body).toContainText("中文输入");
  await expect(page.locator(".save-status")).toHaveText("5 秒后自动保存");
  await expect(page.locator(".save-status")).toHaveText("已保存", { timeout: 8000 });
  await page.reload();
  // Default selection is inbox's first note; choose saved second note.
  await page.locator(".note-tabs button").last().click();
  await expect(body.locator("h1")).toHaveText("A heading");
  expect(await raw(page)).toContain("**bold**");
});

async function openSlashMenuInNewNote(page: Page) {
  await start(page);
  await page.getByRole("button", { name: "新建便签", exact: true }).click();
  const body = page.getByRole("textbox", { name: "便签正文", exact: true });
  await expect(body).toHaveText("");
  await body.click();
  await expect(body).toBeFocused();
  await body.press("/");
  const menu = page.getByRole("menu", { name: "插入内容" });
  await expect(menu).toBeVisible();
  return { body, menu };
}

test("slash opens at the caret, dismisses on typing/click, and mouse/keyboard insert works", async ({ page }) => {
  const { body, menu } = await openSlashMenuInNewNote(page);
  const caret = await body.evaluate(el => {
    const range = window.getSelection()!.getRangeAt(0).cloneRange();
    const r = range.getBoundingClientRect();
    return { top: r.bottom, left: r.left, doc: el.getBoundingClientRect().top };
  });
  const box = (await menu.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(caret.top);
  expect(Math.abs(box.x - caret.left)).toBeLessThan(12);
  await page.keyboard.type("a");
  await expect(menu).not.toBeVisible();

  // A slash after existing text must start in a new, empty paragraph.
  await body.press("Enter");
  await expect(body.locator("p")).toHaveText(["/a", ""]);
  await body.press("/");
  await expect(menu).toBeVisible();
  await page.getByRole("menuitem", { name: /待办纸/ }).click();
  await expect(page.getByRole("region", { name: "待办纸", exact: true })).toBeVisible();
  expect(await raw(page)).toContain("```todo");

  // A fresh paragraph can host a second, independent block.
  await body.click(); await page.keyboard.press("Control+End");
  await page.keyboard.type("/");
  await expect(menu).toBeVisible();
  await page.keyboard.press("ArrowDown"); await page.keyboard.press("Enter");
  await expect(page.locator(".katex")).toBeVisible();
  await page.getByRole("textbox", { name: "公式内容" }).fill("\\frac{a}{b}");
  await expect(page.locator(".katex .mfrac")).toBeVisible();
  expect(await raw(page)).toContain("\\frac{a}{b}");
});

test("todo paper edits, adds empty rows, clears only its own tasks, and supports undo", async ({ page }) => {
  await start(page);
  await setMarkdown(page, "```todo\n- [ ] first\n- [x] done\n```\n\n```todo\n- [x] keep\n```\n\n```js\n- [x] literal\n```");
  const papers = page.getByRole("region", { name: "待办纸", exact: true });
  const first = papers.nth(0);
  await first.getByRole("textbox", { name: "待办内容 1", exact: true }).fill("新的任务");
  await first.getByRole("textbox", { name: "待办内容 1", exact: true }).press("Enter");
  await expect(first.getByRole("textbox")).toHaveCount(3);
  await expect(first.getByRole("textbox").nth(1)).toBeFocused();
  await first.getByRole("textbox").nth(1).fill("");
  await expect(first.getByRole("textbox")).toHaveCount(3);
  await first.getByRole("textbox").nth(1).fill("second");
  await first.getByRole("checkbox").first().check();
  await first.getByRole("button", { name: "清除已完成", exact: true }).click();
  await expect(first.getByRole("textbox")).toHaveCount(1);
  await expect(first.getByRole("textbox").first()).toHaveValue("second");
  await expect(papers.nth(1).getByRole("textbox")).toHaveValue("keep");
  await expect(page.locator(".ordinary-code")).toContainText("- [x] literal");
  await page.getByRole("button", { name: "撤销", exact: true }).click();
  await expect(first.getByRole("textbox")).toHaveCount(3);
  await first.getByRole("button", { name: "删除待办 2", exact: true }).click();
  await expect(first.getByRole("textbox")).toHaveCount(2);
  await first.getByRole("button", { name: "添加待办", exact: false }).click();
  await first.getByRole("textbox").last().fill("last");
  const md = await raw(page);
  expect(md).toContain("- [x] 新的任务");
  expect(md).toContain("- [ ] last");
  expect(md).toContain("- [x] keep");
  expect(md).toContain("```js");
  await page.reload();
  await expect(page.getByRole("region", { name: "待办纸", exact: true }).first().getByRole("textbox").last()).toHaveValue("last");
});

test("legacy workspace migrates intact; folder creation and switching do not lose edits", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => localStorage.setItem("desktodo-workspace-v1", JSON.stringify({ clusters: [{ id: "old", name: "旧工作", icon: "✦", color: "#89abcd", notes: [{ id: "note", title: "原便签", content: "# 旧笔记\n\n- [ ] 待办", color: "#89abcd", updatedAt: 123 }] }] })));
  await page.reload();
  await page.getByRole("button", { name: "迁入便签并开始", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "便签标题", exact: true })).toHaveValue("原便签");
  await expect(page.locator(".note-document h1")).toHaveText("旧笔记");
  await page.getByRole("button", { name: "新建 note 夹", exact: true }).click();
  await page.getByRole("textbox", { name: "Note 夹名称", exact: true }).fill("新工作");
  await page.getByRole("button", { name: "保存", exact: true }).click();
  await page.getByRole("textbox", { name: "便签标题", exact: true }).fill("第二张");
  await page.locator(".folder").first().click();
  await expect(page.getByRole("textbox", { name: "便签标题", exact: true })).toHaveValue("原便签");
  await page.locator(".folder").last().click();
  await expect(page.getByRole("textbox", { name: "便签标题", exact: true })).toHaveValue("第二张");
  expect(await page.evaluate(() => localStorage.getItem("desktodo-workspace-v1"))).toContain("旧笔记");
});

test("clipboard copies markdown without making a duplicate; read failure keeps the data", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await start(page);
  await page.getByRole("button", { name: "复制便签内容", exact: true }).click();
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied).toContain("```todo");
  await expect(page.locator(".note-tabs button")).toHaveCount(1);
  await page.evaluate(() => localStorage.setItem("desktodo-workspace-v2", "{ broken"));
  await page.reload();
  await expect(page.getByRole("heading", { name: "暂时无法读取便签" })).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem("desktodo-workspace-v2"))).toBe("{ broken");
});

test("folders and notes reorder with keyboard, and folder deletion is explicit", async ({ page }) => {
  await start(page);
  await page.locator(".new-note").click();
  await page.getByRole("textbox", { name: "便签标题", exact: true }).fill("Second");
  await page.locator(".new-note").click();
  await page.getByRole("textbox", { name: "便签标题", exact: true }).fill("Third");
  const notes = page.locator(".note-tabs button");
  await expect(notes).toHaveCount(3);
  await notes.last().locator("..").press("Alt+ArrowUp");
  await expect(notes.nth(1)).toHaveText("Third");

  await page.locator(".sidebar-label button").click();
  await page.locator(".modal input").fill("Archive");
  await page.locator(".modal .primary").click();
  await expect(page.locator(".folder")).toHaveCount(2);
  const options = page.getByRole("button", { name: "便签夹选项", exact: true });
  const menu = page.getByRole("menu", { name: "Archive的便签夹操作", exact: true });
  await options.click();
  await expect(page.getByRole("menuitem", { name: "重命名 note 夹", exact: true })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("menuitem", { name: "删除 note 夹", exact: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).not.toBeVisible();
  await expect(options).toBeFocused();
  await options.click();
  await page.getByRole("button", { name: "搜索便签", exact: true }).click();
  await expect(menu).not.toBeVisible();
  await page.keyboard.press("Escape");
  await options.click();
  await page.keyboard.press("Shift+Tab");
  await expect(menu).not.toBeVisible();
  await expect(options).toBeFocused();
  await options.click();
  await page.getByRole("menuitem", { name: "重命名 note 夹", exact: true }).click();
  await page.getByRole("textbox", { name: "Note 夹名称", exact: true }).fill("Archive renamed");
  await page.getByRole("button", { name: "保存", exact: true }).click();
  await expect(page.locator(".folder").last()).toContainText("Archive renamed");
  await expect(options).toBeFocused();
  await options.click();
  await page.screenshot({ path: "test-results/desktodo-folder-menu.png" });
  await page.getByRole("menuitem", { name: "删除 note 夹", exact: true }).click();
  await expect(page.locator(".modal")).toContainText("Archive renamed");
  await expect(page.locator(".modal")).toContainText("永久");
  await page.locator(".modal .button:not(.danger-solid)").click();
  await expect(page.locator(".folder")).toHaveCount(2);
  await page.getByRole("button", { name: "便签夹选项", exact: true }).click();
  await page.getByRole("menuitem", { name: "删除 note 夹", exact: true }).click();
  await page.locator(".modal .danger-solid").click();
  await expect(page.locator(".folder")).toHaveCount(1);
});

test("dragging folders and notes persists their order without switching the active note", async ({ page }) => {
  await start(page);
  const title = page.getByRole("textbox", { name: "便签标题", exact: true });
  await title.fill("First");
  await page.getByRole("button", { name: "新建便签", exact: true }).click();
  await title.fill("Second");
  const tabs = page.locator(".note-tabs button");
  await tabs.last().dragTo(tabs.first());
  await expect(tabs).toHaveText(["Second", "First"]);
  await expect(title).toHaveValue("Second");

  await page.getByRole("button", { name: "新建 note 夹", exact: true }).click();
  await page.getByRole("textbox", { name: "Note 夹名称", exact: true }).fill("Archive");
  await page.getByRole("button", { name: "保存", exact: true }).click();
  await title.fill("Archive note");
  const folders = page.locator(".folder");
  await folders.last().dragTo(folders.first());
  await expect(folders.first()).toContainText("Archive");
  await expect(title).toHaveValue("Archive note");
  await page.reload();
  await expect(folders.first()).toContainText("Archive");
  await folders.last().click();
  await expect(tabs).toHaveText(["Second", "First"]);
  await expect(title).toHaveValue("Second");
  await page.getByRole("button", { name: "搜索便签", exact: true }).click();
  await page.getByRole("button", { name: "切换为搜索此夹", exact: true }).click();
  await page.getByRole("textbox", { name: "搜索当前 note 夹", exact: true }).fill("First");
  await expect(page.locator(".note-tabs .sortable-item")).toHaveAttribute("draggable", "false");
  await page.getByRole("textbox", { name: "搜索当前 note 夹", exact: true }).fill("");
  await page.keyboard.press("Escape");

  // Deleting the selected folder returns to the remaining folder in saved note order.
  await folders.first().click();
  await expect(title).toHaveValue("Archive note");
  await page.getByRole("button", { name: "便签夹选项", exact: true }).click();
  await page.getByRole("menuitem", { name: "删除 note 夹", exact: true }).click();
  await expect(page.getByRole("dialog")).toContainText("1 张便签");
  await page.getByRole("button", { name: "确认永久删除", exact: true }).click();
  await expect(title).toHaveValue("Second");
  await page.getByRole("button", { name: "便签夹选项", exact: true }).click();
  await expect(page.getByRole("menuitem", { name: "删除 note 夹", exact: true })).toBeDisabled();
  await page.reload();
  await expect(folders).toHaveCount(1);
  await expect(tabs).toHaveText(["Second", "First"]);
});

test("todo IME composition & paired Chinese brackets, drag reorder, collapse, and link popover work cleanly", async ({ page, context }, testInfo) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await start(page);
  await setMarkdown(
    page,
    "# 研究路线图\n\n访问 [TinySoul 文档](https://tinysoul.example/docs) 查看架构。\n\n## 今日推进\n\n```todo\n- [ ] 第一项任务 https://example.com/spec\n- [ ] 第二项任务\n- [x] 已归档事项\n```\n\n## 代码示例\n\n```ts\nconst answer: number = 42;\n```",
  );

  const paper = page.getByRole("region", { name: "待办纸", exact: true });
  const firstInput = paper.getByRole("textbox", { name: "待办内容 1", exact: true });

  // 1. 待办行内中文 IME 组合输入、连打两个括号并移入括号内继续拼音输入：不混入 ' 分隔符，且光标稳定不跳到行尾
  await firstInput.click();
  await firstInput.fill("");
  await firstInput.dispatchEvent("compositionstart", { data: "dai'ban" });
  await page.keyboard.insertText("待办事项");
  await firstInput.dispatchEvent("compositionend", { data: "待办事项" });
  await page.keyboard.type("（）");
  await expect(firstInput).toHaveValue("待办事项（）");
  await page.keyboard.press("ArrowLeft");
  await firstInput.dispatchEvent("compositionstart", { data: "zhong'dian" });
  await page.keyboard.insertText("重点");
  await firstInput.dispatchEvent("compositionend", { data: "重点" });
  // 若组合结束时光标未被重置到行尾，继续输入感叹号将精确落在括号内部
  await page.keyboard.insertText("！");
  await expect(firstInput).toHaveValue("待办事项（重点！）");

  // 2. 待办顺序可排序（Alt+ArrowDown & 拖拽句柄）以及收起已完成 / 整块折叠展开
  await paper.locator(".sortable-item").first().press("Alt+ArrowDown");
  await expect(paper.getByRole("textbox").first()).toHaveValue("第二项任务");
  await paper.getByRole("button", { name: "收起已完成" }).click();
  await expect(paper.getByRole("textbox")).toHaveCount(2);
  await paper.getByRole("button", { name: /展开已完成/ }).click();
  await expect(paper.getByRole("textbox")).toHaveCount(3);
  await paper.getByRole("button", { name: "折叠待办纸", exact: true }).click();
  await expect(paper.getByRole("textbox")).toHaveCount(0);
  await paper.getByRole("button", { name: "展开待办纸", exact: true }).click();
  await expect(paper.getByRole("textbox")).toHaveCount(3);

  // 3. 网页链接点击后弹出悬浮详情框并可一键复制链接
  await page.locator(".note-document a", { hasText: "TinySoul 文档" }).click();
  const linkPop = page.getByRole("dialog", { name: "链接详情" });
  await expect(linkPop).toBeVisible();
  await expect(linkPop).toContainText("https://tinysoul.example/docs");
  await linkPop.getByRole("button", { name: "复制链接", exact: true }).click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("https://tinysoul.example/docs");
  await page.keyboard.press("Escape");

  // 4. 悬浮大纲与按标题段复制 Markdown
  const outline = page.getByRole("complementary", { name: "悬浮文档大纲" });
  await outline.hover();
  await expect(page.getByRole("navigation", { name: "章节大纲列表" })).toBeVisible();
  await page.getByRole("button", { name: "固定大纲", exact: true }).click();
  await page.getByRole("button", { name: "复制章节 代码示例", exact: true }).click();
  const copiedSection = await page.evaluate(() => navigator.clipboard.readText());
  expect(copiedSection).toContain("## 代码示例");
  expect(copiedSection).toContain("const answer: number = 42;");
  expect(copiedSection).not.toContain("今日推进");

  // 5. 普通 Markdown 代码块悬停一键复制微钮
  const codeBlock = page.locator(".ordinary-code").first();
  await codeBlock.hover();
  const copyCodeBtn = codeBlock.getByRole("button", { name: "复制代码块", exact: true });
  await expect(copyCodeBtn).toBeVisible();
  await copyCodeBtn.click();
  await expect(copyCodeBtn).toContainText("已复制");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("const answer: number = 42;");
  await expect(page.locator(".note-footer")).toContainText("待办 1/3");

  await page.screenshot({ path: testInfo.outputPath("desktodo-editor-outline.png") });
});

test("global search prioritizes title matches and opens the selected note across folders", async ({ page }, testInfo) => {
  await start(page);
  const title = page.getByRole("textbox", { name: "便签标题", exact: true });
  await title.fill("常规记录");
  await setMarkdown(page, "正文里提到了 架构蓝图 关键词。");

  // 新建第二个便签夹，创建标题直接命中的便签
  await page.getByRole("button", { name: "新建 note 夹", exact: true }).click();
  await page.getByRole("textbox", { name: "Note 夹名称", exact: true }).fill("研发设计");
  await page.getByRole("button", { name: "保存", exact: true }).click();
  await title.fill("架构蓝图总览");
  await setMarkdown(page, "这是设计正文。");

  // 切回第一个夹，测试顶栏悬浮搜索默认即为全局搜索、标题优先排序与跨夹跳转
  await page.locator(".folder").first().click();
  await page.getByRole("button", { name: "搜索便签", exact: true }).click();
  await expect(page.getByRole("button", { name: "切换为搜索此夹", exact: true })).toHaveAttribute("aria-pressed", "true");
  await page.getByRole("textbox", { name: "搜索当前 note 夹", exact: true }).fill("架构蓝图");
  const dropdown = page.getByRole("listbox", { name: "全局搜索结果" });
  await expect(dropdown).toBeVisible();
  const options = dropdown.getByRole("option");
  await expect(options).toHaveCount(2);
  await expect(options.first()).toContainText("架构蓝图总览");
  await expect(options.first()).toContainText("标题命中");
  await page.screenshot({ path: testInfo.outputPath("desktodo-global-search.png") });
  await options.first().click();
  await expect(dropdown).toBeHidden();
  await expect(title).toHaveValue("架构蓝图总览");
  const body = page.getByRole("textbox", { name: "便签正文", exact: true });
  await expect(body).toContainText("这是设计正文。");
});

test("slash menu inserts a launch block and saves reordered items as Markdown", async ({ page }, testInfo) => {
  const { menu } = await openSlashMenuInNewNote(page);
  await page.screenshot({ path: testInfo.outputPath("desktodo-slash-menu.png") });
  await menu.getByRole("menuitem", { name: /启动台/ }).click();

  const launch = page.getByRole("region", { name: "启动台", exact: true });
  await expect(launch).toBeVisible();
  await launch.getByRole("button", { name: "添加启动项", exact: true }).click();
  let dialog = page.getByRole("dialog");
  await dialog.getByLabel("启动项名称").fill("DeskToolkit 仓库");
  await dialog.getByLabel("启动目标路径").fill("D:\\project\\DeskToolkit");
  await dialog.getByRole("button", { name: "保存启动项", exact: true }).click();

  await launch.getByRole("button", { name: "添加启动项", exact: true }).click();
  dialog = page.getByRole("dialog");
  await dialog.getByRole("group", { name: "启动项类型" }).getByRole("button", { name: "命令", exact: true }).click();
  await dialog.getByLabel("启动项名称").fill("启动开发服务");
  await dialog.getByLabel("终端命令内容").fill("cd D:\\project\\DeskToolkit\npnpm dev");
  await dialog.getByRole("group", { name: "终端类型" }).getByRole("button", { name: "PowerShell", exact: true }).click();
  await dialog.getByRole("button", { name: "保存启动项", exact: true }).click();

  await expect(launch.locator(".launch-card")).toHaveCount(2);
  await page.screenshot({ path: testInfo.outputPath("desktodo-launch-block.png") });

  // 键盘/拖拽排序启动项并校验 Markdown 往返持久化
  await launch.locator(".sortable-item").last().press("Alt+ArrowUp");
  await expect(launch.locator(".launch-card strong")).toHaveText(["启动开发服务", "DeskToolkit 仓库"]);
  const md = await raw(page);
  expect(md).toContain("```launch");
  expect(md).toContain("command | 启动开发服务");
  expect(md).toContain("powershell,keep");
});

test("Round 2: 52px TopBar, nebula splash, horizontal tab carousel, Shift+Esc/Ctrl+Tab & shortcut recorder, typography studio, and tray hosting pref", async ({ page }, testInfo) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const launchStartedAt = Date.now();
  await page.goto("/");
  // 星云轻量启动动画在首屏保持精简干脆的默认时长（~0.56s 绽放 + 0.30s 消散），无交互时自然驻留并平滑消散
  const splash = page.getByTestId("nebula-launch-splash");
  await expect(splash).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("desktodo-nebula-splash.png") });
  await expect(splash).toHaveCount(0, { timeout: 2600 });
  expect(Date.now() - launchStartedAt).toBeGreaterThanOrEqual(500);
  await page.getByRole("button", { name: "开始使用", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "便签正文", exact: true })).toBeVisible();

  // 顶栏高度升级为 52px，且顶栏不重复显示夹名、旧二级夹名栏 .workspace-head 已移除
  const topbarH = await page.locator(".lm-topbar").evaluate((el) => el.getBoundingClientRect().height);
  expect(Math.round(topbarH)).toBe(52);
  await expect(page.locator(".workspace-head")).toHaveCount(0);
  await expect(page.locator(".topbar-folder-bar")).toHaveCount(0);

  // 创建多张长标题便签，验证水平滚轮滑轨、向右/向左滑行箭头、便签速览列表及 Shift+Escape / Ctrl+Tab 切换
  const title = page.getByRole("textbox", { name: "便签标题", exact: true });
  await title.fill("第一张长标题便签 · 架构综述");
  for (let i = 2; i <= 9; i++) {
    await page.getByRole("button", { name: "新建便签", exact: true }).click();
    await title.fill(`第 ${i} 张长标题便签 · 星辰模块笔记`);
  }
  await expect(page.locator(".note-tabs button")).toHaveCount(9);
  await expect(page.getByRole("button", { name: "向左滚动便签栏", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "展开全部便签列表", exact: true })).toBeVisible();

  // Shift+Escape 向前切换便签（第 9 -> 第 8），Ctrl+Tab 向后切换便签（第 8 -> 第 9 -> 循环回第 1）
  await page.keyboard.press("Shift+Escape");
  await expect(title).toHaveValue("第 8 张长标题便签 · 星辰模块笔记");
  await page.keyboard.press("Control+Tab");
  await expect(title).toHaveValue("第 9 张长标题便签 · 星辰模块笔记");
  await page.keyboard.press("Control+Tab");
  await expect(title).toHaveValue("第一张长标题便签 · 架构综述");

  // 打开顶栏外观与偏好工作台：验证字号、行距、代码块字号、快捷键录制与关闭后后台托管配置
  await page.getByRole("button", { name: "界面外观", exact: true }).click();
  const studio = page.getByRole("dialog", { name: "界面外观设置" });
  await expect(studio).toBeVisible();
  await studio.getByRole("group", { name: "文档阅读字体" }).getByRole("button", { name: "思源宋体", exact: true }).click();
  expect(
    await page.locator(".note-document").evaluate((el) => getComputedStyle(el).fontFamily),
  ).toContain("Noto Serif SC");
  await studio.getByRole("group", { name: "文档阅读字体" }).getByRole("button", { name: "全局思源宋", exact: true }).click();
  expect(
    await page.evaluate(() => document.documentElement.dataset.uiFont),
  ).toBe("noto_serif");

  // 宽范围流光滑轨 + 步进器：验证 12–24px 正文字号、11–20px 代码字号、行距及字间距（代码严格排除字距形变）
  await studio.getByLabel("正文字号", { exact: true }).fill("21");
  await studio.getByLabel("代码块字号", { exact: true }).fill("17");
  await studio.getByLabel("正文行距", { exact: true }).fill("1.95");
  await studio.getByLabel("字间距", { exact: true }).fill("0.05");

  expect(
    await page.locator(".note-document").evaluate((el) => parseFloat(getComputedStyle(el).fontSize)),
  ).toBe(21);
  expect(
    await page.locator(".note-document").evaluate((el) => parseFloat(getComputedStyle(el).letterSpacing)),
  ).toBeGreaterThan(0.8);

  // 录制自定义向前切换快捷键 Alt+ArrowLeft 并验证生效，再恢复默认
  await studio.getByRole("button", { name: "配置向前切换便签快捷键", exact: true }).click();
  await page.keyboard.press("Alt+ArrowLeft");
  await expect(studio.getByRole("button", { name: "配置向前切换便签快捷键", exact: true })).toContainText("Alt + ←");
  await studio.getByRole("switch", { name: "关闭后后台托管", exact: true }).click();
  await expect(studio.getByRole("switch", { name: "关闭后后台托管", exact: true })).toHaveAttribute("aria-checked", "true");
  await studio.getByRole("button", { name: "恢复默认", exact: true }).click();
  await expect(studio.getByRole("button", { name: "配置向前切换便签快捷键", exact: true })).toContainText("Shift + Esc");
  await page.screenshot({ path: testInfo.outputPath("desktodo-round2-studio.png") });
  await studio.getByRole("button", { name: "重置排版", exact: true }).click();
  expect(
    await page.locator(".note-document").evaluate((el) => parseFloat(getComputedStyle(el).fontSize)),
  ).toBe(15);
  await page.keyboard.press("Escape");

  // Ctrl+\ 一键收起/展开左侧 Note 夹侧栏进入沉浸专注模式
  await page.keyboard.press("Control+\\");
  await expect(page.getByRole("button", { name: "展开侧栏", exact: true })).toBeVisible();
  await page.keyboard.press("Control+\\");
  await expect(page.getByRole("button", { name: "收起侧栏", exact: true })).toBeVisible();
});


