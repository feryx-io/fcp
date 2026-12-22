/**
 * System › SNMP (docs/SNMP.md §3, N6): the active alarms with their history
 * and acknowledgements, the destinations traps go to (with a filter, a test
 * trap and what each was sent), the recent traps across destinations, the
 * catalog of every trap and what every event becomes, each sender's engine
 * ID, the thresholds the admin judges, and the MIB. Platform administrators.
 */
import { useMemo, useState } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { BellRing, Check, Download, History, Pencil, Plus, Send, Trash2, Undo2 } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { services, settings, snmp } from '@/api/endpoints'
import type {
  SnmpAlarm, SnmpAuth, SnmpCatalog, SnmpDestination, SnmpDestinationInput, SnmpPrivacy,
} from '@/types'
import { Pager, usePaged } from '@/components/Paged'
import { useAuthStore } from '@/stores/auth'
import { cn, formatDateTime } from '@/lib/utils'

type Tab = 'alarms' | 'destinations' | 'traps' | 'catalog' | 'engines' | 'thresholds'
const TABS: { id: Tab; label: string }[] = [
  { id: 'alarms', label: 'Alarms' },
  { id: 'destinations', label: 'Destinations' },
  { id: 'traps', label: 'Recent traps' },
  { id: 'catalog', label: 'Catalog' },
  { id: 'engines', label: 'Engines' },
  { id: 'thresholds', label: 'Thresholds' },
]

const SEVERITIES = ['critical', 'major', 'minor', 'warning', 'indeterminate'] as const

function Severity({ value }: { value: string }) {
  const variant = value === 'critical' ? 'destructive'
    : value === 'major' ? 'warning'
      : value === 'cleared' ? 'success' : 'secondary'
  return <Badge variant={variant}>{value}</Badge>
}

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e))

export function SnmpPage() {
  const platformAdmin = useAuthStore((s) => s.user?.role === 'super_admin')
  const [params, setParams] = useSearchParams()
  const tab = (params.get('tab') as Tab | null) ?? 'alarms'
  const catalog = useQuery({ queryKey: ['snmp', 'catalog'], queryFn: snmp.catalog, enabled: platformAdmin, staleTime: Infinity })

  if (!platformAdmin) {
    return <p className="text-muted-foreground">SNMP is for a platform administrator.</p>
  }
  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-3xl font-bold tracking-tight">SNMP</h1>
          <p className="text-muted-foreground">
            Traps to your managers, the alarms they pair, and what each sender is
            {catalog.data && (
              <> · enterprise {catalog.data.enterprise_number}</>
            )}
          </p>
        </div>
        <Button variant="outline" onClick={() => snmp.mib()}>
          <Download className="mr-2 h-4 w-4" /> Download FCP-MIB
        </Button>
      </div>

      <div role="tablist" aria-label="SNMP" className="flex flex-wrap gap-1 border-b">
        {TABS.map((t) => (
          <button
            key={t.id}
            role="tab"
            aria-selected={tab === t.id}
            className={cn('-mb-px border-b-2 px-3 py-2 text-sm font-medium',
              tab === t.id ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground')}
            onClick={() => setParams({ tab: t.id }, { replace: true })}
          >
            {t.label}
          </button>
        ))}
      </div>

      {tab === 'alarms' && <AlarmsTab />}
      {tab === 'destinations' && <DestinationsTab catalog={catalog.data} />}
      {tab === 'traps' && <RecentTab />}
      {tab === 'catalog' && <CatalogTab catalog={catalog.data} />}
      {tab === 'engines' && <EnginesTab />}
      {tab === 'thresholds' && <ThresholdsTab />}
    </div>
  )
}

// ── Alarms ────────────────────────────────────────────────────────────

function AlarmsTab() {
  const queryClient = useQueryClient()
  const [history, setHistory] = useState(false)
  const { rows, pager, loading } = usePaged(['snmp', 'alarms', history], (cursor, size) => snmp.alarms(history, cursor, size))
  const [acknowledging, setAcknowledging] = useState<SnmpAlarm | null>(null)
  const [note, setNote] = useState('')
  const [status, setStatus] = useState<string | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['snmp', 'alarms'] })
  const acknowledge = useMutation({
    mutationFn: ({ id, note }: { id: number; note: string }) => snmp.acknowledge(id, note),
    onSuccess: () => { setAcknowledging(null); setStatus('Acknowledged.'); refresh() },
    onError: (e) => setStatus(errorText(e)),
  })
  const unacknowledge = useMutation({
    mutationFn: (id: number) => snmp.unacknowledge(id),
    onSuccess: () => { setStatus('No longer acknowledged.'); refresh() },
    onError: (e) => setStatus(errorText(e)),
  })
  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between gap-4">
        <div>
          <CardTitle>{history ? 'Alarm history' : 'Active alarms'}</CardTitle>
          <CardDescription>
            {history
              ? 'Every alarm kept, raised and cleared, newest first.'
              : 'What is raised now. Acknowledging is a note on this page; no trap is sent. A raise at another severity takes the acknowledgement away.'}
          </CardDescription>
        </div>
        <label className="flex items-center gap-2 text-sm">
          <Switch checked={history} onCheckedChange={setHistory} aria-label="Show the alarm history" />
          History
        </label>
      </CardHeader>
      <CardContent className="space-y-3">
        {status && <p className="text-sm text-muted-foreground" role="status">{status}</p>}
        <Table aria-label={history ? 'Alarm history' : 'Active alarms'}>
          <TableHeader>
            <TableRow>
              <TableHead>Severity</TableHead>
              <TableHead>Alarm</TableHead>
              <TableHead>Where</TableHead>
              <TableHead>Raised</TableHead>
              <TableHead>{history ? 'Cleared' : 'Acknowledged'}</TableHead>
              {!history && <TableHead className="text-right">Actions</TableHead>}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((a) => (
              <TableRow key={a.id}>
                <TableCell>
                  <div className="flex flex-col items-start gap-1">
                    <Severity value={a.severity} />
                    {a.flapping && <Badge variant="outline">flapping</Badge>}
                  </div>
                </TableCell>
                <TableCell>
                  <div className="font-medium">{a.text || a.trap}</div>
                  <div className="font-mono text-xs text-muted-foreground">{a.alarm_id}</div>
                </TableCell>
                <TableCell className="text-sm">
                  {[a.node_id, a.service_kind, a.host].filter(Boolean).join(' · ') || '—'}
                  {a.site_id && <div className="text-xs text-muted-foreground">site {a.site_id}</div>}
                </TableCell>
                <TableCell className="text-sm">{formatDateTime(a.raised_at)}</TableCell>
                <TableCell className="text-sm">
                  {history
                    ? (a.cleared_at ? formatDateTime(a.cleared_at) : <Badge variant="warning">active</Badge>)
                    : a.acknowledged_at
                      ? <>
                          <div>{a.acknowledged_by} · {formatDateTime(a.acknowledged_at)}</div>
                          {a.acknowledged_note && <div className="text-xs text-muted-foreground">{a.acknowledged_note}</div>}
                        </>
                      : <span className="text-muted-foreground">No</span>}
                </TableCell>
                {!history && (
                  <TableCell className="text-right">
                    {a.acknowledged_at
                      ? <Button requires="DELETE /system/snmp/alarms/:id/acknowledge" size="sm" variant="ghost" aria-label={`Take the acknowledgement of ${a.alarm_id} away`}
                          onClick={() => unacknowledge.mutate(a.id)}>
                          <Undo2 className="h-4 w-4" />
                        </Button>
                      : <Button requires="POST /system/snmp/alarms/:id/acknowledge" size="sm" variant="outline" aria-label={`Acknowledge ${a.alarm_id}`}
                          onClick={() => { setNote(''); setAcknowledging(a) }}>
                          <Check className="mr-1 h-4 w-4" /> Acknowledge
                        </Button>}
                  </TableCell>
                )}
              </TableRow>
            ))}
            {!loading && rows.length === 0 && (
              <TableRow>
                <TableCell colSpan={history ? 5 : 6} className="text-center text-muted-foreground">
                  {history ? 'No alarm has been kept.' : 'No alarm is raised.'}
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
        <Pager {...pager} label="alarms" />
      </CardContent>

      <Dialog open={!!acknowledging} onOpenChange={(open) => !open && setAcknowledging(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Acknowledge</DialogTitle>
            <DialogDescription>{acknowledging?.text || acknowledging?.alarm_id}</DialogDescription>
          </DialogHeader>
          <div className="space-y-1">
            <Label htmlFor="ack-note">Note</Label>
            <Input id="ack-note" value={note} maxLength={500} placeholder="Who is on it, or what was done"
              onChange={(e) => setNote(e.target.value)} />
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setAcknowledging(null)}>Cancel</Button>
            <Button disabled={acknowledge.isPending}
              onClick={() => acknowledging && acknowledge.mutate({ id: acknowledging.id, note })}>
              Acknowledge
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}

// ── Destinations ──────────────────────────────────────────────────────

type Draft = {
  id?: string
  name: string
  host: string
  port: string
  version: 'v2c' | 'v3'
  community: string
  hasCommunity: boolean
  user: string
  auth: SnmpAuth
  authPassword: string
  privacy: SnmpPrivacy
  privacyPassword: string
  notify: 'trap' | 'inform'
  timeoutMs: string
  retries: string
  rate: string
  burst: string
  enabled: boolean
  minSeverity: string
  include: string
  exclude: string
  kinds: string
  tenants: string[]
  sites: boolean
}

const EMPTY: Draft = {
  name: '', host: '', port: '162', version: 'v3', community: '', hasCommunity: false,
  user: '', auth: 'sha256', authPassword: '', privacy: 'aes128', privacyPassword: '',
  notify: 'trap', timeoutMs: '', retries: '', rate: '', burst: '', enabled: true,
  minSeverity: 'any', include: '', exclude: '', kinds: '', tenants: [], sites: false,
}

const list = (text: string) => text.split(/[\s,]+/).map((s) => s.trim()).filter(Boolean)

function draftOf(d: SnmpDestination): Draft {
  return {
    id: d.id,
    name: d.name,
    host: d.host,
    port: String(d.port),
    version: d.version,
    community: '',
    hasCommunity: d.has_community,
    user: d.user?.name ?? '',
    auth: d.user?.auth ?? 'sha256',
    authPassword: '',
    privacy: d.user?.privacy ?? 'aes128',
    privacyPassword: '',
    notify: d.notify,
    timeoutMs: String(d.timeout_ms),
    retries: String(d.retries),
    rate: String(d.rate_per_sec),
    burst: String(d.burst),
    enabled: d.enabled,
    minSeverity: d.filter.min_severity ?? 'any',
    include: (d.filter.include ?? []).join(', '),
    exclude: (d.filter.exclude ?? []).join(', '),
    kinds: (d.filter.service_kinds ?? []).join(', '),
    tenants: (d.filter.tenants ?? []) as string[],
    sites: d.filter.sites ?? false,
  }
}

function inputOf(d: Draft): SnmpDestinationInput {
  const number = (s: string) => (s.trim() === '' ? null : Number(s))
  return {
    name: d.name.trim(),
    host: d.host.trim(),
    port: number(d.port),
    version: d.version,
    // Left empty, a secret kept is kept.
    community: d.version === 'v2c' && d.community ? d.community : null,
    user: d.version === 'v3'
      ? {
          name: d.user.trim(),
          auth: d.auth,
          auth_password: d.authPassword || null,
          privacy: d.privacy,
          privacy_password: d.privacy === 'none' ? null : d.privacyPassword || null,
        }
      : null,
    notify: d.notify,
    timeout_ms: number(d.timeoutMs),
    retries: number(d.retries),
    rate_per_sec: number(d.rate),
    burst: number(d.burst),
    enabled: d.enabled,
    filter: {
      min_severity: d.minSeverity === 'any' ? null : d.minSeverity,
      include: list(d.include),
      exclude: list(d.exclude),
      service_kinds: list(d.kinds),
      tenants: d.tenants,
      sites: d.sites,
    },
  } as SnmpDestinationInput
}

function DestinationsTab({ catalog }: { catalog?: SnmpCatalog }) {
  return <SnmpDestinations catalog={catalog} />
}

/**
 * The destinations card: the platform's (System › SNMP), or a site's own
 * when `site` is given (docs/SNMP.md §2.8) — made here, carried down the
 * site's link and sent to by the site. A site's test traps and history are
 * on its own admin.
 */
export function SnmpDestinations({ catalog, site }: { catalog?: SnmpCatalog; site?: { id: string; name: string } }) {
  const queryClient = useQueryClient()
  const key = site ? ['snmp', 'site-destinations', site.id] : ['snmp', 'destinations']
  const destinations = useQuery({
    queryKey: key,
    queryFn: () => (site ? snmp.siteDestinations(site.id) : snmp.destinations()),
  })
  const [draft, setDraft] = useState<Draft | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [status, setStatus] = useState<string | null>(null)
  const [sentTo, setSentTo] = useState<SnmpDestination | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: key })
  const save = useMutation({
    mutationFn: (d: Draft) => {
      const body = inputOf(d)
      if (site) return d.id ? snmp.updateAtSite(site.id, d.id, body) : snmp.createAtSite(site.id, body)
      return d.id ? snmp.update(d.id, body) : snmp.create(body)
    },
    onSuccess: (saved) => { setDraft(null); setStatus(`Saved ${saved.name}.`); refresh() },
    onError: (e) => setError(errorText(e)),
  })
  const remove = useMutation({
    mutationFn: (d: SnmpDestination) => (site ? snmp.removeAtSite(site.id, d.id) : snmp.remove(d.id)),
    onSuccess: (_, d) => { setStatus(`Removed ${d.name}.`); refresh() },
    onError: (e) => setStatus(errorText(e)),
  })
  const test = useMutation({
    mutationFn: (d: SnmpDestination) => snmp.test(d.id),
    onSuccess: (r, d) => {
      const how = d.notify === 'inform'
        ? (r.acknowledged ? `answered after ${r.attempts} ${r.attempts === 1 ? 'try' : 'tries'}` : 'not answered')
        : (r.sent ? 'sent' : 'not sent')
      setStatus(`Test trap to ${d.name}: ${how}${r.error ? ` (${r.error})` : ''}. From engine ${r.engine_id}.`)
      queryClient.invalidateQueries({ queryKey: ['snmp', 'deliveries'] })
    },
    onError: (e) => setStatus(errorText(e)),
  })
  // What a filter's patterns may name: event types, families and traps.
  const names = useMemo(() => {
    if (!catalog) return []
    const families = new Set(catalog.events.map((e) => `${e.event_type.split('.')[0]}.*`))
    return [...families, ...catalog.events.map((e) => e.event_type), ...catalog.traps.map((t) => t.name)]
  }, [catalog])
  const set = (patch: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...patch } : d))

  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between gap-4">
        <div>
          <CardTitle>{site ? 'SNMP destinations' : 'Destinations'}</CardTitle>
          <CardDescription>
            {site
              ? `The site's own managers: carried to ${site.name} by its link and sent to by its services, as they would be by the cloud's. Test traps and what each was sent are on the site's admin.`
              : 'The managers traps go to. With no filter, a destination is sent every alarm and typed notification, and the generic notification for events outside the quiet families (calls, media, registrations, presence). What happens at sites is sent only where asked for.'}
          </CardDescription>
        </div>
        <Button requires={site ? 'POST /sites/:id/snmp/destinations' : 'POST /system/snmp/destinations'} onClick={() => { setError(null); setDraft({ ...EMPTY }) }}>
          <Plus className="mr-2 h-4 w-4" /> Add destination
        </Button>
      </CardHeader>
      <CardContent className="space-y-3">
        {status && <p className="text-sm text-muted-foreground" role="status">{status}</p>}
        <Table aria-label="Destinations">
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Manager</TableHead>
              <TableHead>Security</TableHead>
              <TableHead>Filter</TableHead>
              <TableHead>State</TableHead>
              <TableHead className="text-right">Actions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {(destinations.data ?? []).map((d) => (
              <TableRow key={d.id}>
                <TableCell className="font-medium">{d.name}</TableCell>
                <TableCell className="font-mono text-sm">{d.host}:{d.port} · {d.notify}</TableCell>
                <TableCell className="text-sm">
                  {d.version === 'v2c' ? 'v2c community' : `v3 ${d.user?.name ?? ''} (${d.user?.auth}${d.user?.privacy !== 'none' ? `, ${d.user?.privacy}` : ''})`}
                </TableCell>
                <TableCell className="text-sm text-muted-foreground">
                  {[
                    d.filter.min_severity && `≥ ${d.filter.min_severity}`,
                    (d.filter.include ?? []).length > 0 && `+${(d.filter.include ?? []).join(', ')}`,
                    (d.filter.exclude ?? []).length > 0 && `−${(d.filter.exclude ?? []).join(', ')}`,
                    (d.filter.service_kinds ?? []).length > 0 && `only ${(d.filter.service_kinds ?? []).join(', ')}`,
                    d.filter.sites && 'with sites',
                  ].filter(Boolean).join(' · ') || 'Default'}
                </TableCell>
                <TableCell>{d.enabled ? <Badge variant="success">On</Badge> : <Badge variant="secondary">Off</Badge>}</TableCell>
                <TableCell className="text-right">
                  <div className="flex justify-end gap-1">
                    {!site && (
                      <>
                        <Button requires="POST /system/snmp/destinations/:id/test" size="sm" variant="outline" aria-label={`Send a test trap to ${d.name}`}
                          disabled={test.isPending} onClick={() => test.mutate(d)}>
                          <Send className="mr-1 h-4 w-4" /> Test
                        </Button>
                        <Button size="sm" variant="ghost" aria-label={`Traps sent to ${d.name}`} onClick={() => setSentTo(d)}>
                          <History className="h-4 w-4" />
                        </Button>
                      </>
                    )}
                    <Button requires={site ? 'PUT /sites/:id/snmp/destinations/:destination' : 'PUT /system/snmp/destinations/:id'} size="sm" variant="ghost" aria-label={`Edit ${d.name}`}
                      onClick={() => { setError(null); setDraft(draftOf(d)) }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires={site ? 'DELETE /sites/:id/snmp/destinations/:destination' : 'DELETE /system/snmp/destinations/:id'} size="sm" variant="ghost" aria-label={`Remove ${d.name}`}
                      onClick={() => { if (window.confirm(`Remove ${d.name}? Its traps stop at once.`)) remove.mutate(d) }}>
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            ))}
            {destinations.data && destinations.data.length === 0 && (
              <TableRow>
                <TableCell colSpan={6} className="text-center text-muted-foreground">
                  {site
                    ? 'No destination of its own: the site keeps its alarm table, and the cloud hears it only where a destination asks for sites.'
                    : 'No destination: traps go nowhere, though the alarm table is kept.'}
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </CardContent>

      <Dialog open={!!draft} onOpenChange={(open) => !open && setDraft(null)}>
        <DialogContent className="max-h-[90vh] max-w-2xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle>{draft?.id ? `Edit ${draft.name}` : 'Add destination'}</DialogTitle>
            <DialogDescription>Secrets are written, never shown. Left empty, the one kept stays.</DialogDescription>
          </DialogHeader>
          {draft && (
            <div className="space-y-4">
              <div className="grid gap-3 sm:grid-cols-3">
                <div className="space-y-1">
                  <Label htmlFor="snmp-name">Name</Label>
                  <Input id="snmp-name" value={draft.name} onChange={(e) => set({ name: e.target.value })} />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="snmp-host">Host</Label>
                  <Input id="snmp-host" value={draft.host} onChange={(e) => set({ host: e.target.value })} />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="snmp-port">Port</Label>
                  <Input id="snmp-port" inputMode="numeric" value={draft.port}
                    onChange={(e) => set({ port: e.target.value.replace(/\D/g, '') })} />
                </div>
              </div>
              <div className="grid gap-3 sm:grid-cols-3">
                <div className="space-y-1">
                  <Label htmlFor="snmp-version">Version</Label>
                  <Select value={draft.version} onValueChange={(v) => set({ version: v as Draft['version'] })}>
                    <SelectTrigger id="snmp-version" aria-label="Version"><SelectValue /></SelectTrigger>
                    <SelectContent>
                      <SelectItem value="v3">SNMPv3</SelectItem>
                      <SelectItem value="v2c">SNMPv2c</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
                <div className="space-y-1">
                  <Label htmlFor="snmp-notify">Send as</Label>
                  <Select value={draft.notify} onValueChange={(v) => set({ notify: v as Draft['notify'] })}>
                    <SelectTrigger id="snmp-notify" aria-label="Send as"><SelectValue /></SelectTrigger>
                    <SelectContent>
                      <SelectItem value="trap">Traps</SelectItem>
                      <SelectItem value="inform">Informs (answered, retried)</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
                <label className="flex items-end gap-2 pb-2 text-sm">
                  <Switch checked={draft.enabled} onCheckedChange={(v) => set({ enabled: v })} aria-label="Enabled" />
                  Enabled
                </label>
              </div>

              {draft.version === 'v2c' ? (
                <div className="space-y-1">
                  <Label htmlFor="snmp-community">Community</Label>
                  <Input id="snmp-community" type="password" autoComplete="off" value={draft.community}
                    placeholder={draft.hasCommunity ? 'Kept (type to replace)' : ''}
                    onChange={(e) => set({ community: e.target.value })} />
                </div>
              ) : (
                <div className="space-y-3">
                  <div className="grid gap-3 sm:grid-cols-3">
                    <div className="space-y-1">
                      <Label htmlFor="snmp-user">User</Label>
                      <Input id="snmp-user" value={draft.user} onChange={(e) => set({ user: e.target.value })} />
                    </div>
                    <div className="space-y-1">
                      <Label htmlFor="snmp-auth">Authentication</Label>
                      <Select value={draft.auth} onValueChange={(v) => set({ auth: v as SnmpAuth })}>
                        <SelectTrigger id="snmp-auth" aria-label="Authentication"><SelectValue /></SelectTrigger>
                        <SelectContent>
                          {(['sha1', 'sha224', 'sha256', 'sha384', 'sha512'] as SnmpAuth[]).map((a) => (
                            <SelectItem key={a} value={a}>{a.toUpperCase().replace('SHA', 'SHA-').replace('SHA-1', 'SHA')}</SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>
                    <div className="space-y-1">
                      <Label htmlFor="snmp-auth-password">Authentication password</Label>
                      <Input id="snmp-auth-password" type="password" autoComplete="off" value={draft.authPassword}
                        placeholder={draft.id ? 'Kept (type to replace)' : 'Eight characters at least'}
                        onChange={(e) => set({ authPassword: e.target.value })} />
                    </div>
                  </div>
                  <div className="grid gap-3 sm:grid-cols-3">
                    <div className="space-y-1">
                      <Label htmlFor="snmp-privacy">Privacy</Label>
                      <Select value={draft.privacy} onValueChange={(v) => set({ privacy: v as SnmpPrivacy })}>
                        <SelectTrigger id="snmp-privacy" aria-label="Privacy"><SelectValue /></SelectTrigger>
                        <SelectContent>
                          <SelectItem value="aes128">AES-128</SelectItem>
                          <SelectItem value="aes192">AES-192</SelectItem>
                          <SelectItem value="aes256">AES-256</SelectItem>
                          <SelectItem value="none">None</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                    {draft.privacy !== 'none' && (
                      <div className="space-y-1">
                        <Label htmlFor="snmp-privacy-password">Privacy password</Label>
                        <Input id="snmp-privacy-password" type="password" autoComplete="off" value={draft.privacyPassword}
                          placeholder={draft.id ? 'Kept (type to replace)' : 'Eight characters at least'}
                          onChange={(e) => set({ privacyPassword: e.target.value })} />
                      </div>
                    )}
                  </div>
                </div>
              )}

              <fieldset className="space-y-3 rounded-md border p-3">
                <legend className="px-1 text-sm font-medium">Filter</legend>
                <div className="grid gap-3 sm:grid-cols-2">
                  <div className="space-y-1">
                    <Label htmlFor="snmp-min-severity">Least severity</Label>
                    <Select value={draft.minSeverity} onValueChange={(v) => set({ minSeverity: v })}>
                      <SelectTrigger id="snmp-min-severity" aria-label="Least severity"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        <SelectItem value="any">Any</SelectItem>
                        {SEVERITIES.map((s) => <SelectItem key={s} value={s}>{s}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="snmp-kinds">Only from these services</Label>
                    <Input id="snmp-kinds" value={draft.kinds} placeholder="Every service (e.g. sbc, call-manager)"
                      onChange={(e) => set({ kinds: e.target.value })} />
                  </div>
                </div>
                <div className="space-y-1">
                  <Label htmlFor="snmp-include">Also send</Label>
                  <Input id="snmp-include" list="snmp-names" value={draft.include}
                    placeholder="Event types, families (call.*) or traps, separated by commas"
                    onChange={(e) => set({ include: e.target.value })} />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="snmp-exclude">Never send</Label>
                  <Input id="snmp-exclude" list="snmp-names" value={draft.exclude}
                    placeholder="The same forms; never send wins"
                    onChange={(e) => set({ exclude: e.target.value })} />
                </div>
                {!site && (
                  <label className="flex items-center gap-2 text-sm">
                    <Switch checked={draft.sites} onCheckedChange={(v) => set({ sites: v })}
                      aria-label="Also what happens at sites" />
                    Also what happens at the tenants' sites, marked with the site
                  </label>
                )}
                <datalist id="snmp-names">
                  {names.map((n) => <option key={n} value={n} />)}
                </datalist>
              </fieldset>

              <details className="text-sm">
                <summary className="cursor-pointer text-muted-foreground">Timing and rate</summary>
                <div className="mt-3 grid gap-3 sm:grid-cols-4">
                  {([
                    ['snmp-timeout', 'Inform timeout (ms)', 'timeoutMs'],
                    ['snmp-retries', 'Inform retries', 'retries'],
                    ['snmp-rate', 'Traps a second', 'rate'],
                    ['snmp-burst', 'Burst', 'burst'],
                  ] as const).map(([id, label, key]) => (
                    <div key={id} className="space-y-1">
                      <Label htmlFor={id}>{label}</Label>
                      <Input id={id} inputMode="numeric" value={draft[key]} placeholder="Default"
                        onChange={(e) => set({ [key]: e.target.value.replace(/\D/g, '') })} />
                    </div>
                  ))}
                </div>
              </details>
              {error && <p className="text-sm text-destructive" role="alert">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setDraft(null)}>Cancel</Button>
            <Button disabled={save.isPending} onClick={() => { setError(null); if (draft) save.mutate(draft) }}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={!!sentTo} onOpenChange={(open) => !open && setSentTo(null)}>
        <DialogContent className="max-w-4xl">
          <DialogHeader>
            <DialogTitle>Sent to {sentTo?.name}</DialogTitle>
            <DialogDescription>The last thousand traps, newest first.</DialogDescription>
          </DialogHeader>
          {sentTo && <Deliveries destination={sentTo.id} />}
        </DialogContent>
      </Dialog>
    </Card>
  )
}

function Outcome({ value }: { value: string }) {
  const variant = value === 'acknowledged' || value === 'sent' ? 'success' : value === 'failed' ? 'destructive' : 'secondary'
  return <Badge variant={variant}>{value}</Badge>
}

function Deliveries({ destination }: { destination?: string }) {
  const { rows, pager, loading } = usePaged(
    ['snmp', 'deliveries', destination ?? 'all'],
    (cursor, size) => (destination ? snmp.deliveries(destination, cursor, size) : snmp.recent(cursor, size)),
  )
  return (
    <div className="space-y-3">
      <Table aria-label={destination ? 'Traps sent' : 'Recent traps'}>
        <TableHeader>
          <TableRow>
            <TableHead>At</TableHead>
            {!destination && <TableHead>Destination</TableHead>}
            <TableHead>Trap</TableHead>
            <TableHead>Event</TableHead>
            <TableHead>Outcome</TableHead>
            <TableHead>Sender</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((d, i) => (
            <TableRow key={`${d.at}-${i}`}>
              <TableCell className="text-sm">{formatDateTime(d.at)}</TableCell>
              {!destination && <TableCell>{d.destination ?? d.destination_id}</TableCell>}
              <TableCell className="font-mono text-sm">{d.trap}</TableCell>
              <TableCell className="text-sm">{d.event_type ?? d.alarm_id ?? '—'}</TableCell>
              <TableCell>
                <Outcome value={d.outcome} />
                {d.attempts > 1 && <span className="ml-1 text-xs text-muted-foreground">×{d.attempts}</span>}
                {d.error && <div className="text-xs text-destructive">{d.error}</div>}
              </TableCell>
              <TableCell className="text-sm text-muted-foreground">{d.sender}</TableCell>
            </TableRow>
          ))}
          {!loading && rows.length === 0 && (
            <TableRow>
              <TableCell colSpan={destination ? 5 : 6} className="text-center text-muted-foreground">Nothing sent yet.</TableCell>
            </TableRow>
          )}
        </TableBody>
      </Table>
      <Pager {...pager} label="traps" />
    </div>
  )
}

function RecentTab() {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Recent traps</CardTitle>
        <CardDescription>
          What the events servers sent to every destination, newest first. A node&apos;s own traps (its start, its
          checks) are counted on the node, not kept here.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Deliveries />
      </CardContent>
    </Card>
  )
}

// ── Catalog ───────────────────────────────────────────────────────────

function CatalogTab({ catalog }: { catalog?: SnmpCatalog }) {
  const [search, setSearch] = useState('')
  const [view, setView] = useState<'traps' | 'events'>('traps')
  const q = search.trim().toLowerCase()
  if (!catalog) return null
  const traps = catalog.traps.filter((t) =>
    !q || [t.name, t.oid, t.description, t.family, ...t.events].some((s) => s.toLowerCase().includes(q)))
  const events = catalog.events.filter((e) =>
    !q || [e.event_type, e.becomes, ...e.traps].some((s) => s.toLowerCase().includes(q)))
  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-4">
        <div>
          <CardTitle>Catalog</CardTitle>
          <CardDescription>
            {catalog.traps.length} traps under {catalog.generic_oid.split('.').slice(0, 7).join('.')}, and what each of{' '}
            {catalog.events.length} event types becomes. An event outside the typed traps is sent as{' '}
            <span className="font-mono">fcpEventNotification</span> ({catalog.generic_oid}) where the filter says.
          </CardDescription>
        </div>
        <div className="flex items-center gap-2">
          <Select value={view} onValueChange={(v) => setView(v as 'traps' | 'events')}>
            <SelectTrigger className="w-32" aria-label="Show"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="traps">Traps</SelectItem>
              <SelectItem value="events">Events</SelectItem>
            </SelectContent>
          </Select>
          <Input className="w-64" placeholder="Search" aria-label="Search the catalog" value={search}
            onChange={(e) => setSearch(e.target.value)} />
        </div>
      </CardHeader>
      <CardContent>
        {view === 'traps' ? (
          <Table aria-label="Traps">
            <TableHeader>
              <TableRow>
                <TableHead>Trap</TableHead>
                <TableHead>Kind</TableHead>
                <TableHead>Severity</TableHead>
                <TableHead>Sent by</TableHead>
                <TableHead>From</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {traps.map((t) => (
                <TableRow key={t.name}>
                  <TableCell>
                    <div className="font-mono text-sm font-medium">{t.name}</div>
                    <div className="font-mono text-xs text-muted-foreground">{t.oid}</div>
                    <div className="text-xs text-muted-foreground">{t.description}</div>
                  </TableCell>
                  <TableCell className="text-sm">
                    {t.family} {t.kind}
                    {t.clears.length > 0 && <div className="text-xs text-muted-foreground">clears {t.clears.join(', ')}</div>}
                  </TableCell>
                  <TableCell><Severity value={t.severity} /></TableCell>
                  <TableCell className="text-sm">{t.sender}</TableCell>
                  <TableCell className="font-mono text-xs">{t.events.join(', ') || '—'}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        ) : (
          <Table aria-label="Events">
            <TableHeader>
              <TableRow>
                <TableHead>Event</TableHead>
                <TableHead>Becomes</TableHead>
                <TableHead>By default</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {events.map((e) => (
                <TableRow key={e.event_type}>
                  <TableCell className="font-mono text-sm">{e.event_type}</TableCell>
                  <TableCell className="text-sm">
                    {e.becomes === 'not_a_trap'
                      ? <span className="text-muted-foreground">Not a trap: {e.reason}</span>
                      : <span className="font-mono">{e.traps.join(' / ')}</span>}
                  </TableCell>
                  <TableCell>{e.sent_by_default ? <Badge variant="success">Sent</Badge> : <Badge variant="secondary">Not sent</Badge>}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </CardContent>
    </Card>
  )
}

// ── Engines ───────────────────────────────────────────────────────────

function EnginesTab() {
  const list = useQuery({ queryKey: ['services', 'list'], queryFn: services.list })
  return (
    <Card>
      <CardHeader>
        <CardTitle>Engines</CardTitle>
        <CardDescription>
          Every sender&apos;s SNMPv3 engine ID. A manager that takes v3 traps (not informs) is told each engine&apos;s
          user, as net-snmp&apos;s <span className="font-mono">createUser -e &lt;engine ID&gt;</span>. Informs are
          discovered and need nothing.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Table aria-label="Engines">
          <TableHeader>
            <TableRow>
              <TableHead>Service</TableHead>
              <TableHead>Kind</TableHead>
              <TableHead>Host</TableHead>
              <TableHead>State</TableHead>
              <TableHead>Engine ID</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {(list.data ?? []).map((s) => (
              <TableRow key={`${s.site_id ?? ''}/${s.id}`}>
                <TableCell className="font-medium">
                  {s.id}
                  {s.site_name && <div className="text-xs text-muted-foreground">at {s.site_name}</div>}
                </TableCell>
                <TableCell>{s.kind}</TableCell>
                <TableCell className="text-sm">{s.host}</TableCell>
                <TableCell><Badge variant={s.state === 'serving' ? 'success' : s.state === 'down' ? 'destructive' : 'secondary'}>{s.state}</Badge></TableCell>
                <TableCell className="font-mono text-xs">{s.snmp_engine_id}</TableCell>
              </TableRow>
            ))}
            {list.data && list.data.length === 0 && (
              <TableRow>
                <TableCell colSpan={5} className="text-center text-muted-foreground">No service has been seen.</TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  )
}

// ── Thresholds ────────────────────────────────────────────────────────

function ThresholdsTab() {
  const effective = useQuery({ queryKey: ['settings', 'effective'], queryFn: settings.effective })
  const admin = effective.data?.services.find((s) => s.kind === 'admin')
  const rows = (admin?.settings ?? []).filter((s) => s.key.startsWith('alarms.') || s.key.startsWith('snmp_agent.'))
  const shown = (v: unknown) => (v === undefined || v === null ? 'default' : typeof v === 'object' ? JSON.stringify(v) : String(v))
  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between gap-4">
        <div>
          <CardTitle>Thresholds</CardTitle>
          <CardDescription>
            What the admin judges every service against: process resources, certificates, loads on the beacon,
            registrations falling, trunks failing, Redis memory. A threshold crossed is an alarm, its return a clear.
          </CardDescription>
        </div>
        <Button asChild variant="outline">
          <Link to="/admin/configuration?tab=services&kind=admin">
            <BellRing className="mr-2 h-4 w-4" /> Edit in Configuration
          </Link>
        </Button>
      </CardHeader>
      <CardContent>
        <Table aria-label="Thresholds">
          <TableHeader>
            <TableRow>
              <TableHead>Setting</TableHead>
              <TableHead>Value</TableHead>
              <TableHead>From</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((s) => (
              <TableRow key={s.key}>
                <TableCell className="font-mono text-sm">{s.key}</TableCell>
                <TableCell className="max-w-md break-all font-mono text-xs">
                  {s.secret ? (s.set ? 'set' : 'not set') : shown(s.value)}
                </TableCell>
                <TableCell className="text-sm text-muted-foreground">{s.source?.layer ?? 'default'}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  )
}
