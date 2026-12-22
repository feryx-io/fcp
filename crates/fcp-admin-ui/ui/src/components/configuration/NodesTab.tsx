/**
 * By node, on System › Configuration: every node the admin has seen, what
 * it applied (version, source, behind), its pending restarts with Drain and
 * restart, its drift and pins, and its settings — its own values editable
 * where a key's scope allows a node's.
 */
import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RotateCw } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
} from '@/components/ui/dialog'
import { settings, type ServiceSchema, type ServiceView } from '@/api/endpoints'
import { catalogKind, kindLabel } from '@/lib/settingsForm'
import { formatDateTime, cn } from '@/lib/utils'
import { SettingField, type Drafts } from './SettingField'

const SOURCE: Record<string, string> = {
  admin: 'fetched from the admin',
  last_known_good: 'its last-known-good file (the admin was not reached)',
  bootstrap_only: 'its file and defaults alone (FCP_SETTINGS=bootstrap-only)',
}

function RestartDialog({ node, pending, open, onClose }: {
  node: string; pending: string[]; open: boolean; onClose: () => void
}) {
  const queryClient = useQueryClient()
  const ask = useMutation({
    mutationFn: () => settings.restart(node),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['settings', 'node', node] })
      void queryClient.invalidateQueries({ queryKey: ['services'] })
    },
  })
  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) { ask.reset(); onClose() } }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Drain and restart {node}</DialogTitle>
          <DialogDescription>
            It drains with its own drain and exits; its supervisor (compose, systemd, Kubernetes) starts it again on the
            new settings. One node of a kind at a time, each back before the next.
          </DialogDescription>
        </DialogHeader>
        {pending.length > 0 && (
          <p className="text-sm">Waiting for it: <span className="font-mono">{pending.join(', ')}</span></p>
        )}
        {ask.isSuccess && (
          <p className="text-sm" role="status">Asked: {node} takes the request within seconds and drains.</p>
        )}
        {ask.error && <p className="text-sm text-destructive" role="alert">{(ask.error as Error).message}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={() => { ask.reset(); onClose() }}>{ask.isSuccess ? 'Done' : 'Cancel'}</Button>
          {!ask.isSuccess && (
            <Button requires="POST /system/settings/nodes/:id/restart" onClick={() => ask.mutate()} disabled={ask.isPending}>
              <RotateCw className="mr-2 h-4 w-4" />Drain and restart
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function NodeDetail({ id, schema, drafts }: { id: string; schema: ServiceSchema[]; drafts: Drafts }) {
  const node = useQuery({ queryKey: ['settings', 'node', id], queryFn: () => settings.node(id), refetchInterval: 10_000 })
  const [filter, setFilter] = useState('')
  const [all, setAll] = useState(false)
  const [restarting, setRestarting] = useState(false)
  const n = node.data
  const service = schema.find((s) => s.kind === n?.kind)
  const effective = useMemo(() => new Map((n?.settings ?? []).map((e) => [e.key, e])), [n])
  if (node.error) return <p className="text-sm text-destructive">{(node.error as Error).message}</p>
  if (!n || !service) return <p className="text-sm text-muted-foreground">Loading…</p>
  const applied = n.applied
  const pins = new Set(applied?.pins ?? [])
  const drift = new Set(applied?.drift ?? [])
  const q = filter.trim().toLowerCase()
  const keys = service.keys.filter((k) => {
    const e = effective.get(k.key)
    const relevant = all || e?.source?.layer === 'node' || pins.has(k.key) || drift.has(k.key) || k.scope === 'node'
    return relevant && (!q || k.key.toLowerCase().includes(q) || k.description.toLowerCase().includes(q))
  })
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader>
          <CardTitle className="flex flex-wrap items-center gap-2">
            <span className="font-mono">{n.node}</span>
            <Badge variant="outline">{kindLabel(n.kind)}</Badge>
            <Badge variant={n.up ? 'success' : 'secondary'}>{n.restarting ? 'restarting' : n.state ?? (n.up ? 'up' : 'not seen')}</Badge>
            {applied?.behind && <Badge variant="warning">behind</Badge>}
          </CardTitle>
          <CardDescription>
            {applied
              ? <>Applied version {applied.version} of {n.version}, {SOURCE[applied.source] ?? applied.source}; last seen {formatDateTime(applied.seen_at)}.{applied.imported ? ' Its file was imported.' : ' Its file has not been imported.'}</>
              : service.reads_store
                ? 'It has not reported settings: never seen, or on its file alone (no [settings] admin_url).'
                : `${kindLabel(n.kind)} read their file until they move to the store (C5–C8): a change here takes effect at their next start.`}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-3 text-sm">
          {applied?.error && <p className="text-destructive">Last error: {applied.error}</p>}
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-medium">Pending restart:</span>
            {applied?.pending_restart.length
              ? applied.pending_restart.map((k) => <Badge key={k} variant="warning" className="font-mono">{k}</Badge>)
              : <span className="text-muted-foreground">none</span>}
            <Button requires="POST /system/settings/nodes/:id/restart" size="sm" variant="outline" className="ml-auto" onClick={() => setRestarting(true)}>
              <RotateCw className="mr-2 h-4 w-4" />Drain and restart
            </Button>
          </div>
          <div className="space-y-1">
            <p><span className="font-medium">Drift:</span>{' '}
              {applied?.drift.length ? applied.drift.map((k) => <code key={k} className="mr-2">{k}</code>) : <span className="text-muted-foreground">none</span>}</p>
            {(applied?.drift.length ?? 0) > 0 && (
              <p className="text-xs text-muted-foreground">
                Its file still sets these after the import, and they are not applied: the store&apos;s value (or the default) is.
                Remove them from the node&apos;s file by hand. The node reports only their names, so the page cannot take the
                file&apos;s value: to keep it, set it here.
              </p>
            )}
            <p><span className="font-medium">Pinned:</span>{' '}
              {applied?.pins.length ? applied.pins.map((k) => <code key={k} className="mr-2">{k}</code>) : <span className="text-muted-foreground">none</span>}</p>
            {(applied?.pins.length ?? 0) > 0 && (
              <p className="text-xs text-muted-foreground">Set by its environment or command line: they win over anything stored here.</p>
            )}
          </div>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Its settings</CardTitle>
          <CardDescription>
            Node settings are set here as its own; the rest come from its kind or the platform.
          </CardDescription>
          <div className="flex flex-wrap items-center gap-3 pt-2">
            <Input placeholder="Filter its settings" aria-label="Filter its settings" className="max-w-xs"
              value={filter} onChange={(e) => setFilter(e.target.value)} />
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} />
              Every setting (not only node settings and its own)
            </label>
          </div>
        </CardHeader>
        <CardContent>
          {keys.length === 0 && <p className="text-sm text-muted-foreground">Nothing matches.</p>}
          {keys.map((k) => (
            <SettingField
              key={k.key}
              k={k}
              defs={service.defs as Record<string, unknown>}
              eff={effective.get(k.key)}
              at={{ layer: 'node', target: n.node, service: n.kind }}
              drafts={drafts}
              readsStore={service.reads_store}
              pinned={pins.has(k.key)}
              drift={drift.has(k.key)}
              readOnly={k.scope === 'node' ? undefined : `A ${k.scope} setting: set it under ${k.scope === 'platform' ? 'the platform' : kindLabel(n.kind)} (By service).`}
            />
          ))}
        </CardContent>
      </Card>
      <RestartDialog node={n.node} pending={applied?.pending_restart ?? []} open={restarting} onClose={() => setRestarting(false)} />
    </div>
  )
}

export function NodesTab({ nodes, schema, drafts, selected, onSelect }: {
  nodes: ServiceView[]
  schema: ServiceSchema[]
  drafts: Drafts
  selected: string | null
  onSelect: (id: string) => void
}) {
  const kinds = new Set(schema.map((s) => s.kind))
  const ours = nodes.filter((n) => !n.site_id && kinds.has(catalogKind(n.kind)))
  return (
    <div className="grid gap-4 lg:grid-cols-[18rem_1fr]">
      <Card>
        <CardContent className="p-2">
          {ours.length === 0 && <p className="p-2 text-sm text-muted-foreground">No node has been seen yet (System › Services).</p>}
          <ul aria-label="Nodes">
            {ours.map((n) => (
              <li key={n.id}>
                <button
                  className={cn('w-full rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent', selected === n.id && 'bg-accent')}
                  onClick={() => onSelect(n.id)}
                  aria-current={selected === n.id ? 'true' : undefined}
                >
                  <span className="block font-mono">{n.id}</span>
                  <span className="flex flex-wrap gap-1 text-xs text-muted-foreground">
                    {kindLabel(catalogKind(n.kind))} · {n.state}
                    {n.settings?.behind && <Badge variant="warning">behind</Badge>}
                    {(n.settings?.pending_restart.length ?? 0) > 0 && <Badge variant="warning">restart</Badge>}
                    {(n.settings?.drift ?? 0) > 0 && <Badge variant="outline">drift</Badge>}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </CardContent>
      </Card>
      {selected
        ? <NodeDetail id={selected} schema={schema} drafts={drafts} />
        : <p className="text-sm text-muted-foreground">Choose a node.</p>}
    </div>
  )
}
