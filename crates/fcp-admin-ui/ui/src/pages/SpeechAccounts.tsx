// A tenant's own TTS vendor accounts (docs/TENANT_SPEECH.md, S3): bring your
// own key. The key is written here and never shown again; an account is
// then a provider the tenant's speech can choose.
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound, Pencil, Play, Plus, Trash2 } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { useCan } from '@/stores/access'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, DialogDescription } from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { platformSpeechProviders, speech } from '@/api/endpoints'
import type { PlatformSpeechProvider, SpeechAccount, SpeechAccountKind } from '@/types'
import { PlatformCaps } from './SpeechCaps'

const KINDS: { value: SpeechAccountKind; label: string; key: string }[] = [
  { value: 'openai', label: 'OpenAI', key: 'API key' },
  { value: 'elevenlabs', label: 'ElevenLabs', key: 'API key' },
  { value: 'azure', label: 'Azure AI Speech', key: 'Subscription key' },
  { value: 'aws_polly', label: 'Amazon Polly', key: 'Secret access key' },
  { value: 'google_cloud', label: 'Google Cloud', key: 'API key' },
  // Recognition only (docs/TENANT_RECOGNITION.md).
  { value: 'deepgram', label: 'Deepgram', key: 'API key' },
]
/** What an account of a kind does: OpenAI speaks and hears, Deepgram hears. */
const HEARS: SpeechAccountKind[] = ['openai', 'deepgram']
const SPEAKS = (k: SpeechAccountKind) => k !== 'deepgram'
export const doesLabel = (k: SpeechAccountKind) =>
  SPEAKS(k) && HEARS.includes(k) ? 'Speaks and hears' : SPEAKS(k) ? 'Speaks' : 'Hears'
const kindLabel = (k: SpeechAccountKind) => KINDS.find((x) => x.value === k)?.label ?? k

interface Draft {
  id?: string
  name: string
  kind: SpeechAccountKind
  region: string
  model: string
  endpoint: string
  access_key_id: string
  secret: string
  has_key: boolean
  price: string
  minutePrice: string
}

const empty: Draft = {
  name: '', kind: 'openai', region: '', model: '', endpoint: '', access_key_id: '', secret: '', has_key: false, price: '', minutePrice: '',
}

const draftOf = (a: SpeechAccount): Draft => ({
  id: a.id,
  name: a.name,
  kind: a.kind,
  region: a.region ?? '',
  model: a.model ?? '',
  endpoint: a.endpoint ?? '',
  access_key_id: a.access_key_id ?? '',
  secret: '',
  has_key: a.has_key,
  price: a.price_per_million != null ? String(a.price_per_million) : '',
  minutePrice: a.price_per_minute != null ? String(a.price_per_minute) : '',
})

export function SpeechAccounts() {
  const queryClient = useQueryClient()
  const accounts = useQuery({ queryKey: ['speech', 'accounts'], queryFn: speech.accounts })
  const [draft, setDraft] = useState<Draft | null>(null)
  const [error, setError] = useState<string | null>(null)
  const changed = () => queryClient.invalidateQueries({ queryKey: ['speech'] })

  const save = useMutation({
    mutationFn: (d: Draft) => {
      const body = {
        name: d.name,
        kind: d.kind,
        region: d.region || null,
        model: d.model || null,
        endpoint: d.endpoint || null,
        access_key_id: d.access_key_id || null,
        secret: d.secret || null,
        price_per_million: d.price.trim() === '' ? null : Number(d.price),
        price_per_minute: d.minutePrice.trim() === '' ? null : Number(d.minutePrice),
      }
      return d.id ? speech.updateAccount(d.id, body) : speech.createAccount(body)
    },
    onSuccess: () => { setDraft(null); setError(null); changed() },
    onError: (e) => setError((e as Error).message),
  })
  const remove = useMutation({
    mutationFn: (id: string) => speech.deleteAccount(id),
    onSuccess: changed,
  })
  const [tested, setTested] = useState<{ id: string; ok: boolean; message: string } | null>(null)
  const test = async (a: SpeechAccount) => {
    setTested(null)
    try {
      if (!SPEAKS(a.kind)) {
        const r = await speech.testHearing(a.id)
        setTested({ id: a.id, ok: true, message: `${a.name} heard “${r.heard}” (the default voice said “${r.spoken}”).` })
        return
      }
      const url = await speech.testAccount(a.id)
      const audio = new Audio(url)
      audio.onended = () => URL.revokeObjectURL(url)
      setTested({ id: a.id, ok: true, message: `${a.name} spoke.` })
      await audio.play().catch(() => undefined)
    } catch (e) {
      setTested({ id: a.id, ok: false, message: `${a.name} could not speak: ${(e as Error).message}` })
    }
  }

  const kind = draft ? KINDS.find((k) => k.value === draft.kind) : undefined
  const set = (patch: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...patch } : d))

  return (
    <Card>
      <CardHeader className="flex flex-row items-center justify-between space-y-0">
        <div>
          <CardTitle>Your accounts</CardTitle>
          <CardDescription>
            Speak with your own account at a vendor. Its key is kept encrypted and never shown again.
          </CardDescription>
        </div>
        <Button requires="POST /speech/accounts" variant="outline" size="sm" onClick={() => { setError(null); setDraft({ ...empty }) }}>
          <Plus className="mr-2 h-4 w-4" /> Add account
        </Button>
      </CardHeader>
      <CardContent>
        {(accounts.data ?? []).length === 0 ? (
          <p className="text-sm text-muted-foreground">None: the platform's providers speak for you.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>Vendor</TableHead>
                  <TableHead>Region</TableHead>
                  <TableHead>Key</TableHead>
                  <TableHead className="w-32" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {(accounts.data ?? []).map((a) => (
                  <TableRow key={a.id}>
                    <TableCell className="font-medium">{a.name}</TableCell>
                    <TableCell>{kindLabel(a.kind)} <span className="text-muted-foreground">· {doesLabel(a.kind)}</span></TableCell>
                    <TableCell>{a.region ?? '—'}</TableCell>
                    <TableCell>{a.has_key ? <KeyRound className="h-4 w-4" aria-label="Key kept" /> : '—'}</TableCell>
                    <TableCell className="text-right">
                      <Button requires="POST /speech/accounts/:id/test" variant="ghost" size="icon" aria-label={`Test ${a.name}`} onClick={() => test(a)}>
                        <Play className="h-4 w-4" />
                      </Button>
                      <Button requires="PUT /speech/accounts/:id" variant="ghost" size="icon" aria-label={`Edit ${a.name}`}
                        onClick={() => { setError(null); setDraft(draftOf(a)) }}>
                        <Pencil className="h-4 w-4" />
                      </Button>
                      <Button requires="DELETE /speech/accounts/:id" variant="ghost" size="icon" aria-label={`Delete ${a.name}`}
                        onClick={() => {
                          if (confirm(`Delete ${a.name}? Speech that chose it goes back to the platform's provider.`)) {
                            remove.mutate(a.id)
                          }
                        }}>
                        <Trash2 className="h-4 w-4" />
                      </Button>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
        {tested && (
          <p role="status" className={`mt-3 text-sm ${tested.ok ? 'text-muted-foreground' : 'text-destructive'}`}>
            {tested.message}
          </p>
        )}
      </CardContent>

      <Dialog open={draft !== null} onOpenChange={(open) => { if (!open) setDraft(null) }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{draft?.id ? 'Edit account' : 'Add account'}</DialogTitle>
            <DialogDescription>Once saved, choose it as the provider above.</DialogDescription>
          </DialogHeader>
          {draft && (
            <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); save.mutate(draft) }}>
              <div className="space-y-1">
                <Label htmlFor="account-name">Name</Label>
                <Input id="account-name" value={draft.name} maxLength={100} required
                  onChange={(e) => set({ name: e.target.value })} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="account-kind">Vendor</Label>
                <Select value={draft.kind} onValueChange={(v) => set({ kind: v as SpeechAccountKind })}>
                  <SelectTrigger id="account-kind" aria-label="Vendor"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    {KINDS.map((k) => <SelectItem key={k.value} value={k.value}>{k.label}</SelectItem>)}
                  </SelectContent>
                </Select>
              </div>
              {(draft.kind === 'azure' || draft.kind === 'aws_polly') && (
                <div className="space-y-1">
                  <Label htmlFor="account-region">Region</Label>
                  <Input id="account-region" value={draft.region} required
                    placeholder={draft.kind === 'azure' ? 'eastus' : 'us-east-1'}
                    onChange={(e) => set({ region: e.target.value })} />
                </div>
              )}
              {draft.kind === 'aws_polly' && (
                <div className="space-y-1">
                  <Label htmlFor="account-key-id">Access key id</Label>
                  <Input id="account-key-id" value={draft.access_key_id} required
                    onChange={(e) => set({ access_key_id: e.target.value })} />
                </div>
              )}
              <div className="space-y-1">
                <Label htmlFor="account-secret">{kind?.key ?? 'Key'}</Label>
                <Input id="account-secret" type="password" autoComplete="off" value={draft.secret}
                  required={!draft.has_key}
                  placeholder={draft.has_key ? 'Kept — type a new one to replace it' : ''}
                  onChange={(e) => set({ secret: e.target.value })} />
              </div>
              {draft.kind !== 'google_cloud' && draft.kind !== 'azure' && (
                <div className="space-y-1">
                  <Label htmlFor="account-model">{draft.kind === 'aws_polly' ? 'Engine' : 'Model'} (optional)</Label>
                  <Input id="account-model" value={draft.model}
                    placeholder={draft.kind === 'openai' ? 'tts-1' : draft.kind === 'aws_polly' ? 'neural' : 'eleven_multilingual_v2'}
                    onChange={(e) => set({ model: e.target.value })} />
                </div>
              )}
              <div className="space-y-1">
                <Label htmlFor="account-endpoint">Endpoint (optional, https)</Label>
                <Input id="account-endpoint" value={draft.endpoint} placeholder="The vendor's own"
                  onChange={(e) => set({ endpoint: e.target.value })} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="account-price">Price per million characters (optional)</Label>
                <Input id="account-price" inputMode="decimal" value={draft.price}
                  placeholder="For an estimated cost beside your usage"
                  onChange={(e) => set({ price: e.target.value })} />
              </div>
              {(draft.kind === 'openai' || draft.kind === 'deepgram') && (
                <div className="space-y-1">
                  <Label htmlFor="account-minute-price">Price per minute heard (optional)</Label>
                  <Input id="account-minute-price" inputMode="decimal" value={draft.minutePrice}
                    placeholder="For an estimated cost of what it hears"
                    onChange={(e) => set({ minutePrice: e.target.value })} />
                </div>
              )}
              {error && <p className="text-sm text-destructive">{error}</p>}
              <DialogFooter>
                <Button type="button" variant="outline" onClick={() => setDraft(null)}>Cancel</Button>
                <Button type="submit" disabled={save.isPending}>Save account</Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>
    </Card>
  )
}

/** The platform administrator's choice of which of the TTS server's
 *  providers tenants may choose. */
export function PlatformOffer() {
  const queryClient = useQueryClient()
  const offer = useQuery({ queryKey: ['speech', 'platform'], queryFn: speech.platform })
  const can = useCan()
  const [error, setError] = useState<string | null>(null)
  const save = useMutation({
    mutationFn: ({ held, prices, minutePrices }: { held: string[]; prices?: Record<string, number>; minutePrices?: Record<string, number> }) =>
      speech.savePlatform(held, prices, minutePrices),
    onSuccess: () => { setError(null); queryClient.invalidateQueries({ queryKey: ['speech'] }) },
    onError: (e) => setError((e as Error).message),
  })
  const providers = offer.data?.providers ?? []
  const held = offer.data?.held_back ?? []
  const prices: Record<string, number> = Object.fromEntries(
    providers.filter((p) => p.price_per_million != null).map((p) => [p.name, p.price_per_million as number]))
  const minutePrices: Record<string, number> = Object.fromEntries(
    providers.filter((p) => p.price_per_minute != null).map((p) => [p.name, p.price_per_minute as number]))
  return (
    <Card>
      <CardHeader>
        <CardTitle>Offered to tenants</CardTitle>
        <CardDescription>
          The platform's providers every tenant may choose. A held-back provider speaks for no tenant
          that chose it: the default does.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-2">
        {providers.length === 0 && <p className="text-sm text-muted-foreground">No TTS service answers this admin.</p>}
        {providers.map((p) => (
          <label key={p.name} className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={p.offered} disabled={p.is_default || save.isPending || !can('PUT /system/speech')}
              aria-label={`Offer ${p.name}`}
              onChange={(e) => save.mutate({ held: e.target.checked ? held.filter((h) => h !== p.name) : [...held, p.name] })} />
            <span className="font-medium">{p.name}</span>
            {p.is_default && <span className="text-muted-foreground">(the default, always offered)</span>}
          </label>
        ))}
        {providers.some((p) => !p.is_default) && (
          <div className="space-y-2 pt-2">
            <p className="text-sm text-muted-foreground">
              Each provider's cap for every tenant (a tenant's own page can set another), and its price for an
              estimated cost beside the tenant's usage. The default provider is never capped.
            </p>
            <PlatformCaps providers={providers} prices={prices} minutePrices={minutePrices}
              onPrices={(next, nextMinutes) => save.mutate({ held, prices: next, minutePrices: nextMinutes })} />
          </div>
        )}
        {error && <p className="text-sm text-destructive">{error}</p>}
      </CardContent>
    </Card>
  )
}

/** The tenant's speech by month and provider (docs/TENANT_SPEECH.md S4). */
export function SpeechUsageCard() {
  const usage = useQuery({ queryKey: ['speech', 'usage'], queryFn: speech.usage })
  const rows = [...(usage.data ?? [])].sort((a, b) => b.period.localeCompare(a.period) || a.label.localeCompare(b.label))
  const n = (v: number) => v.toLocaleString()
  const priced = rows.some((r) => r.estimated_cost != null)
  const heard = rows.some((r) => r.recognized_seconds > 0)
  return (
    <Card>
      <CardHeader>
        <CardTitle>Usage</CardTitle>
        <CardDescription>
          Characters spoken for you by month (UTC). A provider bills for what it spoke; the rest came from the cache.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">Nothing spoken in the last twelve months.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Month</TableHead>
                  <TableHead>Provider</TableHead>
                  <TableHead className="text-right">Requests</TableHead>
                  <TableHead className="text-right">Characters</TableHead>
                  <TableHead className="text-right">Spoken by the provider</TableHead>
                  {heard && <TableHead className="text-right">Minutes heard</TableHead>}
                  {priced && <TableHead className="text-right">Estimated cost</TableHead>}
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((r) => (
                  <TableRow key={`${r.period}-${r.provider}`}>
                    <TableCell>{r.period}</TableCell>
                    <TableCell>{r.label}</TableCell>
                    <TableCell className="text-right tabular-nums">{n(r.requests)}</TableCell>
                    <TableCell className="text-right tabular-nums">{n(r.characters)}</TableCell>
                    <TableCell className="text-right tabular-nums">{n(r.synthesized_characters)}</TableCell>
                    {heard && (
                      <TableCell className="text-right tabular-nums">
                        {(r.recognized_seconds / 60).toLocaleString(undefined, { maximumFractionDigits: 1 })}
                      </TableCell>
                    )}
                    {priced && (
                      <TableCell className="text-right tabular-nums">
                        {r.estimated_cost != null ? r.estimated_cost.toLocaleString(undefined, { maximumFractionDigits: 4 }) : ''}
                      </TableCell>
                    )}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
      </CardContent>
    </Card>
  )
}

// The platform's own providers (docs/CONFIGURATION_IN_DATABASE.md C9e): what
// the TTS server's [[tts.providers]] and [stt.providers] held, as rows. The
// server makes its providers at startup, so a change is taken at its next
// start. Keys are written and never shown.

type ProviderForm = {
  id: string | null
  purpose: 'tts' | 'stt'
  name: string
  type: string
  settings: string
  key: string
  secrets: string[]
}

const emptyProvider = (): ProviderForm => ({
  id: null, purpose: 'tts', name: '', type: '', settings: '{}', key: '', secrets: [],
})

/** The types the TTS server makes for each purpose (fcp-media's
 *  `TtsProviderConfig` and `SttProviderConfig`): picked, never typed, so a
 *  key cannot be filed under a type that does the other job (D8b). */
const PROVIDER_TYPES: Record<'tts' | 'stt', { value: string; label: string }[]> = {
  tts: [
    { value: 'openai', label: 'OpenAI' },
    { value: 'elevenlabs', label: 'ElevenLabs' },
    { value: 'azure', label: 'Azure' },
    { value: 'aws_polly', label: 'Amazon Polly' },
    { value: 'google_cloud', label: 'Google Cloud' },
    { value: 'piper', label: 'Piper (on the server)' },
    { value: 'local', label: 'Local' },
    { value: 'remote', label: 'Remote' },
  ],
  stt: [
    { value: 'deepgram', label: 'Deepgram' },
    { value: 'openai', label: 'OpenAI' },
    { value: 'local', label: 'Local (faster-whisper)' },
    { value: 'remote', label: 'Remote' },
  ],
}

export function PlatformProviders() {
  const queryClient = useQueryClient()
  const rows = useQuery({ queryKey: ['speech', 'platform-providers'], queryFn: platformSpeechProviders.list })
  const [form, setForm] = useState<ProviderForm | null>(null)
  const [error, setError] = useState<string | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['speech', 'platform-providers'] })
  const save = useMutation({
    mutationFn: (f: ProviderForm) => {
      let extra: Record<string, unknown>
      try {
        extra = JSON.parse(f.settings || '{}')
      } catch {
        throw new Error('The settings are not JSON')
      }
      if (!f.type.trim()) throw new Error('Pick the provider\'s type')
      if (!f.name.trim()) throw new Error('Name the provider')
      const entry: Record<string, unknown> = { ...extra, type: f.type.trim() }
      if (f.key) entry.api_key = f.key
      const req = { purpose: f.purpose, name: f.name, entry }
      return f.id ? platformSpeechProviders.update(f.id, req) : platformSpeechProviders.create(req)
    },
    onSuccess: () => { setForm(null); setError(null); refresh() },
    onError: (err) => setError(err instanceof Error ? err.message : 'Failed to save'),
  })
  const remove = useMutation({ mutationFn: platformSpeechProviders.delete, onSuccess: refresh })
  const edit = (p: PlatformSpeechProvider) => {
    const rest: Record<string, unknown> = { ...(p.entry as Record<string, unknown>) }
    delete rest.type
    setError(null)
    setForm({
      id: p.id, purpose: p.purpose, name: p.name, type: p.type,
      settings: JSON.stringify(rest, null, 2), key: '', secrets: p.secrets_set,
    })
  }
  const list = rows.data ?? []

  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between">
        <div>
          <CardTitle>Platform providers</CardTitle>
          <CardDescription>
            The voices and recognizers the TTS server offers every tenant, as its file&apos;s providers were. Taken at
            the server&apos;s next start; a key is never shown once saved.
          </CardDescription>
        </div>
        <Button requires="POST /system/speech/providers" variant="outline" onClick={() => { setError(null); setForm(emptyProvider()) }}>
          <Plus className="mr-2 h-4 w-4" /> New provider
        </Button>
      </CardHeader>
      <CardContent className="p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Provider</TableHead>
              <TableHead>Does</TableHead>
              <TableHead>Type</TableHead>
              <TableHead>Secrets</TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {list.length === 0 && (
              <TableRow>
                <TableCell colSpan={5} className="py-6 text-center text-muted-foreground">
                  None stored: the TTS server&apos;s file names them.
                </TableCell>
              </TableRow>
            )}
            {list.map((p) => (
              <TableRow key={p.id}>
                <TableCell className="font-medium">{p.name}</TableCell>
                <TableCell>{p.purpose === 'tts' ? 'Speaks' : 'Hears'}</TableCell>
                <TableCell className="font-mono text-sm">{p.type}</TableCell>
                <TableCell className="text-sm">{p.secrets_set.join(', ') || '-'}</TableCell>
                <TableCell className="text-right">
                  <Button requires="PUT /system/speech/providers/:id" variant="ghost" size="sm" aria-label={`Edit provider ${p.name} (${p.purpose})`} onClick={() => edit(p)}>
                    <Pencil className="h-4 w-4" />
                  </Button>
                  <Button
                    requires="DELETE /system/speech/providers/:id"
                    variant="ghost"
                    size="sm"
                    aria-label={`Delete provider ${p.name} (${p.purpose})`}
                    onClick={() => { if (window.confirm(`Delete the provider ${p.name}?`)) remove.mutate(p.id) }}
                  >
                    <Trash2 className="h-4 w-4" />
                  </Button>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
      <Dialog open={!!form} onOpenChange={(open) => !open && setForm(null)}>
        <DialogContent className="max-w-2xl">
          <DialogHeader>
            <DialogTitle>{form?.id ? 'Edit platform provider' : 'New platform provider'}</DialogTitle>
            <DialogDescription>
              The file&apos;s table for it: a type and that type&apos;s keys, as <code>[[tts.providers]]</code> or{' '}
              <code>[stt.providers.&lt;name&gt;]</code> took them.
            </DialogDescription>
          </DialogHeader>
          {form && (
            <div className="space-y-4">
              <div className="grid grid-cols-3 gap-4">
                <div className="space-y-2">
                  <Label htmlFor="pp-purpose">Does</Label>
                  <select
                    id="pp-purpose"
                    className="flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm"
                    disabled={!!form.id}
                    value={form.purpose}
                    onChange={(e) => {
                      const purpose = e.target.value as 'tts' | 'stt'
                      const fits = PROVIDER_TYPES[purpose].some((t) => t.value === form.type)
                      setForm({ ...form, purpose, type: fits ? form.type : '' })
                    }}
                  >
                    <option value="tts">Speaks (TTS)</option>
                    <option value="stt">Hears (STT)</option>
                  </select>
                </div>
                <div className="space-y-2">
                  <Label htmlFor="pp-name">Provider name</Label>
                  <Input id="pp-name" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="pp-type">Type</Label>
                  <select
                    id="pp-type"
                    className="flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm"
                    value={form.type}
                    onChange={(e) => setForm({ ...form, type: e.target.value })}
                  >
                    <option value="" disabled>Pick one</option>
                    {PROVIDER_TYPES[form.purpose].map((t) => <option key={t.value} value={t.value}>{t.label}</option>)}
                    {form.type && !PROVIDER_TYPES[form.purpose].some((t) => t.value === form.type) && (
                      <option value={form.type}>{form.type}</option>
                    )}
                  </select>
                </div>
              </div>
              <div className="space-y-2">
                <Label htmlFor="pp-settings">Settings (JSON)</Label>
                <textarea
                  id="pp-settings"
                  className="flex min-h-[100px] w-full rounded-md border border-input bg-background px-3 py-2 font-mono text-xs"
                  value={form.settings}
                  onChange={(e) => setForm({ ...form, settings: e.target.value })}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="pp-key">Provider key (api_key)</Label>
                <Input
                  id="pp-key"
                  type="password"
                  placeholder={form.secrets.includes('api_key') ? 'kept' : ''}
                  value={form.key}
                  onChange={(e) => setForm({ ...form, key: e.target.value })}
                />
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setForm(null)}>Cancel</Button>
            <Button onClick={() => form && save.mutate(form)} disabled={save.isPending}>Save provider</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}
