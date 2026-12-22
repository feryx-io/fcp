import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, Coins } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card'
import {
  Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
} from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { platformLcrRoutes, platformTrunks } from '@/api/endpoints'
import type { PlatformLcrRoute, PlatformLcrRouteRequest } from '@/types'

// The platform's least-cost routes (docs/CONFIGURATION_IN_DATABASE.md
// C9f1): what an SBC's [core.lcr] routes held. Each prices a prefix on one
// of the platform's trunks; an SBC with core.lcr.enabled orders the
// platform's trunks by them. A tenant's own routes are on Least-Cost Routes.

const select = 'flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm'

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

type Form = { id: string | null; req: PlatformLcrRouteRequest }

const empty = (): Form => ({
  id: null,
  req: { prefix: '', trunk_id: '', cost_per_minute: 0, priority: 100, enabled: true, description: null },
})

export function PlatformLcrPage() {
  const queryClient = useQueryClient()
  const [form, setForm] = useState<Form | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: routes = [], isLoading } = useQuery({ queryKey: ['platform-lcr-routes'], queryFn: platformLcrRoutes.list })
  const { data: trunks = [] } = useQuery({ queryKey: ['platform-trunks'], queryFn: platformTrunks.list })
  const trunkName = (id: string) => trunks.find((t) => t.id === id)?.name ?? id
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['platform-lcr-routes'] })
  const save = useMutation({
    mutationFn: (f: Form) => (f.id ? platformLcrRoutes.update(f.id, f.req) : platformLcrRoutes.create(f.req)),
    onSuccess: () => { setForm(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: platformLcrRoutes.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const req = form?.req
  const update = (patch: Partial<PlatformLcrRouteRequest>) =>
    setForm((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))
  const sorted = [...routes].sort((a, b) => a.prefix.localeCompare(b.prefix) || a.cost_per_minute - b.cost_per_minute)

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">Platform LCR</h1>
        <p className="text-muted-foreground">
          What a dialled prefix costs on each of the platform's trunks. An SBC with <code>core.lcr.enabled</code> tries
          the trunks whose routes match the longest prefix, cheapest first; a change here reaches every SBC within 15
          seconds. A tenant's routes over its own trunks are kept apart, under Least-Cost Routes.
        </p>
      </div>

      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Routes</CardTitle>
            <CardDescription>One per prefix and trunk. Priority breaks a tie in cost; lower first.</CardDescription>
          </div>
          <Button requires="POST /system/lcr-routes" onClick={() => { setError(null); setForm(empty()) }}>
            <Plus className="mr-2 h-4 w-4" /> New Platform Route
          </Button>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Prefix</TableHead>
                <TableHead>Trunk</TableHead>
                <TableHead>Cost / min</TableHead>
                <TableHead>Priority</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {isLoading && <TableRow><TableCell colSpan={5} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!isLoading && routes.length === 0 && (
                <TableRow>
                  <TableCell colSpan={5} className="py-8 text-center text-muted-foreground">
                    <Coins className="mx-auto mb-2 h-6 w-6" />
                    No platform routes yet.
                  </TableCell>
                </TableRow>
              )}
              {sorted.map((r: PlatformLcrRoute) => (
                <TableRow key={r.id}>
                  <TableCell className="font-mono">
                    {r.prefix}
                    {!r.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                  </TableCell>
                  <TableCell>{trunkName(r.trunk_id)}</TableCell>
                  <TableCell className="font-mono">{r.cost_per_minute}</TableCell>
                  <TableCell className="font-mono">{r.priority}</TableCell>
                  <TableCell className="text-right">
                    <Button requires="PUT /system/lcr-routes/:id" variant="ghost" size="sm" aria-label={`Edit platform route ${r.prefix} on ${trunkName(r.trunk_id)}`}
                      onClick={() => {
                        setError(null)
                        setForm({
                          id: r.id,
                          req: {
                            prefix: r.prefix, trunk_id: r.trunk_id, cost_per_minute: r.cost_per_minute,
                            priority: r.priority, enabled: r.enabled, description: r.description ?? null,
                          },
                        })
                      }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires="DELETE /system/lcr-routes/:id" variant="ghost" size="sm" aria-label={`Delete platform route ${r.prefix} on ${trunkName(r.trunk_id)}`}
                      onClick={() => { if (window.confirm(`Delete the route for ${r.prefix}?`)) remove.mutate(r.id) }}>
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>

      <Dialog open={!!form} onOpenChange={(open) => !open && setForm(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{form?.id ? 'Edit Platform Route' : 'New Platform Route'}</DialogTitle>
            <DialogDescription>Digits, with an optional leading +. The longest prefix that matches wins.</DialogDescription>
          </DialogHeader>
          {req && (
            <div className="space-y-4">
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="plcr-prefix">Prefix</Label>
                  <Input id="plcr-prefix" className="font-mono" value={req.prefix} onChange={(e) => update({ prefix: e.target.value })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="plcr-trunk">Platform trunk</Label>
                  <select id="plcr-trunk" className={select} value={req.trunk_id}
                    onChange={(e) => update({ trunk_id: e.target.value })}>
                    <option value="">Choose…</option>
                    {trunks.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
                  </select>
                </div>
              </div>
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="plcr-cost">Cost per minute</Label>
                  <Input id="plcr-cost" type="number" min={0} step="0.0001" value={req.cost_per_minute}
                    onChange={(e) => update({ cost_per_minute: Number(e.target.value) })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="plcr-priority">Priority</Label>
                  <Input id="plcr-priority" type="number" min={0} max={1000} value={req.priority ?? 100}
                    onChange={(e) => update({ priority: Number(e.target.value) })} />
                </div>
              </div>
              <div className="space-y-2">
                <Label htmlFor="plcr-description">Description</Label>
                <Input id="plcr-description" value={req.description ?? ''}
                  onChange={(e) => update({ description: e.target.value || null })} />
              </div>
              <div className="flex items-center gap-2">
                <Switch id="plcr-enabled" checked={req.enabled ?? true} onCheckedChange={(v) => update({ enabled: v })} />
                <Label htmlFor="plcr-enabled">Enabled</Label>
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setForm(null)}>Cancel</Button>
            <Button onClick={() => form && save.mutate(form)} disabled={save.isPending}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
