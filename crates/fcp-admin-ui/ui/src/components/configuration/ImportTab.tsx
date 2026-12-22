/**
 * Import and export, and the conflicts imports leave, on System ›
 * Configuration (docs/CONFIGURATION_IN_DATABASE.md §2.7): the whole
 * configuration downloaded as TOML (secrets only when asked); a document
 * (an export, or a service's file for its kind or one node) checked dry
 * first and then imported; and each disagreement settled by keeping the
 * value in force or setting one.
 */
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Download, Upload } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { settings, type SettingsConflict, type SettingsImport } from '@/api/endpoints'
import { draftWhere, kindLabel, show } from '@/lib/settingsForm'
import { formatDateTime } from '@/lib/utils'

const DOCUMENT = '__document'

function ExportCard() {
  const [secrets, setSecrets] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const download = async () => {
    setError(null)
    try {
      const url = await settings.exportUrl(secrets)
      const a = document.createElement('a')
      a.href = url
      a.download = secrets ? 'fcp-settings-with-secrets.toml' : 'fcp-settings.toml'
      document.body.appendChild(a)
      a.click()
      a.remove()
      setTimeout(() => URL.revokeObjectURL(url), 10_000)
    } catch (e) {
      setError((e as Error).message)
    }
  }
  return (
    <Card>
      <CardHeader>
        <CardTitle>Export</CardTitle>
        <CardDescription>
          The whole configuration as one TOML document, a table per layer, that Import takes back. A secret given as a
          reference is written as its reference; a sealed one only when asked.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-wrap items-center gap-4">
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={secrets} onChange={(e) => setSecrets(e.target.checked)} />
          Include sealed secrets (the file then holds them in the clear)
        </label>
        <Button onClick={() => void download()}><Download className="mr-2 h-4 w-4" />Download</Button>
        {error && <p className="text-sm text-destructive" role="alert">{error}</p>}
      </CardContent>
    </Card>
  )
}

function ImportResult({ r }: { r: SettingsImport }) {
  return (
    <div className="space-y-3 text-sm" aria-label="Import result">
      <p className="font-medium">
        {r.dry_run ? 'It would write' : 'Written'}: {r.writes.length} · unchanged: {r.unchanged.length} · left out: {r.skipped.length} · conflicts: {r.conflicts.length}
        {r.change && <> · change {r.change.id}</>}
        {r.already_imported && <> · imported before, not again</>}
      </p>
      {r.writes.length > 0 && (
        <Table>
          <TableHeader>
            <TableRow><TableHead>Where</TableHead><TableHead>Key</TableHead><TableHead>Value</TableHead></TableRow>
          </TableHeader>
          <TableBody>
            {r.writes.map((w) => (
              <TableRow key={`${w.layer}|${w.target}|${w.service}|${w.key}`}>
                <TableCell>{draftWhere(w)}</TableCell>
                <TableCell className="font-mono text-xs">{w.key}</TableCell>
                <TableCell className="font-mono text-xs">{w.secret ? (w.reference ? `reference ${w.reference}` : 'sealed') : show(w.value)}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
      {r.skipped.length > 0 && (
        <div>
          <p className="font-medium">Left out</p>
          <ul className="list-disc pl-5">{r.skipped.map((s) => <li key={s.key}><code>{s.key}</code>: {s.why}</li>)}</ul>
        </div>
      )}
      {r.conflicts.length > 0 && <p>Conflicts are listed below, to settle.</p>}
      {r.restart.length > 0 && (
        <p>Needs a restart: {r.restart.map((n) => `${n.node} (${n.keys.join(', ')})`).join('; ')}</p>
      )}
    </div>
  )
}

function ImportCard({ kinds }: { kinds: string[] }) {
  const queryClient = useQueryClient()
  const [toml, setToml] = useState('')
  const [kind, setKind] = useState(DOCUMENT)
  const [node, setNode] = useState('')
  const [lifelines, setLifelines] = useState(false)
  const [checked, setChecked] = useState<SettingsImport | null>(null)
  const body = (dry: boolean) => ({
    toml,
    kind: kind === DOCUMENT ? null : kind,
    node: kind !== DOCUMENT && node.trim() ? node.trim() : null,
    dry_run: dry,
    confirm_lifelines: lifelines,
  })
  const check = useMutation({ mutationFn: () => settings.import(body(true)), onSuccess: setChecked })
  const run = useMutation({
    mutationFn: () => settings.import(body(false)),
    onSuccess: (r) => { setChecked(r); void queryClient.invalidateQueries({ queryKey: ['settings'] }) },
  })
  const reset = () => { setChecked(null); check.reset(); run.reset() }
  const error = (check.error ?? run.error) as Error | null
  return (
    <Card>
      <CardHeader>
        <CardTitle>Import</CardTitle>
        <CardDescription>
          An export sets what it says, layer by layer, and removes nothing. A service&apos;s file is imported for its kind,
          or for one node. Checked first; nothing is saved until Import.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <Input
            type="file"
            accept=".toml,text/plain"
            aria-label="TOML file"
            className="max-w-xs"
            onChange={async (e) => {
              const file = e.target.files?.[0]
              if (file) { setToml(await file.text()); reset() }
            }}
          />
          <Select value={kind} onValueChange={(v) => { setKind(v); reset() }}>
            <SelectTrigger className="w-64" aria-label="What it is"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value={DOCUMENT}>An export</SelectItem>
              {kinds.map((k) => <SelectItem key={k} value={k}>A {kindLabel(k)} file</SelectItem>)}
            </SelectContent>
          </Select>
          {kind !== DOCUMENT && (
            <Input placeholder="Node id (none: the kind's)" aria-label="Node id" className="max-w-xs"
              value={node} onChange={(e) => { setNode(e.target.value); reset() }} />
          )}
        </div>
        <textarea
          aria-label="TOML"
          className="min-h-40 w-full rounded-md border border-input bg-background p-2 font-mono text-xs"
          placeholder="Choose a file, or paste TOML here"
          value={toml}
          onChange={(e) => { setToml(e.target.value); reset() }}
        />
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={lifelines} onChange={(e) => { setLifelines(e.target.checked); reset() }} />
          Write the admin&apos;s own listener and access too (left out otherwise)
        </label>
        <div className="flex gap-2">
          <Button requires="POST /system/settings/import" variant="outline" onClick={() => check.mutate()} disabled={!toml.trim() || check.isPending}>Check</Button>
          <Button requires="POST /system/settings/import" onClick={() => run.mutate()} disabled={!checked?.dry_run || run.isPending}>
            <Upload className="mr-2 h-4 w-4" />Import
          </Button>
        </div>
        {error && <p className="text-sm text-destructive" role="alert">{error.message}</p>}
        {checked && <ImportResult r={checked} />}
      </CardContent>
    </Card>
  )
}

function Conflict({ c }: { c: SettingsConflict }) {
  const queryClient = useQueryClient()
  const [value, setValue] = useState('')
  const settle = useMutation({
    mutationFn: (body: Parameters<typeof settings.settle>[1]) => settings.settle(c.id!, body),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: ['settings'] }),
  })
  return (
    <li className="space-y-2 py-3" data-conflict={c.key}>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <code className="font-semibold">{c.key}</code>
        <span className="text-muted-foreground">{draftWhere(c)}</span>
        <Badge variant={c.status === 'open' ? 'warning' : 'secondary'}>{c.status}</Badge>
        {c.found_at && <span className="text-xs text-muted-foreground">found {formatDateTime(c.found_at)}</span>}
      </div>
      <p className="text-sm">In force: <span className="font-mono">{c.secret ? 'hidden' : show(c.kept)}</span></p>
      <ul className="space-y-1 text-sm">
        {c.seen.map((s, i) => (
          <li key={i} className="flex flex-wrap items-center gap-2">
            <span className="text-muted-foreground">{s.source}{s.node ? ` (${s.node})` : ''}:</span>
            <span className="font-mono">{c.secret ? 'a different value' : show(s.value)}</span>
            {c.status === 'open' && !c.secret && (
              <Button requires="POST /system/settings/conflicts/:id/settle" size="sm" variant="outline" onClick={() => settle.mutate({ value: s.value })}>Use this</Button>
            )}
          </li>
        ))}
      </ul>
      {c.status === 'open' && (
        <div className="flex flex-wrap items-center gap-2">
          <Button requires="POST /system/settings/conflicts/:id/settle" size="sm" onClick={() => settle.mutate({ keep: true })} aria-label={`Keep ${c.key}`}>Keep the value in force</Button>
          {c.secret && (
            <>
              <Input type="password" placeholder="Or set a new value" aria-label={`New value for ${c.key}`} className="max-w-xs"
                value={value} onChange={(e) => setValue(e.target.value)} />
              <Button requires="POST /system/settings/conflicts/:id/settle" size="sm" variant="outline" disabled={!value} onClick={() => settle.mutate({ value })}>Set</Button>
            </>
          )}
        </div>
      )}
      {c.resolution && <p className="text-xs text-muted-foreground">Settled by {c.settled_by}: {c.resolution}{c.change_id ? `, change ${c.change_id}` : ''}</p>}
      {settle.error && <p className="text-sm text-destructive" role="alert">{(settle.error as Error).message}</p>}
    </li>
  )
}

export function ConflictsCard() {
  const [status, setStatus] = useState<'open' | 'settled' | 'all'>('open')
  const list = useQuery({ queryKey: ['settings', 'conflicts', status], queryFn: () => settings.conflicts(status) })
  return (
    <Card>
      <CardHeader>
        <CardTitle>Conflicts</CardTitle>
        <CardDescription>
          Where an import found a value that disagrees with the one in force. The value in force stands until settled.
        </CardDescription>
        <Select value={status} onValueChange={(v) => setStatus(v as typeof status)}>
          <SelectTrigger className="mt-2 w-40" aria-label="Conflicts shown"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="open">Open</SelectItem>
            <SelectItem value="settled">Settled</SelectItem>
            <SelectItem value="all">All</SelectItem>
          </SelectContent>
        </Select>
      </CardHeader>
      <CardContent>
        {list.isLoading && <p className="text-sm text-muted-foreground">Loading…</p>}
        {list.data?.length === 0 && <p className="text-sm text-muted-foreground">None.</p>}
        <ul className="divide-y" aria-label="Conflicts">
          {(list.data ?? []).map((c) => <Conflict key={c.id ?? c.key} c={c} />)}
        </ul>
      </CardContent>
    </Card>
  )
}

export function ImportTab({ kinds }: { kinds: string[] }) {
  return (
    <div className="space-y-4">
      <ExportCard />
      <ImportCard kinds={kinds} />
    </div>
  )
}
