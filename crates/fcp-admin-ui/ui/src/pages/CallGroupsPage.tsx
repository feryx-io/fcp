import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, UsersRound } from 'lucide-react'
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
import { huntGroups, pickupGroups } from '@/api/endpoints'
import type { HuntGroup, HuntGroupRequest, PickupGroup, PickupGroupRequest } from '@/types'

// A tenant's hunt groups and pickup groups (docs/CONFIGURATION_IN_DATABASE.md
// C9c): what a call manager's [pbx.hunt_groups] and [pbx.pickup_groups] held.

const STRATEGIES: { value: string; label: string }[] = [
  { value: 'simultaneous', label: 'Ring all at once' },
  { value: 'sequential', label: 'One after another' },
  { value: 'round_robin', label: 'Round robin' },
  { value: 'random', label: 'Random order, all at once' },
]

const strategyLabel = (s: string) => STRATEGIES.find((x) => x.value === s)?.label ?? s

const list = (text: string) => text.split(',').map((s) => s.trim()).filter(Boolean)

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

const emptyHunt = (): HuntGroupRequest => ({
  extension: '',
  name: '',
  strategy: 'simultaneous',
  members: [],
  ring_timeout_secs: 20,
  total_timeout_secs: 30,
  no_answer_destination: null,
  skip_busy: false,
  enabled: true,
})

const huntRequest = (g: HuntGroup): HuntGroupRequest => ({
  extension: g.extension,
  name: g.name,
  strategy: g.strategy,
  members: g.members,
  ring_timeout_secs: g.ring_timeout_secs,
  total_timeout_secs: g.total_timeout_secs,
  no_answer_destination: g.no_answer_destination ?? null,
  skip_busy: g.skip_busy,
  enabled: g.enabled,
})

export function CallGroupsPage() {
  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">Hunt &amp; Pickup Groups</h1>
        <p className="text-muted-foreground">
          A hunt group is a number that rings its members; a pickup group is a set of extensions that may answer
          each other's ringing calls with the pickup code. Call managers read them again within
          <code className="mx-1">[pbx] groups_sync_secs</code>(30 s).
        </p>
      </div>
      <HuntGroupsCard />
      <PickupGroupsCard />
    </div>
  )
}

function HuntGroupsCard() {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<{ id: string | null; req: HuntGroupRequest; members: string } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: groups = [], isLoading } = useQuery({ queryKey: ['hunt-groups'], queryFn: huntGroups.list })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['hunt-groups'] })
  const save = useMutation({
    mutationFn: (e: { id: string | null; req: HuntGroupRequest }) =>
      e.id ? huntGroups.update(e.id, e.req) : huntGroups.create(e.req),
    onSuccess: () => { setEditing(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: huntGroups.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const req = editing?.req
  const update = (patch: Partial<HuntGroupRequest>) =>
    setEditing((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))

  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between">
        <div>
          <CardTitle>Hunt groups</CardTitle>
          <CardDescription>A hunt group's number is in the dial plan, beside extensions, queues and parking lots.</CardDescription>
        </div>
        <Button requires="POST /hunt-groups" onClick={() => { setError(null); setEditing({ id: null, req: emptyHunt(), members: '' }) }}>
          <Plus className="mr-2 h-4 w-4" /> New Hunt Group
        </Button>
      </CardHeader>
      <CardContent className="p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Number</TableHead>
              <TableHead>Name</TableHead>
              <TableHead>Rings</TableHead>
              <TableHead>Members</TableHead>
              <TableHead>No answer</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {isLoading && <TableRow><TableCell colSpan={6} className="text-muted-foreground">Loading…</TableCell></TableRow>}
            {!isLoading && groups.length === 0 && (
              <TableRow>
                <TableCell colSpan={6} className="py-8 text-center text-muted-foreground">
                  <UsersRound className="mx-auto mb-2 h-6 w-6" />
                  No hunt groups yet.
                </TableCell>
              </TableRow>
            )}
            {groups.map((g) => (
              <TableRow key={g.id}>
                <TableCell className="font-mono">{g.extension}</TableCell>
                <TableCell className="font-medium">
                  {g.name}
                  {!g.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                </TableCell>
                <TableCell className="text-sm">{strategyLabel(g.strategy)}</TableCell>
                <TableCell className="text-sm">{g.members.join(', ') || '-'}</TableCell>
                <TableCell className="text-sm">{g.no_answer_destination ?? '-'}</TableCell>
                <TableCell className="text-right">
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Edit ${g.name}`}
                    requires="PUT /hunt-groups/:id"
                    onClick={() => { setError(null); setEditing({ id: g.id, req: huntRequest(g), members: g.members.join(', ') }) }}
                  >
                    <Pencil className="h-4 w-4" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Delete ${g.name}`}
                    requires="DELETE /hunt-groups/:id"
                    onClick={() => { if (window.confirm(`Delete the hunt group ${g.extension}?`)) remove.mutate(g.id) }}
                  >
                    <Trash2 className="h-4 w-4" />
                  </Button>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>

      <Dialog open={!!editing} onOpenChange={(open) => !open && setEditing(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{editing?.id ? 'Edit Hunt Group' : 'New Hunt Group'}</DialogTitle>
            <DialogDescription>Members are extensions, rung in the order given.</DialogDescription>
          </DialogHeader>
          {req && editing && (
            <div className="space-y-4">
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="hg-extension">Number</Label>
                  <Input id="hg-extension" value={req.extension} onChange={(e) => update({ extension: e.target.value })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="hg-name">Name</Label>
                  <Input id="hg-name" value={req.name} onChange={(e) => update({ name: e.target.value })} />
                </div>
              </div>
              <div className="space-y-2">
                <Label htmlFor="hg-members">Members (comma-separated)</Label>
                <Input
                  id="hg-members"
                  placeholder="1001, 1002, 1003"
                  value={editing.members}
                  onChange={(e) => setEditing({ ...editing, members: e.target.value })}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="hg-strategy">Rings</Label>
                <select
                  id="hg-strategy"
                  className="flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm"
                  value={req.strategy ?? 'simultaneous'}
                  onChange={(e) => update({ strategy: e.target.value })}
                >
                  {STRATEGIES.map((s) => <option key={s.value} value={s.value}>{s.label}</option>)}
                </select>
              </div>
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="hg-ring">Each member rings (s)</Label>
                  <Input
                    id="hg-ring"
                    type="number"
                    value={req.ring_timeout_secs ?? 20}
                    onChange={(e) => update({ ring_timeout_secs: Number(e.target.value) })}
                  />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="hg-total">Gives up after (s)</Label>
                  <Input
                    id="hg-total"
                    type="number"
                    value={req.total_timeout_secs ?? 30}
                    onChange={(e) => update({ total_timeout_secs: Number(e.target.value) })}
                  />
                </div>
              </div>
              <div className="space-y-2">
                <Label htmlFor="hg-no-answer">When nobody answers</Label>
                <Input
                  id="hg-no-answer"
                  placeholder="voicemail:5000"
                  value={req.no_answer_destination ?? ''}
                  onChange={(e) => update({ no_answer_destination: e.target.value || null })}
                />
              </div>
              <div className="flex items-center gap-6">
                <div className="flex items-center gap-2">
                  <Switch id="hg-skip-busy" checked={!!req.skip_busy} onCheckedChange={(v) => update({ skip_busy: v })} />
                  <Label htmlFor="hg-skip-busy">Skip busy members</Label>
                </div>
                <div className="flex items-center gap-2">
                  <Switch id="hg-enabled" checked={req.enabled ?? true} onCheckedChange={(v) => update({ enabled: v })} />
                  <Label htmlFor="hg-enabled">Enabled</Label>
                </div>
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setEditing(null)}>Cancel</Button>
            <Button
              disabled={save.isPending || !req?.extension.trim() || !req?.name.trim()}
              onClick={() => editing && save.mutate({ id: editing.id, req: { ...editing.req, members: list(editing.members) } })}
            >
              {save.isPending ? 'Saving…' : 'Save'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}

function PickupGroupsCard() {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<{ id: string | null; name: string; members: string } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: groups = [], isLoading } = useQuery({ queryKey: ['pickup-groups'], queryFn: pickupGroups.list })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['pickup-groups'] })
  const save = useMutation({
    mutationFn: (e: { id: string | null; req: PickupGroupRequest }) =>
      e.id ? pickupGroups.update(e.id, e.req) : pickupGroups.create(e.req),
    onSuccess: () => { setEditing(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: pickupGroups.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })

  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between">
        <div>
          <CardTitle>Pickup groups</CardTitle>
          <CardDescription>An extension is in one pickup group at most.</CardDescription>
        </div>
        <Button requires="POST /pickup-groups" onClick={() => { setError(null); setEditing({ id: null, name: '', members: '' }) }}>
          <Plus className="mr-2 h-4 w-4" /> New Pickup Group
        </Button>
      </CardHeader>
      <CardContent className="p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Members</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {isLoading && <TableRow><TableCell colSpan={3} className="text-muted-foreground">Loading…</TableCell></TableRow>}
            {!isLoading && groups.length === 0 && (
              <TableRow>
                <TableCell colSpan={3} className="py-8 text-center text-muted-foreground">No pickup groups yet.</TableCell>
              </TableRow>
            )}
            {groups.map((g: PickupGroup) => (
              <TableRow key={g.id}>
                <TableCell className="font-medium">{g.name}</TableCell>
                <TableCell className="text-sm">{g.members.join(', ') || '-'}</TableCell>
                <TableCell className="text-right">
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Edit ${g.name}`}
                    requires="PUT /pickup-groups/:id"
                    onClick={() => { setError(null); setEditing({ id: g.id, name: g.name, members: g.members.join(', ') }) }}
                  >
                    <Pencil className="h-4 w-4" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Delete ${g.name}`}
                    requires="DELETE /pickup-groups/:id"
                    onClick={() => { if (window.confirm(`Delete the pickup group "${g.name}"?`)) remove.mutate(g.id) }}
                  >
                    <Trash2 className="h-4 w-4" />
                  </Button>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>

      <Dialog open={!!editing} onOpenChange={(open) => !open && setEditing(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{editing?.id ? 'Edit Pickup Group' : 'New Pickup Group'}</DialogTitle>
            <DialogDescription>Members answer each other's ringing calls with the pickup code.</DialogDescription>
          </DialogHeader>
          {editing && (
            <div className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="pg-name">Name</Label>
                <Input id="pg-name" value={editing.name} onChange={(e) => setEditing({ ...editing, name: e.target.value })} />
              </div>
              <div className="space-y-2">
                <Label htmlFor="pg-members">Members (comma-separated)</Label>
                <Input
                  id="pg-members"
                  placeholder="1001, 1002"
                  value={editing.members}
                  onChange={(e) => setEditing({ ...editing, members: e.target.value })}
                />
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setEditing(null)}>Cancel</Button>
            <Button
              disabled={save.isPending || !editing?.name.trim()}
              onClick={() => editing && save.mutate({ id: editing.id, req: { name: editing.name, members: list(editing.members) } })}
            >
              {save.isPending ? 'Saving…' : 'Save'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}
