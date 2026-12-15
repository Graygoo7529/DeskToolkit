export interface StartupLockConfig {
  enabled: boolean
  salt: string
  passwordHash: string
  idleMinutes: number // 0 = 仅每次启动时验证
  failedAttempts: number
  lockedUntil: number
  lastActiveAt: number
}

const CONFIG_KEY = 'deskapi.startupLock.v1'
const SESSION_KEY = 'deskapi.startupLock.session.v1'

export const IDLE_OPTIONS = [
  { value: 0, label: '仅每次启动时验证' },
  { value: 15, label: '闲置 15 分钟后重新验证' },
  { value: 30, label: '闲置 30 分钟后重新验证' },
  { value: 60, label: '闲置 60 分钟后重新验证' },
] as const

const DEFAULT_CONFIG: StartupLockConfig = {
  enabled: false,
  salt: '',
  passwordHash: '',
  idleMinutes: 0,
  failedAttempts: 0,
  lockedUntil: 0,
  lastActiveAt: 0,
}

export function readStartupLockConfig(): StartupLockConfig {
  try {
    const raw = localStorage.getItem(CONFIG_KEY)
    if (!raw) return DEFAULT_CONFIG
    const parsed = JSON.parse(raw) as Partial<StartupLockConfig>
    return {
      enabled: Boolean(parsed.enabled && parsed.passwordHash && parsed.salt),
      salt: typeof parsed.salt === 'string' ? parsed.salt : '',
      passwordHash: typeof parsed.passwordHash === 'string' ? parsed.passwordHash : '',
      idleMinutes: typeof parsed.idleMinutes === 'number' && parsed.idleMinutes >= 0 ? parsed.idleMinutes : 0,
      failedAttempts: typeof parsed.failedAttempts === 'number' ? parsed.failedAttempts : 0,
      lockedUntil: typeof parsed.lockedUntil === 'number' ? parsed.lockedUntil : 0,
      lastActiveAt: typeof parsed.lastActiveAt === 'number' ? parsed.lastActiveAt : 0,
    }
  } catch {
    return DEFAULT_CONFIG
  }
}

export function writeStartupLockConfig(config: StartupLockConfig): StartupLockConfig {
  try {
    localStorage.setItem(CONFIG_KEY, JSON.stringify(config))
  } catch {
    /* ignore */
  }
  return config
}

async function hashSecret(salt: string, secret: string): Promise<string> {
  const data = new TextEncoder().encode(`deskapi:${salt}:${secret}`)
  if (typeof crypto !== 'undefined' && crypto.subtle) {
    const digest = await crypto.subtle.digest('SHA-256', data)
    return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('')
  }
  let h = 2166136261
  for (const byte of data) {
    h ^= byte
    h = Math.imul(h, 16777619)
  }
  return (h >>> 0).toString(16).padStart(8, '0')
}

function randomSalt(): string {
  const bytes = new Uint8Array(16)
  if (typeof crypto !== 'undefined' && crypto.getRandomValues) {
    crypto.getRandomValues(bytes)
  } else {
    for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256)
  }
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}

export function isStartupSessionUnlocked(config: StartupLockConfig, now = Date.now()): boolean {
  if (!config.enabled) return true
  if (config.lockedUntil > now) return false
  try {
    const token = sessionStorage.getItem(SESSION_KEY)
    if (token !== config.passwordHash) return false
  } catch {
    return false
  }
  if (config.idleMinutes > 0 && config.lastActiveAt > 0) {
    if (now - config.lastActiveAt > config.idleMinutes * 60_000) {
      lockStartupSession()
      return false
    }
  }
  return true
}

export function markStartupSessionUnlocked(config: StartupLockConfig, now = Date.now()): StartupLockConfig {
  try {
    sessionStorage.setItem(SESSION_KEY, config.passwordHash)
  } catch {
    /* ignore */
  }
  return writeStartupLockConfig({
    ...config,
    failedAttempts: 0,
    lockedUntil: 0,
    lastActiveAt: now,
  })
}

export function lockStartupSession(): void {
  try {
    sessionStorage.removeItem(SESSION_KEY)
  } catch {
    /* ignore */
  }
}

export function touchStartupActivity(now = Date.now()): StartupLockConfig {
  const cfg = readStartupLockConfig()
  if (!cfg.enabled) return cfg
  if (now - cfg.lastActiveAt < 10_000) return cfg
  return writeStartupLockConfig({ ...cfg, lastActiveAt: now })
}

export async function configureStartupPassword(
  password: string,
  idleMinutes: number,
): Promise<StartupLockConfig> {
  if (password.length < 4 || password.length > 64) {
    throw new Error('启动密码长度需为 4 至 64 个字符')
  }
  const salt = randomSalt()
  const passwordHash = await hashSecret(salt, password)
  const next: StartupLockConfig = {
    enabled: true,
    salt,
    passwordHash,
    idleMinutes,
    failedAttempts: 0,
    lockedUntil: 0,
    lastActiveAt: Date.now(),
  }
  return markStartupSessionUnlocked(next)
}

export function disableStartupPassword(): StartupLockConfig {
  lockStartupSession()
  return writeStartupLockConfig(DEFAULT_CONFIG)
}

export function cooldownDurationMs(attempts: number): number {
  if (attempts >= 10) return 15 * 60_000
  if (attempts >= 8) return 5 * 60_000
  if (attempts >= 5) return 60_000
  return 0
}

export async function isStartupPasswordQuickMatch(
  config: StartupLockConfig,
  candidate: string,
  now = Date.now(),
): Promise<boolean> {
  if (!config.enabled || !config.passwordHash || config.lockedUntil > now) return false
  if (candidate.length < 4) return false
  const digest = await hashSecret(config.salt, candidate)
  return digest === config.passwordHash
}

export async function verifyStartupPassword(
  config: StartupLockConfig,
  candidate: string,
  now = Date.now(),
): Promise<{ ok: boolean; config: StartupLockConfig; error?: string }> {
  if (!config.enabled) return { ok: true, config }
  if (config.lockedUntil > now) {
    const secs = Math.ceil((config.lockedUntil - now) / 1000)
    return { ok: false, config, error: `输入错误过多，请 ${secs} 秒后再试` }
  }
  const digest = await hashSecret(config.salt, candidate)
  if (digest === config.passwordHash) {
    return { ok: true, config: markStartupSessionUnlocked(config, now) }
  }
  const failedAttempts = config.failedAttempts + 1
  const cooldown = cooldownDurationMs(failedAttempts)
  const lockedUntil = cooldown > 0 ? now + cooldown : 0
  const updated = writeStartupLockConfig({
    ...config,
    failedAttempts,
    lockedUntil,
  })
  if (cooldown > 0) {
    const secs = Math.ceil(cooldown / 1000)
    return { ok: false, config: updated, error: `连续输错 ${failedAttempts} 次，界面已暂时锁定 ${secs} 秒` }
  }
  const remain = Math.max(0, 5 - failedAttempts)
  return {
    ok: false,
    config: updated,
    error: remain > 0 ? `密码不正确（还可尝试 ${remain} 次）` : '密码不正确',
  }
}
