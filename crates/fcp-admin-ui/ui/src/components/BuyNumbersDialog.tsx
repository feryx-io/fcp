// Buying numbers from a provider (docs/CLOUD_PSTN_PROVIDERS.md §3.4, P5): an
// account the tenant may buy on, a search, the price shown, and the numbers
// chosen bought onto the account's connection. Twilio delivers at once;
// Telnyx orders, and the number arrives when the provider delivers it.
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Search } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { pstn } from '@/api/endpoints'
import type { NumberKind, PstnCandidate } from '@/types'
import { useTenantStore } from '@/stores/tenant'

const price = (c: PstnCandidate) =>
  c.monthly_cost ? `${c.monthly_cost}${c.currency ? ` ${c.currency}` : ''} a month` : '—'

const needs = (c: PstnCandidate) =>
  c.address_required === 'none' ? null
    : c.address_required === 'local' ? 'A local address at the provider'
      : c.address_required === 'foreign' ? 'A foreign address at the provider'
        : 'An address at the provider'

export function BuyNumbersDialog({ onClose }: { onClose: () => void }) {
  const queryClient = useQueryClient()
  const { selectedTenantId } = useTenantStore()
  const accounts = useQuery({ queryKey: ['pstn', 'tenant', selectedTenantId], queryFn: () => pstn.accounts('tenant') })
  const usable = (accounts.data ?? []).filter((a) => a.tenant_id != null || a.offer?.may_buy)
  const [accountId, setAccountId] = useState('')
  const [areaCode, setAreaCode] = useState('')
  const [contains, setContains] = useState('')
  const [kind, setKind] = useState<NumberKind>('local')
  const [chosen, setChosen] = useState<Set<string>>(new Set())
  const [said, setSaid] = useState<{ ok: boolean; text: string } | null>(null)
  const account = accountId || usable[0]?.id || ''

  const search = useMutation({
    mutationFn: () => pstn.search({ account_id: account, area_code: areaCode.trim() || undefined, contains: contains.trim() || undefined, kind }),
    onSuccess: () => { setChosen(new Set()); setSaid(null) },
    onError: (e: Error) => setSaid({ ok: false, text: e.message }),
  })
  const candidates = search.data ?? []
  const buy = useMutation({
    mutationFn: () => pstn.buy({
      account_id: account,
      numbers: candidates.filter((c) => chosen.has(c.phone_number)).map((c) => ({
        phone_number: c.phone_number,
        monthly_cost: c.monthly_cost ?? null,
        upfront_cost: c.upfront_cost ?? null,
        currency: c.currency ?? null,
      })),
    }),
    onSuccess: (r) => {
      queryClient.invalidateQueries({ queryKey: ['phone-numbers'] })
      const n = r.numbers.length
      const what = `${n} ${n === 1 ? 'number' : 'numbers'}`
      setSaid({
        ok: true,
        text: r.order_id
          ? `Ordered ${what}: ${n === 1 ? 'it arrives' : 'they arrive'} when the provider delivers.`
          : `Bought ${what}.`,
      })
      setChosen(new Set())
      search.reset()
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
          <DialogTitle>Buy numbers</DialogTitle>
          <DialogDescription>From a provider account, onto its connection. The price is the provider's.</DialogDescription>
        </DialogHeader>
        {usable.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            {accounts.isLoading ? 'Loading accounts…' : 'No provider account you may buy on. Add one on the Providers page.'}
          </p>
        ) : (
          <form className="grid grid-cols-2 gap-3" onSubmit={(e) => { e.preventDefault(); search.mutate() }}>
            <div className="col-span-2 space-y-1">
              <Label htmlFor="buy-account">Account</Label>
              <Select value={account} onValueChange={setAccountId}>
                <SelectTrigger id="buy-account" aria-label="Account"><SelectValue /></SelectTrigger>
                <SelectContent>
                  {usable.map((a) => (
                    <SelectItem key={a.id} value={a.id}>
                      {a.name}{a.tenant_id == null ? ' (the platform’s)' : ''}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <div className="space-y-1">
              <Label htmlFor="buy-area-code">Area code</Label>
              <Input id="buy-area-code" inputMode="numeric" value={areaCode} onChange={(e) => setAreaCode(e.target.value)} />
            </div>
            <div className="space-y-1">
              <Label htmlFor="buy-contains">Contains</Label>
              <Input id="buy-contains" value={contains} onChange={(e) => setContains(e.target.value)} />
            </div>
            <div className="space-y-1">
              <Label htmlFor="buy-kind">Kind</Label>
              <Select value={kind} onValueChange={(v) => setKind(v as NumberKind)}>
                <SelectTrigger id="buy-kind" aria-label="Kind"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="local">Local</SelectItem>
                  <SelectItem value="toll_free">Toll-free</SelectItem>
                  <SelectItem value="mobile">Mobile</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div className="flex items-end">
              <Button type="submit" variant="outline" disabled={search.isPending}>
                <Search className="mr-2 h-4 w-4" /> Search
              </Button>
            </div>
          </form>
        )}
        {search.isSuccess && (candidates.length === 0 ? (
          <p className="text-sm text-muted-foreground">Nothing for sale matches.</p>
        ) : (
          <div className="max-h-72 overflow-y-auto">
            <Table aria-label="Numbers for sale">
              <TableHeader>
                <TableRow><TableHead className="w-8" /><TableHead>Number</TableHead><TableHead>Where</TableHead><TableHead>Price</TableHead><TableHead>Needs</TableHead></TableRow>
              </TableHeader>
              <TableBody>
                {candidates.map((c) => (
                  <TableRow key={c.phone_number}>
                    <TableCell>
                      <input type="checkbox" aria-label={`Buy ${c.phone_number}`} disabled={needs(c) !== null}
                        checked={chosen.has(c.phone_number)} onChange={() => toggle(c.phone_number)} />
                    </TableCell>
                    <TableCell className="font-mono">{c.phone_number}</TableCell>
                    <TableCell>{[c.locality, c.region].filter(Boolean).join(', ') || '—'}</TableCell>
                    <TableCell>{price(c)}</TableCell>
                    <TableCell>{needs(c) ?? '—'}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        ))}
        {said && <p role="status" className={`text-sm ${said.ok ? 'text-muted-foreground' : 'text-destructive'}`}>{said.text}</p>}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>Close</Button>
          <Button requires="POST /pstn/numbers" disabled={chosen.size === 0 || buy.isPending} onClick={() => buy.mutate()}>
            Buy {chosen.size > 0 ? chosen.size : ''}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
