/**
 * System › Storage (docs/STORAGE_MONITORING.md T4): for a platform
 * administrator, every node's and site's disks against the levels, the
 * database's size and growth, and each tenant's usage by kind; for a tenant
 * administrator, the tenant's own usage and its history.
 */
import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Database, HardDrive } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { storage, tenants as tenantsApi } from '@/api/endpoints'
import type { DiskView, StorageLevels } from '@/types'
import { formatBytes, formatDateTime } from '@/lib/utils'
import { useIsPlatformAdmin } from '@/components/TenantSelector'

const KIND_LABELS: Record<string, string> = {
  recordings: 'Call recordings',
  voicemail: 'Voicemail',
  conference_recordings: 'Conference recordings',
  prompts: 'Prompts',
  captures: 'Captures',
  exports: 'Exports',
}

const levelColour = (level: DiskView['level']) =>
  level === 'critical' ? 'bg-destructive' : level === 'warning' ? 'bg-yellow-500' : 'bg-primary'

/** A small line of sizes over time. */
function Growth({ points }: { points: { at: string; size_bytes: number }[] }) {
  if (points.length < 2) return <p className="text-xs text-muted-foreground">Growth shows after two hourly samples.</p>
  const w = 320
  const h = 60
  const xs = points.map((p) => new Date(p.at).getTime())
  const ys = points.map((p) => p.size_bytes)
  const [x0, x1] = [Math.min(...xs), Math.max(...xs)]
  const [y0, y1] = [Math.min(...ys), Math.max(...ys)]
  const sx = (x: number) => (x1 === x0 ? 0 : ((x - x0) / (x1 - x0)) * w)
  const sy = (y: number) => (y1 === y0 ? h / 2 : h - ((y - y0) / (y1 - y0)) * h)
  const d = points.map((p, i) => `${i ? 'L' : 'M'}${sx(xs[i]).toFixed(1)},${sy(p.size_bytes).toFixed(1)}`).join(' ')
  return (
    <svg viewBox={`0 0 ${w} ${h}`} className="h-16 w-full max-w-sm" role="img" aria-label="Database size over time">
      <path d={d} fill="none" stroke="currentColor" strokeWidth="2" className="text-primary" />
    </svg>
  )
}

function DisksCard() {
  const disks = useQuery({ queryKey: ['storage', 'disks'], queryFn: storage.disks, refetchInterval: 30_000 })
  const list = disks.data ?? []
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><HardDrive className="h-5 w-5" /> Disks</CardTitle>
        <CardDescription>Every filesystem a service writes to, measured by the service about once a minute.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {list.length === 0 && <p className="text-sm text-muted-foreground">No service has reported a disk yet.</p>}
        {list.map((d) => (
          <div key={d.id} className="space-y-1" data-testid="disk">
            <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
              <span className="font-medium">
                {d.host}{d.mount ? ` · ${d.mount}` : ''}
                {d.site_id && <Badge variant="outline" className="ml-2">site</Badge>}
              </span>
              <span>
                <Badge variant={d.level === 'critical' ? 'destructive' : d.level === 'warning' ? 'warning' : 'success'}>
                  {d.level}
                </Badge>
                <span className="ml-2">{formatBytes(d.used_bytes)} used · {formatBytes(d.free_bytes)} free · {d.used_percent}%</span>
              </span>
            </div>
            <div className="h-2 w-full rounded bg-muted" aria-hidden>
              <div className={`h-2 rounded ${levelColour(d.level)}`} style={{ width: `${Math.min(100, d.used_percent)}%` }} />
            </div>
            <p className="text-xs text-muted-foreground">
              {d.services.join(', ')} — {d.dirs.map((x) => x.split('=')[0]).join(', ')}
            </p>
          </div>
        ))}
      </CardContent>
    </Card>
  )
}

function LevelsCard() {
  const queryClient = useQueryClient()
  const current = useQuery({ queryKey: ['storage', 'levels'], queryFn: storage.levels })
  const [draft, setDraft] = useState<StorageLevels | null>(null)
  const [note, setNote] = useState<string | null>(null)
  useEffect(() => { if (current.data && !draft) setDraft(current.data) }, [current.data, draft])
  const save = useMutation({
    mutationFn: (l: StorageLevels) => storage.putLevels(l),
    onSuccess: () => { setNote('Saved.'); queryClient.invalidateQueries({ queryKey: ['storage'] }) },
    onError: (e) => setNote((e as Error).message),
  })
  if (!draft) return null
  const gb = (b: number) => Math.round(b / 1024 ** 3)
  const field = (id: string, label: string, value: number, set: (n: number) => void) => (
    <div className="space-y-1">
      <Label htmlFor={id}>{label}</Label>
      <Input id={id} inputMode="numeric" value={String(value)} onChange={(e) => set(Number(e.target.value.replace(/\D/g, '')) || 0)} />
    </div>
  )
  return (
    <Card>
      <CardHeader>
        <CardTitle>Levels</CardTitle>
        <CardDescription>A disk past either line is a warning or critical, said once as it rises and once as it recovers.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="grid gap-3 sm:grid-cols-4">
          {field('warn-pct', 'Warning at % used', draft.warning_percent, (n) => setDraft({ ...draft, warning_percent: n }))}
          {field('warn-gb', 'or GB free under', gb(draft.warning_free_bytes), (n) => setDraft({ ...draft, warning_free_bytes: n * 1024 ** 3 }))}
          {field('crit-pct', 'Critical at % used', draft.critical_percent, (n) => setDraft({ ...draft, critical_percent: n }))}
          {field('crit-gb', 'or GB free under', gb(draft.critical_free_bytes), (n) => setDraft({ ...draft, critical_free_bytes: n * 1024 ** 3 }))}
        </div>
        <div className="flex items-center gap-3">
          <Button requires="PUT /system/storage/levels" onClick={() => save.mutate(draft)} disabled={save.isPending}>Save levels</Button>
          {note && <span className="text-sm text-muted-foreground">{note}</span>}
        </div>
      </CardContent>
    </Card>
  )
}

function DatabaseCard() {
  const db = useQuery({ queryKey: ['storage', 'database'], queryFn: storage.database, refetchInterval: 300_000 })
  const d = db.data
  if (!d) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><Database className="h-5 w-5" /> Database</CardTitle>
        <CardDescription>
          {formatBytes(d.size_bytes)} as of {formatDateTime(d.at)}
          {d.growth_bytes_per_day != null && ` · ${d.growth_bytes_per_day >= 0 ? '+' : '−'}${formatBytes(Math.abs(d.growth_bytes_per_day))} a day over the last week`}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <Growth points={d.samples} />
        <div className="overflow-x-auto">
          <Table>
            <TableHeader>
              <TableRow><TableHead>Table</TableHead><TableHead>Size</TableHead><TableHead>Rows (about)</TableHead></TableRow>
            </TableHeader>
            <TableBody>
              {d.tables.map((t) => (
                <TableRow key={t.name}>
                  <TableCell className="font-mono text-xs">{t.name}</TableCell>
                  <TableCell>{formatBytes(t.bytes)}</TableCell>
                  <TableCell>{t.rows.toLocaleString()}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </CardContent>
    </Card>
  )
}

function TenantsCard() {
  const list = useQuery({ queryKey: ['storage', 'tenants'], queryFn: storage.tenants })
  const names = useQuery({ queryKey: ['tenants'], queryFn: tenantsApi.list, retry: false })
  const name = (id: string) => names.data?.find((t) => t.id === id)?.name ?? id
  const rows = list.data ?? []
  return (
    <Card>
      <CardHeader>
        <CardTitle>Tenants</CardTitle>
        <CardDescription>Each tenant's files by kind, largest first, counted hourly from their rows.</CardDescription>
      </CardHeader>
      <CardContent>
        {rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">Not counted yet: the first count runs when the admin starts.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Tenant</TableHead>
                  <TableHead>Total</TableHead>
                  {Object.keys(KIND_LABELS).map((k) => <TableHead key={k}>{KIND_LABELS[k]}</TableHead>)}
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((t) => (
                  <TableRow key={t.tenant_id}>
                    <TableCell>{name(t.tenant_id)}</TableCell>
                    <TableCell className="font-medium">{formatBytes(t.total_bytes)}</TableCell>
                    {Object.keys(KIND_LABELS).map((k) => {
                      const v = t.kinds[k]
                      return (
                        <TableCell key={k}>
                          {v ? formatBytes(v.bytes) : '—'}
                          {v && v.unknown_files > 0 && (
                            <span className="ml-1 text-xs text-muted-foreground" title="Files whose size is not known yet">
                              (+{v.unknown_files} unknown)
                            </span>
                          )}
                        </TableCell>
                      )
                    })}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
      </CardContent>
    </Card>
  )
}

/** Each site's database, as its link last said (T5); its disks are above. */
function SitesCard() {
  const sites = useQuery({ queryKey: ['storage', 'sites'], queryFn: storage.sites })
  const list = sites.data ?? []
  if (list.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>Sites</CardTitle>
        <CardDescription>Each site's database, as its link last said. A site's disks are with the disks above.</CardDescription>
      </CardHeader>
      <CardContent>
        <Table>
          <TableHeader>
            <TableRow><TableHead>Site</TableHead><TableHead>Database</TableHead><TableHead>Largest table</TableHead><TableHead>As of</TableHead></TableRow>
          </TableHeader>
          <TableBody>
            {list.map((s) => (
              <TableRow key={s.site_id}>
                <TableCell>{s.site_name}</TableCell>
                <TableCell>{formatBytes(s.size_bytes)}</TableCell>
                <TableCell className="font-mono text-xs">{s.tables[0] ? `${s.tables[0].name} (${formatBytes(s.tables[0].bytes)})` : ''}</TableCell>
                <TableCell>{formatDateTime(s.at)}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  )
}

/** A tenant administrator's own storage. */
function OwnStorage() {
  const own = useQuery({ queryKey: ['storage', 'own'], queryFn: storage.own })
  const d = own.data
  return (
    <Card>
      <CardHeader>
        <CardTitle>Your storage</CardTitle>
        <CardDescription>{d ? `${formatBytes(d.total_bytes)} in all, counted hourly.` : 'Counting…'}</CardDescription>
      </CardHeader>
      {d && (
        <CardContent className="space-y-4">
          <Growth points={d.history.map((h) => ({ at: h.day, size_bytes: h.bytes }))} />
          <Table>
            <TableHeader>
              <TableRow><TableHead>Kind</TableHead><TableHead>Size</TableHead><TableHead>Files</TableHead></TableRow>
            </TableHeader>
            <TableBody>
              {Object.keys(KIND_LABELS).map((k) => {
                const v = d.kinds[k]
                return (
                  <TableRow key={k}>
                    <TableCell>{KIND_LABELS[k]}</TableCell>
                    <TableCell>{v ? formatBytes(v.bytes) : '0 B'}</TableCell>
                    <TableCell>
                      {v?.files ?? 0}
                      {v && v.unknown_files > 0 && <span className="ml-1 text-xs text-muted-foreground">({v.unknown_files} not sized yet)</span>}
                    </TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
        </CardContent>
      )}
    </Card>
  )
}

export function StoragePage() {
  const platform = useIsPlatformAdmin()
  return (
    <div className="space-y-6">
      <div>
        <h1 className="flex items-center gap-2 text-3xl font-bold tracking-tight"><HardDrive className="h-7 w-7" /> Storage</h1>
        <p className="text-muted-foreground">
          {platform ? 'How much space there is, how much is used, and by whom.' : "How much your organisation's files take."}
        </p>
      </div>
      {platform ? (
        <>
          <DisksCard />
          <LevelsCard />
          <DatabaseCard />
          <SitesCard />
          <TenantsCard />
        </>
      ) : (
        <OwnStorage />
      )}
    </div>
  )
}
