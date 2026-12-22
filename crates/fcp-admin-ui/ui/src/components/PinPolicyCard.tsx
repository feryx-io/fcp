/**
 * Voicemail PIN policy (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.1): the tenant's
 * own or the platform's, and, for a platform administrator, the platform's
 * default for tenants without one.
 */
import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Badge } from '@/components/ui/badge'
import { voicemail } from '@/api/endpoints'
import type { VoicemailPinPolicy as Wire } from '@/types'

/** A policy with every field, as the form edits it. */
type VoicemailPinPolicy = Required<Wire>

const DEFAULTS: VoicemailPinPolicy = {
  max_failed_attempts: 6,
  lockout_secs: 1800,
  min_length: 4,
  max_length: 10,
  reject_trivial: true,
  reject_extension: true,
  attempts_per_call: 3,
}

function Num({ id, label, value, onChange, hint }: {
  id: string; label: string; value: number; onChange: (n: number) => void; hint?: string
}) {
  return (
    <div className="space-y-1">
      <Label htmlFor={id}>{label}</Label>
      <Input id={id} type="number" min={0} value={value} onChange={(e) => onChange(Number(e.target.value))} />
      {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
    </div>
  )
}

/** The fields of a policy, edited in place. */
function PolicyFields({ prefix, draft, set }: {
  prefix: string; draft: VoicemailPinPolicy; set: (p: VoicemailPinPolicy) => void
}) {
  const patch = (p: Partial<VoicemailPinPolicy>) => set({ ...draft, ...p })
  return (
    <div className="space-y-3">
      <div className="grid gap-3 sm:grid-cols-3">
        <Num id={`${prefix}-max`} label="Wrong PINs before locking" value={draft.max_failed_attempts}
          onChange={(n) => patch({ max_failed_attempts: n })} hint="Counted across calls; 3 to 50" />
        <Num id={`${prefix}-lock`} label="Locked for (minutes)" value={Math.round(draft.lockout_secs / 60)}
          onChange={(n) => patch({ lockout_secs: n * 60 })} hint="0: until someone unlocks it" />
        <Num id={`${prefix}-tries`} label="Tries per call" value={draft.attempts_per_call}
          onChange={(n) => patch({ attempts_per_call: n })} hint="1 to 10, then the call ends" />
        <Num id={`${prefix}-min`} label="Shortest PIN (digits)" value={draft.min_length}
          onChange={(n) => patch({ min_length: n })} hint="4 to 12" />
        <Num id={`${prefix}-maxlen`} label="Longest PIN (digits)" value={draft.max_length}
          onChange={(n) => patch({ max_length: n })} hint="Up to 16" />
      </div>
      <label className="flex items-center gap-2 text-sm">
        <Switch checked={draft.reject_trivial} onCheckedChange={(v) => patch({ reject_trivial: v })}
          aria-label="Refuse easy PINs" />
        Refuse easy PINs (1111, 1234, 1212, common PINs and years)
      </label>
      <label className="flex items-center gap-2 text-sm">
        <Switch checked={draft.reject_extension} onCheckedChange={(v) => patch({ reject_extension: v })}
          aria-label="Refuse the mailbox's extension" />
        Refuse the mailbox's own extension, or its reverse
      </label>
    </div>
  )
}

/** The tenant's PIN policy. */
export function PinPolicyCard() {
  const queryClient = useQueryClient()
  const current = useQuery({ queryKey: ['voicemail', 'pin-policy'], queryFn: voicemail.pinPolicy })
  const [draft, setDraft] = useState<VoicemailPinPolicy>(DEFAULTS)
  const [note, setNote] = useState('')
  useEffect(() => { if (current.data) setDraft({ ...DEFAULTS, ...current.data.policy }) }, [current.data])
  const done = (message: string) => {
    setNote(message)
    queryClient.invalidateQueries({ queryKey: ['voicemail', 'pin-policy'] })
  }
  const save = useMutation({
    mutationFn: () => voicemail.putPinPolicy(draft),
    onSuccess: () => done('Saved.'),
    onError: (e) => setNote((e as Error).message),
  })
  const inherit = useMutation({
    mutationFn: voicemail.inheritPinPolicy,
    onSuccess: () => done('Using the platform\'s policy.'),
    onError: (e) => setNote((e as Error).message),
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <KeyRound className="h-5 w-5" /> PIN policy
          {current.data?.inherited && <Badge variant="outline">Platform default</Badge>}
        </CardTitle>
        <CardDescription>
          What a voicemail PIN must be, and when wrong PINs lock a mailbox. Existing PINs keep working; a new
          PIN, set here or by its owner, lifts a lock.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <PolicyFields prefix="pin" draft={draft} set={setDraft} />
        <div className="flex flex-wrap items-center gap-3">
          <Button requires="PUT /voicemail/pin-policy" onClick={() => save.mutate()} disabled={save.isPending}>Save PIN policy</Button>
          {current.data && !current.data.inherited && (
            <Button requires="DELETE /voicemail/pin-policy" variant="outline" onClick={() => inherit.mutate()} disabled={inherit.isPending}>
              Use the platform's
            </Button>
          )}
          {note && <span className="text-sm text-muted-foreground" role="status">{note}</span>}
        </div>
      </CardContent>
    </Card>
  )
}

/** The platform's default policy, for tenants without their own. */
export function PlatformPinPolicyCard() {
  const queryClient = useQueryClient()
  const current = useQuery({ queryKey: ['voicemail', 'platform-pin-policy'], queryFn: voicemail.platformPinPolicy })
  const [draft, setDraft] = useState<VoicemailPinPolicy>(DEFAULTS)
  const [note, setNote] = useState('')
  useEffect(() => { if (current.data) setDraft({ ...DEFAULTS, ...current.data }) }, [current.data])
  const save = useMutation({
    mutationFn: () => voicemail.putPlatformPinPolicy(draft),
    onSuccess: () => {
      setNote('Saved.')
      queryClient.invalidateQueries({ queryKey: ['voicemail'] })
    },
    onError: (e) => setNote((e as Error).message),
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2"><KeyRound className="h-5 w-5" /> Platform PIN policy</CardTitle>
        <CardDescription>The default for every tenant that has not set its own.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <PolicyFields prefix="platform-pin" draft={draft} set={setDraft} />
        <div className="flex items-center gap-3">
          <Button requires="PUT /system/voicemail/pin-policy" onClick={() => save.mutate()} disabled={save.isPending}>Save platform default</Button>
          {note && <span className="text-sm text-muted-foreground" role="status">{note}</span>}
        </div>
      </CardContent>
    </Card>
  )
}
