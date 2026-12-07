/**
 * System › Configuration (docs/CONFIGURATION_IN_DATABASE.md §4, C4): the
 * platform's settings, drawn from the catalog's schema.
 *
 * - By service: each kind's sections as forms; each key with its
 *   description, live or restart mark, the value in effect and where it
 *   comes from, removal back to the layer below, a secret's Replace, and
 *   per-node values where its scope allows; the keys its file keeps
 *   (bootstrap, never read, content) listed with why.
 * - By node: what a node applied, its pending restarts with Drain and
 *   restart, its drift and pins, and its own values.
 * - Save shows the change as a diff, what refuses it, which nodes take it
 *   live and which need a restart; the admin's lifelines are typed back.
 * - History with revert by change; import and export; conflicts; search
 *   across every key and description.
 *
 * Platform administrators only.
 */
import { useCallback, useMemo, useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, Save, Search } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  services as servicesApi, settings, type EffectiveSetting, type ServiceSchema, type SettingKey,
} from '@/api/endpoints'
import { useAuthStore } from '@/stores/auth'
import { type Draft, catalogKind, draftId, kindLabel } from '@/lib/settingsForm'
import { cn } from '@/lib/utils'
import { SettingField, type Drafts, type EditAt } from '@/components/configuration/SettingField'
import { SaveDialog } from '@/components/configuration/SaveDialog'
import { NodesTab } from '@/components/configuration/NodesTab'
import { HistoryTab } from '@/components/configuration/HistoryTab'
import { ConflictsCard, ImportTab } from '@/components/configuration/ImportTab'

const TABS = [
  { id: 'services', label: 'By service' },
  { id: 'nodes', label: 'By node' },
  { id: 'history', label: 'History' },
  { id: 'import', label: 'Import and export' },
] as const
type Tab = (typeof TABS)[number]['id']

/** Where the page writes a key of a kind's: the platform's at the platform. */
const editAt = (k: SettingKey, kind: string): EditAt =>
  k.scope === 'platform'
    ? { layer: 'platform', target: '', service: '' }
    : { layer: 'service', target: kind, service: kind }

/** The first part of a key: its section. */
const section = (key: string) => key.split('.')[0]

const MODE: Record<string, string> = { bootstrap: 'bootstrap', never_read: 'never read', content: 'content' }

function NotStored({ service, filter }: { service: ServiceSchema; filter?: string }) {
  const [open, setOpen] = useState(false)
  const q = filter?.toLowerCase()
  const keys = service.not_stored.filter((n) => !q || [n.key, n.description, n.why].some((t) => t.toLowerCase().includes(q)))
  if (keys.length === 0) return null
  const shown = open || !!q
  return (
    <Card>
      <CardHeader className="pb-2">
        <button className="flex items-center gap-1 text-left font-semibold" onClick={() => setOpen(!open)} aria-expanded={shown}>
          {shown ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
          Kept outside the store ({keys.length})
        </button>
        <CardDescription>
          Read from the node&apos;s file or environment, never read, or records moving to tables of their own: not set here.
        </CardDescription>
      </CardHeader>
      {shown && (
        <CardContent>
          {keys.map((n) => (
            <div key={n.key} className="border-b py-2 last:border-0" data-setting={n.key}>
              <div className="flex flex-wrap items-center gap-2">
                <code className="text-sm font-semibold">{n.key}</code>
                <Badge variant="outline">{MODE[n.mode] ?? n.mode}</Badge>
              </div>
              <p className="text-sm text-muted-foreground">{n.description}</p>
              <p className="text-xs text-muted-foreground">{n.why}</p>
            </div>
          ))}
        </CardContent>
      )}
    </Card>
  )
}

type FieldProps = {
  service: ServiceSchema
  effective: Map<string, EffectiveSetting>
  drafts: Drafts
  nodesOf: (kind: string) => string[]
}

function Field({ k, service, effective, drafts, nodesOf }: FieldProps & { k: SettingKey }) {
  return (
    <SettingField
      k={k}
      defs={service.defs as Record<string, unknown>}
      eff={effective.get(k.key)}
      at={editAt(k, service.kind)}
      drafts={drafts}
      readsStore={service.reads_store}
      kind={service.kind}
      nodes={nodesOf(service.kind)}
    />
  )
}

function ServiceView(props: FieldProps) {
  const { service } = props
  const sections = useMemo(() => {
    const m = new Map<string, SettingKey[]>()
    for (const k of service.keys) {
      const s = section(k.key)
      m.set(s, [...(m.get(s) ?? []), k])
    }
    return [...m.entries()]
  }, [service])
  const [open, setOpen] = useState<Set<string>>(new Set())
  const toggle = (s: string) => {
    const next = new Set(open)
    if (next.has(s)) next.delete(s)
    else next.add(s)
    setOpen(next)
  }
  return (
    <div className="space-y-3">
      <div>
        <h2 className="text-xl font-semibold">{kindLabel(service.kind)}</h2>
        <p className="text-sm text-muted-foreground">
          <code>{service.binary}</code> · {service.keys.length} settings.{' '}
          {service.reads_store
            ? 'It reads the store: live keys are taken at once, restart keys at its next start.'
            : 'It reads its file at startup until it moves to the store (C5–C8): every change here takes effect at its next start, whatever a key\'s mark says.'}
        </p>
      </div>
      {sections.map(([name, keys]) => (
        <Card key={name}>
          <CardHeader className="py-3">
            <button className="flex items-center gap-1 text-left font-semibold" onClick={() => toggle(name)}
              aria-expanded={open.has(name)} aria-label={`Section ${name}`}>
              {open.has(name) ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
              <code>[{name}]</code>
              <span className="text-sm font-normal text-muted-foreground">{keys.length}</span>
            </button>
          </CardHeader>
          {open.has(name) && (
            <CardContent>{keys.map((k) => <Field key={k.key} k={k} {...props} />)}</CardContent>
          )}
        </Card>
      ))}
      <NotStored service={service} />
    </div>
  )
}

/** Every key and description matching, across every service. */
function SearchResults({ q, schema, effectiveOf, drafts, nodesOf }: {
  q: string
  schema: ServiceSchema[]
  effectiveOf: (kind: string) => Map<string, EffectiveSetting>
  drafts: Drafts
  nodesOf: (kind: string) => string[]
}) {
  const needle = q.toLowerCase()
  const groups = schema
    .map((s) => ({
      s,
      keys: s.keys.filter((k) => k.key.toLowerCase().includes(needle) || k.description.toLowerCase().includes(needle)),
      other: s.not_stored.some((n) => [n.key, n.description, n.why].some((t) => t.toLowerCase().includes(needle))),
    }))
    .filter((g) => g.keys.length > 0 || g.other)
  const total = groups.reduce((n, g) => n + g.keys.length, 0)
  if (groups.length === 0) return <p className="text-sm text-muted-foreground">No setting matches “{q}”.</p>
  return (
    <div className="space-y-4" aria-label="Search results">
      <p className="text-sm text-muted-foreground">{total} setting{total === 1 ? '' : 's'} match.</p>
      {groups.map(({ s, keys }) => (
        <div key={s.kind} className="space-y-2">
          {keys.length > 0 && (
            <Card>
              <CardHeader className="py-3"><CardTitle className="text-base">{kindLabel(s.kind)}</CardTitle></CardHeader>
              <CardContent>
                {keys.slice(0, 50).map((k) => (
                  <Field key={k.key} k={k} service={s} effective={effectiveOf(s.kind)} drafts={drafts} nodesOf={nodesOf} />
                ))}
                {keys.length > 50 && <p className="pt-2 text-sm text-muted-foreground">And {keys.length - 50} more: narrow the search.</p>}
              </CardContent>
            </Card>
          )}
          <NotStored service={s} filter={q} />
        </div>
      ))}
    </div>
  )
}

export function ConfigurationPage() {
  const queryClient = useQueryClient()
  const { user } = useAuthStore()
  const platformAdmin = user?.role === 'super_admin'
  const [params, setParams] = useSearchParams()
  const tab = (params.get('tab') as Tab | null) ?? 'services'
  const kind = params.get('kind')
  const node = params.get('node')
  const [search, setSearch] = useState('')
  const [map, setMap] = useState<Map<string, Draft>>(new Map())
  const [saving, setSaving] = useState(false)
  const [note, setNote] = useState<string | null>(null)

  const schema = useQuery({ queryKey: ['settings', 'schema'], queryFn: settings.schema, staleTime: Infinity, enabled: platformAdmin })
  const effective = useQuery({ queryKey: ['settings', 'effective'], queryFn: settings.effective, enabled: platformAdmin })
  const nodes = useQuery({ queryKey: ['services', 'list'], queryFn: servicesApi.list, refetchInterval: 15_000, enabled: platformAdmin })

  const set = useCallback((d: Draft) => setMap((m) => new Map(m).set(draftId(d), d)), [])
  const drop = useCallback((id: string) => setMap((m) => {
    if (!m.has(id)) return m
    const next = new Map(m)
    next.delete(id)
    return next
  }), [])
  const drafts: Drafts = useMemo(() => ({ map, set, drop }), [map, set, drop])

  const services = useMemo(() => schema.data?.services ?? [], [schema.data])
  const byKind = useMemo(() => {
    const m = new Map<string, Map<string, EffectiveSetting>>()
    for (const s of effective.data?.services ?? []) m.set(s.kind, new Map(s.settings.map((e) => [e.key, e])))
    return m
  }, [effective.data])
  const effectiveOf = useCallback((k: string) => byKind.get(k) ?? new Map<string, EffectiveSetting>(), [byKind])
  const nodesOf = useCallback(
    (k: string) => (nodes.data ?? []).filter((n) => !n.site_id && catalogKind(n.kind) === k).map((n) => n.id),
    [nodes.data],
  )
  const notReading = useMemo(() => new Set(services.filter((s) => !s.reads_store).map((s) => s.kind)), [services])
  const platformKinds = useCallback(
    (key: string) => new Set(services.filter((s) => s.keys.some((k) => (k.stored_as ?? k.key) === key && k.scope === 'platform')).map((s) => s.kind)),
    [services],
  )
  const lifelines = useMemo(
    () => new Set(services.flatMap((s) => s.keys.filter((k) => k.lifeline).map((k) => k.stored_as ?? k.key))),
    [services],
  )

  const go = (next: Record<string, string | null>) => {
    const p = new URLSearchParams(params)
    for (const [k, v] of Object.entries(next)) {
      if (v === null) p.delete(k)
      else p.set(k, v)
    }
    setParams(p, { replace: true })
  }

  if (!platformAdmin) {
    return <p className="text-muted-foreground">The platform&apos;s configuration is for a platform administrator.</p>
  }

  const selected = services.find((s) => s.kind === kind) ?? services[0]
  const error = (schema.error ?? effective.error) as Error | null

  return (
    <div className="space-y-6 pb-20">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-3xl font-bold tracking-tight">Configuration</h1>
          <p className="text-muted-foreground">
            Every service&apos;s settings, by service and by node
            {effective.data && <> · version {effective.data.version}</>}
          </p>
        </div>
        <div className="relative w-full max-w-sm">
          <Search className="absolute left-2 top-3 h-4 w-4 text-muted-foreground" />
          <Input
            className="pl-8"
            placeholder="Search every key and description"
            aria-label="Search settings"
            value={search}
            onChange={(e) => { setSearch(e.target.value); if (tab !== 'services') go({ tab: 'services' }) }}
          />
        </div>
      </div>

      <div role="tablist" className="flex flex-wrap gap-1 border-b">
        {TABS.map((t) => (
          <button
            key={t.id}
            role="tab"
            aria-selected={tab === t.id}
            className={cn('-mb-px border-b-2 px-3 py-2 text-sm font-medium',
              tab === t.id ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground')}
            onClick={() => go({ tab: t.id })}
          >
            {t.label}
          </button>
        ))}
      </div>

      {error && <p className="text-sm text-destructive">{error.message}</p>}
      {note && <p className="text-sm" role="status">{note}</p>}

      {tab === 'services' && services.length > 0 && (
        search.trim() ? (
          <SearchResults q={search.trim()} schema={services} effectiveOf={effectiveOf} drafts={drafts} nodesOf={nodesOf} />
        ) : (
          <div className="grid gap-4 lg:grid-cols-[14rem_1fr]">
            <Card>
              <CardContent className="p-2">
                <ul aria-label="Services">
                  {services.map((s) => (
                    <li key={s.kind}>
                      <button
                        className={cn('flex w-full items-center justify-between rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent',
                          selected?.kind === s.kind && 'bg-accent font-medium')}
                        onClick={() => go({ kind: s.kind })}
                        aria-current={selected?.kind === s.kind ? 'true' : undefined}
                      >
                        {kindLabel(s.kind)}
                        <span className="text-xs text-muted-foreground">{s.keys.length}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              </CardContent>
            </Card>
            {selected && (
              <ServiceView key={selected.kind} service={selected} effective={effectiveOf(selected.kind)} drafts={drafts} nodesOf={nodesOf} />
            )}
          </div>
        )
      )}
      {tab === 'nodes' && (
        <NodesTab nodes={nodes.data ?? []} schema={services} drafts={drafts} selected={node}
          onSelect={(id) => go({ node: id })} />
      )}
      {tab === 'history' && <HistoryTab lifelines={lifelines} />}
      {tab === 'import' && (
        <div className="space-y-4">
          <ImportTab kinds={services.map((s) => s.kind)} />
          <ConflictsCard />
        </div>
      )}

      {map.size > 0 && (
        <div className="fixed bottom-4 left-1/2 z-40 flex -translate-x-1/2 items-center gap-3 rounded-lg border bg-card px-4 py-2 shadow-lg">
          <span className="text-sm">{map.size} unsaved change{map.size === 1 ? '' : 's'}</span>
          <Button variant="ghost" size="sm" onClick={() => setMap(new Map())}>Discard</Button>
          <Button size="sm" onClick={() => { setNote(null); setSaving(true) }}>
            <Save className="mr-2 h-4 w-4" />Review and save
          </Button>
        </div>
      )}
      <SaveDialog
        open={saving}
        drafts={[...map.values()]}
        nodes={nodes.data ?? []}
        notReading={notReading}
        platformKinds={platformKinds}
        onClose={() => setSaving(false)}
        onSaved={(saved) => {
          setSaving(false)
          setMap(new Map())
          const restart = saved.restart.length
          setNote(`Saved as change ${saved.change.id}.${restart ? ` ${restart} node${restart === 1 ? ' needs' : 's need'} a restart to take it.` : ''}`)
          void queryClient.invalidateQueries({ queryKey: ['settings'] })
          void queryClient.invalidateQueries({ queryKey: ['services'] })
        }}
      />
    </div>
  )
}
