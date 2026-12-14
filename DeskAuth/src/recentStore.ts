const RECENT_STORAGE_KEY = 'deskauth.recent.v1'

type RecentDirectoryStore = Record<string, Record<string, number>>

function readAll(): RecentDirectoryStore {
  try {
    const raw = localStorage.getItem(RECENT_STORAGE_KEY)
    if (!raw) return {}
    const parsed = JSON.parse(raw) as unknown
    if (!parsed || typeof parsed !== 'object') return {}
    return parsed as RecentDirectoryStore
  } catch {
    return {}
  }
}

function writeAll(store: RecentDirectoryStore): void {
  try {
    localStorage.setItem(RECENT_STORAGE_KEY, JSON.stringify(store))
  } catch {
    /* ignore storage quota errors */
  }
}

export function readRecentMap(dataDir: string | null | undefined): Record<string, number> {
  if (!dataDir) return {}
  const all = readAll()
  const entry = all[dataDir]
  return entry && typeof entry === 'object' ? { ...entry } : {}
}

export function touchRecentAccount(
  dataDir: string | null | undefined,
  accountId: string,
): Record<string, number> {
  if (!dataDir || !accountId) return {}
  const all = readAll()
  const current = all[dataDir] && typeof all[dataDir] === 'object' ? { ...all[dataDir] } : {}
  const highest = Object.values(current).reduce((max, value) => (value > max ? value : max), 0)
  current[accountId] = Math.max(Date.now(), highest + 1)
  all[dataDir] = current
  writeAll(all)
  return current
}
