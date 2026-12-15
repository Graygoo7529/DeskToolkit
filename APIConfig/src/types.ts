export interface Home {
  name: string
  location: string
}

export type ProxyMode = 'global' | 'on' | 'off'

export interface Provider {
  name: string
  color: string
  url: string
  key_masked: string
  proxy_mode?: ProxyMode
  inspection: InspectionSettings
}

export interface HomeStatus {
  config_exists: boolean
  auth_exists: boolean
  base_url: string | null
  api_key_masked: string | null
  matched_provider: string | null
}

export interface ClaudeHome {
  name: string
  location: string
}

export type ClaudeProvider = Provider

export interface ClaudeStatus {
  settings_exists: boolean
  base_url: string | null
  auth_token_masked: string | null
  matched_provider: string | null
}

export interface State {
  homes: Home[]
  providers: Provider[]
  data_dir: string
  statuses: Record<string, HomeStatus>
  claude_homes: ClaudeHome[]
  claude_providers: ClaudeProvider[]
  claude_statuses: Record<string, ClaudeStatus>
  proxy: ProxySettings
}

export interface ProxySettings {
  enabled: boolean
  https_proxy: string
  https_proxys: string
}

export type Scene = 'codex' | 'claude'
export type ProbeTask = 'connection' | 'models' | 'quota'
export type Auth = 'auto' | 'none'
export interface InspectionSettings {
  models_path: string
  models_auth_mode: Auth
  quota: QuotaSettings
}
export type InspectionInput = Omit<InspectionSettings, 'quota'> & { quota: QuotaInput }

export interface ProbeResult {
  status: 'ok' | 'partial' | 'error' | 'skipped'
  message: string
  checked_at: number
  latency_ms: number
  http_status: number | null
  models: { id: string; name: string | null }[]
  quota: {
    balance: number | null
    unit: string
    membership: string | null
    windows: { id?: string; name: string; used: number | null; limit: number | null; remaining: number | null; reset_at: string | null }[]
  } | null
}
export interface ProbeSlot {
  pending?: 'queued' | 'running'
  result?: ProbeResult
  lastGood?: ProbeResult
}
export type ProviderResults = Partial<Record<ProbeTask, ProbeSlot>>

export interface ApiAccount {
  id: string
  kind: 'subscription' | 'direct'
  name: string
  url: string
  key_masked: string
  color: string
  configured: boolean
  endpoints: ApiEndpoint[]
  quota: QuotaSettings
  console_url: string
  proxy_mode?: ProxyMode
}

export type ApiProtocol = 'openai' | 'openai_responses' | 'anthropic' | 'genai'
export interface ApiEndpoint { protocol: ApiProtocol; url: string; auth_mode: Auth }
export interface QuotaSettings { profile: string }
export interface QuotaInput extends QuotaSettings { presentation: 'balance' | 'quota'; path: string; auth_mode: Auth; balance_pointer: string; used_pointer: string; limit_pointer: string; remaining_pointer: string; reset_pointer: string; unit: string }
export interface ApiProbeProfile { id: string; label: string; description: string; kind: string; layout_ids: string[]; layout_label: string; blocks: { component: string; source: string; title: string }[]; editable?: boolean }

export interface ApiProbeResult {
  model_sets: { protocol: ApiProtocol; result: ProbeResult }[]
  quota: ProbeResult | null
}

export interface VaultRecord {
  id: string
  name: string
  url: string
  key_masked: string
  has_key: boolean
  env_key?: string
  scenario: string
  notes: string
  color: string
  updated_at: number
}

export interface VaultRecordInput {
  id: string | null
  name: string
  url: string
  key: string
  keepExistingKey: boolean
  envKey?: string
  scenario: string
  notes: string
}
