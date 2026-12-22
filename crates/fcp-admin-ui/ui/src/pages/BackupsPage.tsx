// Backups from the admin (docs/SCHEDULED_BACKUPS.md B2, B3a): where snapshots
// go (SFTP or an S3-compatible bucket), when, how many are kept, a test and
// "Back up now", every run, the master key downloaded once, and a snapshot
// downloaded for restore.sh. Platform
// administrators only; fcp-backup does the work.
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, Archive, Download, History, KeyRound, Pencil, Play, Plus, RotateCcw, ShieldCheck, Trash2 } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { backups, cluster, tenants } from '@/api/endpoints'
import type { BackupDestination, BackupDestinationRequest, BackupDownload, BackupRun, LostFile } from '@/types'
import { formatDateTime } from '@/lib/utils'
import { useIsPlatformAdmin } from '@/components/TenantSelector'

const bytes = (n: number) => {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
  let v = n
  let u = 0
  while (v >= 1024 && u < units.length - 1) { v /= 1024; u++ }
  return u === 0 ? `${n} B` : `${v.toFixed(1)} ${units[u]}`
}

const runBadge = (r?: BackupRun | null) => {
  if (!r) return <Badge variant="outline">Never run</Badge>
  switch (r.state) {
    case 'succeeded': return <Badge variant="success">Succeeded</Badge>
    case 'failed': return <Badge variant="destructive">Failed</Badge>
    case 'running': return <Badge variant="warning">Running</Badge>
    default: return <Badge variant="secondary">Waiting</Badge>
  }
}

/** A destination's snapshots, each downloadable in backup.sh's layout for
 *  restore.sh on any host (B3a). A point that does not hold the master key,
 *  restored where this system's key is another, needs the key file. */
function SnapshotsDialog({ destination, onClose }: { destination: BackupDestination | null; onClose: () => void }) {
  const snaps = useQuery({
    queryKey: ['backups', 'snapshots', destination?.id],
    queryFn: () => backups.snapshots(destination!.id),
    enabled: destination != null,
    retry: false,
  })
  const [run, setRun] = useState<string | null>(null)
  const [keyFile, setKeyFile] = useState('')
  const [passphrase, setPassphrase] = useState('')
  const [building, setBuilding] = useState<BackupDownload | null>(null)
  const [error, setError] = useState<string | null>(null)
  const follow = useQuery({
    queryKey: ['backups', 'download', building?.id],
    queryFn: () => backups.downloadState(building!.id),
    enabled: building != null,
    refetchInterval: (q) => (q.state.data?.state ?? 'building') === 'building' ? 2000 : false,
  })
  const state = follow.data ?? building
  const start = useMutation({
    mutationFn: () => backups.download(destination!.id, run!, keyFile.trim() ? { key_file: keyFile, passphrase } : {}),
    onSuccess: (d) => { setError(null); setBuilding(d) },
    onError: (e) => setError((e as Error).message),
  })
  const caps = useQuery({ queryKey: ['backups', 'capabilities'], queryFn: backups.capabilities, enabled: destination != null })
  const [putBack, setPutBack] = useState<string | null>(null)
  const restoreVolume = useMutation({
    mutationFn: (volume: string) => backups.restoreVolume(destination!.id, run!, volume),
    onSuccess: (r, volume) => { setError(null); setPutBack(`${volume}: missing files put back (${r.restored.filter((f) => f.present).length} checked)`) },
    onError: (e) => setError((e as Error).message),
  })
  const chosen = (snaps.data ?? []).find((p) => p.run === run)
  const [typed, setTyped] = useState('')
  const queryClient = useQueryClient()
  const whole = useMutation({
    mutationFn: () => backups.restoreSystem(destination!.id, run!, keyFile.trim() ? { confirm: typed, key_file: keyFile, passphrase } : { confirm: typed }),
    onSuccess: (job) => { setError(null); queryClient.setQueryData(['backups', 'restore'], job); close() },
    onError: (e) => setError((e as Error).message),
  })
  const close = () => { setRun(null); setBuilding(null); setKeyFile(''); setPassphrase(''); setError(null); setPutBack(null); setTyped(''); onClose() }
  return (
    <Dialog open={destination != null} onOpenChange={(o) => { if (!o) close() }}>
      <DialogContent className="max-h-[90vh] max-w-3xl overflow-y-auto">
        <DialogHeader>
          <DialogTitle>Snapshots in {destination?.name}</DialogTitle>
          <DialogDescription>
            Download one to restore with <code>restore.sh</code> on any host: the database, every volume and the
            key, checksummed, as <code>backup.sh</code> writes them.
          </DialogDescription>
        </DialogHeader>
        {snaps.isLoading && <p className="text-sm text-muted-foreground">Asking the destination…</p>}
        {snaps.error && <p className="text-sm text-destructive">{(snaps.error as Error).message}</p>}
        {(snaps.data ?? []).length === 0 && snaps.isSuccess && <p className="text-sm text-muted-foreground">No snapshots yet.</p>}
        {(snaps.data ?? []).length > 0 && (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Taken</TableHead>
                <TableHead>Release</TableHead>
                <TableHead>Holds</TableHead>
                <TableHead className="text-right" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {(snaps.data ?? []).map((p) => (
                <TableRow key={p.run} data-state={run === p.run ? 'selected' : undefined}>
                  <TableCell>{formatDateTime(p.time)}</TableCell>
                  <TableCell>{p.release ?? '—'}</TableCell>
                  <TableCell className="text-xs">{['database', ...p.volumes].join(', ')}</TableCell>
                  <TableCell className="text-right">
                    <Button variant={run === p.run ? 'default' : 'outline'} size="sm" aria-label={`Choose the snapshot of ${p.time}`}
                      onClick={() => { setRun(p.run); setBuilding(null) }}>
                      Choose
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
        {run && (
          <div className="space-y-3 rounded border p-3">
            <div className="space-y-1">
              <Label htmlFor="bk-keyfile">Key file (if this system's master key is not the snapshot's)</Label>
              <textarea id="bk-keyfile" className="h-24 w-full rounded border bg-background p-2 font-mono text-xs"
                placeholder="-----BEGIN AGE ENCRYPTED FILE-----" value={keyFile} onChange={(e) => setKeyFile(e.target.value)} />
              <Input type="file" aria-label="Key file to read" onChange={async (e) => {
                const f = e.target.files?.[0]
                if (f) setKeyFile(await f.text())
              }} />
            </div>
            {keyFile.trim() && (
              <div className="space-y-1">
                <Label htmlFor="bk-pass">Its passphrase</Label>
                <Input id="bk-pass" type="password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />
              </div>
            )}
            {chosen && chosen.volumes.length > 0 && (
              <div className="space-y-1">
                <Label>Put back missing files</Label>
                <p className="text-xs text-muted-foreground">
                  {caps.data?.file_restores
                    ? 'Files the volume no longer has come back; nothing there now is overwritten. Files removed on purpose come back too.'
                    : 'Restores are off: start fcp-backup with docker-compose.restore.yml to put files back here.'}
                </p>
                <div className="flex flex-wrap gap-1">
                  {chosen.volumes.filter((v) => v !== 'fcp-certs').map((v) => (
                    <Button key={v} requires="POST /system/backups/destinations/:id/snapshots/:run/restore-files" variant="outline" size="sm" aria-label={`Put back ${v}`}
                      disabled={!caps.data?.file_restores || restoreVolume.isPending}
                      onClick={() => { if (confirm(`Put back every file ${v} is missing from this backup?`)) restoreVolume.mutate(v) }}>
                      <RotateCcw className="mr-1 h-3 w-3" /> {v}
                    </Button>
                  ))}
                </div>
                {putBack && <p className="text-sm">{putBack}</p>}
              </div>
            )}
            {chosen && (
              <div className="space-y-2 rounded border border-destructive/40 p-3">
                <Label className="flex items-center gap-2 text-destructive"><AlertTriangle className="h-4 w-4" /> Restore the whole system to this point</Label>
                <p className="text-xs text-muted-foreground">
                  Every service is drained and stopped, this admin with them. The database is replaced by this point's,
                  the old one kept beside it under another name, and every volume ({chosen.volumes.join(', ') || 'none'}) is
                  made as the point holds it: what came after {formatDateTime(chosen.time)} is gone. The page comes back when the admin does.
                </p>
                {caps.data?.full_restore ? (
                  <>
                    <Label htmlFor="bk-confirm">Type the point's time to confirm: <code>{chosen.time}</code></Label>
                    <Input id="bk-confirm" value={typed} onChange={(e) => setTyped(e.target.value)} />
                    <Button requires="POST /system/backups/destinations/:id/snapshots/:run/restore-system" variant="destructive" size="sm" disabled={typed !== chosen.time || whole.isPending} onClick={() => whole.mutate()}>
                      Restore the system
                    </Button>
                  </>
                ) : (
                  <p className="text-xs">Restores of the whole system are off: start fcp-backup with docker-compose.restore.yml.</p>
                )}
              </div>
            )}
            {error && <p className="text-sm text-destructive">{error}</p>}
            {state?.state === 'building' && <p className="text-sm text-muted-foreground">Putting the download together…</p>}
            {state?.state === 'failed' && <p className="text-sm text-destructive">{state.error}</p>}
            {state?.state === 'ready' && state.file_url && (
              <p className="text-sm">
                Ready{state.size != null && ` (${bytes(state.size)})`}:{' '}
                <a className="font-medium underline" href={state.file_url} download>save it</a>. The link works once.
              </p>
            )}
          </div>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={close}>Close</Button>
          <Button requires="POST /system/backups/destinations/:id/snapshots/:run/download" disabled={!run || start.isPending || state?.state === 'building'} onClick={() => start.mutate()}>
            <Download className="mr-2 h-4 w-4" /> Make the download
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** The master key, downloaded once wrapped in a passphrase (Q4). */
/** Whether a recovery key is set (docs/ENCRYPTION.md, "The recovery key"). */
function RecoveryKeyLine({ recipient }: { recipient?: string | null }) {
  return recipient ? (
    <div>
      <span className="text-muted-foreground">Recovery key: </span>
      <code className="break-all">{recipient}</code>
    </div>
  ) : (
    <div className="text-muted-foreground">
      No recovery key: set <code>FCP_RECOVERY_RECIPIENT</code> to have a way back to the secrets that does not depend
      on this key.
    </div>
  )
}

function KeyCard() {
  const queryClient = useQueryClient()
  const status = useQuery({ queryKey: ['backups', 'key'], queryFn: backups.keyStatus })
  const [open, setOpen] = useState(false)
  const [phrase, setPhrase] = useState('')
  const [again, setAgain] = useState('')
  const [error, setError] = useState<string | null>(null)
  const download = useMutation({
    mutationFn: () => backups.exportKey(phrase),
    onSuccess: (url) => {
      const a = document.createElement('a')
      a.href = url
      a.download = `fcp-master-key-${(status.data?.kek_id ?? 'key').replace(/:/g, '-')}.age`
      a.click()
      URL.revokeObjectURL(url)
      setOpen(false)
      setPhrase('')
      setAgain('')
      setError(null)
      queryClient.invalidateQueries({ queryKey: ['backups', 'key'] })
    },
    onError: (e) => setError((e as Error).message),
  })
  const s = status.data
  if (!s) return null
  if (!s.exportable) {
    return (
      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2"><KeyRound className="h-5 w-5" /> The master key</CardTitle>
          <CardDescription>
            {s.provider === 'none'
              ? 'Encryption at rest is off: nothing sealed needs a key to restore.'
              : `The master key is in ${s.provider === 'gcp-kms' ? 'Cloud KMS' : 'AWS KMS'} and never leaves it. A restore opens the key ring through the same key, so the restoring system's account must be granted on it.`}
          </CardDescription>
        </CardHeader>
        {s.provider !== 'none' && (
          <CardContent className="space-y-1 text-sm">
            {s.kms_key && (
              <div>
                <span className="text-muted-foreground">Key: </span>
                <code className="break-all">{s.kms_key}</code>
              </div>
            )}
            <RecoveryKeyLine recipient={s.recovery_recipient} />
          </CardContent>
        )}
      </Card>
    )
  }
  const needed = !s.last_exported_at
  return (
    <Card className={needed ? 'border-amber-500' : undefined}>
      <CardHeader className="flex flex-row items-start justify-between space-y-0">
        <div>
          <CardTitle className="flex items-center gap-2"><KeyRound className="h-5 w-5" /> The master key</CardTitle>
          <CardDescription>
            Snapshots do not hold the key that opens their sealed secrets. Keep a copy off this machine, apart from
            the backups: a restore needs it.
          </CardDescription>
        </div>
        <Button requires="POST /system/backups/key" variant={needed ? 'default' : 'outline'} size="sm" onClick={() => setOpen(true)}>
          <Download className="mr-2 h-4 w-4" /> {needed ? 'Download your master key' : 'Download again'}
        </Button>
      </CardHeader>
      <CardContent className="text-sm text-muted-foreground">
        {needed
          ? 'Not downloaded yet.'
          : `Downloaded ${formatDateTime(s.last_exported_at!)} by ${s.last_exported_by}.`}
        {' '}Key {s.kek_id}.
        <RecoveryKeyLine recipient={s.recovery_recipient} />
      </CardContent>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Download the master key</DialogTitle>
            <DialogDescription>
              The file is wrapped in this passphrase (an age file: <code>age -d</code> opens it too). The passphrase is
              kept nowhere; without it the file is useless.
            </DialogDescription>
          </DialogHeader>
          <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); download.mutate() }}>
            <div className="space-y-1">
              <Label htmlFor="key-phrase">Passphrase</Label>
              <Input id="key-phrase" type="password" autoComplete="new-password" value={phrase} onChange={(e) => setPhrase(e.target.value)} />
            </div>
            <div className="space-y-1">
              <Label htmlFor="key-phrase-again">Passphrase again</Label>
              <Input id="key-phrase-again" type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />
            </div>
            {phrase && again && phrase !== again && <p className="text-sm text-destructive">The passphrases differ.</p>}
            {error && <p className="text-sm text-destructive">{error}</p>}
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setOpen(false)}>Cancel</Button>
              <Button type="submit" disabled={phrase.length < 12 || phrase !== again || download.isPending}>Download</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </Card>
  )
}

interface Draft {
  id?: string
  name: string
  type: 'sftp' | 's3' | 'directory' | 'rest' | 'rclone'
  url: string
  username: string
  rest_password: string
  has_rest_password: boolean
  remote: string
  rclone_config: string
  has_config: boolean
  host: string
  port: string
  user: string
  path: string
  private_key: string
  has_private_key: boolean
  endpoint: string
  bucket: string
  region: string
  prefix: string
  access_key_id: string
  secret_access_key: string
  has_secret: boolean
  password: string
  time_of_day: string
  cron: string
  daily: string
  weekly: string
  monthly: string
  include_key: boolean
  enabled: boolean
}

const empty: Draft = {
  name: '', type: 'sftp', host: '', port: '22', user: '', path: '', private_key: '', has_private_key: false,
  endpoint: '', bucket: '', region: '', prefix: '', access_key_id: '', secret_access_key: '', has_secret: false,
  url: '', username: '', rest_password: '', has_rest_password: false, remote: '', rclone_config: '', has_config: false,
  password: '', time_of_day: '02:00', cron: '', daily: '7', weekly: '4', monthly: '12', include_key: false, enabled: true,
}

const draftOf = (d: BackupDestination): Draft => {
  const t = d.target
  return {
    ...empty,
    id: d.id,
    name: d.name,
    type: t.type,
    ...(t.type === 'sftp'
      ? { host: t.host, port: String(t.port), user: t.user, path: t.path, has_private_key: t.has_private_key }
      : t.type === 's3'
        ? { endpoint: t.endpoint, bucket: t.bucket, region: t.region ?? '', prefix: t.prefix ?? '',
            access_key_id: t.access_key_id, has_secret: t.has_secret_access_key }
        : t.type === 'directory'
          ? { path: t.path }
          : t.type === 'rest'
            ? { url: t.url, username: t.username ?? '', has_rest_password: t.has_password }
            : { remote: t.remote, has_config: t.has_config }),
    time_of_day: d.schedule.time_of_day ?? '',
    cron: d.schedule.cron ?? '',
    daily: String(d.keep.daily), weekly: String(d.keep.weekly), monthly: String(d.keep.monthly),
    include_key: d.include_key,
    enabled: d.enabled,
  }
}

const requestOf = (d: Draft): BackupDestinationRequest => ({
  name: d.name,
  target: d.type === 'sftp'
    ? { type: 'sftp', host: d.host, port: Number(d.port) || 22, user: d.user, path: d.path, private_key: d.private_key || null }
    : d.type === 's3'
      ? { type: 's3', endpoint: d.endpoint, bucket: d.bucket, region: d.region || null, prefix: d.prefix || null,
          access_key_id: d.access_key_id, secret_access_key: d.secret_access_key || null }
      : d.type === 'directory'
        ? { type: 'directory', path: d.path }
        : d.type === 'rest'
          ? { type: 'rest', url: d.url, username: d.username || null, password: d.rest_password || null }
          : { type: 'rclone', remote: d.remote, config: d.rclone_config || null },
  password: d.password || null,
  schedule: { time_of_day: d.time_of_day || null, cron: d.cron.trim() || null },
  keep: { daily: Number(d.daily) || 0, weekly: Number(d.weekly) || 0, monthly: Number(d.monthly) || 0 },
  include_key: d.include_key,
  enabled: d.enabled,
})

function DestinationDialog({ draft, setDraft, onSaved }: {
  draft: Draft | null
  setDraft: (d: Draft | null) => void
  onSaved: (made: BackupDestination) => void
}) {
  const [error, setError] = useState<string | null>(null)
  const save = useMutation({
    mutationFn: (d: Draft) => (d.id ? backups.update(d.id, requestOf(d)) : backups.create(requestOf(d))),
    onSuccess: (made) => { setError(null); setDraft(null); onSaved(made) },
    onError: (e) => setError((e as Error).message),
  })
  const set = (patch: Partial<Draft>) => draft && setDraft({ ...draft, ...patch })
  return (
    <Dialog open={draft != null} onOpenChange={(o) => { if (!o) setDraft(null) }}>
      <DialogContent className="max-h-[90vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{draft?.id ? 'Edit destination' : 'Add a destination'}</DialogTitle>
          <DialogDescription>Snapshots are encrypted with the repository password before they leave this machine.</DialogDescription>
        </DialogHeader>
        {draft && (
          <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); save.mutate(draft) }}>
            <div className="space-y-1">
              <Label htmlFor="dest-name">Name</Label>
              <Input id="dest-name" value={draft.name} onChange={(e) => set({ name: e.target.value })} required />
            </div>
            <div className="space-y-1">
              <Label htmlFor="dest-type">Where</Label>
              <Select value={draft.type} onValueChange={(v) => set({ type: v as Draft['type'] })} disabled={!!draft.id}>
                <SelectTrigger id="dest-type"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="sftp">SFTP server</SelectItem>
                  <SelectItem value="s3">S3-compatible bucket</SelectItem>
                  <SelectItem value="directory">A directory (a share or a disk)</SelectItem>
                  <SelectItem value="rest">restic REST server</SelectItem>
                  <SelectItem value="rclone">rclone remote</SelectItem>
                </SelectContent>
              </Select>
            </div>
            {draft.type === 'sftp' && (
              <>
                <div className="grid gap-2 sm:grid-cols-[1fr_6rem]">
                  <div className="space-y-1">
                    <Label htmlFor="dest-host">Host</Label>
                    <Input id="dest-host" value={draft.host} onChange={(e) => set({ host: e.target.value })} required />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="dest-port">Port</Label>
                    <Input id="dest-port" inputMode="numeric" value={draft.port} onChange={(e) => set({ port: e.target.value })} />
                  </div>
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <div className="space-y-1">
                    <Label htmlFor="dest-user">User</Label>
                    <Input id="dest-user" value={draft.user} onChange={(e) => set({ user: e.target.value })} required />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="dest-path">Directory</Label>
                    <Input id="dest-path" placeholder="/srv/fcp" value={draft.path} onChange={(e) => set({ path: e.target.value })} required />
                  </div>
                </div>
                <div className="space-y-1">
                  <Label htmlFor="dest-key">Private key</Label>
                  <textarea id="dest-key" className="min-h-24 w-full rounded-md border bg-background p-2 font-mono text-xs"
                    placeholder={draft.has_private_key ? 'Kept — paste a new one to replace it' : '-----BEGIN OPENSSH PRIVATE KEY-----'}
                    value={draft.private_key} onChange={(e) => set({ private_key: e.target.value })} required={!draft.has_private_key} />
                  <p className="text-xs text-muted-foreground">The server's host key is pinned by the first test.</p>
                </div>
              </>
            )}
            {draft.type === 's3' && (
              <>
                <div className="space-y-1">
                  <Label htmlFor="dest-endpoint">Endpoint</Label>
                  <Input id="dest-endpoint" placeholder="https://s3.us-east-1.amazonaws.com" value={draft.endpoint}
                    onChange={(e) => set({ endpoint: e.target.value })} required />
                </div>
                <div className="grid gap-2 sm:grid-cols-3">
                  <div className="space-y-1">
                    <Label htmlFor="dest-bucket">Bucket</Label>
                    <Input id="dest-bucket" value={draft.bucket} onChange={(e) => set({ bucket: e.target.value })} required />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="dest-region">Region</Label>
                    <Input id="dest-region" value={draft.region} onChange={(e) => set({ region: e.target.value })} />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="dest-prefix">Folder</Label>
                    <Input id="dest-prefix" value={draft.prefix} onChange={(e) => set({ prefix: e.target.value })} />
                  </div>
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <div className="space-y-1">
                    <Label htmlFor="dest-key-id">Access key id</Label>
                    <Input id="dest-key-id" value={draft.access_key_id} onChange={(e) => set({ access_key_id: e.target.value })} required />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="dest-secret">Secret access key</Label>
                    <Input id="dest-secret" type="password" autoComplete="off" value={draft.secret_access_key}
                      placeholder={draft.has_secret ? 'Kept' : ''} required={!draft.has_secret}
                      onChange={(e) => set({ secret_access_key: e.target.value })} />
                  </div>
                </div>
              </>
            )}
            {draft.type === 'directory' && (
              <div className="space-y-1">
                <Label htmlFor="dest-dir">Directory in the backup service</Label>
                <Input id="dest-dir" placeholder="/mnt/backups/fcp" value={draft.path} onChange={(e) => set({ path: e.target.value })} required />
                <p className="text-xs text-muted-foreground">An NFS or SMB share or a disk, mounted into fcp-backup. Off this machine only if the mount is.</p>
              </div>
            )}
            {draft.type === 'rest' && (
              <>
                <div className="space-y-1">
                  <Label htmlFor="dest-url">Server URL</Label>
                  <Input id="dest-url" placeholder="https://backup.example.com:8000/fcp/" value={draft.url} onChange={(e) => set({ url: e.target.value })} required />
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <div className="space-y-1">
                    <Label htmlFor="dest-rest-user">User</Label>
                    <Input id="dest-rest-user" value={draft.username} onChange={(e) => set({ username: e.target.value })} />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="dest-rest-pass">Password</Label>
                    <Input id="dest-rest-pass" type="password" autoComplete="off" value={draft.rest_password}
                      placeholder={draft.has_rest_password ? 'Kept' : ''} onChange={(e) => set({ rest_password: e.target.value })} />
                  </div>
                </div>
                <p className="text-xs text-muted-foreground">Run the server with --append-only and a stolen password cannot delete what is there.</p>
              </>
            )}
            {draft.type === 'rclone' && (
              <>
                <div className="space-y-1">
                  <Label htmlFor="dest-remote">Remote</Label>
                  <Input id="dest-remote" placeholder="b2:bucket/fcp" value={draft.remote} onChange={(e) => set({ remote: e.target.value })} required />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="dest-rclone">rclone configuration</Label>
                  <textarea id="dest-rclone" className="min-h-24 w-full rounded-md border bg-background p-2 font-mono text-xs"
                    placeholder={draft.has_config ? 'Kept — paste a new one to replace it' : '[b2]\ntype = b2\naccount = …\nkey = …'}
                    value={draft.rclone_config} onChange={(e) => set({ rclone_config: e.target.value })} />
                  <p className="text-xs text-muted-foreground">The section that defines the remote, as rclone config writes it; sealed at rest.</p>
                </div>
              </>
            )}
            <div className="space-y-1">
              <Label htmlFor="dest-password">Repository password</Label>
              <Input id="dest-password" type="password" autoComplete="new-password" value={draft.password}
                placeholder={draft.id ? 'Kept' : 'Leave empty to have one made'} onChange={(e) => set({ password: e.target.value })} />
            </div>
            <div className="space-y-1">
              <Label htmlFor="dest-cron">Cron schedule (UTC, optional)</Label>
              <Input id="dest-cron" className="font-mono" placeholder="30 3 * * 0" value={draft.cron}
                onChange={(e) => set({ cron: e.target.value })} />
              <p className="text-xs text-muted-foreground">
                Five fields, minute hour day-of-month month day-of-week. When set it runs in place of the daily time:
                <span className="font-mono"> 30 3 * * 0</span> is Sundays at 03:30.
              </p>
            </div>
            <div className="grid gap-2 sm:grid-cols-4">
              <div className="space-y-1">
                <Label htmlFor="dest-time">Daily at (UTC)</Label>
                <Input id="dest-time" placeholder="02:00" value={draft.time_of_day} disabled={draft.cron.trim() !== ''}
                  onChange={(e) => set({ time_of_day: e.target.value })} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="dest-daily">Keep daily</Label>
                <Input id="dest-daily" inputMode="numeric" value={draft.daily} onChange={(e) => set({ daily: e.target.value })} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="dest-weekly">Weekly</Label>
                <Input id="dest-weekly" inputMode="numeric" value={draft.weekly} onChange={(e) => set({ weekly: e.target.value })} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="dest-monthly">Monthly</Label>
                <Input id="dest-monthly" inputMode="numeric" value={draft.monthly} onChange={(e) => set({ monthly: e.target.value })} />
              </div>
            </div>
            <label className="flex items-start gap-2 text-sm">
              <input type="checkbox" checked={draft.include_key} onChange={(e) => set({ include_key: e.target.checked })} />
              <span>Include the master key in each snapshot. One file then restores everything; whoever has the
                snapshots and the repository password has every tenant's secrets.</span>
            </label>
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={draft.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
              <span>Enabled (scheduled backups run)</span>
            </label>
            {error && <p className="text-sm text-destructive">{error}</p>}
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setDraft(null)}>Cancel</Button>
              <Button type="submit" disabled={save.isPending}>Save destination</Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}

/** A restore of the whole system, followed through the admin going away
 *  and coming back. */
function RestoreProgress() {
  const caps = useQuery({ queryKey: ['backups', 'capabilities'], queryFn: backups.capabilities })
  const job = useQuery({
    queryKey: ['backups', 'restore'],
    queryFn: backups.currentRestore,
    enabled: caps.data?.service === true,
    retry: false,
    refetchInterval: (q) => (q.state.data?.state === 'running' ? 3000 : false),
    // Kept while the admin is down part way through.
    refetchOnWindowFocus: false,
  })
  const j = job.data
  if (!j) return null
  const running = j.state === 'running'
  return (
    <Card>
      <CardHeader>
        <CardTitle>Restore of the whole system</CardTitle>
        <CardDescription>
          To the point of {formatDateTime(j.point_time)}, started {formatDateTime(j.started_at)}.{' '}
          {running ? (job.isError ? 'The admin is restarting as part of the restore; this page reconnects when it is back.' : 'Under way.')
            : j.state === 'succeeded' ? `Done ${j.finished_at ? formatDateTime(j.finished_at) : ''}.` : 'It failed.'}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-2 text-sm">
        <ol className="space-y-1">
          {j.steps.map((s) => (
            <li key={s.name} className="flex flex-wrap items-center gap-2">
              <Badge variant={s.state === 'done' ? 'success' : s.state === 'failed' ? 'destructive' : s.state === 'running' ? 'warning' : 'outline'}>{s.name}</Badge>
              {s.detail && <span className="text-muted-foreground">{s.detail}</span>}
            </li>
          ))}
        </ol>
        {j.error && <p className="text-destructive">{j.error}</p>}
        {j.previous_database && <p className="text-xs text-muted-foreground">The database as it was is kept as <code>{j.previous_database}</code>.</p>}
      </CardContent>
    </Card>
  )
}

/** Each site's own backups, as its link last said (B5): a site whose
 *  backups stopped is seen here without signing in to it. */
function SitesBackupsCard() {
  // Every tenant's sites (the platform's view), not the picked tenant's.
  const list = useQuery({
    queryKey: ['backups', 'sites'],
    queryFn: () => cluster.sites().then((r) => r.sites),
    retry: false,
  })
  const tenantList = useQuery({ queryKey: ['tenants'], queryFn: tenants.list, retry: false })
  const tenantName = (id: string) => tenantList.data?.find((t) => t.id === id)?.name ?? id
  const withBackups = (list.data ?? [])
  if (withBackups.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>Sites</CardTitle>
        <CardDescription>Each site backs itself up, set up on its own admin. This is what their links last said.</CardDescription>
      </CardHeader>
      <CardContent>
        <div className="overflow-x-auto">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Tenant</TableHead>
                <TableHead>Site</TableHead>
                <TableHead>Destination</TableHead>
                <TableHead>Last good backup</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {withBackups.flatMap((site) => (site.backups.length === 0
                ? [(
                  <TableRow key={site.id}>
                    <TableCell>{tenantName(site.tenant_id)}</TableCell>
                    <TableCell className="font-medium">{site.name}</TableCell>
                    <TableCell colSpan={2}><Badge variant="outline">No backups set up</Badge></TableCell>
                  </TableRow>
                )]
                : site.backups.map((b) => (
                  <TableRow key={`${site.id}:${b.destination_id}`}>
                    <TableCell>{tenantName(site.tenant_id)}</TableCell>
                    <TableCell className="font-medium">{site.name}</TableCell>
                    <TableCell>{b.name} <span className="text-xs text-muted-foreground">{b.kind}</span></TableCell>
                    <TableCell>
                      {b.overdue && <Badge variant="destructive" className="mr-2">Overdue</Badge>}
                      {b.last_success_at ? formatDateTime(b.last_success_at) : <span className="text-muted-foreground">Never</span>}
                    </TableCell>
                  </TableRow>
                ))))}
            </TableBody>
          </Table>
        </div>
      </CardContent>
    </Card>
  )
}

/** Whether restores are on, and how to turn them on. */
function RestoresCard() {
  const caps = useQuery({ queryKey: ['backups', 'capabilities'], queryFn: backups.capabilities })
  if (!caps.data) return null
  const c = caps.data
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><RotateCcw className="h-5 w-5" /> Restores</CardTitle>
        <CardDescription>
          {!c.service ? 'The backup service is not reachable from the admin ([backup] url).'
            : c.file_restores ? 'On: files can be put back from a snapshot, here and by tenant administrators.'
              : 'Off: the backup service reads every volume read-only, so nothing can be put back yet.'}
        </CardDescription>
      </CardHeader>
      {c.service && !c.file_restores && (
        <CardContent className="space-y-2 text-sm">
          <p>Switch them on for a restore, and off after:</p>
          <pre className="overflow-x-auto rounded bg-muted p-2 text-xs">docker compose -f docker-compose.yml -f docker-compose.restore.yml up -d fcp-backup</pre>
          {c.read_only.length > 0 && <p className="text-xs text-muted-foreground">Read-only now: {c.read_only.join(', ')}</p>}
        </CardContent>
      )}
    </Card>
  )
}

const CLASS_NAMES: Record<string, string> = {
  call_recording: 'Call recording',
  conference_recording: 'Conference recording',
  voicemail: 'Voicemail',
  voicemail_greeting: 'Voicemail greeting',
  prompt: 'Audio prompt',
}

/** A tenant administrator's view (Q9): the platform's schedule, the last
 *  good backup, and the tenant's own lost files put back. */
function TenantBackupsView() {
  const queryClient = useQueryClient()
  const status = useQuery({ queryKey: ['backups', 'tenant'], queryFn: backups.tenantStatus })
  const missing = useQuery({ queryKey: ['backups', 'missing'], queryFn: backups.tenantMissing, retry: false })
  const [note, setNote] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const restore = useMutation({
    mutationFn: async (files: LostFile[]) => {
      // One request per backup, each file from its newest.
      const byPoint = new Map<string, { class: string; item: string }[]>()
      for (const f of files) {
        const p = f.held_in[0]?.point
        if (!p) continue
        byPoint.set(p, [...(byPoint.get(p) ?? []), { class: f.class, item: f.item }])
      }
      let back = 0
      for (const [point, items] of byPoint) back += (await backups.tenantRestore(point, items)).restored.filter((r) => r.present).length
      return back
    },
    onSuccess: (n) => { setError(null); setNote(`${n} file${n === 1 ? '' : 's'} put back.`); queryClient.invalidateQueries({ queryKey: ['backups', 'missing'] }) },
    onError: (e) => setError((e as Error).message),
  })
  const list = missing.data ?? []
  const restorable = list.filter((f) => f.held_in.length > 0)
  const s = status.data
  return (
    <div className="space-y-6">
      <div>
        <h1 className="flex items-center gap-2 text-3xl font-bold tracking-tight"><Archive className="h-7 w-7" /> Backups</h1>
        <p className="text-muted-foreground">The platform backs up your recordings, voicemail and prompts with everything else.</p>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Schedule</CardTitle>
          <CardDescription>
            {s?.times_of_day.length
              ? `Daily at ${s.times_of_day.join(', ')} UTC.`
              : s?.next_backup_at ? 'On a schedule.' : 'No scheduled backups.'}{' '}
            {s?.next_backup_at ? `The next is due ${formatDateTime(s.next_backup_at)}.` : ''}{' '}
            {s?.last_good_backup_at ? `The last good backup finished ${formatDateTime(s.last_good_backup_at)}.` : 'No backup has finished yet.'}
          </CardDescription>
        </CardHeader>
      </Card>
      <Card>
        <CardHeader>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <CardTitle>Lost files</CardTitle>
              <CardDescription>Files your records still name that are gone. Each comes back from the newest backup holding it; nothing there now is overwritten.</CardDescription>
            </div>
            <Button requires="POST /backups/restore-files" disabled={!s?.restores_available || restorable.length === 0 || restore.isPending} onClick={() => restore.mutate(restorable)}>
              <RotateCcw className="mr-2 h-4 w-4" /> Restore all
            </Button>
          </div>
        </CardHeader>
        <CardContent className="space-y-2">
          {s && !s.restores_available && <p className="text-sm text-muted-foreground">Restores are not available right now; your platform administrator can switch them on.</p>}
          {note && <p className="text-sm">{note}</p>}
          {error && <p className="text-sm text-destructive">{error}</p>}
          {missing.error && <p className="text-sm text-destructive">{(missing.error as Error).message}</p>}
          {missing.isSuccess && list.length === 0 && <p className="text-sm text-muted-foreground">Nothing is missing.</p>}
          {list.length > 0 && (
            <div className="overflow-x-auto">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>What</TableHead>
                    <TableHead>Made</TableHead>
                    <TableHead>In a backup of</TableHead>
                    <TableHead className="text-right" />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {list.map((f) => (
                    <TableRow key={`${f.class}:${f.item}`}>
                      <TableCell>{CLASS_NAMES[f.class] ?? f.class} <span className="font-mono text-xs text-muted-foreground">{f.item}</span></TableCell>
                      <TableCell>{f.created_at ? formatDateTime(f.created_at) : '—'}</TableCell>
                      <TableCell>{f.held_in[0] ? formatDateTime(f.held_in[0].time) : <span className="text-muted-foreground">No backup holds it</span>}</TableCell>
                      <TableCell className="text-right">
                        <Button requires="POST /backups/restore-files" variant="outline" size="sm" aria-label={`Restore ${f.item}`}
                          disabled={!s?.restores_available || f.held_in.length === 0 || restore.isPending}
                          onClick={() => restore.mutate([f])}>
                          Restore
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
    </div>
  )
}

export function BackupsPage() {
  const platform = useIsPlatformAdmin()
  return platform ? <PlatformBackups /> : <TenantBackupsView />
}

function PlatformBackups() {
  const queryClient = useQueryClient()
  const destinations = useQuery({ queryKey: ['backups', 'destinations'], queryFn: backups.destinations })
  const runs = useQuery({
    queryKey: ['backups', 'runs'],
    queryFn: () => backups.runs(),
    // Follow a run that is waiting or going.
    refetchInterval: (q) => (q.state.data ?? []).some((r) => r.state === 'requested' || r.state === 'running') ? 3000 : false,
  })
  const [draft, setDraft] = useState<Draft | null>(null)
  const [password, setPassword] = useState<string | null>(null)
  const [browsing, setBrowsing] = useState<BackupDestination | null>(null)
  const [error, setError] = useState<string | null>(null)
  const changed = () => queryClient.invalidateQueries({ queryKey: ['backups'] })
  const act = useMutation({
    mutationFn: async ({ id, what }: { id: string; what: 'test' | 'run' | 'check' | 'delete' }) => {
      if (what === 'test') await backups.test(id)
      else if (what === 'run') await backups.run(id)
      else if (what === 'check') await backups.check(id)
      else await backups.remove(id)
    },
    onSuccess: () => { setError(null); changed() },
    onError: (e) => setError((e as Error).message),
  })
  const names = new Map((destinations.data ?? []).map((d) => [d.id, d.name]))
  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h1 className="flex items-center gap-2 text-3xl font-bold tracking-tight"><Archive className="h-7 w-7" /> Backups</h1>
          <p className="text-muted-foreground">
            The database and every recording, voicemail and prompt, off this machine on a schedule. Each run sends only
            what the destination does not have yet.
          </p>
        </div>
        <Button requires="POST /system/backups/destinations" onClick={() => setDraft({ ...empty })}><Plus className="mr-2 h-4 w-4" /> Add a destination</Button>
      </div>
      {error && <p className="rounded border border-destructive/40 bg-destructive/10 p-3 text-sm text-destructive">{error}</p>}

      <KeyCard />
      <RestoreProgress />
      <RestoresCard />
      <SitesBackupsCard />

      <Card>
        <CardHeader>
          <CardTitle>Destinations</CardTitle>
          <CardDescription>Test a new destination first: it pins an SFTP server's host key and makes the repository.</CardDescription>
        </CardHeader>
        <CardContent>
          {(destinations.data ?? []).length === 0 ? (
            <p className="text-sm text-muted-foreground">None yet: nothing is backed up off this machine.</p>
          ) : (
            <div className="overflow-x-auto">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Name</TableHead>
                    <TableHead>Where</TableHead>
                    <TableHead>Schedule</TableHead>
                    <TableHead>Keeps</TableHead>
                    <TableHead>Last backup</TableHead>
                    <TableHead className="text-right">Actions</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {(destinations.data ?? []).map((d) => (
                    <TableRow key={d.id}>
                      <TableCell className="font-medium">
                        {d.name}
                        {!d.enabled && <Badge variant="outline" className="ml-2">Off</Badge>}
                        {d.include_key && <Badge variant="warning" className="ml-2">Holds the key</Badge>}
                        {d.overdue && <Badge variant="destructive" className="ml-2">Overdue</Badge>}
                      </TableCell>
                      <TableCell className="font-mono text-xs">{d.repository}</TableCell>
                      <TableCell>
                        <div>
                          {d.schedule.cron
                            ? <span className="font-mono text-xs">{d.schedule.cron}</span>
                            : d.schedule.time_of_day ? `Daily at ${d.schedule.time_of_day} UTC` : 'By hand'}
                        </div>
                        {d.schedule.next_at && (
                          <div className="text-xs text-muted-foreground">Next {new Date(d.schedule.next_at).toLocaleString()}</div>
                        )}
                      </TableCell>
                      <TableCell>{d.keep.daily} daily, {d.keep.weekly} weekly, {d.keep.monthly} monthly</TableCell>
                      <TableCell>
                        <div className="flex flex-col gap-1">
                          {runBadge(d.last_run)}
                          {d.last_run?.finished_at && <span className="text-xs text-muted-foreground">{formatDateTime(d.last_run.finished_at)}</span>}
                          {d.last_check && <span className="text-xs text-muted-foreground">Checked: {d.last_check.state === 'succeeded' ? formatDateTime(d.last_check.finished_at ?? d.last_check.requested_at) : d.last_check.state}</span>}
                        </div>
                      </TableCell>
                      <TableCell className="text-right">
                        <div className="flex justify-end gap-1">
                          <Button requires="POST /system/backups/destinations/:id/test" variant="outline" size="sm" aria-label={`Test ${d.name}`} onClick={() => act.mutate({ id: d.id, what: 'test' })}>
                            <ShieldCheck className="mr-1 h-4 w-4" /> Test
                          </Button>
                          <Button requires="POST /system/backups/destinations/:id/run" variant="outline" size="sm" aria-label={`Back up ${d.name} now`} onClick={() => act.mutate({ id: d.id, what: 'run' })}>
                            <Play className="mr-1 h-4 w-4" /> Back up now
                          </Button>
                          <Button requires="POST /system/backups/destinations/:id/check" variant="outline" size="sm" aria-label={`Check ${d.name}`} title="Read a share of the stored data back" onClick={() => act.mutate({ id: d.id, what: 'check' })}>
                            Check
                          </Button>
                          <Button variant="outline" size="sm" aria-label={`Snapshots in ${d.name}`} onClick={() => setBrowsing(d)}>
                            <History className="mr-1 h-4 w-4" /> Snapshots
                          </Button>
                          <Button requires="PUT /system/backups/destinations/:id" variant="ghost" size="icon" aria-label={`Edit ${d.name}`} onClick={() => setDraft(draftOf(d))}>
                            <Pencil className="h-4 w-4" />
                          </Button>
                          <Button requires="DELETE /system/backups/destinations/:id" variant="ghost" size="icon" aria-label={`Delete ${d.name}`}
                            onClick={() => { if (confirm(`Delete ${d.name}? The snapshots stored there are not touched.`)) act.mutate({ id: d.id, what: 'delete' }) }}>
                            <Trash2 className="h-4 w-4" />
                          </Button>
                        </div>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Runs</CardTitle>
          <CardDescription>Every test and backup, newest first.</CardDescription>
        </CardHeader>
        <CardContent>
          {(runs.data ?? []).length === 0 ? (
            <p className="text-sm text-muted-foreground">Nothing has run yet.</p>
          ) : (
            <div className="overflow-x-auto">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Destination</TableHead>
                    <TableHead>What</TableHead>
                    <TableHead>State</TableHead>
                    <TableHead>Asked for</TableHead>
                    <TableHead>Finished</TableHead>
                    <TableHead className="text-right">Added</TableHead>
                    <TableHead>Said</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {(runs.data ?? []).map((r) => (
                    <TableRow key={r.id}>
                      <TableCell>{names.get(r.destination_id) ?? r.destination_id}</TableCell>
                      <TableCell>{r.kind === 'test' ? 'Test' : r.kind === 'check' ? 'Check' : 'Backup'} <span className="text-muted-foreground">· {r.trigger}</span></TableCell>
                      <TableCell>{runBadge(r)}</TableCell>
                      <TableCell>{formatDateTime(r.requested_at)}</TableCell>
                      <TableCell>{r.finished_at ? formatDateTime(r.finished_at) : ''}</TableCell>
                      <TableCell className="text-right tabular-nums">{r.kind === 'backup' && r.state === 'succeeded' ? bytes(r.bytes_added) : ''}</TableCell>
                      <TableCell className="max-w-md truncate text-sm" title={r.message ?? ''}>{r.message ?? ''}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          )}
        </CardContent>
      </Card>

      <SnapshotsDialog destination={browsing} onClose={() => setBrowsing(null)} />
      <DestinationDialog draft={draft} setDraft={setDraft}
        onSaved={(made) => { changed(); if (made.password) setPassword(made.password) }} />

      <Dialog open={password != null} onOpenChange={(o) => { if (!o) setPassword(null) }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Keep the repository password</DialogTitle>
            <DialogDescription>
              It was made for this destination and is shown this once. Every snapshot there is encrypted with it; restic
              needs it to restore without this admin.
            </DialogDescription>
          </DialogHeader>
          <code className="block break-all rounded border bg-muted p-3 text-sm" aria-label="Repository password">{password}</code>
          <DialogFooter>
            <Button onClick={() => { void navigator.clipboard?.writeText(password ?? ''); setPassword(null) }}>Copy and close</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
