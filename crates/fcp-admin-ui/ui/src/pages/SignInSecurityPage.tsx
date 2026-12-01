/**
 * System › Sign-in security (docs/SIGN_IN_SECURITY.md S3): the platform's
 * limits on SIP authentication failures and web sign-in, the SIP sources
 * blocked now on every node (with the usernames they tried), their history,
 * allow and deny rules, the accounts and addresses locked from web sign-in
 * now, and every lockout kept (§2.4), each history paged and exportable.
 * Platform administrators.
 * A source that comes back is blocked for longer each time and, past a
 * number of blocks, denied for a while (§2.1); any block's row makes a rule
 * for its source.
 */
import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Ban, ChevronLeft, ChevronRight, Download, History, LockOpen, Pencil, Plus, ShieldAlert, ShieldPlus, Trash2 } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { signInSecurity } from '@/api/endpoints'
import type { LockoutKind, Page, SignInSecuritySettings, SipBlockView, SourceRuleView } from '@/types'
import { formatDateTime } from '@/lib/utils'

/** An RFC 3339 time as a `datetime-local` input's value, in local time. */
const localInput = (iso: string) => {
  const d = new Date(iso)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`
}

/** What a block's row asks the rule form to fill in. */
type RuleDraft = { network: string; action: 'allow' | 'deny'; note: string; seq: number }

const left = (secs?: number | null) => {
  if (secs == null) return ''
  if (secs < 90) return `${secs}s`
  if (secs < 5400) return `${Math.round(secs / 60)} min`
  return `${Math.round(secs / 3600)} h`
}

function Field({ id, label, value, onChange, hint }: {
  id: string; label: string; value: number; onChange: (n: number) => void; hint?: string
}) {
  return (
    <div className="space-y-1">
      <Label htmlFor={id}>{label}</Label>
      <Input id={id} inputMode="numeric" value={String(value)}
        onChange={(e) => onChange(Number(e.target.value.replace(/\D/g, '')) || 0)} />
      {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
    </div>
  )
}

function SettingsCard() {
  const queryClient = useQueryClient()
  const current = useQuery({ queryKey: ['sign-in-security'], queryFn: signInSecurity.get })
  const [draft, setDraft] = useState<SignInSecuritySettings | null>(null)
  const [note, setNote] = useState<string | null>(null)
  useEffect(() => { if (current.data && !draft) setDraft(current.data) }, [current.data, draft])
  const save = useMutation({
    mutationFn: (s: SignInSecuritySettings) => signInSecurity.put(s),
    onSuccess: (s) => { setNote('Saved. Every node takes the SIP limits within a few seconds.'); setDraft(s); queryClient.invalidateQueries({ queryKey: ['sign-in-security'] }) },
    onError: (e) => setNote((e as Error).message),
  })
  if (!draft) return null
  const sip = (patch: Partial<SignInSecuritySettings['sip']>) => setDraft({ ...draft, sip: { ...draft.sip, ...patch } })
  const web = (patch: Partial<SignInSecuritySettings['web']>) => setDraft({ ...draft, web: { ...draft.web, ...patch } })
  return (
    <Card>
      <CardHeader>
        <CardTitle>Limits</CardTitle>
        <CardDescription>
          A SIP source that fails authentication this often is refused for the block's length, on every node. A web
          account that fails sign-in this often is locked.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-6">
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-6">
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={draft.sip.enabled} onCheckedChange={(v) => sip({ enabled: v })} aria-label="Block SIP sources" />
              Block SIP sources that keep failing
            </label>
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={draft.sip.cluster_wide} onCheckedChange={(v) => sip({ cluster_wide: v })} aria-label="Blocks apply on every node" />
              A block on one node applies on every node
            </label>
          </div>
          <div className="grid gap-3 sm:grid-cols-3">
            <Field id="sip-max" label="SIP failures" value={draft.sip.max_failures} onChange={(n) => sip({ max_failures: n })} />
            <Field id="sip-window" label="Within (seconds)" value={draft.sip.window_secs} onChange={(n) => sip({ window_secs: n })} hint="10 to 3600" />
            <Field id="sip-block" label="Blocked for (seconds)" value={draft.sip.block_secs} onChange={(n) => sip({ block_secs: n })} hint="60 to 86400" />
          </div>
          <div className="grid gap-3 sm:grid-cols-3">
            <Field id="sip-unanswered" label="Unanswered challenges" value={draft.sip.max_unanswered ?? 30}
              onChange={(n) => sip({ max_unanswered: n })} hint="0 off: a source challenged this often that never signs in, or refused this often for naming no trunk" />
            <Field id="sip-unanswered-window" label="Within (minutes)" value={Math.round((draft.sip.unanswered_window_secs ?? 600) / 60)}
              onChange={(n) => sip({ unanswered_window_secs: n * 60 })} hint="1 to 60" />
          </div>
          <label className="flex items-center gap-2 text-sm">
            <Switch checked={draft.sip.escalate ?? true} onCheckedChange={(v) => sip({ escalate: v })} aria-label="Double the block for a source that comes back" />
            Double the block each time a source comes back (up to a day)
          </label>
          <div className="grid gap-3 sm:grid-cols-3">
            <Field id="sip-repeat" label="Remember blocks for (hours)" value={Math.round((draft.sip.repeat_window_secs ?? 86400) / 3600)}
              onChange={(n) => sip({ repeat_window_secs: n * 3600 })} hint="1 to 168" />
            <Field id="sip-deny-after" label="Deny after this many blocks" value={draft.sip.deny_after_blocks ?? 3}
              onChange={(n) => sip({ deny_after_blocks: n })} hint="0 never, else 2 to 100" />
            <Field id="sip-deny-for" label="Denied for (days)" value={Math.round((draft.sip.deny_secs ?? 604800) / 86400)}
              onChange={(n) => sip({ deny_secs: n * 86400 })} hint="1 to 90" />
          </div>
        </div>
        <div className="grid gap-3 sm:grid-cols-3">
          <Field id="web-max" label="Web sign-in failures" value={draft.web.max_failed_attempts} onChange={(n) => web({ max_failed_attempts: n })} />
          <Field id="web-lock" label="Locked for (seconds)" value={draft.web.lockout_secs} onChange={(n) => web({ lockout_secs: n })} hint="60 to 604800" />
        </div>
        <div className="space-y-1">
          <p className="text-sm text-muted-foreground">
            An address that fails this often, whatever names it tries, is refused web sign-in for a while.
          </p>
          <div className="grid gap-3 sm:grid-cols-3">
            <Field id="web-source-max" label="Failures from one address" value={draft.web.max_failed_per_source ?? 20}
              onChange={(n) => web({ max_failed_per_source: n })} hint="0 off, else up to 1000" />
            <Field id="web-source-window" label="Counted over (minutes)" value={Math.round((draft.web.source_window_secs ?? 900) / 60)}
              onChange={(n) => web({ source_window_secs: n * 60 })} hint="1 to 1440" />
            <Field id="web-source-block" label="Address refused for (minutes)" value={Math.round((draft.web.source_block_secs ?? 1800) / 60)}
              onChange={(n) => web({ source_block_secs: n * 60 })} hint="1 to 10080" />
          </div>
        </div>
        <div className="flex items-center gap-3">
          <Button onClick={() => save.mutate(draft)} disabled={save.isPending}>Save limits</Button>
          {note && <span className="text-sm text-muted-foreground" role="status">{note}</span>}
        </div>
      </CardContent>
    </Card>
  )
}

/** A block's rule, or a button to make one for its source. */
function RuleCell({ block, onCreate }: { block: SipBlockView; onCreate: (d: Omit<RuleDraft, 'seq'>) => void }) {
  if (block.rule) {
    return (
      <Badge variant={block.rule.action === 'deny' ? 'destructive' : 'success'} title={block.rule.network}>
        {block.rule.action === 'deny' ? 'Denied' : 'Allowed'}
      </Badge>
    )
  }
  const tried = block.usernames.length ? ` (tried ${block.usernames.join(', ')})` : ''
  return (
    <Button size="sm" variant="outline" className="gap-1" aria-label={`Create a rule for ${block.source}`}
      onClick={() => onCreate({ network: block.source, action: 'deny', note: `From a block on ${block.node ?? 'a node'}${tried}`.slice(0, 500) })}>
      <ShieldPlus className="h-4 w-4" /> Create rule
    </Button>
  )
}

/** How many, and of what: wrong passwords, or challenges never answered. */
const Count = ({ block }: { block: SipBlockView }) =>
  block.failures == null ? <>—</> : (
    <>{block.failures}{block.reason === 'unanswered' && <span className="text-muted-foreground"> unanswered</span>}
      {block.reason === 'no_trunk' && <span className="text-muted-foreground" title="INVITEs from an address no trunk names; never denied automatically"> not a trunk</span>}</>
  )

const Repeat = ({ n }: { n: number }) =>
  n > 0 ? <Badge variant="outline" className="ml-2" title="Blocks of this source before this one, within the window">repeat {n}</Badge> : null

function BlockedCard({ onCreateRule }: { onCreateRule: (d: Omit<RuleDraft, 'seq'>) => void }) {
  const queryClient = useQueryClient()
  const blocked = useQuery({ queryKey: ['sign-in-security', 'blocked'], queryFn: signInSecurity.blocked, refetchInterval: 10_000 })
  const unblock = useMutation({
    mutationFn: (source: string) => signInSecurity.unblock(source),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['sign-in-security'] }),
  })
  const list = blocked.data ?? []
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><Ban className="h-5 w-5" /> Blocked now</CardTitle>
        <CardDescription>SIP sources refused on every node, and the usernames they tried.</CardDescription>
      </CardHeader>
      <CardContent>
        {list.length === 0 ? (
          <p className="text-sm text-muted-foreground">No source is blocked.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Source</TableHead>
                  <TableHead>Node</TableHead>
                  <TableHead>Failures</TableHead>
                  <TableHead>Usernames tried</TableHead>
                  <TableHead>Time left</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {list.map((b) => (
                  <TableRow key={b.source}>
                    <TableCell className="font-mono text-xs">{b.source}</TableCell>
                    <TableCell>{b.node ?? '—'}{b.site_id && <Badge variant="outline" className="ml-2">site</Badge>}</TableCell>
                    <TableCell><Count block={b} /><Repeat n={b.repeat} /></TableCell>
                    <TableCell className="font-mono text-xs">{b.usernames.join(', ') || '—'}</TableCell>
                    <TableCell>{left(b.secs_left)}</TableCell>
                    <TableCell className="flex gap-2">
                      <Button size="sm" variant="outline" aria-label={`Unblock ${b.source}`} onClick={() => unblock.mutate(b.source)}>
                        Unblock
                      </Button>
                      <RuleCell block={b} onCreate={onCreateRule} />
                    </TableCell>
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

function RulesCard({ prefill }: { prefill: RuleDraft | null }) {
  const queryClient = useQueryClient()
  const networkInput = useRef<HTMLInputElement>(null)
  const rules = useQuery({ queryKey: ['sign-in-security', 'rules'], queryFn: signInSecurity.rules })
  const [network, setNetwork] = useState('')
  const [action, setAction] = useState<'allow' | 'deny'>('allow')
  const [note, setNote] = useState('')
  const [expires, setExpires] = useState('')
  const [error, setError] = useState<string | null>(null)
  // The rule the form is changing, else the form adds one.
  const [editing, setEditing] = useState<string | null>(null)
  const clear = () => { setEditing(null); setNetwork(''); setAction('allow'); setNote(''); setExpires(''); setError(null) }
  // A rule's Edit: its values in the form; an expiry cleared is for ever.
  const edit = (r: SourceRuleView) => {
    setEditing(r.id); setNetwork(r.network); setAction(r.action); setNote(r.note ?? '')
    setExpires(r.expires_at ? localInput(r.expires_at) : ''); setError(null)
    networkInput.current?.scrollIntoView({ behavior: 'smooth', block: 'center' })
    networkInput.current?.focus()
  }
  // A block's "Create rule": its source in the form, ready to widen to a
  // network or change to allow before adding.
  useEffect(() => {
    if (!prefill) return
    setEditing(null)
    setNetwork(prefill.network); setAction(prefill.action); setNote(prefill.note); setExpires(''); setError(null)
    networkInput.current?.scrollIntoView({ behavior: 'smooth', block: 'center' })
    networkInput.current?.focus()
  }, [prefill])
  const done = () => queryClient.invalidateQueries({ queryKey: ['sign-in-security'] })
  const add = useMutation({
    mutationFn: () => {
      const body = {
        network, action, note: note || null,
        expires_at: expires ? new Date(expires).toISOString() : null,
      }
      return editing ? signInSecurity.updateRule(editing, body) : signInSecurity.createRule(body)
    },
    onSuccess: () => { clear(); done() },
    onError: (e) => setError((e as Error).message),
  })
  const remove = useMutation({ mutationFn: (id: string) => signInSecurity.removeRule(id), onSuccess: done })
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><ShieldAlert className="h-5 w-5" /> Allow and deny</CardTitle>
        <CardDescription>
          An allowed address or network is never counted or blocked (an office's NAT address); a denied one is never
          read. Rules apply on every node.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid gap-2 sm:grid-cols-[2fr_1fr_2fr_1.5fr_auto] sm:items-end">
          <div className="space-y-1">
            <Label htmlFor="rule-network">Address or network</Label>
            <Input id="rule-network" ref={networkInput} className="font-mono" placeholder="203.0.113.0/24" value={network} onChange={(e) => setNetwork(e.target.value)} />
          </div>
          <div className="space-y-1">
            <Label htmlFor="rule-action">Action</Label>
            <Select value={action} onValueChange={(v) => setAction(v as 'allow' | 'deny')}>
              <SelectTrigger id="rule-action"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="allow">Allow</SelectItem>
                <SelectItem value="deny">Deny</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className="space-y-1">
            <Label htmlFor="rule-note">Note</Label>
            <Input id="rule-note" value={note} onChange={(e) => setNote(e.target.value)} />
          </div>
          <div className="space-y-1">
            <Label htmlFor="rule-expires">Expires (empty: never)</Label>
            <Input id="rule-expires" type="datetime-local" value={expires} onChange={(e) => setExpires(e.target.value)} />
          </div>
          <div className="flex gap-2">
            <Button onClick={() => add.mutate()} disabled={!network.trim() || add.isPending} className="gap-1">
              {editing ? <><Pencil className="h-4 w-4" /> Save rule</> : <><Plus className="h-4 w-4" /> Add rule</>}
            </Button>
            {editing && <Button variant="outline" onClick={clear}>Cancel</Button>}
          </div>
        </div>
        {error && <p className="text-sm text-destructive" role="alert">{error}</p>}
        {(rules.data ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Network</TableHead>
                  <TableHead>Action</TableHead>
                  <TableHead>Note</TableHead>
                  <TableHead>Expires</TableHead>
                  <TableHead>By</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {(rules.data ?? []).map((r) => (
                  <TableRow key={r.id}>
                    <TableCell className="font-mono text-xs">{r.network}</TableCell>
                    <TableCell>
                      <Badge variant={r.action === 'deny' ? 'destructive' : 'success'}>{r.action}</Badge>
                      {!r.active && <Badge variant="outline" className="ml-2">expired</Badge>}
                    </TableCell>
                    <TableCell>{r.note ?? ''}</TableCell>
                    <TableCell>{r.expires_at ? formatDateTime(r.expires_at) : 'Never'}</TableCell>
                    <TableCell>{r.created_by ?? ''}</TableCell>
                    <TableCell className="whitespace-nowrap">
                      <Button size="icon" variant="ghost" aria-label={`Edit the rule for ${r.network}`} onClick={() => edit(r)}>
                        <Pencil className="h-4 w-4" />
                      </Button>
                      <Button size="icon" variant="ghost" aria-label={`Remove the rule for ${r.network}`}
                        onClick={() => { if (editing === r.id) clear(); remove.mutate(r.id) }}>
                        <Trash2 className="h-4 w-4" />
                      </Button>
                    </TableCell>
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

const PAGE_SIZES = [10, 25, 50, 100]

/**
 * A list read a page at a time by cursor: the size chosen, the cursors of
 * the pages seen so far (to go back), and the page shown. Starts again at
 * the first page when `key` (the filters) or the size changes.
 */
function usePaged<T>(key: unknown[], fetch: (cursor: string | undefined, size: number) => Promise<Page<T>>) {
  const [size, setSize] = useState(25)
  const [cursors, setCursors] = useState<(string | undefined)[]>([undefined])
  const index = cursors.length - 1
  const keyText = JSON.stringify(key)
  useEffect(() => { setCursors([undefined]) }, [keyText, size])
  const page = useQuery({
    queryKey: [...key, size, cursors[index]],
    queryFn: () => fetch(cursors[index], size),
    placeholderData: (previous) => previous,
  })
  return {
    rows: page.data?.data ?? [],
    loading: page.isLoading,
    pager: {
      index,
      size,
      total: page.data?.total ?? null,
      hasNext: !!page.data?.next_cursor,
      onSize: setSize,
      onPrev: () => setCursors((c) => (c.length > 1 ? c.slice(0, -1) : c)),
      onNext: () => {
        const next = page.data?.next_cursor
        if (next) setCursors((c) => [...c, next])
      },
    },
  }
}

type PagerProps = {
  index: number
  size: number
  total: number | null
  hasNext: boolean
  onSize: (n: number) => void
  onPrev: () => void
  onNext: () => void
}

/** Rows per page, where we are, and back and forward. */
function Pager({ index, size, total, hasNext, onSize, onPrev, onNext, label }: PagerProps & { label: string }) {
  const pages = total != null ? Math.max(1, Math.ceil(total / size)) : null
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 text-sm">
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground">Rows per page</span>
        <Select value={String(size)} onValueChange={(v) => onSize(Number(v))}>
          <SelectTrigger className="h-8 w-20" aria-label={`${label}: rows per page`}><SelectValue /></SelectTrigger>
          <SelectContent>
            {PAGE_SIZES.map((n) => <SelectItem key={n} value={String(n)}>{n}</SelectItem>)}
          </SelectContent>
        </Select>
      </div>
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground" role="status">
          Page {index + 1}{pages != null ? ` of ${pages}` : ''}{total != null ? ` · ${total} in all` : ''}
        </span>
        <Button size="sm" variant="outline" onClick={onPrev} disabled={index === 0} aria-label={`${label}: previous page`}>
          <ChevronLeft className="h-4 w-4" />
        </Button>
        <Button size="sm" variant="outline" onClick={onNext} disabled={!hasNext} aria-label={`${label}: next page`}>
          <ChevronRight className="h-4 w-4" />
        </Button>
      </div>
    </div>
  )
}

/** Save everything the list's filters match, as CSV or JSON Lines. */
function ExportButtons({ label, onExport }: { label: string; onExport: (format: 'csv' | 'jsonl') => Promise<void> }) {
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const run = async (format: 'csv' | 'jsonl') => {
    setBusy(true)
    setError('')
    try {
      await onExport(format)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The export failed')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex items-center gap-2">
      <Button size="sm" variant="outline" disabled={busy} onClick={() => run('csv')} aria-label={`Export ${label} as CSV`}>
        <Download className="mr-1 h-4 w-4" /> CSV
      </Button>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => run('jsonl')} aria-label={`Export ${label} as JSON Lines`}>
        <Download className="mr-1 h-4 w-4" /> JSON
      </Button>
      {error && <span className="text-sm text-destructive" role="alert">{error}</span>}
    </div>
  )
}

function HistoryCard({ onCreateRule }: { onCreateRule: (d: Omit<RuleDraft, 'seq'>) => void }) {
  const [source, setSource] = useState('')
  const search = source.trim() || undefined
  const { rows, pager } = usePaged(['sign-in-security', 'history', search],
    (cursor, size) => signInSecurity.history(search, cursor, size))
  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <CardTitle>History</CardTitle>
            <CardDescription>Every block, newest first, kept 90 days.</CardDescription>
          </div>
          <ExportButtons label="the block history" onExport={(format) => signInSecurity.exportHistory(format, search)} />
        </div>
      </CardHeader>
      <CardContent className="space-y-3">
        <Input aria-label="Search by address" placeholder="Search by address" className="max-w-xs font-mono"
          value={source} onChange={(e) => setSource(e.target.value)} />
        {rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">No blocks recorded.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table aria-label="Block history">
              <TableHeader>
                <TableRow>
                  <TableHead>Blocked</TableHead>
                  <TableHead>Source</TableHead>
                  <TableHead>Node</TableHead>
                  <TableHead>Failures</TableHead>
                  <TableHead>Usernames tried</TableHead>
                  <TableHead>Until</TableHead>
                  <TableHead>Rule</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((b) => (
                  <TableRow key={b.id}>
                    <TableCell>{b.blocked_at ? formatDateTime(b.blocked_at) : ''}</TableCell>
                    <TableCell className="font-mono text-xs">{b.source}</TableCell>
                    <TableCell>{b.node ?? ''}</TableCell>
                    <TableCell><Count block={b} /><Repeat n={b.repeat} /></TableCell>
                    <TableCell className="font-mono text-xs">{b.usernames.join(', ')}</TableCell>
                    <TableCell>
                      {b.unblocked_at
                        ? <span>Lifted by {b.unblocked_by ?? 'someone'}</span>
                        : formatDateTime(b.until)}
                    </TableCell>
                    <TableCell><RuleCell block={b} onCreate={onCreateRule} /></TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
        <Pager label="Block history" {...pager} />
      </CardContent>
    </Card>
  )
}

function LockedCard() {
  const queryClient = useQueryClient()
  const locked = useQuery({ queryKey: ['sign-in-security', 'locked'], queryFn: signInSecurity.lockedAccounts })
  const unlock = useMutation({
    mutationFn: ({ tenant, username }: { tenant: string; username: string }) => signInSecurity.unlock(tenant, username),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['sign-in-security', 'locked'] }),
  })
  const list = locked.data ?? []
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><LockOpen className="h-5 w-5" /> Locked accounts</CardTitle>
        <CardDescription>Accounts locked now for failing web sign-in, in every tenant.</CardDescription>
      </CardHeader>
      <CardContent>
        {list.length === 0 ? (
          <p className="text-sm text-muted-foreground">No account is locked.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table aria-label="Locked accounts">
              <TableHeader>
                <TableRow>
                  <TableHead>User</TableHead>
                  <TableHead>Tenant</TableHead>
                  <TableHead>Failed attempts</TableHead>
                  <TableHead>From</TableHead>
                  <TableHead>Locked until</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {list.map((a) => (
                  <TableRow key={a.user_id}>
                    <TableCell>{a.username}</TableCell>
                    <TableCell className="font-mono text-xs">{a.tenant_id}</TableCell>
                    <TableCell>{a.failed_attempts}</TableCell>
                    <TableCell className="font-mono text-xs">{a.source_ips.length ? a.source_ips.join(', ') : 'not known'}</TableCell>
                    <TableCell>{formatDateTime(a.locked_until)}</TableCell>
                    <TableCell>
                      <Button size="sm" variant="outline" aria-label={`Unlock ${a.username}`}
                        onClick={() => unlock.mutate({ tenant: a.tenant_id, username: a.username })}>
                        Unlock
                      </Button>
                    </TableCell>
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

function WebSourcesCard() {
  const queryClient = useQueryClient()
  const sources = useQuery({ queryKey: ['sign-in-security', 'web-sources'], queryFn: signInSecurity.webSources, refetchInterval: 10_000 })
  const unblock = useMutation({
    mutationFn: signInSecurity.unblockWebSource,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['sign-in-security'] }),
  })
  const list = sources.data ?? []
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><Ban className="h-5 w-5" /> Addresses refused sign-in</CardTitle>
        <CardDescription>Addresses that failed web sign-in too often, whatever names they tried.</CardDescription>
      </CardHeader>
      <CardContent>
        {list.length === 0 ? (
          <p className="text-sm text-muted-foreground">No address is refused.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table aria-label="Addresses refused sign-in">
              <TableHeader>
                <TableRow>
                  <TableHead>Address</TableHead>
                  <TableHead>Failures</TableHead>
                  <TableHead>Names tried</TableHead>
                  <TableHead>Refused for</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {list.map((s) => (
                  <TableRow key={s.source}>
                    <TableCell className="font-mono text-xs">{s.source}</TableCell>
                    <TableCell>{s.failures}</TableCell>
                    <TableCell className="font-mono text-xs">{s.usernames.join(', ')}</TableCell>
                    <TableCell>{left(s.secs_left)}</TableCell>
                    <TableCell>
                      <Button size="sm" variant="outline" aria-label={`Let ${s.source} sign in`} onClick={() => unblock.mutate(s.source)}>
                        Unblock
                      </Button>
                    </TableCell>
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

const KIND_LABEL: Record<LockoutKind, string> = {
  account: 'Account',
  unknown_account: 'No such account',
  source: 'Address',
}

function LockoutHistoryCard() {
  const [view, setView] = useState<'summary' | 'every'>('summary')
  const [kind, setKind] = useState<'all' | LockoutKind>('all')
  const [subject, setSubject] = useState('')
  const filter = { kind: kind === 'all' ? undefined : kind, subject: subject.trim() || undefined }
  const summary = usePaged(['sign-in-security', 'lockouts', 'summary'],
    (cursor, size) => signInSecurity.lockoutSummary(cursor, size))
  const every = usePaged(['sign-in-security', 'lockouts', filter],
    (cursor, size) => signInSecurity.lockouts(filter, cursor, size))
  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <CardTitle className="flex items-center gap-2"><History className="h-5 w-5" /> Lockout history</CardTitle>
            <CardDescription>
              Every web sign-in lockout, kept 90 days: accounts, names with no account, and addresses, with where the
              failures came from.
            </CardDescription>
          </div>
          <ExportButtons label="the lockout history" onExport={(format) => signInSecurity.exportLockouts(format, filter)} />
        </div>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <Select value={view} onValueChange={(v) => setView(v as 'summary' | 'every')}>
            <SelectTrigger className="w-56" aria-label="Show"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="summary">By account or address</SelectItem>
              <SelectItem value="every">Every lockout</SelectItem>
            </SelectContent>
          </Select>
          {view === 'every' && (
            <>
              <Select value={kind} onValueChange={(v) => setKind(v as 'all' | LockoutKind)}>
                <SelectTrigger className="w-44" aria-label="Kind"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="all">Every kind</SelectItem>
                  <SelectItem value="account">Accounts</SelectItem>
                  <SelectItem value="unknown_account">No such account</SelectItem>
                  <SelectItem value="source">Addresses</SelectItem>
                </SelectContent>
              </Select>
              <Input aria-label="Search by name or address" placeholder="Search by name or address" className="max-w-xs font-mono"
                value={subject} onChange={(e) => setSubject(e.target.value)} />
            </>
          )}
        </div>
        {view === 'summary' ? (
          summary.rows.length === 0 ? (
            <p className="text-sm text-muted-foreground">No lockouts recorded.</p>
          ) : (
            <div className="overflow-x-auto">
              <Table aria-label="Lockouts by account or address">
                <TableHeader>
                  <TableRow>
                    <TableHead>Locked</TableHead>
                    <TableHead>Kind</TableHead>
                    <TableHead>Tenant</TableHead>
                    <TableHead>Times locked</TableHead>
                    <TableHead>Last locked</TableHead>
                    <TableHead>From</TableHead>
                    <TableHead>Names tried</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {summary.rows.map((r) => (
                    <TableRow key={`${r.kind}:${r.tenant_id ?? ''}:${r.subject}`}>
                      <TableCell className="font-mono text-xs">{r.subject}</TableCell>
                      <TableCell><Badge variant="outline">{KIND_LABEL[r.kind]}</Badge></TableCell>
                      <TableCell className="font-mono text-xs">{r.tenant_id ?? ''}</TableCell>
                      <TableCell>{r.times}</TableCell>
                      <TableCell>{formatDateTime(r.last_locked_at)}</TableCell>
                      <TableCell className="font-mono text-xs">{r.source_ips.join(', ')}</TableCell>
                      <TableCell className="font-mono text-xs">{r.usernames.join(', ')}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          )
        ) : every.rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">No lockouts recorded.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table aria-label="Every lockout">
              <TableHeader>
                <TableRow>
                  <TableHead>Locked at</TableHead>
                  <TableHead>Kind</TableHead>
                  <TableHead>Name or address</TableHead>
                  <TableHead>Tenant</TableHead>
                  <TableHead>Attempts</TableHead>
                  <TableHead>From</TableHead>
                  <TableHead>Names tried</TableHead>
                  <TableHead>Until</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {every.rows.map((l) => (
                  <TableRow key={l.id}>
                    <TableCell>{formatDateTime(l.locked_at)}</TableCell>
                    <TableCell><Badge variant="outline">{KIND_LABEL[l.kind]}</Badge></TableCell>
                    <TableCell className="font-mono text-xs">{l.username ?? l.source_ips[0] ?? ''}</TableCell>
                    <TableCell className="font-mono text-xs">{l.tenant_id ?? ''}</TableCell>
                    <TableCell>{l.attempts}</TableCell>
                    <TableCell className="font-mono text-xs">{l.source_ips.join(', ')}</TableCell>
                    <TableCell className="font-mono text-xs">{l.usernames.join(', ')}</TableCell>
                    <TableCell>
                      {l.unlocked_at
                        ? <span>Lifted by {l.unlocked_by ?? 'someone'}</span>
                        : formatDateTime(l.locked_until)}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
        {view === 'summary'
          ? <Pager label="Lockout summary" {...summary.pager} />
          : <Pager label="Every lockout" {...every.pager} />}
      </CardContent>
    </Card>
  )
}

export function SignInSecurityPage() {
  const [prefill, setPrefill] = useState<RuleDraft | null>(null)
  const createRule = (d: Omit<RuleDraft, 'seq'>) => setPrefill((p) => ({ ...d, seq: (p?.seq ?? 0) + 1 }))
  return (
    <div className="space-y-6">
      <div>
        <h1 className="flex items-center gap-2 text-3xl font-bold tracking-tight"><ShieldAlert className="h-7 w-7" /> Sign-in security</h1>
        <p className="text-muted-foreground">Who keeps failing to sign in, and what is done about it.</p>
      </div>
      <SettingsCard />
      <h2 className="text-xl font-semibold">SIP</h2>
      <BlockedCard onCreateRule={createRule} />
      <RulesCard prefill={prefill} />
      <HistoryCard onCreateRule={createRule} />
      <h2 className="text-xl font-semibold">Web sign-in</h2>
      <LockedCard />
      <WebSourcesCard />
      <LockoutHistoryCard />
    </div>
  )
}
