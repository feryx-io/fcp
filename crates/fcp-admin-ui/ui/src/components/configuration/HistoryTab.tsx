/**
 * History, on System › Configuration: every change, newest first, a page at
 * a time, each with its keys; revert by change, which saves a new change
 * putting each key back. A secret's old value is never kept, so a change
 * that wrote one reverts only with its secrets left as they are; the
 * admin's lifelines are typed back.
 */
import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, Undo2 } from 'lucide-react'
import { Card, CardContent } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
} from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { settings, type SettingsChangeRecord } from '@/api/endpoints'
import { Pager, usePaged } from '@/components/Paged'
import { draftWhere, show } from '@/lib/settingsForm'
import { formatDateTime } from '@/lib/utils'

type Entry = SettingsChangeRecord['entries'][number]

const was = (e: Entry, side: 'old' | 'new') => {
  const set = side === 'old' ? e.old_set : e.new_set
  if (!set) return 'not set'
  if (e.secret) return 'set (hidden)'
  return show(side === 'old' ? e.old_value : e.new_value)
}

function Entries({ entries }: { entries: Entry[] }) {
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead>Where</TableHead>
          <TableHead>Key</TableHead>
          <TableHead>Was</TableHead>
          <TableHead>Became</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {entries.map((e) => (
          <TableRow key={`${e.layer}|${e.target}|${e.service}|${e.key}`}>
            <TableCell>{draftWhere(e)}</TableCell>
            <TableCell className="font-mono text-xs">{e.key}</TableCell>
            <TableCell className="font-mono text-xs">{was(e, 'old')}</TableCell>
            <TableCell className="font-mono text-xs">{was(e, 'new')}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}

function RevertDialog({ change, lifelines, onClose }: {
  change: SettingsChangeRecord; lifelines: Set<string>; onClose: () => void
}) {
  const queryClient = useQueryClient()
  const secrets = change.entries.filter((e) => e.secret)
  const typedBack = change.entries.filter((e) => !e.secret && (e.layer === 'platform' || e.service === 'admin') && lifelines.has(e.key))
  const [skip, setSkip] = useState(false)
  const [typed, setTyped] = useState<Record<string, string>>({})
  const revert = useMutation({
    mutationFn: () => settings.revert(change.id, {
      skip_secrets: skip,
      confirm: typedBack.filter((e) => typed[e.key] === e.key).map((e) => e.key),
    }),
    onSuccess: () => { void queryClient.invalidateQueries({ queryKey: ['settings'] }); onClose() },
  })
  const blocked = (secrets.length > 0 && !skip) || typedBack.some((e) => typed[e.key] !== e.key) ||
    secrets.length === change.entries.length
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent className="max-w-3xl">
        <DialogHeader>
          <DialogTitle>Revert change {change.id}</DialogTitle>
          <DialogDescription>A new change puts each key back as it was before this one, checked as any change is.</DialogDescription>
        </DialogHeader>
        <Entries entries={change.entries} />
        {secrets.length > 0 && (
          <div className="space-y-1 text-sm">
            <p>It wrote {secrets.length === 1 ? 'a secret' : 'secrets'}, whose old values are never kept: set {secrets.length === 1 ? 'it' : 'them'} again by hand.</p>
            {secrets.length < change.entries.length ? (
              <label className="flex items-center gap-2">
                <input type="checkbox" checked={skip} onChange={(e) => setSkip(e.target.checked)} />
                Revert the rest and leave the secrets as they are
              </label>
            ) : (
              <p className="text-destructive">It wrote only secrets: nothing to revert.</p>
            )}
          </div>
        )}
        {typedBack.map((e) => (
          <div key={e.key} className="space-y-1">
            <Label htmlFor={`revert-confirm-${e.key}`}>The admin&apos;s own {e.key}: type the key back</Label>
            <Input id={`revert-confirm-${e.key}`} value={typed[e.key] ?? ''} onChange={(ev) => setTyped({ ...typed, [e.key]: ev.target.value })} />
          </div>
        ))}
        {revert.error && <p className="text-sm text-destructive" role="alert">{(revert.error as Error).message}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>Cancel</Button>
          <Button requires="POST /system/settings/history/:change/revert" onClick={() => revert.mutate()} disabled={blocked || revert.isPending}>Revert</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

export function HistoryTab({ lifelines }: { lifelines: Set<string> }) {
  const { rows, loading, pager } = usePaged(['settings', 'history'], (cursor, size) => settings.history({ limit: size, cursor }))
  const [open, setOpen] = useState<Set<number>>(new Set())
  const [reverting, setReverting] = useState<SettingsChangeRecord | null>(null)
  const toggle = (id: number) => {
    const next = new Set(open)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    setOpen(next)
  }
  return (
    <Card>
      <CardContent className="space-y-2 p-4">
        {loading && <p className="text-sm text-muted-foreground">Loading…</p>}
        {!loading && rows.length === 0 && <p className="text-sm text-muted-foreground">No change has been saved yet.</p>}
        <ul aria-label="Changes" className="divide-y">
          {rows.map((c) => (
            <li key={c.id} className="py-2" data-change={c.id}>
              <div className="flex flex-wrap items-center gap-2 text-sm">
                <button className="flex items-center gap-1 font-medium" onClick={() => toggle(c.id)} aria-expanded={open.has(c.id)}>
                  {open.has(c.id) ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
                  Change {c.id}
                </button>
                <span className="text-muted-foreground">{formatDateTime(c.at)} by {c.actor}</span>
                {c.reverts != null && <Badge variant="outline">reverts {c.reverts}</Badge>}
                <span className="font-mono text-xs text-muted-foreground">{c.entries.map((e) => e.key).join(', ')}</span>
                <Button requires="POST /system/settings/history/:change/revert" size="sm" variant="outline" className="ml-auto" onClick={() => setReverting(c)} aria-label={`Revert change ${c.id}`}>
                  <Undo2 className="mr-1 h-3 w-3" />Revert
                </Button>
              </div>
              {open.has(c.id) && <div className="pt-2"><Entries entries={c.entries} /></div>}
            </li>
          ))}
        </ul>
        <Pager {...pager} label="changes" />
      </CardContent>
      {reverting && <RevertDialog change={reverting} lifelines={lifelines} onClose={() => setReverting(null)} />}
    </Card>
  )
}
