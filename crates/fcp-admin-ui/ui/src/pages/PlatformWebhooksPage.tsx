import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, Pencil, Webhook } from 'lucide-react'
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
import { platformWebhooks } from '@/api/endpoints'
import type { PlatformWebhook, PlatformWebhookRequest } from '@/types'

// The platform's webhooks (docs/CONFIGURATION_IN_DATABASE.md C9f1): what a
// call manager's [events] webhooks held. Every call manager posts its own
// events to each enabled one; a tenant's webhooks are on Advanced › Webhooks.

const CATEGORIES = [
  'call', 'media', 'queue', 'recording', 'system', 'user', 'registration', 'voicemail', 'conference', 'ivr', 'flow',
]

const message = (err: unknown, what: string) => (err instanceof Error ? err.message : what)

type Form = { id: string | null; signed: boolean; req: PlatformWebhookRequest }

const empty = (): Form => ({
  id: null,
  signed: false,
  req: { url: 'https://', events: [], enabled: true, description: null, secret: null },
})

export function PlatformWebhooksPage() {
  const queryClient = useQueryClient()
  const [form, setForm] = useState<Form | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { data: hooks = [], isLoading } = useQuery({ queryKey: ['platform-webhooks'], queryFn: platformWebhooks.list })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['platform-webhooks'] })
  const save = useMutation({
    mutationFn: (f: Form) => (f.id ? platformWebhooks.update(f.id, f.req) : platformWebhooks.create(f.req)),
    onSuccess: () => { setForm(null); setError(null); refresh() },
    onError: (err) => setError(message(err, 'Failed to save')),
  })
  const remove = useMutation({
    mutationFn: platformWebhooks.delete,
    onSuccess: refresh,
    onError: (err) => window.alert(message(err, 'Failed to delete')),
  })
  const req = form?.req
  const update = (patch: Partial<PlatformWebhookRequest>) =>
    setForm((prev) => (prev ? { ...prev, req: { ...prev.req, ...patch } } : prev))
  const toggle = (category: string, on: boolean) => {
    const events = new Set(req?.events ?? [])
    if (on) events.add(category)
    else events.delete(category)
    update({ events: CATEGORIES.filter((c) => events.has(c)) })
  }

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold">Platform Webhooks</h1>
        <p className="text-muted-foreground">
          URLs every call manager posts its own events to, as JSON, signed with <code>X-FCP-Signature</code> when a
          secret is set. A change here reaches every call manager within its trunk refresh. A tenant's own webhooks
          are kept apart, under Webhooks.
        </p>
      </div>

      <Card>
        <CardHeader className="flex flex-row items-start justify-between">
          <div>
            <CardTitle>Endpoints</CardTitle>
            <CardDescription>One per URL. No categories is every event.</CardDescription>
          </div>
          <Button requires="POST /system/webhooks" onClick={() => { setError(null); setForm(empty()) }}>
            <Plus className="mr-2 h-4 w-4" /> New Platform Webhook
          </Button>
        </CardHeader>
        <CardContent className="p-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>URL</TableHead>
                <TableHead>Events</TableHead>
                <TableHead>Signed</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {isLoading && <TableRow><TableCell colSpan={4} className="text-muted-foreground">Loading…</TableCell></TableRow>}
              {!isLoading && hooks.length === 0 && (
                <TableRow>
                  <TableCell colSpan={4} className="py-8 text-center text-muted-foreground">
                    <Webhook className="mx-auto mb-2 h-6 w-6" />
                    No platform webhooks yet.
                  </TableCell>
                </TableRow>
              )}
              {hooks.map((h: PlatformWebhook) => (
                <TableRow key={h.id}>
                  <TableCell className="font-mono text-sm">
                    {h.url}
                    {!h.enabled && <Badge variant="outline" className="ml-2">off</Badge>}
                    {h.description && <div className="font-sans text-xs text-muted-foreground">{h.description}</div>}
                  </TableCell>
                  <TableCell className="text-sm">{h.events.length > 0 ? h.events.join(', ') : 'every event'}</TableCell>
                  <TableCell>{h.signed ? 'yes' : 'no'}</TableCell>
                  <TableCell className="text-right">
                    <Button requires="PUT /system/webhooks/:id" variant="ghost" size="sm" aria-label={`Edit platform webhook ${h.url}`}
                      onClick={() => {
                        setError(null)
                        setForm({
                          id: h.id,
                          signed: h.signed,
                          req: { url: h.url, events: h.events, enabled: h.enabled, description: h.description ?? null, secret: null },
                        })
                      }}>
                      <Pencil className="h-4 w-4" />
                    </Button>
                    <Button requires="DELETE /system/webhooks/:id" variant="ghost" size="sm" aria-label={`Delete platform webhook ${h.url}`}
                      onClick={() => { if (window.confirm(`Delete the platform webhook to ${h.url}?`)) remove.mutate(h.id) }}>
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
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{form?.id ? 'Edit Platform Webhook' : 'New Platform Webhook'}</DialogTitle>
            <DialogDescription>An http or https URL every call manager posts its events to.</DialogDescription>
          </DialogHeader>
          {req && form && (
            <div className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="pwh-url">URL</Label>
                <Input id="pwh-url" className="font-mono" value={req.url} onChange={(e) => update({ url: e.target.value })} />
              </div>
              <div className="space-y-2">
                <Label htmlFor="pwh-description">Description</Label>
                <Input id="pwh-description" value={req.description ?? ''}
                  onChange={(e) => update({ description: e.target.value || null })} />
              </div>
              <fieldset className="space-y-2">
                <legend className="text-sm font-medium">Event categories</legend>
                <div className="grid grid-cols-3 gap-2">
                  {CATEGORIES.map((c) => (
                    <label key={c} className="flex items-center gap-2 text-sm">
                      <input type="checkbox" checked={(req.events ?? []).includes(c)}
                        onChange={(e) => toggle(c, e.target.checked)} />
                      {c}
                    </label>
                  ))}
                </div>
              </fieldset>
              <div className="space-y-2">
                <Label htmlFor="pwh-secret">Signing secret</Label>
                <Input id="pwh-secret" type="password" autoComplete="new-password"
                  placeholder={form.signed ? 'kept unless typed here' : 'none: deliveries unsigned'}
                  value={req.secret ?? ''} onChange={(e) => update({ secret: e.target.value || null })} />
                {form.signed && (
                  <Button variant="outline" size="sm" onClick={() => setForm({ ...form, signed: false, req: { ...req, secret: '' } })}>
                    Remove the secret
                  </Button>
                )}
              </div>
              <div className="flex items-center gap-2">
                <Switch id="pwh-enabled" checked={req.enabled ?? true} onCheckedChange={(v) => update({ enabled: v })} />
                <Label htmlFor="pwh-enabled">Enabled</Label>
              </div>
              {error && <p className="text-sm text-destructive">{error}</p>}
            </div>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setForm(null)}>Cancel</Button>
            <Button onClick={() => form && save.mutate(form)} disabled={save.isPending}>Save</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
