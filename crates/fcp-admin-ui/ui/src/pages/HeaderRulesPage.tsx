import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, X, FileCode } from 'lucide-react'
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
import { headerRules } from '@/api/endpoints'
import type { HeaderRule, HeaderRuleRequest, HmrAction, HmrCondition } from '@/types'

// The platform's header manipulation rules (docs/CONFIGURATION_IN_DATABASE.md
// C9d): what [core.header_manipulation] rules and a call manager's
// [header_manipulation] rules held. A trunk names the rules it runs.

const DIRECTIONS = ['Both', 'Ingress', 'Egress'] as const
const MESSAGE_TYPES = ['Any', 'Request', 'Response'] as const
const ACTIONS = ['Add', 'Remove', 'Replace', 'Modify'] as const

const select = 'flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm'

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

type Form = { id: string | null; req: HeaderRuleRequest; methods: string }

const empty = (): Form => ({
  id: null,
  methods: '',
  req: {
    name: '',
    priority: 100,
    enabled: true,
    direction: 'Both',
    message_type: 'Any',
    methods: [],
    conditions: [],
    actions: [{ action_type: 'Add', header_name: '', value: '', pattern: null }],
  },
})

const fromRule = (r: HeaderRule): Form => ({
  id: r.id,
  methods: r.methods.join(', '),
  req: {
    name: r.name,
    priority: r.priority,
    enabled: r.enabled,
    direction: r.direction,
    message_type: r.message_type,
    methods: r.methods,
    conditions: r.conditions,
    actions: r.actions,
  },
})

const describe = (a: HmrAction) => {
  switch (a.action_type) {
    case 'Remove': return `remove ${a.header_name}`
    case 'Modify': return `rewrite ${a.header_name}`
    default: return `${a.action_type.toLowerCase()} ${a.header_name}`
  }
}

export function HeaderRulesPage() {
  const queryClient = useQueryClient()
  const [form, setForm] = useState<Form | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: rules = [], isLoading } = useQuery({ queryKey: ['header-rules'], queryFn: headerRules.list })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['header-rules'] })
  const save = useMutation({
    mutationFn: (f: Form) => {
      const req = { ...f.req, methods: f.methods.split(',').map((m) => m.trim()).filter(Boolean) }
      return f.id ? headerRules.update(f.id, req) : headerRules.create(req)
    },
    onSuccess: () => { setForm(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: headerRules.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const req = form?.req
  const update = (patch: Partial<HeaderRuleRequest>) =>
    setForm((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))
  const setCondition = (i: number, patch: Partial<HmrCondition>) =>
    req && update({ conditions: (req.conditions ?? []).map((c, j) => (j === i ? { ...c, ...patch } : c)) })
  const setAction = (i: number, patch: Partial<HmrAction>) =>
    req && update({ actions: req.actions.map((a, j) => (j === i ? { ...a, ...patch } : a)) })

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">Header Rules</h1>
        <p className="text-muted-foreground">
          Rules that add, remove, replace or rewrite SIP headers and the Request-URI. A trunk runs the rules it names,
          on the SBC and the call managers whose <code>header_manipulation.enabled</code> is on; a change applies
          within a trunk refresh.
        </p>
      </div>
      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Rules</CardTitle>
            <CardDescription>Lower priority runs first. A rule a trunk names keeps its name and cannot be deleted.</CardDescription>
          </div>
          <Button onClick={() => { setError(null); setForm(empty()) }} requires="POST /system/header-rules">
            <Plus className="mr-2 h-4 w-4" /> New Rule
          </Button>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Priority</TableHead>
                <TableHead>Name</TableHead>
                <TableHead>Applies to</TableHead>
                <TableHead>Does</TableHead>
                <TableHead>Named by</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {isLoading && <TableRow><TableCell colSpan={6} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!isLoading && rules.length === 0 && (
                <TableRow>
                  <TableCell colSpan={6} className="py-8 text-center text-muted-foreground">
                    <FileCode className="mx-auto mb-2 h-6 w-6" />
                    No header rules yet.
                  </TableCell>
                </TableRow>
              )}
              {rules.map((r) => (
                <TableRow key={r.id}>
                  <TableCell className="font-mono">{r.priority}</TableCell>
                  <TableCell className="font-medium">
                    {r.name}
                    {!r.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                  </TableCell>
                  <TableCell className="text-sm">
                    {r.direction} · {r.message_type}{r.methods.length > 0 && ` · ${r.methods.join(', ')}`}
                  </TableCell>
                  <TableCell className="text-sm">{r.actions.map(describe).join('; ')}</TableCell>
                  <TableCell className="text-sm">{r.trunks.join(', ') || '-'}</TableCell>
                  <TableCell className="text-right">
                    <Button variant="ghost" size="sm" aria-label={`Edit ${r.name}`} requires="PUT /system/header-rules/:id" onClick={() => { setError(null); setForm(fromRule(r)) }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button
                      requires="DELETE /system/header-rules/:id"
                      variant="ghost"
                      size="sm"
                      aria-label={`Delete ${r.name}`}
                      onClick={() => { if (window.confirm(`Delete the header rule ${r.name}?`)) remove.mutate(r.id) }}
                    >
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
        <DialogContent className="max-w-3xl">
          <DialogHeader>
            <DialogTitle>{form?.id ? 'Edit Header Rule' : 'New Header Rule'}</DialogTitle>
            <DialogDescription>
              Header names <code>$request-uri</code>, <code>$method</code> and <code>$status-code</code> name the
              Request-URI, the method and the status. Patterns are regular expressions; a rewrite's value may use
              <code className="mx-1">$1</code>.
            </DialogDescription>
          </DialogHeader>
          {req && form && (
            <div className="max-h-[65vh] space-y-4 overflow-y-auto pr-1">
              <div className="grid grid-cols-3 gap-4">
                <div className="col-span-2 space-y-2">
                  <Label htmlFor="hr-name">Name</Label>
                  <Input id="hr-name" value={req.name} onChange={(e) => update({ name: e.target.value })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="hr-priority">Priority</Label>
                  <Input
                    id="hr-priority"
                    type="number"
                    min={0}
                    max={10000}
                    value={req.priority ?? 100}
                    onChange={(e) => update({ priority: Number(e.target.value) })}
                  />
                </div>
              </div>
              <div className="grid grid-cols-3 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="hr-direction">Direction</Label>
                  <select id="hr-direction" className={select} value={req.direction ?? 'Both'} onChange={(e) => update({ direction: e.target.value as HeaderRuleRequest['direction'] })}>
                    {DIRECTIONS.map((d) => <option key={d} value={d}>{d}</option>)}
                  </select>
                </div>
                <div className="space-y-2">
                  <Label htmlFor="hr-type">Messages</Label>
                  <select id="hr-type" className={select} value={req.message_type ?? 'Any'} onChange={(e) => update({ message_type: e.target.value as HeaderRuleRequest['message_type'] })}>
                    {MESSAGE_TYPES.map((d) => <option key={d} value={d}>{d}</option>)}
                  </select>
                </div>
                <div className="space-y-2">
                  <Label htmlFor="hr-methods">Methods</Label>
                  <Input id="hr-methods" placeholder="all" value={form.methods} onChange={(e) => setForm({ ...form, methods: e.target.value })} />
                </div>
              </div>
              <div className="flex items-center gap-2">
                <Switch id="hr-enabled" checked={req.enabled ?? true} onCheckedChange={(v) => update({ enabled: v })} />
                <Label htmlFor="hr-enabled">Enabled</Label>
              </div>

              <div className="space-y-2">
                <div className="flex items-center justify-between">
                  <Label>Conditions (all must match)</Label>
                  <Button variant="outline" size="sm" onClick={() => update({ conditions: [...(req.conditions ?? []), { header_name: '', pattern: '', negate: false }] })}>
                    <Plus className="mr-1 h-3 w-3" /> Condition
                  </Button>
                </div>
                {(req.conditions ?? []).map((c, i) => (
                  <div key={i} className="grid grid-cols-12 items-center gap-2">
                    <Input className="col-span-4" aria-label={`Condition ${i + 1} header`} placeholder="Header" value={c.header_name} onChange={(e) => setCondition(i, { header_name: e.target.value })} />
                    <Input className="col-span-5 font-mono" aria-label={`Condition ${i + 1} pattern`} placeholder="Pattern" value={c.pattern} onChange={(e) => setCondition(i, { pattern: e.target.value })} />
                    <label className="col-span-2 flex items-center gap-1 text-sm">
                      <input type="checkbox" checked={c.negate ?? false} onChange={(e) => setCondition(i, { negate: e.target.checked })} /> not
                    </label>
                    <Button variant="ghost" size="sm" aria-label={`Remove condition ${i + 1}`} onClick={() => update({ conditions: (req.conditions ?? []).filter((_, j) => j !== i) })}>
                      <X className="h-4 w-4" />
                    </Button>
                  </div>
                ))}
              </div>

              <div className="space-y-2">
                <div className="flex items-center justify-between">
                  <Label>Actions (in order)</Label>
                  <Button variant="outline" size="sm" onClick={() => update({ actions: [...req.actions, { action_type: 'Add', header_name: '', value: '', pattern: null }] })}>
                    <Plus className="mr-1 h-3 w-3" /> Action
                  </Button>
                </div>
                {req.actions.map((a, i) => (
                  <div key={i} className="grid grid-cols-12 items-center gap-2">
                    <select className={`${select} col-span-2`} aria-label={`Action ${i + 1}`} value={a.action_type} onChange={(e) => setAction(i, { action_type: e.target.value as HmrAction['action_type'] })}>
                      {ACTIONS.map((t) => <option key={t} value={t}>{t}</option>)}
                    </select>
                    <Input className="col-span-3" aria-label={`Action ${i + 1} header`} placeholder="Header" value={a.header_name} onChange={(e) => setAction(i, { header_name: e.target.value })} />
                    <Input
                      className="col-span-3 font-mono"
                      aria-label={`Action ${i + 1} pattern`}
                      placeholder="Pattern"
                      disabled={a.action_type !== 'Modify'}
                      value={a.pattern ?? ''}
                      onChange={(e) => setAction(i, { pattern: e.target.value || null })}
                    />
                    <Input
                      className="col-span-3"
                      aria-label={`Action ${i + 1} value`}
                      placeholder="Value"
                      disabled={a.action_type === 'Remove'}
                      value={a.value ?? ''}
                      onChange={(e) => setAction(i, { value: e.target.value })}
                    />
                    <Button variant="ghost" size="sm" aria-label={`Remove action ${i + 1}`} onClick={() => update({ actions: req.actions.filter((_, j) => j !== i) })}>
                      <X className="h-4 w-4" />
                    </Button>
                  </div>
                ))}
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setForm(null)}>Cancel</Button>
            <Button
              onClick={() => form && save.mutate({
                ...form,
                req: {
                  ...form.req,
                  actions: form.req.actions.map((a) => ({
                    ...a,
                    value: a.action_type === 'Remove' ? null : a.value,
                    pattern: a.action_type === 'Modify' ? a.pattern : null,
                  })),
                },
              })}
              disabled={save.isPending}
            >
              Save
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
