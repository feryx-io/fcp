// Cloud PSTN providers (docs/CLOUD_PSTN_PROVIDERS.md, P5): Twilio and Telnyx
// accounts, the platform's and a tenant's own. Each account is checked with
// its provider, connected (both halves made at once), repaired when it
// drifts, and the numbers it holds imported. A platform administrator
// offers the platform's accounts to tenants.
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Cable, Hash, Pencil, Plus, RefreshCw, ShieldCheck, Trash2, Unplug, Users, Wrench } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { pstn, tenants, type PstnScope } from '@/api/endpoints'
import type { PstnAccount, PstnAccountInput, PstnHeldNumber, PstnProviderKind } from '@/types'
import { useIsPlatformAdmin } from '@/components/TenantSelector'
import { useTenantStore } from '@/stores/tenant'

export const providerLabel = (p: PstnProviderKind) => (p === 'twilio' ? 'Twilio' : 'Telnyx')

const statusBadge = (a: PstnAccount) => {
  switch (a.status) {
    case 'ok': return <Badge variant="success">Working</Badge>
    case 'failing': return <Badge variant="destructive" title={a.status_reason ?? undefined}>Failing</Badge>
    default: return <Badge variant="outline">Not checked</Badge>
  }
}

export function ProvidersPage() {
  const isPlatformAdmin = useIsPlatformAdmin()
  const { selectedTenantId } = useTenantStore()
  const tenantScoped = !isPlatformAdmin || selectedTenantId !== null
  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-3xl font-bold tracking-tight">Providers</h1>
        <p className="text-muted-foreground">
          Twilio and Telnyx accounts: connected to FCP in one step, their numbers bought and imported here.
        </p>
      </div>
      {isPlatformAdmin && <AccountsCard scope="system" />}
      {tenantScoped ? (
        <AccountsCard scope="tenant" />
      ) : (
        <Card>
          <CardHeader>
            <CardTitle>A tenant's accounts</CardTitle>
            <CardDescription>Pick a tenant in the top bar to see its own accounts.</CardDescription>
          </CardHeader>
        </Card>
      )}
    </div>
  )
}

/** The route template a button needs, in the platform's or the tenant's
 * account routes (`route_permissions.rs`). */
const pstnRoute = (scope: PstnScope, method: string, rest = '') =>
  `${method} ${scope === 'system' ? '/system' : ''}/pstn/accounts${rest}`

function AccountsCard({ scope }: { scope: PstnScope }) {
  const queryClient = useQueryClient()
  const { selectedTenantId } = useTenantStore()
  const key = ['pstn', scope, scope === 'tenant' ? selectedTenantId : null]
  const accounts = useQuery({ queryKey: key, queryFn: () => pstn.accounts(scope) })
  const [editing, setEditing] = useState<PstnAccount | 'new' | null>(null)
  const [offering, setOffering] = useState<PstnAccount | null>(null)
  const [holding, setHolding] = useState<PstnAccount | null>(null)
  const [said, setSaid] = useState<{ ok: boolean; text: string } | null>(null)
  const changed = () => queryClient.invalidateQueries({ queryKey: ['pstn'] })
  const report = (ok: boolean, text: string) => setSaid({ ok, text })

  const check = useMutation({
    mutationFn: (a: PstnAccount) => pstn.check(scope, a.id),
    onSuccess: (r) => {
      changed()
      const drift = r.connection?.drift ?? []
      report(
        r.account.status === 'ok',
        r.account.status === 'ok'
          ? `${r.account.name} works${r.info?.name ? ` (${r.info.name})` : ''}${drift.length ? `; its connection has drifted: ${drift.join('; ')}` : '.'}`
          : `${r.account.name} is failing: ${r.account.status_reason ?? 'the provider refused it'}`,
      )
    },
    onError: (e: Error) => report(false, e.message),
  })
  const remove = useMutation({
    mutationFn: (a: PstnAccount) => pstn.remove(scope, a.id),
    onSuccess: changed,
    onError: (e: Error) => report(false, e.message),
  })

  const own = (accounts.data ?? []).filter((a) => scope === 'system' || a.tenant_id != null)
  const offered = scope === 'tenant' ? (accounts.data ?? []).filter((a) => a.tenant_id == null) : []
  const title = scope === 'system' ? 'Platform accounts' : 'Your accounts'

  return (
    <Card>
      <CardHeader className="flex flex-row items-center justify-between space-y-0">
        <div>
          <CardTitle>{title}</CardTitle>
          <CardDescription>
            {scope === 'system'
              ? 'The platform’s own accounts, offered to the tenants you choose.'
              : 'Accounts of your own. Credentials are checked with the provider and never shown again.'}
          </CardDescription>
        </div>
        <Button requires={pstnRoute(scope, 'POST')} variant="outline" size="sm" onClick={() => setEditing('new')}>
          <Plus className="mr-2 h-4 w-4" /> Add account
        </Button>
      </CardHeader>
      <CardContent className="space-y-4">
        {own.length === 0 ? (
          <p className="text-sm text-muted-foreground">No accounts yet.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table aria-label={title}>
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>Provider</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead>Connection</TableHead>
                  <TableHead className="w-80" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {own.map((a) => (
                  <TableRow key={a.id}>
                    <TableCell className="font-medium">
                      {a.name}
                      {a.account_ref && <div className="text-xs font-normal text-muted-foreground">{a.account_ref}</div>}
                    </TableCell>
                    <TableCell>{providerLabel(a.provider)}</TableCell>
                    <TableCell>{statusBadge(a)}</TableCell>
                    <TableCell><ConnectionCell scope={scope} account={a} onSaid={report} /></TableCell>
                    <TableCell className="text-right">
                      <Button requires={pstnRoute(scope, 'POST', '/:id/check')} variant="ghost" size="icon" aria-label={`Check ${a.name}`} onClick={() => check.mutate(a)}>
                        <ShieldCheck className="h-4 w-4" />
                      </Button>
                      <Button variant="ghost" size="icon" aria-label={`Numbers on ${a.name}`} onClick={() => setHolding(a)}>
                        <Hash className="h-4 w-4" />
                      </Button>
                      {scope === 'system' && (
                        <Button variant="ghost" size="icon" aria-label={`Tenants of ${a.name}`} onClick={() => setOffering(a)}>
                          <Users className="h-4 w-4" />
                        </Button>
                      )}
                      <Button requires={pstnRoute(scope, 'PUT', '/:id')} variant="ghost" size="icon" aria-label={`Edit ${a.name}`} onClick={() => setEditing(a)}>
                        <Pencil className="h-4 w-4" />
                      </Button>
                      <Button requires={pstnRoute(scope, 'DELETE', '/:id')} variant="ghost" size="icon" aria-label={`Delete ${a.name}`}
                        onClick={() => { if (confirm(`Delete ${a.name}? Its connection must be removed first.`)) remove.mutate(a) }}>
                        <Trash2 className="h-4 w-4" />
                      </Button>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
        {offered.length > 0 && (
          <div className="space-y-2">
            <h3 className="text-sm font-medium">Offered by the platform</h3>
            <ul className="space-y-1 text-sm">
              {offered.map((a) => (
                <li key={a.id}>
                  <span className="font-medium">{a.name}</span> · {providerLabel(a.provider)} ·{' '}
                  {a.offer?.may_buy ? `you may buy${a.offer.max_numbers != null ? ` up to ${a.offer.max_numbers} numbers` : ''}` : 'numbers are given to you'}
                </li>
              ))}
            </ul>
          </div>
        )}
        {said && (
          <p role="status" className={`text-sm ${said.ok ? 'text-muted-foreground' : 'text-destructive'}`}>{said.text}</p>
        )}
      </CardContent>

      {editing && (
        <AccountDialog scope={scope} account={editing === 'new' ? null : editing}
          onDone={() => { setEditing(null); changed() }} onCancel={() => setEditing(null)} />
      )}
      {offering && <OffersDialog account={offering} onClose={() => setOffering(null)} />}
      {holding && <NumbersDialog scope={scope} account={holding} onClose={() => setHolding(null)} />}
    </Card>
  )
}

/** Whether the account is connected, its drift, and connect, repair, remove. */
function ConnectionCell({ scope, account, onSaid }: {
  scope: PstnScope; account: PstnAccount; onSaid: (ok: boolean, text: string) => void
}) {
  const queryClient = useQueryClient()
  const connection = useQuery({
    queryKey: ['pstn', 'connection', scope, account.id],
    queryFn: () => pstn.connection(scope, account.id),
  })
  const changed = () => queryClient.invalidateQueries({ queryKey: ['pstn'] })
  const act = useMutation({
    mutationFn: async (what: 'connect' | 'repair' | 'disconnect'): Promise<void> => {
      if (what === 'connect') await pstn.connect(scope, account.id)
      else if (what === 'repair') await pstn.repair(scope, account.id)
      else await pstn.disconnect(scope, account.id)
    },
    onSuccess: (_r, what) => {
      changed()
      onSaid(true, what === 'connect' ? `${account.name} is connected.` : what === 'repair' ? `${account.name}'s connection is repaired.` : `${account.name}'s connection is removed.`)
    },
    onError: (e: Error) => onSaid(false, e.message),
  })
  if (connection.isLoading) return <span className="text-muted-foreground">…</span>
  const c = connection.data
  if (!c) {
    return (
      <Button requires={pstnRoute(scope, 'POST', '/:id/connection')} variant="outline" size="sm" disabled={act.isPending} onClick={() => act.mutate('connect')}>
        <Cable className="mr-2 h-4 w-4" /> Connect
      </Button>
    )
  }
  return (
    <div className="flex items-center gap-2">
      {c.drift.length === 0
        ? <Badge variant="success">Connected</Badge>
        : <Badge variant="warning" title={c.drift.join('\n')}>Drifted ({c.drift.length})</Badge>}
      <Button requires={pstnRoute(scope, 'POST', '/:id/connection/repair')} variant="ghost" size="icon" aria-label={`Repair ${account.name}'s connection`} disabled={act.isPending}
        onClick={() => act.mutate('repair')}>
        <Wrench className="h-4 w-4" />
      </Button>
      <Button requires={pstnRoute(scope, 'DELETE', '/:id/connection')} variant="ghost" size="icon" aria-label={`Disconnect ${account.name}`} disabled={act.isPending}
        onClick={() => { if (confirm(`Remove ${account.name}'s connection? Calls stop until it is made again.`)) act.mutate('disconnect') }}>
        <Unplug className="h-4 w-4" />
      </Button>
    </div>
  )
}

function AccountDialog({ scope, account, onDone, onCancel }: {
  scope: PstnScope; account: PstnAccount | null; onDone: () => void; onCancel: () => void
}) {
  const [provider, setProvider] = useState<PstnProviderKind>(account?.provider ?? 'twilio')
  const [name, setName] = useState(account?.name ?? '')
  const [sid, setSid] = useState('')
  const [token, setToken] = useState('')
  // Twilio: a Standard API key (recommended), or the account's Auth Token.
  const [twilioAuth, setTwilioAuth] = useState<'key' | 'token'>(
    account && !account.account_ref?.includes('(key ') ? 'token' : 'key')
  const [keySid, setKeySid] = useState('')
  const [keySecret, setKeySecret] = useState('')
  const [apiKey, setApiKey] = useState('')
  const [countries, setCountries] = useState((account?.settings?.allowed_countries ?? ['US', 'CA']).join(', '))
  const [tls, setTls] = useState(account?.settings?.tls ?? true)
  const [error, setError] = useState<string | null>(null)
  const typed = provider === 'twilio'
    ? [sid, token, keySid, keySecret].some((v) => v.trim() !== '')
    : apiKey.trim() !== ''
  const save = useMutation({
    mutationFn: () => {
      const body: PstnAccountInput = {
        name,
        settings: {
          allowed_countries: countries.split(',').map((c) => c.trim().toUpperCase()).filter(Boolean),
          tls,
        },
      }
      if (!account) body.provider = provider
      if (!account || typed) {
        body.credentials = provider !== 'twilio'
          ? { api_key: apiKey.trim() }
          : twilioAuth === 'key'
            ? { account_sid: sid.trim(), api_key_sid: keySid.trim(), api_key_secret: keySecret.trim() }
            : { account_sid: sid.trim(), auth_token: token.trim() }
      }
      return account ? pstn.update(scope, account.id, body) : pstn.create(scope, body)
    },
    onSuccess: onDone,
    onError: (e: Error) => setError(e.message),
  })
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onCancel() }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{account ? `Edit ${account.name}` : 'Add account'}</DialogTitle>
          <DialogDescription>
            The credentials are checked with the provider before they are kept.
            {account && ' Left empty, the kept ones stay.'}
          </DialogDescription>
        </DialogHeader>
        <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); setError(null); save.mutate() }}>
          {!account && (
            <div className="space-y-1">
              <Label htmlFor="pstn-provider">Provider</Label>
              <Select value={provider} onValueChange={(v) => setProvider(v as PstnProviderKind)}>
                <SelectTrigger id="pstn-provider" aria-label="Provider"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="twilio">Twilio</SelectItem>
                  <SelectItem value="telnyx">Telnyx</SelectItem>
                </SelectContent>
              </Select>
            </div>
          )}
          <div className="space-y-1">
            <Label htmlFor="pstn-name">Name</Label>
            <Input id="pstn-name" value={name} required maxLength={100} onChange={(e) => setName(e.target.value)} />
          </div>
          {provider === 'twilio' ? (
            <>
              <div className="space-y-1">
                <Label htmlFor="pstn-sid">Account SID</Label>
                <Input id="pstn-sid" value={sid} required={!account} autoComplete="off"
                  placeholder={account ? 'Kept' : 'AC…'} onChange={(e) => setSid(e.target.value)} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="pstn-auth">Sign in with</Label>
                <Select value={twilioAuth} onValueChange={(v) => setTwilioAuth(v as 'key' | 'token')}>
                  <SelectTrigger id="pstn-auth" aria-label="Sign in with"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value="key">An API key (recommended)</SelectItem>
                    <SelectItem value="token">The Auth Token</SelectItem>
                  </SelectContent>
                </Select>
                <p className="text-xs text-muted-foreground">
                  {twilioAuth === 'key'
                    ? 'A Standard key, which cannot reach the account itself or its keys. A Restricted key cannot manage SIP trunks, so it is refused.'
                    : 'The Auth Token opens the whole account. An API key can be revoked on its own.'}
                </p>
              </div>
              {twilioAuth === 'key' ? (
                <>
                  <div className="space-y-1">
                    <Label htmlFor="pstn-key-sid">API key SID</Label>
                    <Input id="pstn-key-sid" value={keySid} required={!account || sid.trim() !== ''} autoComplete="off"
                      placeholder={account ? 'Kept' : 'SK…'} onChange={(e) => setKeySid(e.target.value)} />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="pstn-key-secret">API key secret</Label>
                    <Input id="pstn-key-secret" type="password" value={keySecret} required={!account || sid.trim() !== '' || keySid.trim() !== ''} autoComplete="off"
                      placeholder={account ? 'Kept' : ''} onChange={(e) => setKeySecret(e.target.value)} />
                  </div>
                </>
              ) : (
                <div className="space-y-1">
                  <Label htmlFor="pstn-token">Auth token</Label>
                  <Input id="pstn-token" type="password" value={token} required={!account || sid.trim() !== ''} autoComplete="off"
                    placeholder={account ? 'Kept' : ''} onChange={(e) => setToken(e.target.value)} />
                </div>
              )}
            </>
          ) : (
            <div className="space-y-1">
              <Label htmlFor="pstn-api-key">API key</Label>
              <Input id="pstn-api-key" type="password" value={apiKey} required={!account} autoComplete="off"
                placeholder={account ? 'Kept' : 'KEY…'} onChange={(e) => setApiKey(e.target.value)} />
            </div>
          )}
          <div className="space-y-1">
            <Label htmlFor="pstn-countries">Countries it may call</Label>
            <Input id="pstn-countries" value={countries} onChange={(e) => setCountries(e.target.value)} />
          </div>
          <div className="flex items-center gap-2">
            <Switch id="pstn-tls" checked={tls} onCheckedChange={setTls} />
            <Label htmlFor="pstn-tls">TLS and SRTP</Label>
          </div>
          {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onCancel}>Cancel</Button>
            <Button type="submit" disabled={save.isPending}>{save.isPending ? 'Checking…' : 'Save'}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** The tenants a platform account is offered to, and on what terms. */
function OffersDialog({ account, onClose }: { account: PstnAccount; onClose: () => void }) {
  const queryClient = useQueryClient()
  const offers = useQuery({ queryKey: ['pstn', 'offers', account.id], queryFn: () => pstn.offers(account.id) })
  const tenantList = useQuery({ queryKey: ['tenants'], queryFn: tenants.list })
  const [tenant, setTenant] = useState('')
  const [mayBuy, setMayBuy] = useState(true)
  const [max, setMax] = useState('')
  const [error, setError] = useState<string | null>(null)
  const changed = () => queryClient.invalidateQueries({ queryKey: ['pstn'] })
  const offer = useMutation({
    mutationFn: () => pstn.offer(account.id, tenant, { may_buy: mayBuy, max_numbers: max.trim() === '' ? null : Number(max) }),
    onSuccess: () => { setTenant(''); setMax(''); setError(null); changed() },
    onError: (e: Error) => setError(e.message),
  })
  const withdraw = useMutation({
    mutationFn: (t: string) => pstn.withdraw(account.id, t),
    onSuccess: changed,
    onError: (e: Error) => setError(e.message),
  })
  const tenantName = (id: string) => tenantList.data?.find((t) => t.id === id)?.name ?? id
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent className="max-w-xl">
        <DialogHeader>
          <DialogTitle>Tenants of {account.name}</DialogTitle>
          <DialogDescription>A tenant offered the account sees it, and buys on it when allowed.</DialogDescription>
        </DialogHeader>
        {(offers.data ?? []).length === 0 ? (
          <p className="text-sm text-muted-foreground">Offered to no tenant.</p>
        ) : (
          <Table aria-label="Tenants offered">
            <TableHeader>
              <TableRow><TableHead>Tenant</TableHead><TableHead>May buy</TableHead><TableHead>Up to</TableHead><TableHead /></TableRow>
            </TableHeader>
            <TableBody>
              {(offers.data ?? []).map((o) => (
                <TableRow key={o.tenant_id}>
                  <TableCell>{tenantName(o.tenant_id)}</TableCell>
                  <TableCell>{o.may_buy ? 'Yes' : 'No'}</TableCell>
                  <TableCell>{o.max_numbers ?? 'No limit'}</TableCell>
                  <TableCell className="text-right">
                    <Button requires="DELETE /system/pstn/accounts/:id/tenants/:tenant" variant="ghost" size="sm" onClick={() => withdraw.mutate(o.tenant_id)}>Withdraw</Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
        <form className="space-y-3 border-t pt-3" onSubmit={(e) => { e.preventDefault(); if (tenant) offer.mutate() }}>
          <div className="space-y-1">
            <Label htmlFor="offer-tenant">Tenant</Label>
            <Select value={tenant} onValueChange={setTenant}>
              <SelectTrigger id="offer-tenant" aria-label="Tenant to offer"><SelectValue placeholder="Choose a tenant" /></SelectTrigger>
              <SelectContent>
                {(tenantList.data ?? []).map((t) => <SelectItem key={t.id} value={t.id}>{t.name}</SelectItem>)}
              </SelectContent>
            </Select>
          </div>
          <div className="flex items-center gap-2">
            <Switch id="offer-may-buy" checked={mayBuy} onCheckedChange={setMayBuy} />
            <Label htmlFor="offer-may-buy">May buy numbers</Label>
          </div>
          <div className="space-y-1">
            <Label htmlFor="offer-max">At most (numbers)</Label>
            <Input id="offer-max" type="number" min={0} value={max} placeholder="No limit" onChange={(e) => setMax(e.target.value)} />
          </div>
          {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>Close</Button>
            <Button requires="PUT /system/pstn/accounts/:id/tenants/:tenant" type="submit" disabled={!tenant || offer.isPending}>Offer</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

const heldLabel = (h: PstnHeldNumber) =>
  h.in_fcp === 'here' ? 'In FCP' : h.in_fcp === 'elsewhere' ? 'In FCP elsewhere' : 'Not in FCP'

/** What the account holds, and importing the numbers FCP does not have. */
function NumbersDialog({ scope, account, onClose }: { scope: PstnScope; account: PstnAccount; onClose: () => void }) {
  const queryClient = useQueryClient()
  const held = useQuery({ queryKey: ['pstn', 'held', scope, account.id], queryFn: () => pstn.held(scope, account.id) })
  const tenantList = useQuery({ queryKey: ['tenants'], queryFn: tenants.list, enabled: scope === 'system' })
  const [chosen, setChosen] = useState<Set<string>>(new Set())
  const [tenant, setTenant] = useState('')
  const [confirmMoves, setConfirmMoves] = useState(false)
  const [said, setSaid] = useState<{ ok: boolean; text: string } | null>(null)
  const moving = (held.data ?? []).filter((h) => chosen.has(h.phone_number) && h.rings_elsewhere)
  const run = useMutation({
    mutationFn: () => pstn.import(scope, account.id, {
      numbers: [...chosen].map((n) => ({ phone_number: n, tenant_id: scope === 'system' ? tenant : null })),
      confirm_moves: confirmMoves,
    }),
    onSuccess: (r) => {
      setSaid({ ok: true, text: `Imported ${r.data.length} ${r.data.length === 1 ? 'number' : 'numbers'}.` })
      setChosen(new Set())
      queryClient.invalidateQueries({ queryKey: ['pstn'] })
      queryClient.invalidateQueries({ queryKey: ['phone-numbers'] })
    },
    onError: (e: Error) => setSaid({ ok: false, text: e.message }),
  })
  const toggle = (n: string) => setChosen((s) => {
    const next = new Set(s)
    if (next.has(n)) next.delete(n)
    else next.add(n)
    return next
  })
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent className="max-w-2xl">
        <DialogHeader>
          <DialogTitle>Numbers on {account.name}</DialogTitle>
          <DialogDescription>Import what FCP does not have yet onto the account's connection.</DialogDescription>
        </DialogHeader>
        <div className="flex justify-end">
          <Button variant="ghost" size="sm" onClick={() => held.refetch()}><RefreshCw className="mr-2 h-4 w-4" /> Refresh</Button>
        </div>
        {held.isError ? (
          <p role="alert" className="text-sm text-destructive">{(held.error as Error).message}</p>
        ) : (held.data ?? []).length === 0 ? (
          <p className="text-sm text-muted-foreground">{held.isLoading ? 'Asking the provider…' : 'The account holds no numbers.'}</p>
        ) : (
          <div className="max-h-80 overflow-y-auto">
            <Table aria-label="Numbers held">
              <TableHeader>
                <TableRow><TableHead className="w-8" /><TableHead>Number</TableHead><TableHead>In FCP</TableHead><TableHead>Rings</TableHead></TableRow>
              </TableHeader>
              <TableBody>
                {(held.data ?? []).map((h) => (
                  <TableRow key={h.phone_number}>
                    <TableCell>
                      {h.in_fcp === 'new' && (
                        <input type="checkbox" aria-label={`Import ${h.phone_number}`} checked={chosen.has(h.phone_number)}
                          onChange={() => toggle(h.phone_number)} />
                      )}
                    </TableCell>
                    <TableCell className="font-mono">{h.phone_number}</TableCell>
                    <TableCell>{heldLabel(h)}</TableCell>
                    <TableCell>{h.on_connection ? 'On the connection' : h.rings_elsewhere ? `Elsewhere: ${h.rings_elsewhere}` : 'Nowhere'}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
        {scope === 'system' && (
          <div className="space-y-1">
            <Label htmlFor="import-tenant">Into tenant</Label>
            <Select value={tenant} onValueChange={setTenant}>
              <SelectTrigger id="import-tenant" aria-label="Into tenant"><SelectValue placeholder="Choose a tenant" /></SelectTrigger>
              <SelectContent>
                {(tenantList.data ?? []).map((t) => <SelectItem key={t.id} value={t.id}>{t.name}</SelectItem>)}
              </SelectContent>
            </Select>
          </div>
        )}
        {moving.length > 0 && (
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" checked={confirmMoves} onChange={(e) => setConfirmMoves(e.target.checked)} />
            <span>{moving.map((h) => h.phone_number).join(', ')} {moving.length === 1 ? 'rings' : 'ring'} somewhere else now and will stop. Take {moving.length === 1 ? 'it' : 'them'} anyway.</span>
          </label>
        )}
        {said && <p role="status" className={`text-sm ${said.ok ? 'text-muted-foreground' : 'text-destructive'}`}>{said.text}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>Close</Button>
          <Button requires={pstnRoute(scope, 'POST', '/:id/numbers/import')} disabled={chosen.size === 0 || (scope === 'system' && !tenant) || (moving.length > 0 && !confirmMoves) || run.isPending}
            onClick={() => run.mutate()}>
            Import {chosen.size > 0 ? chosen.size : ''}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
