/**
 * System › Email (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.5): the SMTP relay mail
 * goes out through. A platform administrator keeps the platform's; a tenant
 * may keep its own, used for its mail instead. The password is written,
 * never shown.
 */
import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Mail, Send } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Badge } from '@/components/ui/badge'
import {
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from '@/components/ui/select'
import { email } from '@/api/endpoints'
import { TenantScope, useIsPlatformAdmin } from '@/components/TenantSelector'
import type { RelayInput, RelaySecurity, RelayTestResult, RelayView } from '@/types'

interface Draft {
  host: string
  port: number
  security: RelaySecurity
  username: string
  /** Blank keeps the kept password. */
  password: string
  clearPassword: boolean
  from_address: string
  from_name: string
  reply_to: string
}

const EMPTY: Draft = {
  host: '', port: 587, security: 'starttls', username: '', password: '', clearPassword: false,
  from_address: '', from_name: '', reply_to: '',
}

function draftOf(relay?: RelayView | null): Draft {
  if (!relay) return EMPTY
  return {
    host: relay.host, port: relay.port, security: relay.security, username: relay.username ?? '',
    password: '', clearPassword: false, from_address: relay.from_address,
    from_name: relay.from_name ?? '', reply_to: relay.reply_to ?? '',
  }
}

function inputOf(d: Draft): RelayInput {
  return {
    host: d.host, port: d.port, security: d.security,
    username: d.username || null,
    // Absent keeps the kept password; empty clears it.
    password: d.clearPassword ? '' : (d.password || null),
    from_address: d.from_address, from_name: d.from_name || null, reply_to: d.reply_to || null,
  }
}

/** The relay's fields and its test email. */
function RelayForm({ prefix, kept, onSave, onTest, saving, children }: {
  prefix: string
  kept?: RelayView | null
  onSave: (input: RelayInput) => Promise<unknown>
  onTest: (to: string, input: RelayInput) => Promise<RelayTestResult>
  saving: boolean
  children?: React.ReactNode
}) {
  const [d, setD] = useState<Draft>(draftOf(kept))
  const [to, setTo] = useState('')
  const [note, setNote] = useState('')
  const [tested, setTested] = useState<RelayTestResult | null>(null)
  const [testing, setTesting] = useState(false)
  useEffect(() => { setD(draftOf(kept)) }, [kept])
  const patch = (p: Partial<Draft>) => setD({ ...d, ...p })
  const field = (id: string, label: string, value: string, set: (v: string) => void, extra?: {
    type?: string; placeholder?: string; hint?: string
  }) => (
    <div className="space-y-1">
      <Label htmlFor={`${prefix}-${id}`}>{label}</Label>
      <Input id={`${prefix}-${id}`} type={extra?.type ?? 'text'} value={value} placeholder={extra?.placeholder}
        onChange={(e) => set(e.target.value)} autoComplete="off" />
      {extra?.hint && <p className="text-xs text-muted-foreground">{extra.hint}</p>}
    </div>
  )
  const save = async () => {
    setNote('')
    try {
      await onSave(inputOf(d))
      setNote('Saved.')
    } catch (e) {
      setNote((e as Error).message)
    }
  }
  const test = async () => {
    setTested(null)
    setTesting(true)
    try {
      setTested(await onTest(to, inputOf(d)))
    } catch (e) {
      setTested({ sent: false, error: (e as Error).message })
    } finally {
      setTesting(false)
    }
  }
  return (
    <div className="space-y-4">
      <div className="grid gap-3 sm:grid-cols-3">
        <div className="sm:col-span-2">
          {field('host', 'SMTP host', d.host, (v) => patch({ host: v }), { placeholder: 'smtp.example.com' })}
        </div>
        <div className="space-y-1">
          <Label htmlFor={`${prefix}-port`}>Port</Label>
          <Input id={`${prefix}-port`} type="number" min={1} max={65535} value={d.port}
            onChange={(e) => patch({ port: Number(e.target.value) })} />
        </div>
        <div className="space-y-1">
          <Label htmlFor={`${prefix}-security`}>Security</Label>
          <Select value={d.security} onValueChange={(v) => patch({ security: v as RelaySecurity })}>
            <SelectTrigger id={`${prefix}-security`} aria-label="Security"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="starttls">STARTTLS (usually 587)</SelectItem>
              <SelectItem value="tls">TLS (usually 465)</SelectItem>
              <SelectItem value="none">None (a relay on this network only)</SelectItem>
            </SelectContent>
          </Select>
        </div>
        {field('username', 'Username', d.username, (v) => patch({ username: v }))}
        <div className="space-y-1">
          <Label htmlFor={`${prefix}-password`}>Password</Label>
          <Input id={`${prefix}-password`} type="password" value={d.password} autoComplete="new-password"
            placeholder={kept?.has_password && !d.clearPassword ? 'Kept — type to change' : ''}
            disabled={d.clearPassword}
            onChange={(e) => patch({ password: e.target.value })} />
          {kept?.has_password && (
            <label className="flex items-center gap-2 text-xs text-muted-foreground">
              <input type="checkbox" checked={d.clearPassword}
                onChange={(e) => patch({ clearPassword: e.target.checked, password: '' })} />
              Remove the password
            </label>
          )}
        </div>
        {field('from', 'From address', d.from_address, (v) => patch({ from_address: v }),
          { placeholder: 'phones@example.com' })}
        {field('from-name', 'From name', d.from_name, (v) => patch({ from_name: v }), { placeholder: 'Example Phones' })}
        {field('reply-to', 'Reply-to', d.reply_to, (v) => patch({ reply_to: v }), { hint: 'Optional' })}
      </div>
      <div className="flex flex-wrap items-center gap-3">
        <Button onClick={save} disabled={saving}>Save relay</Button>
        {children}
        {note && <span className="text-sm text-muted-foreground" role="status">{note}</span>}
      </div>
      <div className="flex flex-wrap items-end gap-3 border-t pt-4">
        <div className="space-y-1">
          <Label htmlFor={`${prefix}-test-to`}>Send a test email to</Label>
          <Input id={`${prefix}-test-to`} type="email" value={to} onChange={(e) => setTo(e.target.value)}
            className="w-72" />
        </div>
        <Button variant="outline" onClick={test} disabled={testing || !to || !d.host || !d.from_address}>
          <Send className="mr-2 h-4 w-4" /> {testing ? 'Sending…' : 'Send test email'}
        </Button>
        {tested && (
          <span role="status" className={tested.sent ? 'text-sm text-green-600' : 'text-sm text-destructive'}>
            {tested.sent ? 'Sent. Check the inbox.' : `Not sent: ${tested.error}`}
          </span>
        )}
      </div>
      <p className="text-xs text-muted-foreground">
        The test uses the form as it is, saved or not.
        {kept?.updated_at && <> Last saved {new Date(kept.updated_at).toLocaleString()}{kept.updated_by && <> by {kept.updated_by}</>}.</>}
      </p>
    </div>
  )
}

function PlatformRelayCard() {
  const queryClient = useQueryClient()
  const current = useQuery({ queryKey: ['email', 'platform-relay'], queryFn: email.platformRelay })
  const save = useMutation({
    mutationFn: email.putPlatformRelay,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['email'] }),
  })
  const remove = useMutation({
    mutationFn: email.deletePlatformRelay,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['email'] }),
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <Mail className="h-5 w-5" /> Platform relay
          {current.data && !current.data.relay && <Badge variant="outline">Not set</Badge>}
        </CardTitle>
        <CardDescription>
          The relay every tenant's mail goes out through unless the tenant has its own: voicemail and
          emergency notices. Until one is set here, the events server's <code>[notifications.smtp]</code> is
          used, if it has one.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {current.isLoading ? <p className="text-sm text-muted-foreground">Loading…</p> : (
          <RelayForm prefix="platform-relay" kept={current.data?.relay}
            saving={save.isPending}
            onSave={(input) => save.mutateAsync(input)}
            onTest={(to, input) => email.testPlatformRelay(to, input)}>
            {current.data?.relay && (
              <Button variant="outline" onClick={() => remove.mutate()} disabled={remove.isPending}>
                Remove
              </Button>
            )}
          </RelayForm>
        )}
      </CardContent>
    </Card>
  )
}

function TenantRelayCard() {
  const queryClient = useQueryClient()
  const current = useQuery({ queryKey: ['email', 'relay'], queryFn: email.relay })
  const [own, setOwn] = useState(false)
  useEffect(() => { if (current.data?.relay) setOwn(true) }, [current.data?.relay])
  const save = useMutation({
    mutationFn: email.putRelay,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['email'] }),
  })
  const inherit = useMutation({
    mutationFn: email.deleteRelay,
    onSuccess: () => {
      setOwn(false)
      queryClient.invalidateQueries({ queryKey: ['email'] })
    },
  })
  const data = current.data
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <Mail className="h-5 w-5" /> Your email relay
          {data && !data.relay && <Badge variant="outline">Platform's relay</Badge>}
        </CardTitle>
        <CardDescription>
          Mail for your organisation (voicemail, emergency notices) goes out through your own SMTP relay when
          you set one, so it comes from your domain; otherwise through the platform's.
          {data && !data.relay && !data.platform_relay && ' The platform has no relay set in the admin.'}
        </CardDescription>
      </CardHeader>
      <CardContent>
        {current.isLoading ? <p className="text-sm text-muted-foreground">Loading…</p> : own || data?.relay ? (
          <RelayForm prefix="tenant-relay" kept={data?.relay}
            saving={save.isPending}
            onSave={(input) => save.mutateAsync(input)}
            onTest={(to, input) => email.testRelay(to, input)}>
            <Button variant="outline" disabled={inherit.isPending}
              onClick={() => (data?.relay ? inherit.mutate() : setOwn(false))}>
              Use the platform's
            </Button>
          </RelayForm>
        ) : (
          <Button variant="outline" onClick={() => setOwn(true)}>Use our own relay</Button>
        )}
      </CardContent>
    </Card>
  )
}

export function EmailPage() {
  const platform = useIsPlatformAdmin()
  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-3xl font-bold tracking-tight">Email</h1>
        <p className="text-muted-foreground">The SMTP relay voicemail and notices are sent through.</p>
      </div>
      {platform && <PlatformRelayCard />}
      <TenantScope what="email relay">
        <TenantRelayCard />
      </TenantScope>
    </div>
  )
}
