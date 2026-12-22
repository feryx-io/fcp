/**
 * Save on System › Configuration (docs/CONFIGURATION_IN_DATABASE.md §4):
 * the change as a diff, checked by `POST /validate` before anything is
 * saved — what would refuse it, which nodes need a restart to take it and
 * which take it live — and the admin's own lifelines typed back.
 */
import { useEffect, useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { AlertCircle, CheckCircle2 } from 'lucide-react'
import {
  Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { settings, type ServiceView, type SettingsSaved } from '@/api/endpoints'
import { type Draft, addressLabel, catalogKind, draftAfter, draftWhere, kindLabel, toChange } from '@/lib/settingsForm'

export function SaveDialog({ open, drafts, nodes, notReading, platformKinds, onClose, onSaved }: {
  open: boolean
  drafts: Draft[]
  /** The nodes the admin knows, to say which take the change live. */
  nodes: ServiceView[]
  /** Kinds whose binary still reads its file alone. */
  notReading: Set<string>
  /** The kinds that have a platform key. */
  platformKinds: (key: string) => Set<string>
  onClose: () => void
  onSaved: (saved: SettingsSaved) => void
}) {
  const changes = drafts.map((d) => toChange(d))
  const check = useQuery({
    queryKey: ['settings', 'validate', JSON.stringify(changes)],
    queryFn: () => settings.validate(changes),
    enabled: open && drafts.length > 0,
    retry: false,
    gcTime: 0,
  })
  const [typed, setTyped] = useState<Record<string, string>>({})
  useEffect(() => { if (!open) setTyped({}) }, [open])

  const required = check.data?.confirm_required ?? []
  const byLabel = new Map(drafts.map((d) => [addressLabel(d), d]))
  const save = useMutation({
    mutationFn: () =>
      settings.save(drafts.map((d) => {
        const label = addressLabel(d)
        return required.includes(label) ? toChange(d, typed[label] ?? '') : toChange(d)
      })),
    onSuccess: onSaved,
  })

  const restartNodes = new Set((check.data?.restart ?? []).map((r) => r.node))
  // The running nodes a change concerns: a platform key's by the kinds
  // that have it, a kind's, or the one node.
  const touched = nodes.filter((n) => {
    if (n.site_id || ['down', 'stopped'].includes(n.state)) return false
    const kind = catalogKind(n.kind)
    return drafts.some((d) =>
      (d.layer === 'platform' && platformKinds(d.key).has(kind)) ||
      (d.layer === 'service' && d.service === kind) ||
      (d.layer === 'node' && d.target === n.id))
  })
  const live = touched.filter((n) => !restartNodes.has(n.id) && !notReading.has(catalogKind(n.kind)))
  const atStart = touched.filter((n) => !restartNodes.has(n.id) && notReading.has(catalogKind(n.kind)))
  const unconfirmed = required.some((l) => !(typed[l] ?? '').trim())
  const problems = check.data?.problems ?? []

  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) onClose() }}>
      <DialogContent className="max-w-3xl">
        <DialogHeader>
          <DialogTitle>Save {drafts.length} change{drafts.length === 1 ? '' : 's'}</DialogTitle>
          <DialogDescription>Checked against every service it touches before anything is saved.</DialogDescription>
        </DialogHeader>
        <div className="max-h-[60vh] space-y-4 overflow-y-auto">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Where</TableHead>
                <TableHead>Key</TableHead>
                <TableHead>Was</TableHead>
                <TableHead>Becomes</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {drafts.map((d) => (
                <TableRow key={addressLabel(d)}>
                  <TableCell>{draftWhere(d)}</TableCell>
                  <TableCell className="font-mono text-xs">{d.key}</TableCell>
                  <TableCell className="font-mono text-xs">{d.before}</TableCell>
                  <TableCell className="font-mono text-xs">{draftAfter(d)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>

          {check.isLoading && <p className="text-sm text-muted-foreground">Checking…</p>}
          {check.error && <p className="text-sm text-destructive">{(check.error as Error).message}</p>}
          {problems.length > 0 && (
            <div className="space-y-1 rounded-md border border-destructive/50 p-3 text-sm" role="alert">
              <p className="flex items-center gap-1 font-semibold text-destructive"><AlertCircle className="h-4 w-4" />It would be refused</p>
              <ul className="list-disc pl-5">{problems.map((p) => <li key={p}>{p}</li>)}</ul>
            </div>
          )}
          {check.data && problems.length === 0 && (
            <div className="space-y-2 text-sm" aria-label="What the nodes do">
              <p className="flex items-center gap-1 font-medium"><CheckCircle2 className="h-4 w-4 text-green-600" />Valid</p>
              {(check.data.restart ?? []).length > 0 && (
                <div className="rounded-md border border-yellow-500/50 bg-yellow-50 p-3 dark:bg-yellow-950/30">
                  <p className="font-semibold">Needs a restart to take it</p>
                  <ul className="pl-1">
                    {check.data.restart.map((r) => (
                      <li key={r.node}><span className="font-mono">{r.node}</span> ({kindLabel(r.kind)}): {r.keys.join(', ')}</li>
                    ))}
                  </ul>
                </div>
              )}
              {live.length > 0 && (
                <p>Takes it live: {live.map((n) => n.id).join(', ')}</p>
              )}
              {atStart.length > 0 && (
                <p className="text-muted-foreground">
                  At their next start (their service reads its file until it moves to the store): {atStart.map((n) => n.id).join(', ')}
                </p>
              )}
              {touched.length === 0 && (
                <p className="text-muted-foreground">No running node it concerns has been seen: nodes take it when they start.</p>
              )}
            </div>
          )}
          {required.length > 0 && (
            <div className="space-y-2 rounded-md border border-destructive/50 p-3">
              <p className="text-sm font-semibold">The admin&apos;s own listener and access</p>
              <p className="text-xs text-muted-foreground">
                A mistake here can lock every administrator out at the admin&apos;s next start. Type each value back (for a removal, the key).
              </p>
              {required.map((label) => {
                const d = byLabel.get(label)
                return (
                  <div key={label} className="space-y-1">
                    <Label htmlFor={`confirm-${label}`}>{d ? `${d.key} (${draftWhere(d)})` : label}</Label>
                    <Input
                      id={`confirm-${label}`}
                      aria-label={`Type ${d?.key ?? label} back`}
                      type={d?.secret ? 'password' : 'text'}
                      autoComplete="off"
                      value={typed[label] ?? ''}
                      onChange={(e) => setTyped({ ...typed, [label]: e.target.value })}
                    />
                  </div>
                )
              })}
            </div>
          )}
          {save.error && <p className="text-sm text-destructive" role="alert">{(save.error as Error).message}</p>}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>Cancel</Button>
          <Button
            requires="PUT /system/settings"
            onClick={() => save.mutate()}
            disabled={!check.data?.valid || unconfirmed || save.isPending}
          >
            {save.isPending ? 'Saving…' : 'Save'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
