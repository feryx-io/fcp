import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, Disc } from 'lucide-react'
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
import { siprec } from '@/api/endpoints'
import type { SiprecServer, SiprecServerRequest, SiprecRule, SiprecRuleRequest } from '@/types'

// The platform's SIPREC recording servers and selective recording rules
// (docs/CONFIGURATION_IN_DATABASE.md C9d3): what an SBC's [core.siprec]
// servers and rules held. Each SBC's own `policy` says which calls it
// records: every call, or those a rule here matches.

const select = 'flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm'

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

type ServerForm = { id: string | null; req: SiprecServerRequest }
type RuleForm = { id: string | null; req: SiprecRuleRequest; trunks: string }

const emptyServer = (): ServerForm => ({ id: null, req: { name: '', uri: 'sip:', enabled: true, priority: 1, required: false, srtp: 'auto' } })
const emptyRule = (): RuleForm => ({
  id: null,
  trunks: '',
  req: { name: '', enabled: true, caller_pattern: null, callee_pattern: null, trunk_names: null, direction: null },
})

const describeRule = (r: SiprecRule) => {
  const parts: string[] = []
  if (r.direction) parts.push(r.direction)
  if (r.caller_pattern) parts.push(`from ${r.caller_pattern}`)
  if (r.callee_pattern) parts.push(`to ${r.callee_pattern}`)
  if (r.trunk_names && r.trunk_names.length > 0) parts.push(`trunks ${r.trunk_names.join(', ')}`)
  return parts.join(' · ') || 'every call'
}

export function SiprecPage() {
  const queryClient = useQueryClient()
  const [serverForm, setServerForm] = useState<ServerForm | null>(null)
  const [ruleForm, setRuleForm] = useState<RuleForm | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: servers = [], isLoading: loadingServers } = useQuery({ queryKey: ['siprec-servers'], queryFn: siprec.servers.list })
  const { data: rules = [], isLoading: loadingRules } = useQuery({ queryKey: ['siprec-rules'], queryFn: siprec.rules.list })
  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['siprec-servers'] })
    queryClient.invalidateQueries({ queryKey: ['siprec-rules'] })
  }
  const done = () => { setServerForm(null); setRuleForm(null); setError(null); refresh() }
  const saveServer = useMutation({
    mutationFn: (f: ServerForm) => (f.id ? siprec.servers.update(f.id, f.req) : siprec.servers.create(f.req)),
    onSuccess: done,
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const saveRule = useMutation({
    mutationFn: (f: RuleForm) => {
      const names = f.trunks.split(',').map((t) => t.trim()).filter(Boolean)
      const req = { ...f.req, trunk_names: names.length > 0 ? names : null }
      return f.id ? siprec.rules.update(f.id, req) : siprec.rules.create(req)
    },
    onSuccess: done,
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const removeServer = useMutation({
    mutationFn: siprec.servers.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const removeRule = useMutation({
    mutationFn: siprec.rules.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const server = serverForm?.req
  const rule = ruleForm?.req
  const updateServer = (patch: Partial<SiprecServerRequest>) =>
    setServerForm((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))
  const updateRule = (patch: Partial<SiprecRuleRequest>) =>
    setRuleForm((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">SIPREC</h1>
        <p className="text-muted-foreground">
          Where the SBCs send the calls they record (RFC 7866), and which calls those are. Each SBC's{' '}
          <code>core.siprec.policy</code> setting says whether it records none, every call, or the calls a rule here
          matches; a change here reaches every SBC within 15 seconds.
        </p>
      </div>

      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Recording servers</CardTitle>
            <CardDescription>A call is sent to the enabled server of the lowest priority; if it does not take the call, the next. A server that does not answer is tried last until it does.</CardDescription>
          </div>
          <Button requires="POST /system/siprec/servers" onClick={() => { setError(null); setServerForm(emptyServer()) }}>
            <Plus className="mr-2 h-4 w-4" /> New Server
          </Button>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Priority</TableHead>
                <TableHead>Name</TableHead>
                <TableHead>URI</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {loadingServers && <TableRow><TableCell colSpan={4} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!loadingServers && servers.length === 0 && (
                <TableRow>
                  <TableCell colSpan={4} className="py-8 text-center text-muted-foreground">
                    <Disc className="mx-auto mb-2 h-6 w-6" />
                    No recording servers yet.
                  </TableCell>
                </TableRow>
              )}
              {servers.map((s: SiprecServer) => (
                <TableRow key={s.id}>
                  <TableCell className="font-mono">{s.priority}</TableCell>
                  <TableCell className="font-medium">
                    {s.name}
                    {!s.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                    {s.required && <Badge variant="secondary" className="ml-2">required</Badge>}
                    {s.srtp === 'required' && <Badge variant="secondary" className="ml-2">SRTP only</Badge>}
                  </TableCell>
                  <TableCell className="font-mono text-sm">{s.uri}</TableCell>
                  <TableCell className="text-right">
                    <Button requires="PUT /system/siprec/servers/:id" variant="ghost" size="sm" aria-label={`Edit server ${s.name}`}
                      onClick={() => { setError(null); setServerForm({ id: s.id, req: { name: s.name, uri: s.uri, enabled: s.enabled, priority: s.priority, required: s.required, srtp: s.srtp } }) }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires="DELETE /system/siprec/servers/:id" variant="ghost" size="sm" aria-label={`Delete server ${s.name}`}
                      onClick={() => { if (window.confirm(`Delete the recording server ${s.name}?`)) removeServer.mutate(s.id) }}>
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Selective recording rules</CardTitle>
            <CardDescription>
              Under a <code>Selective</code> policy a call is recorded when an enabled rule matches it: every filter a
              rule sets must match.
            </CardDescription>
          </div>
          <Button requires="POST /system/siprec/rules" onClick={() => { setError(null); setRuleForm(emptyRule()) }}>
            <Plus className="mr-2 h-4 w-4" /> New Rule
          </Button>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Name</TableHead>
                <TableHead>Matches</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {loadingRules && <TableRow><TableCell colSpan={3} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!loadingRules && rules.length === 0 && (
                <TableRow>
                  <TableCell colSpan={3} className="py-8 text-center text-muted-foreground">No recording rules yet.</TableCell>
                </TableRow>
              )}
              {rules.map((r: SiprecRule) => (
                <TableRow key={r.id}>
                  <TableCell className="font-medium">
                    {r.name}
                    {!r.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                  </TableCell>
                  <TableCell className="text-sm">{describeRule(r)}</TableCell>
                  <TableCell className="text-right">
                    <Button requires="PUT /system/siprec/rules/:id" variant="ghost" size="sm" aria-label={`Edit rule ${r.name}`}
                      onClick={() => {
                        setError(null)
                        setRuleForm({
                          id: r.id,
                          trunks: (r.trunk_names ?? []).join(', '),
                          req: {
                            name: r.name, enabled: r.enabled, caller_pattern: r.caller_pattern ?? null,
                            callee_pattern: r.callee_pattern ?? null, trunk_names: r.trunk_names ?? null,
                            direction: r.direction ?? null,
                          },
                        })
                      }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires="DELETE /system/siprec/rules/:id" variant="ghost" size="sm" aria-label={`Delete rule ${r.name}`}
                      onClick={() => { if (window.confirm(`Delete the recording rule ${r.name}?`)) removeRule.mutate(r.id) }}>
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>

      <Dialog open={!!serverForm} onOpenChange={(open) => !open && setServerForm(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{serverForm?.id ? 'Edit Recording Server' : 'New Recording Server'}</DialogTitle>
            <DialogDescription>A SIP or SIPS URI the SBC sends its SIPREC INVITEs to.</DialogDescription>
          </DialogHeader>
          {server && (
            <div className="space-y-4">
              <div className="grid grid-cols-3 gap-4">
                <div className="col-span-2 space-y-2">
                  <Label htmlFor="srs-name">Name</Label>
                  <Input id="srs-name" value={server.name} onChange={(e) => updateServer({ name: e.target.value })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="srs-priority">Priority</Label>
                  <Input id="srs-priority" type="number" min={0} value={server.priority ?? 1}
                    onChange={(e) => updateServer({ priority: Number(e.target.value) })} />
                </div>
              </div>
              <div className="space-y-2">
                <Label htmlFor="srs-uri">URI</Label>
                <Input id="srs-uri" className="font-mono" value={server.uri} onChange={(e) => updateServer({ uri: e.target.value })} />
              </div>
              <div className="flex items-center gap-2">
                <Switch id="srs-enabled" checked={server.enabled ?? true} onCheckedChange={(v) => updateServer({ enabled: v })} />
                <Label htmlFor="srs-enabled">Enabled</Label>
              </div>
              <div className="space-y-1">
                <div className="flex items-center gap-2">
                  <Switch id="srs-required" checked={server.required ?? false} onCheckedChange={(v) => updateServer({ required: v })} />
                  <Label htmlFor="srs-required">Required</Label>
                </div>
                <p className="text-sm text-muted-foreground">
                  A call recorded to SIPREC ends when no server takes it, or when the server recording it leaves and no other
                  takes it. Off: the call goes on unrecorded.
                </p>
              </div>
              <div className="space-y-1">
                <div className="flex items-center gap-2">
                  <Switch id="srs-srtp" checked={server.srtp === 'required'}
                    onCheckedChange={(v) => updateServer({ srtp: v ? 'required' : 'auto' })} />
                  <Label htmlFor="srs-srtp">SRTP only</Label>
                </div>
                <p className="text-sm text-muted-foreground">
                  To a server reached over TLS (<span className="font-mono">sips:</span> or{' '}
                  <span className="font-mono">;transport=tls</span>) the call is sent as SRTP; otherwise as plain RTP. On: never
                  plain, and the URI must be reached over TLS.
                </p>
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setServerForm(null)}>Cancel</Button>
            <Button onClick={() => serverForm && saveServer.mutate(serverForm)} disabled={saveServer.isPending}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={!!ruleForm} onOpenChange={(open) => !open && setRuleForm(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{ruleForm?.id ? 'Edit Recording Rule' : 'New Recording Rule'}</DialogTitle>
            <DialogDescription>Leave a filter empty to match every call. Patterns are regular expressions.</DialogDescription>
          </DialogHeader>
          {rule && ruleForm && (
            <div className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="srr-name">Name</Label>
                <Input id="srr-name" value={rule.name} onChange={(e) => updateRule({ name: e.target.value })} />
              </div>
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="srr-caller">Caller pattern</Label>
                  <Input id="srr-caller" className="font-mono" value={rule.caller_pattern ?? ''}
                    onChange={(e) => updateRule({ caller_pattern: e.target.value || null })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="srr-callee">Callee pattern</Label>
                  <Input id="srr-callee" className="font-mono" value={rule.callee_pattern ?? ''}
                    onChange={(e) => updateRule({ callee_pattern: e.target.value || null })} />
                </div>
              </div>
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="srr-trunks">Trunks</Label>
                  <Input id="srr-trunks" placeholder="any" value={ruleForm.trunks}
                    onChange={(e) => setRuleForm({ ...ruleForm, trunks: e.target.value })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="srr-direction">Direction</Label>
                  <select id="srr-direction" className={select} value={rule.direction ?? ''}
                    onChange={(e) => updateRule({ direction: (e.target.value || null) as SiprecRuleRequest['direction'] })}>
                    <option value="">Either</option>
                    <option value="inbound">Inbound</option>
                    <option value="outbound">Outbound</option>
                  </select>
                </div>
              </div>
              <div className="flex items-center gap-2">
                <Switch id="srr-enabled" checked={rule.enabled ?? true} onCheckedChange={(v) => updateRule({ enabled: v })} />
                <Label htmlFor="srr-enabled">Enabled</Label>
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setRuleForm(null)}>Cancel</Button>
            <Button onClick={() => ruleForm && saveRule.mutate(ruleForm)} disabled={saveRule.isPending}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
