import { test, expect, type Page, type TestInfo } from '@playwright/test'

async function capture(page: Page, testInfo: TestInfo, name: string) {
  await page.screenshot({ path: testInfo.outputPath(name) })
}

test('地区代理在全局可开关并保存为全局设置', async ({ page }) => {
  await fixture(page)
  const toggle = page.locator('.proxy-toggle')
  await expect(toggle).toHaveAttribute('aria-checked', 'true')
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-checked', 'false')
  await expect.poll(() => page.evaluate(() => (window as any).__fixture.calls.some((c: any) => c.cmd === 'save_proxy_settings' && c.args.settings.enabled === false))).toBe(true)
  await page.locator('.proxy-settings').click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.locator('input').nth(1)).toHaveValue('http://127.0.0.1:7897')
  await expect(dialog.locator('input').nth(2)).toHaveValue('http://127.0.0.1:7897')
})

// Register before navigation for startup checks, or after idle() for a manual batch.
async function holdInspections(page: Page) {
  const { promise, resolve } = Promise.withResolvers<void>()
  await page.exposeFunction('__waitForInspections', () => promise)
  return resolve
}

async function fixture(page: Page, options: { count?: number } = {}) {
  await page.addInitScript(({ count }) => {
    const inspection = (profile = 'none') => ({ models_path: '', models_auth_mode: 'auto', quota: { profile } })
    const provider = (name: string, adapter = 'none') => ({ name, color: name === 'Relay' ? '#86CDB7' : '#A7B8EF', url: `https://${name.toLowerCase().replace(/ /g, '-')}.example/v1`, key_masked: 'test…only', inspection: inspection(adapter) })
    const initial = {
      homes: [{ name: 'Personal', location: 'D:\\Fixtures\\codex' }, { name: 'Work', location: 'D:\\Fixtures\\work' }, { name: 'Lab', location: 'D:\\Fixtures\\lab' }],
      providers: [provider('Kimi', 'quota_kimi'), provider('Relay', 'quota_kimi'), provider('Offline'), ...Array.from({ length: count ?? 0 }, (_, i) => provider(`Provider ${i + 1}`))],
      claude_homes: [{ name: 'Claude Home', location: 'D:\\Fixtures\\claude' }], claude_providers: [provider('Claude A'), provider('Claude B', 'balance_deepseek')],
      statuses: { Work: { matched_provider: 'Relay', config_exists: true, auth_exists: true, base_url: 'https://relay.example/v1', api_key_masked: 'test…only' } },
      claude_statuses: {}, data_dir: 'D:\\Fixtures\\APIConfig',
      proxy: { enabled: true, https_proxy: 'http://127.0.0.1:7897', https_proxys: 'http://127.0.0.1:7897' },
    }
    const state = JSON.parse(localStorage.getItem('fixture-state') ?? JSON.stringify(initial))
    state.proxy ??= initial.proxy
    const profiles = [
      { id: 'none', kind: 'none', label: '未配置', description: '', layout_ids: ['none'], layout_label: '', blocks: [] },
      { id: 'quota_kimi', kind: 'subscription', label: '额度 [Kimi]', description: '使用当前账号地址和 Key', layout_ids: ['weekly', 'hourly'], layout_label: '订阅额度', blocks: [
        { component: 'quota_card', source: 'windows.weekly', title: '周额度' }, { component: 'quota_card', source: 'windows.hourly', title: '5 小时窗口' },
      ] },
      { id: 'balance_deepseek', kind: 'balance', label: '余额 [DeepSeek]', description: '', layout_ids: ['balance'], layout_label: '账户余额', blocks: [{ component: 'balance_card', source: 'balance', title: '账户余额' }] },
    ]
    const account = (name: string, kimi = false) => ({ id: `api:${name}`, name, kind: 'subscription',
      url: 'https://fixture.example/v1', key_masked: 'fixture…only', color: '#A7B8EF', configured: true, console_url: '', proxy_mode: 'global',
      endpoints: [{ protocol: 'openai', url: 'https://fixture.example/v1', auth_mode: 'auto' }, ...kimi ? [] : [{ protocol: 'anthropic', url: 'https://fixture.example/anthropic', auth_mode: 'auto' }]],
      quota: { profile: kimi ? 'quota_kimi' : 'none' },
    })
    let apiAccounts = [account('Token Plan'), account('Kimi Code', true)]
    let vaultRecords: any[] = JSON.parse(localStorage.getItem('fixture-vault') ?? '[]')
    const controls = { calls: [] as { cmd: string; args: any }[], folder: 'D:\\Fixtures\\Moved', failDirectory: false, failModels: false, failKimi: false, failQuota: false, failProbe: false, kimiPartial: false }
    ;(window as any).__fixture = controls
    ;(window as any).__TAURI_INTERNALS__ = { invoke: async (cmd: string, args: any = {}) => {
      controls.calls.push({ cmd, args })
      const providers = args.scene === 'claude' ? state.claude_providers : state.providers
      const base = () => ({ status: 'ok', message: '查询成功', checked_at: Date.now(), latency_ms: 42, http_status: 200, models: [], quota: null }) as any
      if (cmd === 'plugin:dialog|open') return controls.folder
      if (cmd === 'inspect_data_dir') return controls.failDirectory
        ? { status: 'invalid', message: '目录包含无法识别的内容，需要备份后初始化', path: args.path, entries: ['notes.txt'], backup_path: `${args.path}.apiconfig-backup` }
        : { status: 'valid', message: '发现有效配置，将直接使用', path: args.path, entries: ['codex.toml', 'definitions'], backup_path: null }
      if (cmd === 'change_data_dir') {
        if (controls.failDirectory && !args.confirmBackup) throw 'DATA_DIR_CONFIRM_REQUIRED'
        state.data_dir = args.path
        if (args.confirmBackup) { state.providers = [provider('Saved provider')]; state.homes = []; state.statuses = {}; apiAccounts = [account('Saved Kimi', true)] }
      }
      if (cmd === 'save_proxy_settings') { state.proxy = args.settings; return JSON.parse(JSON.stringify(state)) }
      if (cmd === 'get_api_probe_profiles') return profiles
      if (cmd === 'create_quota_profile') return { id: 'custom_fixture', kind: args.input.kind, label: args.input.label, description: '使用当前账号地址和 Key', layout_ids: ['custom_fixture_layout'], layout_label: args.input.layout_label, blocks: args.input.blocks, editable: true }
      if (cmd === 'get_api_accounts') return apiAccounts
      if (cmd === 'probe_api_account') {
        await new Promise((resolve) => setTimeout(resolve, 50))
        if (controls.failProbe) throw '网络连接失败'
        const current = apiAccounts.find((a) => a.id === args.id)!
        const isKimi = current.quota.profile === 'quota_kimi'
        const models = [{ id: isKimi ? 'kimi-k2.5' : 'qwen3.7-plus', name: null }, { id: isKimi ? 'kimi-k2' : 'qwen3.6-flash', name: null }, ...isKimi ? [] : [{ id: 'glm-5.3', name: null }]]
        return { model_sets: current.endpoints.map((ep) => ({ protocol: ep.protocol, result: { ...base(), models } })), quota: isKimi ? controls.failKimi ? { ...base(), status: 'error', message: 'HTTP 401 · 认证失败', quota: null } : { ...base(), status: controls.kimiPartial ? 'partial' : 'ok', quota: { balance: null, unit: '', membership: 'LEVEL_2', windows: [{ id: 'weekly', name: '周额度', used: controls.kimiPartial ? null : 26, limit: 100, remaining: 74, reset_at: '2026-10-05T12:00:00Z' }, ...controls.kimiPartial ? [] : [{ id: 'hourly', name: '5 小时窗口', used: 4, limit: 100, remaining: 96, reset_at: '2026-10-02T12:00:00Z' }]] } } : null }
      }
      if (cmd === 'check_api_model') return { ...base(), message: `${args.protocol} 可用` }
      if (cmd === 'get_provider_key') {
        const list = args.scene === 'claude' ? state.claude_providers : state.providers
        const found = list.find((p: any) => p.name === args.name)
        return found?.secret_key ?? `sk-fixture-${args.scene}-${args.name}`
      }
      if (cmd === 'save_api_account') {
        const old = apiAccounts.find((a) => a.name === args.originalName)
        if (old) {
          apiAccounts = apiAccounts.filter((a) => a !== old)
          apiAccounts.push({ ...old, id: `api:${args.name}`, name: args.name, endpoints: args.endpoints, quota: { profile: args.quota.profile }, proxy_mode: args.proxyMode ?? old.proxy_mode ?? 'global' })
        } else {
          apiAccounts.push({ ...account(args.name, false), kind: args.kind, endpoints: args.endpoints, quota: { profile: args.quota.profile }, proxy_mode: args.proxyMode ?? 'global' })
        }
        return apiAccounts
      }
      if (cmd === 'delete_api_account') { apiAccounts = apiAccounts.filter((a) => a.name !== args.name); return apiAccounts }
      if (cmd === 'get_vault_records') return vaultRecords.map(({ secret_key, ...rest }) => rest)
      if (cmd === 'get_vault_record_key') {
        const found = vaultRecords.find((r) => r.id === args.id)
        if (!found) throw '密钥记录不存在'
        return found.secret_key ?? ''
      }
      if (cmd === 'save_vault_record') {
        const inp = args.input
        const mask = (k: string) => (!k ? '未填写' : k.length <= 8 ? '••••' : `${k.slice(0, 4)}…${k.slice(-4)}`)
        if (inp.id) {
          vaultRecords = vaultRecords.map((r) => {
            if (r.id !== inp.id) return r
            const secret = inp.keepExistingKey ? r.secret_key : inp.key
            return { ...r, name: inp.name, url: inp.url, env_key: inp.envKey ?? '', scenario: inp.scenario, notes: inp.notes, secret_key: secret, has_key: Boolean(secret), key_masked: mask(secret), updated_at: 1700000100 }
          })
        } else {
          const secret = inp.key ?? ''
          vaultRecords.push({ id: `vault-${vaultRecords.length + 1}`, name: inp.name, url: inp.url ?? '', env_key: inp.envKey ?? '', scenario: inp.scenario ?? '', notes: inp.notes ?? '', secret_key: secret, has_key: Boolean(secret), key_masked: mask(secret), color: '#A7B8EF', updated_at: 1700000100 })
        }
        localStorage.setItem('fixture-vault', JSON.stringify(vaultRecords))
        return vaultRecords.map(({ secret_key, ...rest }) => rest)
      }
      if (cmd === 'delete_vault_record') {
        vaultRecords = vaultRecords.filter((r) => r.id !== args.id)
        localStorage.setItem('fixture-vault', JSON.stringify(vaultRecords))
        return vaultRecords.map(({ secret_key, ...rest }) => rest)
      }
      if (cmd === 'reorder_vault_records') {
        vaultRecords = args.ids.map((id: string) => vaultRecords.find((r) => r.id === id))
        localStorage.setItem('fixture-vault', JSON.stringify(vaultRecords))
        return vaultRecords.map(({ secret_key, ...rest }) => rest)
      }
      if (cmd === 'inspect_provider') {
        const p = providers.find((p: any) => p.name === args.name)
        await (window as any).__waitForInspections?.()
        if (args.task === 'quota' && p.inspection.quota.profile === 'none') return { ...base(), status: 'skipped', message: '未配置额度查询，已跳过' }
        if (args.name === 'Offline' || (args.task === 'models' && controls.failModels)) return { ...base(), status: 'error', message: 'HTTP 401 · 认证失败或无权限', http_status: 401 }
        if (args.task === 'models') return { ...base(), models: [{ id: 'fixture-opus', name: 'Fixture Opus' }, { id: 'fixture-fast', name: null }] }
        if (args.task === 'quota' && controls.failQuota) return { ...base(), status: 'error', message: '额度服务暂不可用' }
        if (args.task === 'quota' && p.inspection.quota.profile === 'balance_deepseek') return { ...base(), quota: { balance: 0, unit: 'CNY', membership: null, windows: [{ id: 'unused', remaining: 99 }] } }
        if (args.task === 'quota') return { ...base(), status: 'partial', message: '部分额度字段缺失，已展示可用数据', quota: { balance: null, unit: '', membership: null, windows: [{ id: 'weekly', name: '错误的响应标题', used: null, limit: 100, remaining: 30, reset_at: null }] } }
        return base()
      }
      if (cmd === 'reorder_items') {
        const key = `${args.scene === 'claude' ? 'claude_' : ''}${args.kind}`
        state[key] = args.names.map((name: string) => state[key].find((p: any) => p.name === name))
      }
      if (cmd === 'save_inspection') providers.find((p: any) => p.name === args.name).inspection = args.settings
      if (cmd === 'save_provider' || cmd === 'save_claude_provider') {
        const list = cmd === 'save_provider' ? state.providers : state.claude_providers
        const p = list.find((p: any) => p.name === args.originalName)
        if (p) {
          Object.assign(p, {
            name: args.name,
            url: args.url,
            proxy_mode: args.proxyMode ?? p.proxy_mode ?? 'global',
            ...(args.key ? { secret_key: args.key } : {}),
          })
        } else {
          list.push({
            ...provider(args.name),
            url: args.url,
            proxy_mode: args.proxyMode ?? 'global',
            secret_key: args.key,
          })
        }
      }
      if (cmd === 'delete_provider') state.providers = state.providers.filter((p: any) => p.name !== args.name)
      if (cmd === 'apply_provider') state.statuses[args.homeName] = { matched_provider: args.providerName, config_exists: true, auth_exists: true, base_url: 'https://fixture.example/v1', api_key_masked: 'test…only' }
      if (cmd === 'apply_claude_provider') state.claude_statuses[args.claudeHomeName] = { matched_provider: args.claudeProviderName, settings_exists: true, base_url: 'https://fixture.example', auth_token_masked: 'test…only' }
      localStorage.setItem('fixture-state', JSON.stringify(state))
      return JSON.parse(JSON.stringify(state))
    } }
  }, options)
  await page.goto('/')
}

const codex = (page: Page) => page.locator('#panel-codex')
async function idle(page: Page) { await expect(codex(page).locator('.pane-footer').first()).toContainText('启动检查完成') }
async function details(page: Page, name: string) { await page.getByRole('button', { name: `查看 ${name} 详情`, exact: true }).click(); return page.getByRole('dialog') }

test('启动只检查连接一次，检查期间仍可选择与应用', async ({ page }, testInfo) => {
  const release = await holdInspections(page)
  await fixture(page)
  const panel = codex(page)
  const progress = panel.locator('.pane-footer').first()
  await expect(progress).toContainText('启动连接检查')
  await panel.getByRole('button', { name: 'Kimi', exact: true }).click()
  const apply = panel.getByRole('button', { name: '应用「Kimi」到「Personal」', exact: true })
  await expect(apply).toBeInViewport()
  await apply.click()
  await expect(panel.getByRole('button', { name: 'Personal 已使用 Kimi', exact: true })).toBeDisabled()
  await expect(progress).toContainText('启动连接检查 0 / 3')
  release()
  await idle(page)
  await page.getByRole('tab', { name: 'Claude', exact: true }).click()
  await page.getByRole('tab', { name: 'Codex', exact: true }).click()
  const calls = await page.evaluate(() => (window as any).__fixture.calls.filter((c: any) => c.cmd === 'inspect_provider'))
  expect(calls).toHaveLength(5)
  expect(calls.every((c: any) => c.args.task === 'connection')).toBe(true)
  await expect(panel.locator('.provider-card').first()).toHaveClass(/connection-ok/)
  await expect(panel.locator('.provider-card').nth(2)).toHaveClass(/connection-error/)
  await expect(panel.locator('input[type=checkbox]')).toHaveCount(0)
  await expect(panel.locator('.provider-inspection')).toHaveCount(0)
  expect(await panel.locator('.provider-card').evaluateAll((cards) => cards.slice(1).every((card, i) => card.getBoundingClientRect().top >= cards[i].getBoundingClientRect().bottom))).toBe(true)
  await capture(page, testInfo, 'workspace.png')
})

test('全选只用于批量查询，详情隐藏且不挤压目标配置', async ({ page }, testInfo) => {
  await fixture(page)
  await idle(page)
  const panel = codex(page)
  await panel.getByRole('button', { name: 'Kimi', exact: true }).click()
  await panel.getByRole('button', { name: '全选', exact: true }).click()
  await panel.getByRole('button', { name: '全部检查', exact: true }).click()
  await expect(panel.getByRole('status')).toContainText('9 / 9 项 · 成功 4 · 部分 2 · 失败 2 · 跳过 1')
  const targetBefore = await panel.locator('.target-pane').boundingBox()
  const drawer = await details(page, 'Kimi')
  await drawer.locator('summary').filter({ hasText: '模型发现' }).click()
  await drawer.getByRole('textbox', { name: '搜索模型' }).fill('opus')
  await expect(drawer.locator('.model-list')).toHaveText('fixture-opusFixture Opus')
  await drawer.locator('summary').filter({ hasText: '额度查询' }).click()
  await expect(drawer.locator('.subscription-quota-values').first()).toHaveText('已用—总量100剩余30')
  expect(await panel.locator('.target-pane').boundingBox()).toEqual(targetBefore)
  await capture(page, testInfo, 'provider-drawer.png')
  await page.keyboard.press('Escape')
  await expect(drawer).toHaveCount(0)
  await expect(panel.getByRole('button', { name: 'Kimi', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(panel.getByRole('button', { name: '应用「Kimi」到「Personal」', exact: true })).toBeInViewport()
})

test('详情重试失败保留上次模型并能重新打开', async ({ page }) => {
  await fixture(page); await idle(page)
  let drawer = await details(page, 'Kimi')
  await drawer.locator('summary').filter({ hasText: '模型发现' }).click()
  await expect(drawer.locator('.model-list')).toContainText('fixture-opus')
  await page.evaluate(() => { (window as any).__fixture.failModels = true })
  await drawer.getByRole('button', { name: '刷新模型发现' }).click()
  await expect(drawer.locator('.stale')).toContainText('上次可用结果')
  await page.keyboard.press('Escape')
  drawer = await details(page, 'Kimi')
  await drawer.locator('summary').filter({ hasText: '模型发现' }).click()
  await expect(drawer.locator('.model-list')).toContainText('fixture-opus')
})

test('详情中连续展开模型和额度时都会自动查询', async ({ page }) => {
  await fixture(page); await idle(page)
  const release = await holdInspections(page)
  const drawer = await details(page, 'Kimi')
  const models = drawer.locator('summary').filter({ hasText: '模型发现' })
  await models.click()
  await expect(models).toContainText('查询中')
  await drawer.locator('summary').filter({ hasText: '额度查询' }).click()
  release()
  await expect(drawer.locator('.model-list')).toContainText('fixture-opus')
  await expect(drawer.locator('.subscription-quota-values').first()).toContainText('30')
  await expect.poll(() => page.evaluate(() => (window as any).__fixture.calls.filter((call: any) => call.cmd === 'inspect_provider' && call.args.name === 'Kimi' && ['models', 'quota'].includes(call.args.task)).map((call: any) => call.args.task).sort())).toEqual(['models', 'quota'])
})

test('整卡拖动与键盘排序保存，不触发选择或应用', async ({ page }) => {
  await fixture(page); await idle(page)
  const panel = codex(page)
  const rows = panel.locator('.provider-list .sortable-item')
  await rows.first().dragTo(rows.nth(1), { sourcePosition: { x: 7, y: 30 }, targetPosition: { x: 7, y: 35 } })
  await expect(panel.locator('.provider-name')).toHaveText(['Relay', 'Kimi', 'Offline'])
  await expect(panel.locator('.apply-context')).toContainText('从左侧选择一个 Provider')
  const homes = panel.locator('.home-list .sortable-item')
  await homes.first().dragTo(homes.nth(1), { sourcePosition: { x: 6, y: 50 }, targetPosition: { x: 6, y: 50 } })
  await expect(panel.locator('.target-card .card-title')).toHaveText(['Work', 'Personal', 'Lab'])
  expect(await page.evaluate(() => (window as any).__fixture.calls.some((c: any) => c.cmd.startsWith('apply_')))).toBe(false)
  await page.reload(); await idle(page)
  await expect(panel.locator('.provider-name')).toHaveText(['Relay', 'Kimi', 'Offline'])
  await page.getByRole('tab', { name: 'Claude', exact: true }).click()
  await page.getByRole('group', { name: '排序 Claude A', exact: true }).focus()
  await page.keyboard.press('Alt+ArrowDown')
  await expect(page.locator('#panel-claude .provider-name')).toHaveText(['Claude B', 'Claude A'])
})

test('长 Provider 列表独立滚动，920×620 下目标应用保持可见', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 920, height: 620 })
  await fixture(page, { count: 24 })
  const panel = codex(page)
  await panel.getByRole('button', { name: 'Kimi', exact: true }).click()
  const before = await panel.locator('.target-pane').boundingBox()
  await panel.locator('.providers-scroll').evaluate((el) => { el.scrollTop = el.scrollHeight })
  await expect(panel.getByRole('button', { name: 'Provider 24', exact: true })).toBeInViewport()
  expect(await panel.locator('.target-pane').boundingBox()).toEqual(before)
  await expect(panel.getByRole('button', { name: '应用「Kimi」到「Personal」', exact: true })).toBeInViewport()
  expect(await page.evaluate(() => document.documentElement.scrollHeight <= innerHeight)).toBe(true)
  await panel.getByRole('textbox', { name: '搜索 Provider' }).fill('Provider 24')
  await expect(panel.locator('.provider-name')).toHaveText(['Provider 24'])
  await expect(panel.getByRole('button', { name: 'Provider 24', exact: true })).toBeInViewport()
  await expect(panel.locator('.provider-list .sortable-item')).toHaveAttribute('draggable', 'false')
  await capture(page, testInfo, 'compact-workspace.png')
})

test('Claude 额度设置仍可保存，目标可应用并查看配置详情', async ({ page }) => {
  await fixture(page); await idle(page)
  await page.getByRole('tab', { name: 'Claude', exact: true }).click()
  let drawer = await details(page, 'Claude A')
  await drawer.getByRole('button', { name: '查询设置', exact: true }).last().click()
  const modal = page.getByRole('dialog')
  await modal.getByRole('button', { name: '新建额度方案' }).click()
  const wizard = page.getByRole('dialog').filter({ hasText: '新建额度查询方案' })
  await wizard.getByLabel('方案名称').fill('Claude 余额方案')
  await wizard.locator('button').filter({ hasText: '账户余额' }).click()
  await wizard.getByRole('button', { name: '下一步' }).click()
  await wizard.getByLabel('查询路径').fill('/account/usage')
  await wizard.getByRole('button', { name: '下一步' }).click()
  await wizard.getByLabel('余额字段路径').fill('/data/balance')
  await wizard.getByLabel('单位').fill('USD')
  await wizard.getByRole('button', { name: '生成并使用' }).click()
  await expect(wizard).toHaveCount(0)
  await modal.getByRole('button', { name: '保存查询设置' }).click()
  await expect(modal).toHaveCount(0)
  const args = await page.evaluate(() => (window as any).__fixture.calls.find((c: any) => c.cmd === 'save_inspection').args)
  expect(args.settings.quota.profile).toMatch(/^custom_/)
  await page.getByRole('button', { name: 'Claude A', exact: true }).click()
  await page.getByRole('button', { name: '应用「Claude A」到「Claude Home」', exact: true }).click()
  await page.getByRole('button', { name: '查看 Claude Home 配置', exact: true }).click()
  drawer = page.getByRole('dialog')
  await expect(drawer).toContainText('Claude A')
  await expect(drawer).toContainText('settings.json 已存在')
})

test('启动旧请求不会在编辑 Provider 后恢复旧状态', async ({ page }) => {
  const release = await holdInspections(page)
  await fixture(page)
  const drawer = await details(page, 'Kimi')
  await drawer.getByRole('button', { name: '编辑 Provider', exact: true }).click()
  await page.getByRole('dialog').getByLabel('名称', { exact: true }).fill('Kimi new')
  await page.getByRole('dialog').getByRole('button', { name: '保存', exact: true }).click()
  const updated = codex(page).locator('.provider-card').filter({ has: page.getByRole('button', { name: 'Kimi new', exact: true }) })
  await expect(updated).toBeVisible()
  release()
  await idle(page)
  await expect(updated).toHaveClass(/connection-idle/)
  await expect(updated.getByRole('img', { name: '尚未检查', exact: true })).toBeVisible()
})

test('停止批量队列保留已开始任务且不取消应用选择', async ({ page }) => {
  await fixture(page); await idle(page)
  const release = await holdInspections(page)
  const panel = codex(page)
  await panel.getByRole('button', { name: '全选', exact: true }).click()
  await panel.getByRole('button', { name: '全部检查', exact: true }).click()
  await panel.getByRole('button', { name: '停止', exact: true }).click()
  release()
  await expect(panel.getByRole('status')).toContainText('已取消 6')
  await expect(panel.getByRole('button', { name: '全部检查', exact: true })).toBeEnabled()
})

test('API 订阅首次打开自动刷新，显示 Kimi 额度且可恢复部分数据', async ({ page }, testInfo) => {
  await fixture(page)
  expect(await page.evaluate(() => (window as any).__fixture.calls.some((c: any) => c.cmd === 'probe_api_account'))).toBe(false)
  await page.getByRole('tab', { name: 'API Probe', exact: true }).click()
  const panel = page.locator('#panel-api')
  await panel.locator('.api-account').filter({ hasText: 'Kimi Code' }).click()
  await expect(panel.locator('.subscription-quota-ring').first()).toContainText('74%')
  await expect(panel.locator('.subscription-quota-ring').nth(1)).toContainText('96%')
  await expect(panel.locator('.api-model-row')).toHaveCount(2)
  expect(await page.evaluate(() => (window as any).__fixture.calls.filter((c: any) => c.cmd === 'probe_api_account').length)).toBe(2)
  await capture(page, testInfo, 'api-subscriptions-kimi.png')
  await page.evaluate(() => { (window as any).__fixture.failKimi = true })
  await panel.getByRole('button', { name: '刷新', exact: true }).click()
  await expect(panel.locator('.inline-error')).toContainText('HTTP 401')
  await expect(panel.locator('.subscription-quota-ring').first()).toContainText('—')
  await expect(panel.locator('.api-account').filter({ hasText: 'Kimi Code' }).locator('.api-account-dot')).toHaveClass(/ok/)
  await page.evaluate(() => { (window as any).__fixture.failKimi = false; (window as any).__fixture.kimiPartial = true })
  await panel.getByRole('button', { name: '刷新', exact: true }).click()
  await expect(panel.locator('.subscription-quota-ring').nth(1)).toContainText('—')
  await page.getByRole('tab', { name: 'Codex', exact: true }).click()
  await page.getByRole('tab', { name: 'API Probe', exact: true }).click()
  await expect.poll(() => page.evaluate(() => (window as any).__fixture.calls.filter((c: any) => c.cmd === 'probe_api_account').length)).toBe(6)
})

test('API 订阅保留模型过滤、协议切换与 Kimi Key 编辑', async ({ page }) => {
  await fixture(page)
  await page.getByRole('tab', { name: 'API Probe', exact: true }).click()
  const panel = page.locator('#panel-api')
  await panel.getByLabel('过滤模型').fill('qwen3.7')
  await expect(panel.locator('.api-model-row')).toHaveCount(1)
  await panel.getByLabel('过滤模型').fill('')
  await panel.getByRole('button', { name: 'Anthropic', exact: true }).click()
  await panel.getByRole('button', { name: /qwen3\.7-plus/ }).click()
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__fixture.calls.findLast((c: any) => c.cmd === 'check_api_model')))).toBe(true)
  const check = await page.evaluate(() => (window as any).__fixture.calls.findLast((c: any) => c.cmd === 'check_api_model'))
  expect(check.args.protocol).toBe('anthropic')
  expect(check.args.model).toBe('qwen3.7-plus')
  await panel.locator('.api-account').filter({ hasText: 'Kimi Code' }).click()
  await expect(panel.locator('.subscription-quota-ring').first()).toBeVisible()
  await panel.getByRole('button', { name: '编辑账号' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByLabel('API Key', { exact: true })).toHaveValue('')
  await dialog.getByLabel('账号名称').fill('My Kimi')
  await dialog.getByRole('button', { name: '保存', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(panel.locator('.api-account').filter({ hasText: 'My Kimi' })).toBeVisible()
  const call = await page.evaluate(() => (window as any).__fixture.calls.findLast((c: any) => c.cmd === 'save_api_account'))
  expect(call.args.key).toBe('')
})

test('来源身份色贯穿已应用目标，选中与取消只改变匹配光晕', async ({ page }, testInfo) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await fixture(page); await idle(page)
  const panel = codex(page)
  const relay = panel.locator('.provider-card').filter({ has: page.getByRole('button', { name: 'Relay', exact: true }) })
  const work = panel.locator('.target-card').filter({ has: page.getByRole('heading', { name: 'Work', exact: true }) })
  const personal = panel.locator('.target-card').filter({ has: page.getByRole('heading', { name: 'Personal', exact: true }) })
  await expect(relay.locator('.applied-count')).toHaveText('1 个目标')
  await expect(work).toHaveClass(/has-provider/)
  expect(await work.evaluate((el) => el.style.getPropertyValue('--provider-color'))).toBe(await relay.evaluate((el) => el.style.getPropertyValue('--provider-color')))
  await panel.getByRole('button', { name: 'Relay', exact: true }).click()
  await expect(work).toHaveClass(/matches/)
  await expect(personal).not.toHaveClass(/matches/)
  await expect(panel.locator('.apply-context')).toContainText('1 个目标已生效')
  await panel.getByRole('button', { name: '应用「Relay」到「Personal」', exact: true }).click()
  await expect(personal).toHaveClass(/matches/)
  await expect(relay.locator('.applied-count')).toHaveText('2 个目标')
  await capture(page, testInfo, 'provider-colors.png')
  await panel.getByRole('button', { name: '取消待应用 Provider' }).click()
  await expect(work).not.toHaveClass(/matches/)
  await expect(work).toHaveClass(/has-provider/)
  await panel.getByRole('button', { name: 'Relay', exact: true }).click()
  await page.emulateMedia({ reducedMotion: 'reduce' })
  expect(await work.evaluate((el) => getComputedStyle(el).animationName)).toBe('none')
  expect(await work.evaluate((el) => getComputedStyle(el, '::after').display)).toBe('none')
})

test('数据目录可选择并自动识别，切换即时刷新且重启保持', async ({ page }, testInfo) => {
  await fixture(page); await idle(page)
  await codex(page).getByRole('button', { name: 'Relay', exact: true }).click()
  await page.getByRole('button', { name: '数据目录设置' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('definitions/')
  await dialog.getByRole('button', { name: '选择目录', exact: true }).click()
  await expect(dialog.getByRole('textbox', { name: '新的数据目录' })).toHaveValue('D:\\Fixtures\\Moved')
  await capture(page, testInfo, 'storage-settings.png')
  await expect(dialog).toContainText('发现有效配置，将直接使用')
  await dialog.getByRole('button', { name: '使用此目录', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByRole('button', { name: '数据目录设置' })).toHaveAttribute('title', 'D:\\Fixtures\\Moved')
  await expect(codex(page).locator('.provider-name')).toHaveText(['Kimi', 'Relay', 'Offline'])
  await expect(codex(page).locator('.apply-context')).toContainText('从左侧选择一个 Provider')
  await page.reload(); await idle(page)
  await expect(page.getByRole('button', { name: '数据目录设置' })).toHaveAttribute('title', 'D:\\Fixtures\\Moved')
})

test('无法识别的目录需确认备份后初始化', async ({ page }) => {
  const release = await holdInspections(page)
  await fixture(page, { count: 10 })
  await page.getByRole('button', { name: '数据目录设置' }).click()
  const dialog = page.getByRole('dialog')
  await page.evaluate(() => { (window as any).__fixture.failDirectory = true })
  await dialog.getByRole('button', { name: '选择目录', exact: true }).click()
  await expect(dialog).toContainText('目录包含无法识别的内容，需要备份后初始化')
  await dialog.getByRole('button', { name: '备份并初始化', exact: true }).click()
  await expect(codex(page).locator('.provider-name')).toHaveText(['Saved provider'])
  release()
  await idle(page)
  await page.getByRole('tab', { name: 'API Probe', exact: true }).click()
  await expect(page.locator('.api-account').filter({ hasText: 'Saved Kimi' })).toBeVisible()
  const calls = await page.evaluate(() => (window as any).__fixture.calls)
  const switched = calls.findLastIndex((c: any) => c.cmd === 'change_data_dir')
  expect(calls.slice(switched + 1).filter((c: any) => c.cmd === 'inspect_provider' && c.args.scene === 'codex').every((c: any) => c.args.name === 'Saved provider')).toBe(true)
})

test('API 订阅整合账号状态、额度与协议模型检查，删除位于编辑中', async ({ page }, testInfo) => {
  await fixture(page)
  await page.getByRole('tab', { name: 'API Probe', exact: true }).click()
  const panel = page.locator('#panel-api')
  await expect(panel.locator('.api-account').first()).toContainText('Token Plan')
  await expect(panel.locator('.api-quota-section')).toContainText('未配置额度适配器')
  const tokenPlan = panel.locator('.api-account').filter({ hasText: 'Token Plan' })
  await expect(tokenPlan.locator('.api-account-dot')).toHaveClass(/ok/)
  await page.evaluate(() => { (window as any).__fixture.failProbe = true })
  await panel.getByRole('button', { name: '刷新', exact: true }).click()
  await expect(tokenPlan.locator('.api-account-dot')).toHaveClass(/error/)
  await page.evaluate(() => { (window as any).__fixture.failProbe = false })
  await expect(panel.locator('.api-quota-section')).toContainText('未配置额度适配器')
  await expect(panel.locator('.api-model-row')).toHaveCount(3)
  await capture(page, testInfo, 'api-management.png')
  await panel.getByRole('button', { name: '编辑账号', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.locator('input[type="password"]')).toHaveValue('')
  await expect(dialog.getByRole('button', { name: '删除账号' })).toBeVisible()
  await dialog.getByRole('button', { name: '取消', exact: true }).click()
  await panel.getByRole('button', { name: 'Anthropic', exact: true }).click()
  await panel.getByRole('button', { name: /qwen3\.7-plus/ }).click()
  await expect.poll(() => page.evaluate(() => (window as any).__fixture.calls.some((c: any) => c.cmd === 'check_api_model' && c.args.protocol === 'anthropic'))).toBe(true)
})

for (const scene of ['Codex', 'Claude'] as const) {
  test(`${scene} 共用 TOML 额度方案，查询前显示固定组件，失败保留上次结果`, async ({ page }, testInfo) => {
    await fixture(page); await idle(page)
    await page.getByRole('tab', { name: scene, exact: true }).click()
    const name = scene === 'Codex' ? 'Kimi' : 'Claude B'
    const drawer = await details(page, name)
    await drawer.locator('summary').filter({ hasText: '额度查询' }).click()
    const cards = drawer.locator('.subscription-quota')
    await expect(cards).toHaveCount(scene === 'Codex' ? 2 : 1)
    await expect(cards.first()).toHaveAttribute('data-component', scene === 'Codex' ? 'quota_card' : 'balance_card')
    await expect(cards.first()).toContainText(scene === 'Codex' ? '30%' : '余额0单位CNY')
    await expect(drawer.getByRole('button', { name: '刷新额度查询' })).toBeVisible()
    await expect(drawer.locator('.probe-actions')).toHaveCount(0)
    await expect(cards).not.toContainText(['错误的响应标题'])
    if (scene === 'Codex') await expect(cards.nth(1)).toContainText('—')
    await page.evaluate(() => { (window as any).__fixture.failQuota = true })
    await drawer.getByRole('button', { name: '刷新额度查询' }).click()
    await expect(drawer.locator('.stale')).toContainText('上次可用结果')
    await expect(drawer.locator('.inline-error')).toHaveText('额度服务暂不可用')
    await expect(cards.first()).toContainText(scene === 'Codex' ? '30%' : '余额0单位CNY')
    await capture(page, testInfo, `${scene.toLowerCase()}-quota.png`)
  })
}

test('DeskAPI：Codex 与 Claude 编辑回显已配置密钥、分来源地区代理策略、点击模型行检测并自动复制 ID', async ({ page, context }, testInfo) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await fixture(page)
  await idle(page)
  await expect(page.locator('.lm-brand-title')).toHaveText('DeskAPI')

  await capture(page, testInfo, 'deskapi-codex.png')

  // 1. Codex Provider 编辑自动回显已配置 API Key + 切换分来源代理策略
  let drawer = await details(page, 'Kimi')
  await drawer.getByRole('button', { name: '编辑 Provider', exact: true }).click()
  const editDialog = page.getByRole('dialog')
  const keyInput = editDialog.getByLabel('API Key', { exact: true })
  await expect(keyInput).toHaveValue('sk-fixture-codex-Kimi')
  await expect(keyInput).toHaveAttribute('type', 'password')
  await editDialog.getByRole('button', { name: '显示', exact: true }).click()
  await expect(keyInput).toHaveAttribute('type', 'text')
  await editDialog.getByRole('group', { name: 'Provider 地区代理策略' }).getByRole('button', { name: '强制直连', exact: true }).click()
  await capture(page, testInfo, 'deskapi-provider-edit.png')
  await editDialog.getByRole('button', { name: '保存', exact: true }).click()
  await expect(editDialog).toHaveCount(0)

  const kimiCard = codex(page).locator('.provider-card').filter({ has: page.getByRole('button', { name: 'Kimi', exact: true }) })
  await expect(kimiCard.locator('.provider-proxy-tag')).toHaveText('直连')

  // 2. Provider 详情模型列表点击顺带复制远程模型 ID
  drawer = await details(page, 'Kimi')
  await drawer.locator('summary').filter({ hasText: '模型发现' }).click()
  await drawer.getByRole('button', { name: '复制模型 ID fixture-opus' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('fixture-opus')
  await expect(page.locator('.toast').last()).toContainText('已复制模型 ID：fixture-opus')
  await page.keyboard.press('Escape')

  // 3. Claude Provider 编辑同样回显已配置 ANTHROPIC_AUTH_TOKEN + 分来源代理策略
  await page.getByRole('tab', { name: 'Claude', exact: true }).click()
  drawer = await details(page, 'Claude A')
  await drawer.getByRole('button', { name: '编辑 Provider', exact: true }).click()
  const claudeDialog = page.getByRole('dialog')
  const tokenInput = claudeDialog.getByLabel('ANTHROPIC_AUTH_TOKEN', { exact: true })
  await expect(tokenInput).toHaveValue('sk-fixture-claude-Claude A')
  await claudeDialog.getByRole('group', { name: 'Provider 地区代理策略' }).getByRole('button', { name: '启用代理', exact: true }).click()
  await claudeDialog.getByRole('button', { name: '保存', exact: true }).click()
  await expect(page.locator('#panel-claude .provider-card').first().locator('.provider-proxy-tag')).toHaveText('代理')

  // 4. API Probe 点击模型行检测可用性的同时自动顺带复制模型 ID
  await page.getByRole('tab', { name: 'API Probe', exact: true }).click()
  const apiPanel = page.locator('#panel-api')
  await expect(apiPanel.locator('.api-model-row').first()).toBeVisible()
  await apiPanel.getByRole('button', { name: /qwen3\.7-plus/ }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('qwen3.7-plus')
  await expect(page.locator('.toast').last()).toContainText('已复制模型 ID：qwen3.7-plus')
  await expect.poll(() => page.evaluate(() => (window as any).__fixture.calls.some((c: any) => c.cmd === 'check_api_model' && c.args.model === 'qwen3.7-plus'))).toBe(true)
  await capture(page, testInfo, 'deskapi-probe.png')
})

test('DeskAPI：非探测密钥备忘页面（URL/Key/使用场景注释）与启动时密码锁', async ({ page, context }, testInfo) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await fixture(page)
  await idle(page)

  // 1. 顶栏高度为 52px，切换至「密钥备忘」页新增记录，全程不触发任何网络探测
  const topbarH = await page.locator('.lm-topbar').evaluate((el) => el.getBoundingClientRect().height)
  expect(Math.round(topbarH)).toBe(52)

  const probeCountBefore = await page.evaluate(
    () => (window as any).__fixture.calls.filter((c: any) => c.cmd === 'inspect_provider' || c.cmd === 'probe_api_account').length,
  )

  await page.getByRole('tab', { name: '密钥备忘', exact: true }).click()
  const vaultPanel = page.locator('#panel-vault')
  await vaultPanel.getByRole('button', { name: '新增第一条备忘', exact: true }).click()

  const modal = page.getByRole('dialog')
  await modal.getByLabel('备忘名称', { exact: true }).fill('Tavily Search')
  await modal.getByRole('button', { name: '搜索 / RAG', exact: true }).click()
  await modal.getByLabel('备忘 URL', { exact: true }).fill('https://api.tavily.com/search')
  await modal.getByLabel('环境变量名', { exact: true }).fill('TAVILY_API_KEY')
  await modal.getByLabel('备忘 Key', { exact: true }).fill('tvly-prod-987654')
  await modal.getByLabel('使用场景注释', { exact: true }).fill('TinySoul 网页检索主用密钥；环境变量 TAVILY_API_KEY，免费额度 1000 次/月。')
  await modal.getByRole('button', { name: '保存备忘', exact: true }).click()

  await expect(vaultPanel.locator('.vault-detail h3')).toHaveText('Tavily Search')
  await expect(vaultPanel.locator('.vault-scenario-pill')).toHaveText('搜索 / RAG')
  await expect(vaultPanel.locator('.vault-env-pill')).toHaveText('TAVILY_API_KEY')
  await expect(vaultPanel.locator('.vault-notes-box')).toContainText('TAVILY_API_KEY')

  // 显示密钥顺带自动复制，也可按填好的环境变量名一键复制真实 .env 片段，且无任何探测请求发出
  await vaultPanel.getByRole('button', { name: '显示备忘密钥', exact: true }).click()
  await expect(vaultPanel.getByTestId('vault-key-value')).toHaveText('tvly-prod-987654')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('tvly-prod-987654')

  await vaultPanel.getByRole('button', { name: '复制 .env', exact: true }).click()
  const copiedEnv = await page.evaluate(() => navigator.clipboard.readText())
  expect(copiedEnv).toContain('TAVILY_BASE_URL="https://api.tavily.com/search"')
  expect(copiedEnv).toContain('TAVILY_API_KEY="tvly-prod-987654"')

  const probeCountAfter = await page.evaluate(
    () => (window as any).__fixture.calls.filter((c: any) => c.cmd === 'inspect_provider' || c.cmd === 'probe_api_account').length,
  )
  expect(probeCountAfter).toBe(probeCountBefore)
  await capture(page, testInfo, 'deskapi-vault.png')

  // 2. 配置启动时密码保护，模拟重新启动应用后输入正确密码即免回车自动解锁
  await page.getByRole('button', { name: '启动锁', exact: true }).click()
  const lockDialog = page.getByRole('dialog')
  await lockDialog.getByLabel('新启动密码', { exact: true }).fill('desk-2026')
  await lockDialog.getByLabel('确认新密码', { exact: true }).fill('desk-2026')
  await lockDialog.getByRole('button', { name: '启用启动密码', exact: true }).click()
  await expect(page.getByRole('button', { name: '立即锁定', exact: true })).toBeVisible()

  await page.evaluate(() => sessionStorage.clear())
  await page.reload()
  const lockStage = page.getByRole('main', { name: '启动密码验证界面' })
  await expect(lockStage).toBeVisible()
  await expect(page.locator('.scene-workspace')).toHaveCount(0)
  await capture(page, testInfo, 'deskapi-startup-lock.png')

  // 输错并提交会提示剩余尝试次数；随后输入正确密码无需按回车/无需点按钮即刻自动解锁
  await lockStage.getByLabel('启动密码', { exact: true }).fill('wrong')
  await lockStage.getByRole('button', { name: '解锁进入 DeskAPI', exact: true }).click()
  await expect(lockStage.getByRole('alert')).toContainText('还可尝试 4 次')

  await lockStage.getByLabel('启动密码', { exact: true }).fill('desk-2026')
  await expect(page.getByRole('tab', { name: '密钥备忘', exact: true })).toBeVisible()
})


