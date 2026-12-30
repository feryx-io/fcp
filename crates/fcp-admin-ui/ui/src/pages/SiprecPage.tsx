import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, Disc, Activity } from 'lucide-react'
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
import { TenantScope } from '@/components/TenantSelector'
import { siprec, tenantSiprec } from '@/api/endpoints'
import type {
  SiprecServer, SiprecServerRequest, SiprecRule, SiprecRuleRequest, SiprecProbe, SiprecSession,
} from '@/types'

// The platform's SIPREC recording servers and selective recording rules
// (docs/CONFIGURATION_IN_DATABASE.md C9d3): what an SBC's [core.siprec]
// servers and rules held. Each SBC's own `policy` says which calls it
// records: every call, or those a rule here matches. With `tenant`, a
// tenant's own servers (docs/SIPREC.md §2.3), tried before the platform's
// offered ones. Both show each server's state from the nodes' OPTIONS,
// a test, and the calls' recent sessions (§4.5).

const select = 'flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm'

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

type ServerForm = { id: string | null; req: SiprecServerRequest }
type RuleForm = { id: string | null; req: SiprecRuleRequest; trunks: string }

const emptyServer = (): ServerForm => ({
  id: null,
  req: { name: '', uri: 'sip:', enabled: true, priority: 1, required: false, srtp: 'auto', offered: false, username: null, password: null },
})

const when = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleString() : '—')

/** One word for a server from its nodes' probes: up, down, mixed, or not checked. */
function serverState(probes: SiprecProbe[]): { label: string; variant: 'default' | 'secondary' | 'destructive' | 'outline' } {
  const fresh = probes.filter((p) => !p.stale)
  if (fresh.length === 0) return { label: 'not checked', variant: 'outline' }
  const up = fresh.filter((p) => p.up).length
  if (up === fresh.length) return { label: 'up', variant: 'default' }
  if (up === 0) return { label: 'down', variant: 'destructive' }
  return { label: `up on ${up} of ${fresh.length}`, variant: 'secondary' }
}

function probeLine(p: SiprecProbe) {
  const what = p.up ? `answered ${p.status ?? ''}${p.latency_ms != null ? ` in ${p.latency_ms} ms` : ''}` : `down: ${p.error ?? 'no answer'}`
  return `${p.node_id}: ${what} (${when(p.checked_at)}${p.stale ? ', stale' : ''})`
}

const outcomeVariant = (o: string): 'default' | 'secondary' | 'destructive' | 'outline' =>
  o === 'recording' ? 'default' : o === 'failed' ? 'destructive' : o === 'server_ended' ? 'secondary' : 'outline'
const outcomeLabel: Record<string, string> = {
  recording: 'recording', ended: 'ended', server_ended: 'ended by server', failed: 'refused',
}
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

export function SiprecPage({ tenant = false }: { tenant?: boolean } = {}) {
  const page = <SiprecServers tenant={tenant} />
  return tenant ? <TenantScope what="recording servers">{page}</TenantScope> : page
}

function SiprecServers({ tenant }: { tenant: boolean }) {
  const queryClient = useQueryClient()
  const api = tenant ? tenantSiprec : siprec
  // What the Button gates check, by scope.
  const routes = tenant ? '/siprec/servers' : '/system/siprec/servers'
  const serversKey = tenant ? 'tenant-siprec-servers' : 'siprec-servers'
  const sessionsKey = tenant ? 'tenant-siprec-sessions' : 'siprec-sessions'
  const [serverForm, setServerForm] = useState<ServerForm | null>(null)
  const [ruleForm, setRuleForm] = useState<RuleForm | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [tested, setTested] = useState<Record<string, string>>({})
  const [outcome, setOutcome] = useState('')
  const { data: servers = [], isLoading: loadingServers } = useQuery({
    queryKey: [serversKey], queryFn: api.servers.list, refetchInterval: 30_000,
  })
  const { data: rules = [], isLoading: loadingRules } = useQuery({
    queryKey: ['siprec-rules'], queryFn: siprec.rules.list, enabled: !tenant,
  })
  const { data: sessions = [], isLoading: loadingSessions } = useQuery({
    queryKey: [sessionsKey, outcome],
    queryFn: () => api.sessions.list({ limit: 50, outcome: outcome || undefined }),
    refetchInterval: 15_000,
  })
  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: [serversKey] })
    queryClient.invalidateQueries({ queryKey: ['siprec-rules'] })
  }
  const test = useMutation({
    mutationFn: (s: SiprecServer) => api.servers.test(s.id),
    onSuccess: (probe, s) => {
      setTested((prev) => ({ ...prev, [s.id]: probeLine(probe) }))
      queryClient.invalidateQueries({ queryKey: [serversKey] })
    },
    onError: (err, s) => setTested((prev) => ({ ...prev, [s.id]: message(err, 'The test failed') })),
  })
  const done = () => { setServerForm(null); setRuleForm(null); setError(null); refresh() }
  const saveServer = useMutation({
    mutationFn: (f: ServerForm) => {
      // A tenant's server is never offered; an empty password field keeps
      // the stored one (null), unless the account is removed.
      const req: SiprecServerRequest = {
        ...f.req,
        offered: tenant ? false : f.req.offered,
        username: f.req.username?.trim() || null,
        password: f.req.username?.trim() ? (f.req.password || null) : null,
      }
      return f.id ? api.servers.update(f.id, req) : api.servers.create(req)
    },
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
    mutationFn: api.servers.delete,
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
        <h1 className="text-2xl font-bold">{tenant ? 'Recording Servers' : 'SIPREC'}</h1>
        {tenant ? (
          <p className="text-muted-foreground">
            Your own recording servers (SIPREC, RFC 7866). A call whose recording goes to SIPREC is sent to these first,
            by priority, then to any the platform offers. Which recordings go to SIPREC is set under Compliance.
          </p>
        ) : (
          <p className="text-muted-foreground">
            Where the SBCs send the calls they record (RFC 7866), and which calls those are. Each SBC's{' '}
            <code>core.siprec.policy</code> setting says whether it records none, every call, or the calls a rule here
            matches; a change here reaches every SBC within 15 seconds. A server marked offered is also used for
            tenants' recordings, after their own servers.
          </p>
        )}
      </div>

      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Recording servers</CardTitle>
            <CardDescription>A call is sent to the enabled server of the lowest priority; if it does not take the call, the next. A server that does not answer is tried last until it does.</CardDescription>
          </div>
          <Button requires={`POST ${routes}`} onClick={() => { setError(null); setServerForm(emptyServer()) }}>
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
                <TableHead>State</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {loadingServers && <TableRow><TableCell colSpan={5} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!loadingServers && servers.length === 0 && (
                <TableRow>
                  <TableCell colSpan={5} className="py-8 text-center text-muted-foreground">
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
                    {s.offered && <Badge variant="secondary" className="ml-2">offered</Badge>}
                    {s.username && <Badge variant="outline" className="ml-2">account {s.username}</Badge>}
                  </TableCell>
                  <TableCell className="font-mono text-sm">{s.uri}</TableCell>
                  <TableCell className="text-sm">
                    <Badge variant={serverState(s.probes).variant} title={s.probes.map(probeLine).join('\n') || 'No node has probed it yet'}
                      data-testid={`srs-state-${s.name}`}>
                      {serverState(s.probes).label}
                    </Badge>
                    {tested[s.id] && <p className="mt-1 text-xs text-muted-foreground" data-testid={`srs-tested-${s.name}`}>{tested[s.id]}</p>}
                  </TableCell>
                  <TableCell className="whitespace-nowrap text-right">
                    <Button requires={`POST ${routes}/:id/test`} variant="ghost" size="sm" aria-label={`Test server ${s.name}`}
                      disabled={test.isPending && test.variables?.id === s.id}
                      onClick={() => test.mutate(s)}>
                      <Activity className="h-4 w-4" />
                    </Button>
                    <Button requires={`PUT ${routes}/:id`} variant="ghost" size="sm" aria-label={`Edit server ${s.name}`}
                      onClick={() => {
                        setError(null)
                        setServerForm({
                          id: s.id,
                          req: {
                            name: s.name, uri: s.uri, enabled: s.enabled, priority: s.priority, required: s.required,
                            srtp: s.srtp, offered: s.offered, username: s.username ?? null, password: null,
                          },
                        })
                      }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires={`DELETE ${routes}/:id`} variant="ghost" size="sm" aria-label={`Delete server ${s.name}`}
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
        <CardHeader className="flex flex-row items-start justify-between gap-4">
          <div>
            <CardTitle>Recent sessions</CardTitle>
            <CardDescription>
              Each server tried for a call: the one recording it, those that refused, and how each session ended.
            </CardDescription>
          </div>
          <select aria-label="Outcome" className={`${select} w-48`} value={outcome} onChange={(e) => setOutcome(e.target.value)}>
            <option value="">Every outcome</option>
            <option value="recording">Recording</option>
            <option value="ended">Ended</option>
            <option value="server_ended">Ended by server</option>
            <option value="failed">Refused</option>
          </select>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Started</TableHead>
                <TableHead>Call</TableHead>
                <TableHead>Server</TableHead>
                <TableHead>Outcome</TableHead>
                <TableHead className="text-right">Packets</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {loadingSessions && <TableRow><TableCell colSpan={5} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!loadingSessions && sessions.length === 0 && (
                <TableRow>
                  <TableCell colSpan={5} className="py-8 text-center text-muted-foreground">No sessions yet.</TableCell>
                </TableRow>
              )}
              {sessions.map((r: SiprecSession) => (
                <TableRow key={r.id} data-testid={`srs-session-${r.id}`}>
                  <TableCell className="whitespace-nowrap text-sm">{when(r.started_at)}</TableCell>
                  <TableCell className="font-mono text-xs">
                    {r.call_id}
                    {r.site_id && <p className="mt-1 font-sans text-muted-foreground">at site {r.site_id}</p>}
                  </TableCell>
                  <TableCell className="text-sm">{r.server_name}</TableCell>
                  <TableCell className="text-sm">
                    <Badge variant={outcomeVariant(r.outcome)}>{outcomeLabel[r.outcome] ?? r.outcome}</Badge>
                    {r.reason && <p className="mt-1 text-xs text-muted-foreground">{r.reason}</p>}
                  </TableCell>
                  <TableCell className="text-right font-mono text-sm">{r.ended_at ? r.packets : '—'}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>

      {!tenant && (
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
      )}

      <Dialog open={!!serverForm} onOpenChange={(open) => !open && setServerForm(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{serverForm?.id ? 'Edit Recording Server' : 'New Recording Server'}</DialogTitle>
            <DialogDescription>A SIP or SIPS URI the SIPREC INVITEs are sent to.</DialogDescription>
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
              {!tenant && (
                <div className="space-y-1">
                  <div className="flex items-center gap-2">
                    <Switch id="srs-offered" checked={server.offered ?? false} onCheckedChange={(v) => updateServer({ offered: v })} />
                    <Label htmlFor="srs-offered">Offered to tenants</Label>
                  </div>
                  <p className="text-sm text-muted-foreground">
                    Tenants' calls whose recordings go to SIPREC may be sent here, after the tenant's own servers.
                  </p>
                </div>
              )}
              <div className="grid grid-cols-2 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="srs-username">Account username</Label>
                  <Input id="srs-username" autoComplete="off" placeholder="none" value={server.username ?? ''}
                    onChange={(e) => updateServer({ username: e.target.value || null })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="srs-password">Password</Label>
                  <Input id="srs-password" type="password" autoComplete="new-password" disabled={!server.username}
                    placeholder={serverForm?.id && servers.find((x) => x.id === serverForm.id)?.has_password ? 'kept: type to replace' : ''}
                    value={server.password ?? ''} onChange={(e) => updateServer({ password: e.target.value || null })} />
                </div>
              </div>
              <p className="text-sm text-muted-foreground">
                The digest account answered when the server challenges the INVITE. The password is kept sealed and never
                shown again.
              </p>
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
