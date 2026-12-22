import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { BellRing, KeyRound, Pencil, Plus, Trash2 } from 'lucide-react'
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
import { pushApps } from '@/api/endpoints'
import type { PushApp, PushAppRequest } from '@/types'

// The platform's push apps (docs/CONFIGURATION_IN_DATABASE.md C9e): what
// [push] apns, fcm and relay held on the call managers and registrars. A key,
// service account or token is written and never shown again.

type Provider = PushAppRequest['provider']

const select = 'flex h-10 w-full rounded-md border border-input bg-background px-3 py-2 text-sm'

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

const SECRET_LABEL: Record<Provider, string> = {
  apns: 'Key (.p8)',
  fcm: 'Service account (JSON)',
  relay: 'Push token',
}

type Form = {
  id: string | null
  provider: Provider
  team_id: string
  key_id: string
  topics: string
  sandbox: boolean
  project_id: string
  url: string
  endpoint: string
  secret: string
  hasSecret: boolean
}

const empty = (): Form => ({
  id: null, provider: 'apns', team_id: '', key_id: '', topics: '', sandbox: false,
  project_id: '', url: '', endpoint: '', secret: '', hasSecret: false,
})

const fromApp = (a: PushApp): Form => ({
  id: a.id,
  provider: a.provider,
  team_id: a.team_id ?? '',
  key_id: a.key_id ?? '',
  topics: (a.topics ?? []).join(', '),
  sandbox: a.sandbox ?? false,
  project_id: a.project_id ?? '',
  url: a.url ?? '',
  endpoint: a.endpoint ?? '',
  secret: '',
  hasSecret: a.has_secret,
})

const toRequest = (f: Form): PushAppRequest => {
  const base: PushAppRequest = { provider: f.provider }
  // Left empty on an edit, the secret there is kept.
  if (f.secret.trim()) base.secret = f.secret
  switch (f.provider) {
    case 'apns':
      return {
        ...base,
        team_id: f.team_id,
        key_id: f.key_id,
        topics: f.topics.split(',').map((t) => t.trim()).filter(Boolean),
        sandbox: f.sandbox,
        endpoint: f.endpoint || null,
      }
    case 'fcm':
      return { ...base, project_id: f.project_id, endpoint: f.endpoint || null }
    default:
      return { ...base, url: f.url }
  }
}

const appName = (a: PushApp) =>
  a.provider === 'apns' ? `APNs ${a.team_id}` : a.provider === 'fcm' ? `FCM ${a.project_id}` : 'Relay'

export function PushAppsPage() {
  const queryClient = useQueryClient()
  const [form, setForm] = useState<Form | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: apps = [], isLoading } = useQuery({ queryKey: ['push-apps'], queryFn: pushApps.list })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['push-apps'] })
  const save = useMutation({
    mutationFn: (f: Form) => (f.id ? pushApps.update(f.id, toRequest(f)) : pushApps.create(toRequest(f))),
    onSuccess: () => { setForm(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: pushApps.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const update = (patch: Partial<Form>) => setForm((prev) => (prev ? { ...prev, ...patch } : prev))

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">Push Apps</h1>
        <p className="text-muted-foreground">
          The publisher&apos;s keys that wake a sleeping phone app for a call: an Apple team&apos;s VoIP key, a Firebase
          project&apos;s service account. A site lists its apps without keys beside its relay, which sends each push
          up its link. Every call manager and registrar takes a change within seconds.
        </p>
      </div>
      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Apps</CardTitle>
            <CardDescription>One per Apple team or Firebase project. A key is never shown once saved.</CardDescription>
          </div>
          <Button requires="POST /system/push-apps" onClick={() => { setError(null); setForm(empty()) }}>
            <Plus className="mr-2 h-4 w-4" /> New App
          </Button>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>App</TableHead>
                <TableHead>Pushes to</TableHead>
                <TableHead>Key</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {isLoading && <TableRow><TableCell colSpan={4} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!isLoading && apps.length === 0 && (
                <TableRow>
                  <TableCell colSpan={4} className="py-8 text-center text-muted-foreground">
                    <BellRing className="mx-auto mb-2 h-6 w-6" />
                    No push apps yet.
                  </TableCell>
                </TableRow>
              )}
              {apps.map((a) => (
                <TableRow key={a.id}>
                  <TableCell className="font-medium">
                    {appName(a)}
                    {a.sandbox && <Badge variant="outline" className="ml-2">development</Badge>}
                  </TableCell>
                  <TableCell className="text-sm">
                    {a.provider === 'apns' && (a.topics ?? []).join(', ')}
                    {a.provider === 'relay' && <span className="font-mono">{a.url}</span>}
                    {a.provider === 'fcm' && 'Android'}
                    {a.endpoint && <span className="ml-2 text-muted-foreground">via {a.endpoint}</span>}
                  </TableCell>
                  <TableCell>
                    {a.has_secret
                      ? <KeyRound className="h-4 w-4" aria-label="Key kept" />
                      : <span className="text-sm text-muted-foreground">none</span>}
                  </TableCell>
                  <TableCell className="text-right">
                    <Button requires="PUT /system/push-apps/:id" variant="ghost" size="sm" aria-label={`Edit ${appName(a)}`} onClick={() => { setError(null); setForm(fromApp(a)) }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires="DELETE /system/push-apps/:id"
                      variant="ghost"
                      size="sm"
                      aria-label={`Delete ${appName(a)}`}
                      onClick={() => { if (window.confirm(`Delete the push app ${appName(a)}?`)) remove.mutate(a.id) }}
                    >
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>

      <Dialog open={!!form} onOpenChange={(open) => !open && setForm(null)}>
        <DialogContent className="max-w-2xl">
          <DialogHeader>
            <DialogTitle>{form?.id ? 'Edit Push App' : 'New Push App'}</DialogTitle>
            <DialogDescription>
              {form?.id && form.hasSecret
                ? 'Leave the key empty to keep the one saved.'
                : 'The key is sealed when saved and never shown again.'}
            </DialogDescription>
          </DialogHeader>
          {form && (
            <div className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="pa-provider">Provider</Label>
                <select
                  id="pa-provider"
                  className={select}
                  disabled={!!form.id}
                  value={form.provider}
                  onChange={(e) => update({ provider: e.target.value as Provider })}
                >
                  <option value="apns">Apple (APNs)</option>
                  <option value="fcm">Firebase (FCM)</option>
                  <option value="relay">A site&apos;s relay</option>
                </select>
              </div>
              {form.provider === 'apns' && (
                <>
                  <div className="grid grid-cols-2 gap-4">
                    <div className="space-y-2">
                      <Label htmlFor="pa-team">Team ID</Label>
                      <Input id="pa-team" value={form.team_id} onChange={(e) => update({ team_id: e.target.value })} />
                    </div>
                    <div className="space-y-2">
                      <Label htmlFor="pa-key-id">Key ID</Label>
                      <Input id="pa-key-id" placeholder="none at a site" value={form.key_id} onChange={(e) => update({ key_id: e.target.value })} />
                    </div>
                  </div>
                  <div className="space-y-2">
                    <Label htmlFor="pa-topics">Topics</Label>
                    <Input id="pa-topics" placeholder="com.example.app.voip" value={form.topics} onChange={(e) => update({ topics: e.target.value })} />
                  </div>
                  <div className="flex items-center gap-2">
                    <Switch id="pa-sandbox" checked={form.sandbox} onCheckedChange={(v) => update({ sandbox: v })} />
                    <Label htmlFor="pa-sandbox">Development build (Apple&apos;s sandbox)</Label>
                  </div>
                </>
              )}
              {form.provider === 'fcm' && (
                <div className="space-y-2">
                  <Label htmlFor="pa-project">Project ID</Label>
                  <Input id="pa-project" value={form.project_id} onChange={(e) => update({ project_id: e.target.value })} />
                </div>
              )}
              {form.provider === 'relay' && (
                <div className="space-y-2">
                  <Label htmlFor="pa-url">Link URL</Label>
                  <Input id="pa-url" placeholder="http://127.0.0.1:18096/push" value={form.url} onChange={(e) => update({ url: e.target.value })} />
                </div>
              )}
              {form.provider !== 'relay' && (
                <div className="space-y-2">
                  <Label htmlFor="pa-endpoint">Endpoint (optional)</Label>
                  <Input id="pa-endpoint" placeholder="the provider's own" value={form.endpoint} onChange={(e) => update({ endpoint: e.target.value })} />
                </div>
              )}
              <div className="space-y-2">
                <Label htmlFor="pa-secret">{SECRET_LABEL[form.provider]}</Label>
                <textarea
                  id="pa-secret"
                  className="flex min-h-[80px] w-full rounded-md border border-input bg-background px-3 py-2 font-mono text-xs"
                  placeholder={form.hasSecret ? 'kept' : form.provider === 'relay' ? '' : 'none at a site'}
                  value={form.secret}
                  onChange={(e) => update({ secret: e.target.value })}
                />
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setForm(null)}>Cancel</Button>
            <Button onClick={() => form && save.mutate(form)} disabled={save.isPending}>Save app</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
