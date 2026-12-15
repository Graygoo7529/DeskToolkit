export const PIN_STORAGE_KEY = 'deskauth.pin.v1'
export const PIN_SESSION_KEY = 'deskauth.pin.session'

export interface PinLockConfig {
  enabled: boolean
  salt: string
  pinHash: string
  pinLength: number
  idleMinutes: number
  failedAttempts: number
  lockedUntil: number
  lastActiveAt: number
}

export const IDLE_OPTIONS = [
  { value: 0, label: '仅重启时验证' },
  { value: 5, label: '5 分钟未打开' },
  { value: 15, label: '15 分钟未打开' },
  { value: 30, label: '30 分钟未打开' },
  { value: 60, label: '60 分钟未打开' },
] as const

const DEFAULT_PIN_CONFIG: PinLockConfig = {
  enabled: false,
  salt: '',
  pinHash: '',
  pinLength: 4,
  idleMinutes: 30,
  failedAttempts: 0,
  lockedUntil: 0,
  lastActiveAt: 0,
}

export function readPinConfig(): PinLockConfig {
  try {
    const raw = localStorage.getItem(PIN_STORAGE_KEY)
    if (!raw) return { ...DEFAULT_PIN_CONFIG }
    const parsed = JSON.parse(raw) as Partial<PinLockConfig>
    if (!parsed || typeof parsed !== 'object') return { ...DEFAULT_PIN_CONFIG }
    return {
      enabled: Boolean(parsed.enabled && parsed.pinHash),
      salt: typeof parsed.salt === 'string' ? parsed.salt : '',
      pinHash: typeof parsed.pinHash === 'string' ? parsed.pinHash : '',
      pinLength:
        typeof parsed.pinLength === 'number' && parsed.pinLength >= 4 && parsed.pinLength <= 8
          ? parsed.pinLength
          : 4,
      idleMinutes: typeof parsed.idleMinutes === 'number' && parsed.idleMinutes >= 0 ? parsed.idleMinutes : 30,
      failedAttempts:
        typeof parsed.failedAttempts === 'number' && parsed.failedAttempts > 0
          ? parsed.failedAttempts
          : 0,
      lockedUntil: typeof parsed.lockedUntil === 'number' ? parsed.lockedUntil : 0,
      lastActiveAt: typeof parsed.lastActiveAt === 'number' ? parsed.lastActiveAt : 0,
    }
  } catch {
    return { ...DEFAULT_PIN_CONFIG }
  }
}

export function writePinConfig(next: PinLockConfig): PinLockConfig {
  try {
    localStorage.setItem(PIN_STORAGE_KEY, JSON.stringify(next))
  } catch {
    /* ignore */
  }
  return next
}

export function clearPinConfig(): PinLockConfig {
  try {
    localStorage.removeItem(PIN_STORAGE_KEY)
    sessionStorage.removeItem(PIN_SESSION_KEY)
  } catch {
    /* ignore */
  }
  return { ...DEFAULT_PIN_CONFIG }
}

export function isSessionUnlocked(config: PinLockConfig, now = Date.now()): boolean {
  if (!config.enabled || !config.pinHash) return true
  if (config.lockedUntil > now) return false
  let token = ''
  try {
    token = sessionStorage.getItem(PIN_SESSION_KEY) ?? ''
  } catch {
    return false
  }
  if (token !== config.pinHash) return false
  if (config.idleMinutes > 0 && config.lastActiveAt > 0) {
    if (now - config.lastActiveAt >= config.idleMinutes * 60_000) {
      lockPinSession()
      return false
    }
  }
  return true
}

export function lockPinSession(): void {
  try {
    sessionStorage.removeItem(PIN_SESSION_KEY)
  } catch {
    /* ignore */
  }
}

export function markPinSessionUnlocked(config: PinLockConfig, now = Date.now()): PinLockConfig {
  const updated: PinLockConfig = {
    ...config,
    failedAttempts: 0,
    lockedUntil: 0,
    lastActiveAt: now,
  }
  writePinConfig(updated)
  try {
    sessionStorage.setItem(PIN_SESSION_KEY, config.pinHash)
  } catch {
    /* ignore */
  }
  return updated
}

export function touchPinActivity(now = Date.now()): void {
  const current = readPinConfig()
  if (!current.enabled) return
  if (now - current.lastActiveAt < 15_000) return
  writePinConfig({ ...current, lastActiveAt: now })
}

export function randomSalt(): string {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}

export async function hashPin(pin: string, salt: string): Promise<string> {
  const payload = new TextEncoder().encode(`deskauth:${salt}:${pin}`)
  if (crypto.subtle) {
    const digest = await crypto.subtle.digest('SHA-256', payload)
    return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('')
  }
  // Fallback FNV-1a double-pass for non-secure test contexts if subtle is unavailable
  let h1 = 0x811c9dc5
  let h2 = 0x01000193
  for (const byte of payload) {
    h1 ^= byte
    h1 = Math.imul(h1, 0x01000193) >>> 0
    h2 ^= byte + (h1 & 0xff)
    h2 = Math.imul(h2, 0x85ebca6b) >>> 0
  }
  return `${h1.toString(16).padStart(8, '0')}${h2.toString(16).padStart(8, '0')}`
}

export function lockoutDurationMs(failedAttempts: number): number {
  if (failedAttempts >= 10) return 15 * 60_000
  if (failedAttempts >= 8) return 5 * 60_000
  if (failedAttempts >= 5) return 60_000
  return 0
}

export async function setupPin(pin: string, idleMinutes: number): Promise<PinLockConfig> {
  if (!/^\d{4,8}$/.test(pin)) {
    throw new Error('请输入 4 至 8 位数字 PIN')
  }
  const salt = randomSalt()
  const pinHash = await hashPin(pin, salt)
  const now = Date.now()
  const next: PinLockConfig = {
    enabled: true,
    salt,
    pinHash,
    pinLength: pin.length,
    idleMinutes,
    failedAttempts: 0,
    lockedUntil: 0,
    lastActiveAt: now,
  }
  return markPinSessionUnlocked(next, now)
}

export async function isPinQuickMatch(
  config: PinLockConfig,
  candidate: string,
  now = Date.now(),
): Promise<boolean> {
  if (!config.enabled || !config.pinHash || config.lockedUntil > now) return false
  if (candidate.length < 4) return false
  const candidateHash = await hashPin(candidate, config.salt)
  return candidateHash === config.pinHash
}

export async function verifyPinAttempt(
  config: PinLockConfig,
  candidate: string,
  now = Date.now(),
): Promise<{ ok: boolean; config: PinLockConfig; error?: string }> {
  if (config.lockedUntil > now) {
    const remainSec = Math.max(1, Math.ceil((config.lockedUntil - now) / 1000))
    return {
      ok: false,
      config,
      error: `错误次数过多，请等待 ${remainSec} 秒后重试`,
    }
  }
  const candidateHash = await hashPin(candidate, config.salt)
  if (candidateHash === config.pinHash) {
    return {
      ok: true,
      config: markPinSessionUnlocked(config, now),
    }
  }
  const failedAttempts = config.failedAttempts + 1
  const penaltyMs = lockoutDurationMs(failedAttempts)
  const lockedUntil = penaltyMs > 0 ? now + penaltyMs : 0
  const next = writePinConfig({
    ...config,
    failedAttempts,
    lockedUntil,
  })
  lockPinSession()
  if (penaltyMs > 0) {
    const remainSec = Math.ceil(penaltyMs / 1000)
    return {
      ok: false,
      config: next,
      error: `PIN 连续错误 ${failedAttempts} 次，界面已暂时锁定 ${remainSec} 秒`,
    }
  }
  return {
    ok: false,
    config: next,
    error: `PIN 不正确，还可尝试 ${5 - failedAttempts} 次`,
  }
}
