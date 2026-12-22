/**
 * System › Encryption (docs/KEY_MANAGEMENT.md §3.3, K4): for a platform
 * administrator, what seals the secrets: the provider and its KEK, the key
 * ring, the sealed columns, whether every service can use the KEK now, and
 * the recovery key. Rotate, Re-encrypt and Rewrap, each confirmed. The
 * provider is not chosen here: every binary must know it before it can read
 * the database, so it is set in the deployment's environment (Q12).
 */
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, CheckCircle2, KeyRound, Lock, RefreshCw, XCircle } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { encryption, services, type EncryptionStatus } from '@/api/endpoints'
import { formatDateTime } from '@/lib/utils'
import { useIsPlatformAdmin } from '@/components/TenantSelector'

const PROVIDERS: Record<string, string> = {
  none: 'Off',
  local: 'Local master key',
  'gcp-kms': 'Google Cloud KMS',
  'aws-kms': 'AWS KMS',
}

type Action = 'rotate' | 'reencrypt' | 'rewrap'

const ACTIONS: Record<Action, { title: string; button: string; description: string }> = {
  rotate: {
    title: 'Rotate the data encryption key',
    button: 'Rotate',
    description:
      'A new key becomes the one new values are sealed with. The old keys stay for reading what they sealed; ' +
      'Re-encrypt afterwards, once every service has picked up the new key, moves those values to it.',
  },
  reencrypt: {
    title: 'Re-encrypt every secret',
    button: 'Re-encrypt',
    description:
      'Every sealed column is read and written again with the active key: plaintext left from before ' +
      'encryption was on, and values sealed with an older key. It touches every secret row once.',
  },
  rewrap: {
    title: 'Rewrap the key ring',
    button: 'Rewrap',
    description:
      'Every key the previous KEK wraps (FCP_PREVIOUS_MASTER_KEY_FILE, FCP_PREVIOUS_GCP_KMS_KEY or ' +
      'FCP_PREVIOUS_AWS_KMS_KEY_ID on the admin) is unwrapped with it and wrapped with the current one. ' +
      'The values the keys sealed are not touched. Afterwards, remove the previous key from every service.',
  },
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="grid grid-cols-[10rem_1fr] gap-2 text-sm">
      <span className="text-muted-foreground">{label}</span>
      <span className="min-w-0 break-all">{children}</span>
    </div>
  )
}

function KeyCard({ status, onAction }: { status: EncryptionStatus; onAction: (a: Action) => void }) {
  const waiting = (status.keys ?? []).filter((k) => k.kek_id !== status.kek_id)
  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between space-y-0">
        <div>
          <CardTitle className="flex items-center gap-2"><Lock className="h-5 w-5" /> Encryption at rest</CardTitle>
          <CardDescription>
            Secrets FCP must read back (SIP and trunk passwords, PINs, webhook and provider secrets) are sealed with a
            data encryption key; the key-encryption key (KEK) wraps those keys. The provider is set in the deployment's
            environment (<code>FCP_ENCRYPTION_PROVIDER</code>), not here.
          </CardDescription>
        </div>
        {status.enabled && (
          <div className="flex shrink-0 gap-2">
            <Button variant="outline" size="sm" onClick={() => onAction('rotate')}
              requires="POST /system/encryption/rotate">Rotate</Button>
            <Button variant="outline" size="sm" onClick={() => onAction('reencrypt')}
              requires="POST /system/encryption/reencrypt">Re-encrypt</Button>
            <Button variant="outline" size="sm" onClick={() => onAction('rewrap')}
              requires="POST /system/encryption/rewrap">Rewrap</Button>
          </div>
        )}
      </CardHeader>
      <CardContent className="space-y-2">
        <Field label="Provider">
          <Badge variant={status.enabled ? 'default' : 'secondary'}>{PROVIDERS[status.provider] ?? status.provider}</Badge>
        </Field>
        {status.kek_id && <Field label="KEK"><code>{status.kek_id}</code></Field>}
        {status.active_key_id && <Field label="Active key"><code>{status.active_key_id}</code></Field>}
        {status.enabled && (
          <Field label="Recovery key">
            {status.recovery_recipient ? (
              <code>{status.recovery_recipient}</code>
            ) : (
              <span className="text-muted-foreground">
                None. Set <code>FCP_RECOVERY_RECIPIENT</code> to an age public key, its private half kept off the
                box, for a way back to the secrets that does not depend on the KEK (docs/ENCRYPTION.md).
              </span>
            )}
          </Field>
        )}
        {!status.enabled && (
          <p className="text-sm text-muted-foreground">
            Encryption at rest is off: secrets are stored as written. Set <code>FCP_ENCRYPTION_PROVIDER</code> on every
            service (docs/ENCRYPTION.md), then Re-encrypt to seal what is already stored.
          </p>
        )}
        {waiting.length > 0 && (
          <p className="flex items-center gap-2 text-sm text-amber-600" data-testid="keys-waiting">
            <AlertTriangle className="h-4 w-4" />
            {waiting.length} {waiting.length === 1 ? 'key is' : 'keys are'} still wrapped by another KEK: Rewrap moves
            them while the previous key is set.
          </p>
        )}
      </CardContent>
    </Card>
  )
}

function RingCard({ status }: { status: EncryptionStatus }) {
  if (!status.enabled) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><KeyRound className="h-5 w-5" /> Key ring</CardTitle>
        <CardDescription>Every data encryption key, oldest first. Old keys stay for reading what they sealed.</CardDescription>
      </CardHeader>
      <CardContent>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Key</TableHead>
              <TableHead>Wrapped by</TableHead>
              <TableHead>Created</TableHead>
              <TableHead>Recovery copy</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {(status.keys ?? []).map((k) => (
              <TableRow key={k.id} data-testid={`key-${k.id}`}>
                <TableCell>
                  <code>{k.id}</code> {k.active && <Badge className="ml-2">Active</Badge>}
                </TableCell>
                <TableCell className="max-w-xs break-all">
                  <code className={k.kek_id === status.kek_id ? undefined : 'text-amber-600'}>{k.kek_id}</code>
                </TableCell>
                <TableCell>{formatDateTime(k.created_at)}</TableCell>
                <TableCell>{k.recoverable ? 'Yes' : status.recovery_recipient ? 'Not yet' : '—'}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </CardContent>
    </Card>
  )
}

function ServicesCard() {
  const list = useQuery({ queryKey: ['services'], queryFn: services.list, refetchInterval: 30_000 })
  const rows = (list.data ?? []).flatMap((svc) =>
    svc.checks.filter((c) => c.name === 'kek').map((check) => ({ svc, check })),
  )
  return (
    <Card>
      <CardHeader>
        <CardTitle>Every service's KEK</CardTitle>
        <CardDescription>
          Each service with encryption on wraps and unwraps a test key through its KEK every fifteen minutes. A failing
          one keeps working on the keys it holds but would not start again.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">No service reports a KEK check.</p>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Service</TableHead>
                <TableHead>Host</TableHead>
                <TableHead>KEK</TableHead>
                <TableHead>Since</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map(({ svc, check }) => (
                <TableRow key={`${svc.site_id ?? ''}/${svc.id}`}>
                  <TableCell>
                    {svc.kind} <span className="text-muted-foreground">{svc.id}</span>
                    {svc.site_name && <Badge variant="outline" className="ml-2">{svc.site_name}</Badge>}
                  </TableCell>
                  <TableCell>{svc.host}</TableCell>
                  <TableCell>
                    {check.ok ? (
                      <span className="flex items-center gap-1 text-green-600"><CheckCircle2 className="h-4 w-4" /> Answers</span>
                    ) : (
                      <span className="flex items-start gap-1 text-destructive">
                        <XCircle className="mt-0.5 h-4 w-4 shrink-0" /> <span className="break-all">{check.error}</span>
                      </span>
                    )}
                  </TableCell>
                  <TableCell>{formatDateTime(check.since)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </CardContent>
    </Card>
  )
}

function ColumnsCard({ status }: { status: EncryptionStatus }) {
  if (!status.enabled) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>Sealed columns</CardTitle>
        <CardDescription>Written sealed; plaintext left from before is sealed by Re-encrypt.</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-wrap gap-2">
        {status.sealed_columns.map((c) => (
          <Badge key={c} variant="secondary"><code>{c}</code></Badge>
        ))}
      </CardContent>
    </Card>
  )
}

/** What an action answered, shown until dismissed. */
function Outcome({ action, value }: { action: Action; value: unknown }) {
  if (action === 'rewrap') {
    const r = value as { rewrapped: number; already_current: number; unreadable: string[] }
    return (
      <div className="space-y-1 text-sm" data-testid="rewrap-outcome">
        <p>Rewrapped {r.rewrapped}; {r.already_current} already under this KEK.</p>
        {r.unreadable.length > 0 && (
          <p className="text-destructive">
            No KEK here opens {r.unreadable.join(', ')}: values sealed with {r.unreadable.length === 1 ? 'it' : 'them'}{' '}
            cannot be read until a service with that KEK rewraps {r.unreadable.length === 1 ? 'it' : 'them'}.
          </p>
        )}
      </div>
    )
  }
  if (action === 'reencrypt') {
    const r = value as { rewritten: number; already_current: number }
    return <p className="text-sm">Re-encrypted {r.rewritten} values; {r.already_current} were already current.</p>
  }
  const r = value as EncryptionStatus
  return <p className="text-sm">The active key is now <code>{r.active_key_id}</code>.</p>
}

export function EncryptionPage() {
  const platformAdmin = useIsPlatformAdmin()
  const queryClient = useQueryClient()
  const status = useQuery({ queryKey: ['encryption'], queryFn: encryption.status, enabled: platformAdmin })
  const [confirming, setConfirming] = useState<Action | null>(null)
  const [done, setDone] = useState<{ action: Action; value: unknown } | null>(null)
  const run = useMutation({
    mutationFn: (a: Action) => encryption[a]() as Promise<unknown>,
    onSuccess: (value, action) => {
      setDone({ action, value })
      setConfirming(null)
      queryClient.invalidateQueries({ queryKey: ['encryption'] })
    },
  })

  if (!platformAdmin) {
    return <p className="text-muted-foreground">Encryption is the platform administrator's.</p>
  }
  const s = status.data
  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold">Encryption</h1>
        <Button variant="ghost" size="sm" onClick={() => status.refetch()}>
          <RefreshCw className="mr-2 h-4 w-4" /> Refresh
        </Button>
      </div>
      {status.error && <p className="text-destructive">{(status.error as Error).message}</p>}
      {done && (
        <Card>
          <CardContent className="flex items-start justify-between gap-4 pt-6">
            <Outcome action={done.action} value={done.value} />
            <Button variant="ghost" size="sm" onClick={() => setDone(null)}>Dismiss</Button>
          </CardContent>
        </Card>
      )}
      {s && (
        <>
          <KeyCard status={s} onAction={(a) => { run.reset(); setConfirming(a) }} />
          <ServicesCard />
          <RingCard status={s} />
          <ColumnsCard status={s} />
        </>
      )}
      <Dialog open={confirming !== null} onOpenChange={(open) => !open && setConfirming(null)}>
        {confirming && (
          <DialogContent>
            <DialogHeader>
              <DialogTitle>{ACTIONS[confirming].title}</DialogTitle>
              <DialogDescription>{ACTIONS[confirming].description}</DialogDescription>
            </DialogHeader>
            {run.error && <p className="text-sm text-destructive">{(run.error as Error).message}</p>}
            <DialogFooter>
              <Button variant="outline" onClick={() => setConfirming(null)}>Cancel</Button>
              <Button disabled={run.isPending} onClick={() => run.mutate(confirming)}>
                {ACTIONS[confirming].button}
              </Button>
            </DialogFooter>
          </DialogContent>
        )}
      </Dialog>
    </div>
  )
}
