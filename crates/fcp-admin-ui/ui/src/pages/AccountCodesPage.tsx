import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, KeyRound } from 'lucide-react'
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
import { accountCodes } from '@/api/endpoints'
import type {
  AccountCodePolicyRequest, AuthorizationCodeRequest, ClientMatterCode, ClientMatterCodeRequest, CodeRule,
} from '@/types'

// A tenant's account codes (docs/CONFIGURATION_IN_DATABASE.md C9c2): which
// dialed numbers ask for a forced authorization code and a client matter
// code, and the codes. An authorization code's digits are typed here and
// never shown again.

const list = (text: string) => text.split(',').map((s) => s.trim()).filter(Boolean)

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

export function AccountCodesPage() {
  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">Account Codes</h1>
        <p className="text-muted-foreground">
          A call to a number named here is answered and asked for its codes before it is placed: an authorization
          code first, then a client matter code. A wrong or missing code ends the call. Emergency calls are never
          asked. The matter code and the authorization code's name are kept on the call's record.
        </p>
      </div>
      <PolicyCard />
      <AuthorizationCodesCard />
      <MatterCodesCard />
    </div>
  )
}

type RuleForm = { enabled: boolean; patterns: string; digits: string }

const ruleForm = (r: CodeRule): RuleForm => ({
  enabled: r.enabled ?? false,
  patterns: (r.required_for ?? []).join(', '),
  digits: String(r.digits),
})

const ruleBody = (f: RuleForm): CodeRule => ({
  enabled: f.enabled,
  required_for: list(f.patterns),
  digits: Number(f.digits) || 0,
})

function PolicyCard() {
  const queryClient = useQueryClient()
  const { data: policy } = useQuery({ queryKey: ['account-codes-policy'], queryFn: accountCodes.policy })
  const [fac, setFac] = useState<RuleForm | null>(null)
  const [cmc, setCmc] = useState<RuleForm | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  useEffect(() => {
    if (policy) {
      setFac(ruleForm(policy.fac))
      setCmc(ruleForm(policy.cmc))
    }
  }, [policy])
  const save = useMutation({
    mutationFn: (req: AccountCodePolicyRequest) => accountCodes.setPolicy(req),
    onSuccess: () => {
      setError(null)
      setSaved(true)
      queryClient.invalidateQueries({ queryKey: ['account-codes-policy'] })
    },
    onError: (err) => { setSaved(false); setError(message(err, 'Failed to save')) },
  })
  if (!fac || !cmc) return null
  const rule = (
    id: string, title: string, help: string, form: RuleForm, set: (f: RuleForm) => void,
  ) => (
    <div className="space-y-3 rounded-md border p-4">
      <div className="flex items-center justify-between">
        <div>
          <div className="font-medium">{title}</div>
          <div className="text-sm text-muted-foreground">{help}</div>
        </div>
        <Switch
          aria-label={`Ask for ${title.toLowerCase()}`}
          checked={form.enabled}
          onCheckedChange={(v) => { setSaved(false); set({ ...form, enabled: v }) }}
        />
      </div>
      <div className="grid grid-cols-3 gap-4">
        <div className="col-span-2 space-y-2">
          <Label htmlFor={`${id}-patterns`}>Numbers that ask (comma-separated)</Label>
          <Input
            id={`${id}-patterns`}
            placeholder="011*, _1NXXNXXXXXX"
            value={form.patterns}
            onChange={(e) => { setSaved(false); set({ ...form, patterns: e.target.value }) }}
          />
        </div>
        <div className="space-y-2">
          <Label htmlFor={`${id}-digits`}>Digits</Label>
          <Input
            id={`${id}-digits`}
            type="number"
            min={1}
            max={16}
            value={form.digits}
            onChange={(e) => { setSaved(false); set({ ...form, digits: e.target.value }) }}
          />
        </div>
      </div>
    </div>
  )
  return (
    <Card>
      <CardHeader>
        <CardTitle>When codes are asked for</CardTitle>
        <CardDescription>
          A pattern is a number exactly, a prefix ending in <code>*</code>, or <code>_</code> followed by digits,
          <code className="mx-1">X</code>(any digit) and <code>N</code> (2–9).
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {rule('fac', 'Authorization codes', 'With no codes listed below, every call that asks for one is refused.', fac, setFac)}
        {rule('cmc', 'Client matter codes', 'With no codes listed below, any code of the right length is taken.', cmc, setCmc)}
        {error && <p className="text-sm text-destructive">{error}</p>}
        <div className="flex items-center gap-3">
          <Button requires="PUT /account-codes/policy" onClick={() => save.mutate({ fac: ruleBody(fac), cmc: ruleBody(cmc) })} disabled={save.isPending}>
            Save
          </Button>
          {saved && <span className="text-sm text-muted-foreground">Saved; it applies to the next call.</span>}
        </div>
      </CardContent>
    </Card>
  )
}

function AuthorizationCodesCard() {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<{ id: string | null; req: AuthorizationCodeRequest } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: codes = [], isLoading } = useQuery({
    queryKey: ['authorization-codes'],
    queryFn: accountCodes.authorization.list,
  })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['authorization-codes'] })
  const save = useMutation({
    mutationFn: (e: { id: string | null; req: AuthorizationCodeRequest }) =>
      e.id ? accountCodes.authorization.update(e.id, e.req) : accountCodes.authorization.create(e.req),
    onSuccess: () => { setEditing(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: accountCodes.authorization.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const req = editing?.req
  const update = (patch: Partial<AuthorizationCodeRequest>) =>
    setEditing((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))

  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between">
        <div>
          <CardTitle>Authorization codes</CardTitle>
          <CardDescription>
            Credentials: kept sealed and never shown. Wrong codes count against the caller as wrong PINs do.
          </CardDescription>
        </div>
        <Button requires="POST /account-codes/authorization-codes" onClick={() => { setError(null); setEditing({ id: null, req: { name: '', code: '', enabled: true } }) }}>
          <Plus className="mr-2 h-4 w-4" /> New Code
        </Button>
      </CardHeader>
      <CardContent className="p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Digits</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {isLoading && <TableRow><TableCell colSpan={3} className="text-muted-foreground">Loading…</TableCell></TableRow>}
            {!isLoading && codes.length === 0 && (
              <TableRow>
                <TableCell colSpan={3} className="py-8 text-center text-muted-foreground">
                  <KeyRound className="mx-auto mb-2 h-6 w-6" />
                  No authorization codes yet.
                </TableCell>
              </TableRow>
            )}
            {codes.map((c) => (
              <TableRow key={c.id}>
                <TableCell className="font-medium">
                  {c.name}
                  {!c.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                </TableCell>
                <TableCell className="font-mono text-muted-foreground">••••</TableCell>
                <TableCell className="text-right">
                  <Button
                    requires="PUT /account-codes/authorization-codes/:id"
                    variant="ghost"
                    size="sm"
                    aria-label={`Edit ${c.name}`}
                    onClick={() => { setError(null); setEditing({ id: c.id, req: { name: c.name, code: null, enabled: c.enabled } }) }}
                  >
                    <Pencil className="h-4 w-4" />
                  </Button>
                  <Button
                    requires="DELETE /account-codes/authorization-codes/:id"
                    variant="ghost"
                    size="sm"
                    aria-label={`Delete ${c.name}`}
                    onClick={() => { if (window.confirm(`Delete the authorization code ${c.name}?`)) remove.mutate(c.id) }}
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
            <DialogTitle>{editing?.id ? 'Edit Authorization Code' : 'New Authorization Code'}</DialogTitle>
            <DialogDescription>
              {editing?.id ? 'Leave the code empty to keep the one it has.' : 'The code is shown only as you type it.'}
            </DialogDescription>
          </DialogHeader>
          {req && editing && (
            <div className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="fac-name">Name</Label>
                <Input id="fac-name" value={req.name} onChange={(e) => update({ name: e.target.value })} />
              </div>
              <div className="space-y-2">
                <Label htmlFor="fac-code">Code</Label>
                <Input
                  id="fac-code"
                  type="password"
                  inputMode="numeric"
                  autoComplete="off"
                  value={req.code ?? ''}
                  onChange={(e) => update({ code: e.target.value || null })}
                />
              </div>
              <div className="flex items-center gap-2">
                <Switch id="fac-enabled" checked={req.enabled ?? true} onCheckedChange={(v) => update({ enabled: v })} />
                <Label htmlFor="fac-enabled">Enabled</Label>
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setEditing(null)}>Cancel</Button>
            <Button onClick={() => editing && save.mutate(editing)} disabled={save.isPending}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}

function MatterCodesCard() {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<{ id: string | null; req: ClientMatterCodeRequest } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: codes = [], isLoading } = useQuery({ queryKey: ['matter-codes'], queryFn: accountCodes.matter.list })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['matter-codes'] })
  const save = useMutation({
    mutationFn: (e: { id: string | null; req: ClientMatterCodeRequest }) =>
      e.id ? accountCodes.matter.update(e.id, e.req) : accountCodes.matter.create(e.req),
    onSuccess: () => { setEditing(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: accountCodes.matter.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const req = editing?.req
  const open = (c: ClientMatterCode | null) => {
    setError(null)
    setEditing(c ? { id: c.id, req: { code: c.code, description: c.description ?? null } } : { id: null, req: { code: '', description: null } })
  }

  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between">
        <div>
          <CardTitle>Client matter codes</CardTitle>
          <CardDescription>The clients or matters a call can be billed to.</CardDescription>
        </div>
        <Button requires="POST /account-codes/matter-codes" onClick={() => open(null)}>
          <Plus className="mr-2 h-4 w-4" /> New Matter Code
        </Button>
      </CardHeader>
      <CardContent className="p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Code</TableHead>
              <TableHead>Description</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {isLoading && <TableRow><TableCell colSpan={3} className="text-muted-foreground">Loading…</TableCell></TableRow>}
            {!isLoading && codes.length === 0 && (
              <TableRow>
                <TableCell colSpan={3} className="py-8 text-center text-muted-foreground">No matter codes yet.</TableCell>
              </TableRow>
            )}
            {codes.map((c) => (
              <TableRow key={c.id}>
                <TableCell className="font-mono">{c.code}</TableCell>
                <TableCell className="text-sm">{c.description ?? '-'}</TableCell>
                <TableCell className="text-right">
                  <Button requires="PUT /account-codes/matter-codes/:id" variant="ghost" size="sm" aria-label={`Edit ${c.code}`} onClick={() => open(c)}>
                    <Pencil className="h-4 w-4" />
                  </Button>
                  <Button
                    requires="DELETE /account-codes/matter-codes/:id"
                    variant="ghost"
                    size="sm"
                    aria-label={`Delete ${c.code}`}
                    onClick={() => { if (window.confirm(`Delete the matter code ${c.code}?`)) remove.mutate(c.id) }}
                  >
                    <Trash2 className="h-4 w-4" />
                  </Button>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>

      <Dialog open={!!editing} onOpenChange={(o) => !o && setEditing(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{editing?.id ? 'Edit Matter Code' : 'New Matter Code'}</DialogTitle>
            <DialogDescription>Digits, unique in the tenant.</DialogDescription>
          </DialogHeader>
          {req && editing && (
            <div className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="cmc-code">Code</Label>
                <Input
                  id="cmc-code"
                  inputMode="numeric"
                  value={req.code}
                  onChange={(e) => setEditing({ ...editing, req: { ...req, code: e.target.value } })}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="cmc-description">Description</Label>
                <Input
                  id="cmc-description"
                  value={req.description ?? ''}
                  onChange={(e) => setEditing({ ...editing, req: { ...req, description: e.target.value || null } })}
                />
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setEditing(null)}>Cancel</Button>
            <Button onClick={() => editing && save.mutate(editing)} disabled={save.isPending}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}
