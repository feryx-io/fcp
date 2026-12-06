/**
 * How System › Configuration draws a setting from its JSON Schema
 * (docs/CONFIGURATION_IN_DATABASE.md §4): the control a key gets, a value
 * as text and back, where a value comes from, and the changes a page has
 * made but not saved.
 */
import type { EffectiveSetting, SettingChange, SettingKey, SettingLayer } from '@/api/endpoints'

type Json = unknown
type Schema = Record<string, Json>

/** The control a key is edited with. */
export type Shape =
  | { type: 'boolean'; nullable: boolean }
  | { type: 'integer' | 'number'; nullable: boolean; min?: number; max?: number }
  | { type: 'string'; nullable: boolean }
  | { type: 'enum'; nullable: boolean; options: string[] }
  | { type: 'strings'; nullable: boolean }
  | { type: 'json'; nullable: boolean }

const isObj = (v: Json): v is Schema => typeof v === 'object' && v !== null && !Array.isArray(v)

/** A schema with its `$ref` (into the service's `defs`) followed. */
function deref(schema: Json, defs: Schema, depth = 0): Schema {
  if (!isObj(schema)) return {}
  const ref = schema.$ref
  if (typeof ref === 'string' && depth < 8) {
    const name = ref.replace(/^#\/(\$defs|definitions)\//, '')
    const target = defs[name]
    const { $ref: _ignored, ...rest } = schema
    return { ...deref(target, defs, depth + 1), ...rest }
  }
  if (Array.isArray(schema.allOf) && schema.allOf.length === 1) {
    const { allOf, ...rest } = schema
    return { ...deref(allOf[0], defs, depth + 1), ...rest }
  }
  return schema
}

const isNull = (s: Schema) => s.type === 'null' || (s.const === null && s.type === undefined)

/** The values of an enum schema, if it is one. */
function enumValues(s: Schema, defs: Schema): string[] | null {
  if (Array.isArray(s.enum) && s.enum.every((v) => typeof v === 'string')) return s.enum as string[]
  const alts = (s.oneOf ?? s.anyOf) as Json[] | undefined
  if (Array.isArray(alts) && alts.length > 0) {
    const values: string[] = []
    for (const a of alts.map((x) => deref(x, defs))) {
      if (isNull(a)) continue
      if (typeof a.const === 'string') values.push(a.const)
      else if (Array.isArray(a.enum) && a.enum.every((v) => typeof v === 'string')) values.push(...(a.enum as string[]))
      else return null
    }
    return values.length > 0 ? values : null
  }
  return null
}

/** The control for a key. */
export function shapeOf(key: SettingKey, defs: Schema): Shape {
  if (key.collection) return { type: 'json', nullable: false }
  let s = deref(key.schema, defs)
  let nullable = false
  // `anyOf: [T, null]` and `type: [T, "null"]`: an optional value.
  const alts = (s.anyOf ?? s.oneOf) as Json[] | undefined
  if (Array.isArray(alts)) {
    const resolved = alts.map((a) => deref(a, defs))
    const rest = resolved.filter((a) => !isNull(a))
    if (rest.length < resolved.length) nullable = true
    if (rest.length === 1) s = { ...rest[0] }
  }
  if (Array.isArray(s.type)) {
    const types = (s.type as string[]).filter((t) => t !== 'null')
    if (types.length < (s.type as string[]).length) nullable = true
    s = { ...s, type: types.length === 1 ? types[0] : types }
  }
  const options = enumValues(s, defs)
  if (options) return { type: 'enum', nullable, options }
  switch (s.type) {
    case 'boolean':
      return { type: 'boolean', nullable }
    case 'integer':
    case 'number':
      return {
        type: s.type,
        nullable,
        min: typeof s.minimum === 'number' ? s.minimum : undefined,
        max: typeof s.maximum === 'number' ? s.maximum : undefined,
      }
    case 'string':
      return { type: 'string', nullable }
    case 'array': {
      const items = deref(s.items, defs)
      if (items.type === 'string' && !enumValues(items, defs)) return { type: 'strings', nullable }
      return { type: 'json', nullable }
    }
    default:
      return { type: 'json', nullable }
  }
}

/** A value as its control shows it. */
export function toText(shape: Shape, value: Json): string {
  if (value === null || value === undefined) return ''
  switch (shape.type) {
    case 'strings':
      return Array.isArray(value) ? value.join('\n') : JSON.stringify(value)
    case 'json':
      return JSON.stringify(value, null, 2)
    default:
      return typeof value === 'string' ? value : JSON.stringify(value)
  }
}

/** What a control's text means as a value, or why it means nothing. */
export function fromText(shape: Shape, text: string): { value: Json } | { error: string } {
  const t = text.trim()
  if (t === '' && shape.nullable && shape.type !== 'strings') return { value: null }
  switch (shape.type) {
    case 'integer': {
      if (!/^-?\d+$/.test(t)) return { error: 'a whole number' }
      return inRange(shape, Number(t))
    }
    case 'number': {
      const n = Number(t)
      if (t === '' || Number.isNaN(n)) return { error: 'a number' }
      return inRange(shape, n)
    }
    case 'strings':
      return { value: text.split('\n').map((l) => l.trim()).filter((l) => l !== '') }
    case 'json':
      try {
        return { value: JSON.parse(text) }
      } catch {
        return { error: 'JSON' }
      }
    default:
      return { value: text }
  }
}

function inRange(shape: { min?: number; max?: number }, n: number): { value: Json } | { error: string } {
  if (shape.min !== undefined && n < shape.min) return { error: `at least ${shape.min}` }
  if (shape.max !== undefined && n > shape.max) return { error: `at most ${shape.max}` }
  return { value: n }
}

/** A value in a line of text: the page's display of one. */
export function show(value: Json): string {
  if (value === null || value === undefined) return 'none'
  if (typeof value === 'string') return value === '' ? '""' : value
  return JSON.stringify(value)
}

/** The kinds' names as the page says them. */
const KINDS: Record<string, string> = {
  admin: 'Admin',
  'api-gateway': 'API gateway',
  backup: 'Backup',
  'call-manager': 'Call managers',
  conference: 'Conference servers',
  'events-server': 'Events servers',
  events: 'Events servers',
  ivr: 'IVR servers',
  jobs: 'Jobs',
  link: 'Site link',
  'media-server': 'Media servers',
  media: 'Media servers',
  presence: 'Presence servers',
  registrar: 'Registrars',
  sbc: 'SBCs',
  tts: 'TTS servers',
  voicemail: 'Voicemail servers',
  'webrtc-gateway': 'WebRTC gateways',
}

export const kindLabel = (kind: string) => KINDS[kind] ?? kind

/** A beacon's kind (`call_manager`) as the catalog names it (`call-manager`). */
export const catalogKind = (beaconKind: string) => beaconKind.replace(/_/g, '-')

/** Where an effective value comes from, in words. */
export function sourceLabel(e: Pick<EffectiveSetting, 'source'> | undefined): string {
  const s = e?.source
  if (!s) return 'default'
  if (s.layer === 'platform') return 'platform'
  if (s.layer === 'service') return kindLabel(s.target)
  return s.target
}

/** A change made on the page and not yet saved: one key at one layer. */
export type Draft = {
  layer: SettingLayer
  /** The node's id, the kind, or '' for the platform. */
  target: string
  /** The kind, '' for the platform. */
  service: string
  key: string
  secret: boolean
  /** A remove: back to the layer below. */
  remove?: boolean
  value?: Json
  reference?: string
  /** What it was, for the diff. */
  before: string
}

export const draftId = (d: Pick<Draft, 'layer' | 'target' | 'service' | 'key'>) =>
  `${d.layer}|${d.target}|${d.service}|${d.key}`

/** Where a draft is set, in words: platform, a kind, or a node. */
export function draftWhere(d: Pick<Draft, 'layer' | 'target' | 'service'>): string {
  if (d.layer === 'platform') return 'platform'
  if (d.layer === 'service') return kindLabel(d.service)
  return `${d.target} (${kindLabel(d.service)})`
}

/** What a draft sets, in words. */
export function draftAfter(d: Draft): string {
  if (d.remove) return 'removed: back to the layer below'
  if (d.reference) return `reference ${d.reference}`
  if (d.secret) return 'replaced (hidden)'
  return show(d.value)
}

/** A draft as the API takes it; `confirm` for one of the admin's lifelines. */
export function toChange(d: Draft, confirm?: string): SettingChange {
  const change: SettingChange = { layer: d.layer, key: d.key }
  if (d.layer === 'node') change.target = d.target
  if (d.layer !== 'platform') change.service = d.service
  if (d.remove) change.remove = true
  else if (d.reference) change.reference = d.reference
  else change.value = (d.value ?? null) as SettingChange['value']
  if (confirm !== undefined) {
    // A removal is confirmed by its key, a value by itself typed back.
    let typed: Json = confirm
    if (!d.remove && !d.reference && typeof d.value !== 'string') {
      try { typed = JSON.parse(confirm) } catch { typed = confirm }
    }
    change.confirm = typed as SettingChange['confirm']
  }
  return change
}

/** The label the API gives an address (`SettingAddress::label`). */
export function addressLabel(d: Pick<Draft, 'layer' | 'target' | 'service' | 'key'>): string {
  if (d.layer === 'platform') return `platform:${d.key}`
  if (d.layer === 'service') return `service ${d.service}:${d.key}`
  return `node ${d.target} (${d.service}):${d.key}`
}
