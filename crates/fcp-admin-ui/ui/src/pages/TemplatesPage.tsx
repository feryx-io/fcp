import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, Eye, FileText, Pencil, Plus, RefreshCw, RotateCcw, Trash2 } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { configTemplates } from '@/api/endpoints'
import { useIsPlatformAdmin } from '@/components/TenantSelector'
import type { ConfigTemplate } from '@/types'

const VENDORS = ['yealink', 'polycom', 'grandstream', 'cisco', 'fanvil', 'snom', 'generic']

type Scope = 'tenant' | 'platform'

interface Draft {
  id?: string
  scope: Scope
  /** A platform template shown to a tenant: read, not changed. */
  readOnly?: boolean
  name: string
  vendor: string
  model_pattern: string
  description: string
  template_body: string
}

const empty = (scope: Scope): Draft => ({
  scope,
  name: '',
  vendor: 'yealink',
  model_pattern: '',
  description: '',
  template_body: '',
})

/** Where a template a tenant has comes from (docs/PHONE_MODELS.md §3.4). */
function origin(t: ConfigTemplate) {
  if (t.platform) return <Badge variant="secondary">Platform</Badge>
  if (t.overrides) return <Badge variant="outline">Platform, copied</Badge>
  return <Badge variant="outline">Own</Badge>
}

/** Phone templates (docs/PROVISIONING.md §5): Jinja bodies, picked by vendor
 * and model when a device names none. The platform's are every tenant's; a
 * tenant copies one to change it, and deleting the copy restores it. */
export function TemplatesPage() {
  const queryClient = useQueryClient()
  const platformAdmin = useIsPlatformAdmin()
  const [scope, setScope] = useState<Scope>('tenant')
  const [draft, setDraft] = useState<Draft | null>(null)
  const [preview, setPreview] = useState<{ content?: string; error?: string } | null>(null)
  const { data: templates = [], isLoading } = useQuery({
    queryKey: ['config-templates'],
    queryFn: configTemplates.list,
    enabled: scope === 'tenant',
  })
  const { data: platform = [], isLoading: platformLoading } = useQuery({
    queryKey: ['config-templates', 'platform'],
    queryFn: configTemplates.platform.list,
    enabled: platformAdmin && scope === 'platform',
  })
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['config-templates'] })
  const failed = (e: unknown) => alert((e as Error).message)

  const save = useMutation({
    mutationFn: (d: Draft) => {
      const body = {
        name: d.name.trim(),
        vendor: d.vendor,
        model_pattern: d.model_pattern.trim(),
        description: d.description.trim() || undefined,
        template_body: d.template_body,
      }
      const api = d.scope === 'platform' ? configTemplates.platform : configTemplates
      return d.id ? api.update(d.id, body) : api.create(body)
    },
    onSuccess: () => {
      refresh()
      setDraft(null)
      setPreview(null)
    },
  })
  const copy = useMutation({ mutationFn: configTemplates.copy, onSuccess: refresh, onError: failed })
  const remove = useMutation({
    mutationFn: ({ scope, id }: { scope: Scope; id: string }) =>
      scope === 'platform' ? configTemplates.platform.delete(id) : configTemplates.delete(id),
    onSuccess: refresh,
    onError: failed,
  })
  const reset = useMutation({ mutationFn: configTemplates.platform.reset, onSuccess: refresh, onError: failed })
  const resync = useMutation({
    mutationFn: (t: ConfigTemplate) => configTemplates.resync(t.id),
    onSuccess: (res, t) =>
      alert(`"${t.name}": ${res.devices} phone(s) use it; ${res.sent} registered contact(s) told to fetch again.`),
    onError: failed,
  })
  const tryIt = useMutation({
    mutationFn: (d: Draft) => configTemplates.preview(d.template_body, d.vendor),
    onSuccess: (res) => setPreview({ content: res.content }),
    onError: (e) => setPreview({ error: (e as Error).message }),
  })

  const open = (t: ConfigTemplate, as: Scope, readOnly = false) => {
    setPreview(null)
    setDraft({
      id: t.id,
      scope: as,
      readOnly,
      name: t.name,
      vendor: t.vendor,
      model_pattern: t.model_pattern ?? '',
      description: t.description ?? '',
      template_body: t.template_body,
    })
  }
  const rows = scope === 'platform' ? platform : templates
  const loading = scope === 'platform' ? platformLoading : isLoading

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between gap-4">
        <div>
          <h1 className="text-3xl font-bold tracking-tight">Phone templates</h1>
          <p className="text-muted-foreground">
            {scope === 'platform'
              ? "The platform's templates, offered to every tenant. A tenant with a copy of one gets its copy instead."
              : "What a phone is given when it fetches its file. A device that names none gets its model's template, else its vendor's whose model pattern matches it. The platform's are read-only here: copy one to change it."}
          </p>
        </div>
        <div className="flex items-center gap-2">
          {platformAdmin && (
            <Select value={scope} onValueChange={(v) => setScope(v as Scope)}>
              <SelectTrigger className="w-44" aria-label="Templates of"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="tenant">This tenant</SelectItem>
                <SelectItem value="platform">The platform</SelectItem>
              </SelectContent>
            </Select>
          )}
          <Button
            requires={scope === 'platform' ? 'POST /system/config-templates' : 'POST /config-templates'}
            onClick={() => { setPreview(null); setDraft(empty(scope)) }}
          >
            <Plus className="mr-2 h-4 w-4" /> {scope === 'platform' ? 'New platform template' : 'New template'}
          </Button>
        </div>
      </div>

      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Name</TableHead>
            <TableHead>{scope === 'platform' ? 'Starter' : 'From'}</TableHead>
            <TableHead>Vendor</TableHead>
            <TableHead>Models</TableHead>
            <TableHead>Description</TableHead>
            <TableHead />
          </TableRow>
        </TableHeader>
        <TableBody>
          {loading && <TableRow><TableCell colSpan={6}>Loading…</TableCell></TableRow>}
          {!loading && rows.length === 0 && (
            <TableRow><TableCell colSpan={6} className="text-muted-foreground">No templates yet.</TableCell></TableRow>
          )}
          {rows.map((t) => (
            <TableRow key={t.id}>
              <TableCell className="font-medium">{t.name}</TableCell>
              <TableCell>
                {scope === 'platform'
                  ? (t.builtin ? <Badge variant="secondary">built in</Badge> : <span className="text-muted-foreground">—</span>)
                  : origin(t)}
              </TableCell>
              <TableCell><Badge variant="outline">{t.vendor}</Badge></TableCell>
              <TableCell className="font-mono text-xs">{t.model_pattern || 'any'}</TableCell>
              <TableCell className="text-sm text-muted-foreground">{t.description}</TableCell>
              <TableCell className="whitespace-nowrap text-right">
                {scope === 'platform' ? (
                  <>
                    <Button requires="PATCH /system/config-templates/:id" variant="ghost" size="icon" aria-label="Edit" onClick={() => open(t, 'platform')}><Pencil className="h-4 w-4" /></Button>
                    {t.builtin ? (
                      <Button
                        requires="POST /system/config-templates/:id/reset"
                        variant="ghost"
                        size="icon"
                        aria-label="Reset to this release's"
                        title="Reset to this release's starter"
                        onClick={() => { if (confirm(`Put "${t.name}" back to this release's starter?`)) reset.mutate(t.id) }}
                      >
                        <RotateCcw className="h-4 w-4" />
                      </Button>
                    ) : (
                      <Button
                        requires="DELETE /system/config-templates/:id"
                        variant="ghost"
                        size="icon"
                        aria-label="Delete"
                        onClick={() => { if (confirm(`Delete the platform template "${t.name}"? Tenants' copies stay theirs.`)) remove.mutate({ scope: 'platform', id: t.id }) }}
                      >
                        <Trash2 className="h-4 w-4" />
                      </Button>
                    )}
                  </>
                ) : t.platform ? (
                  <>
                    <Button variant="ghost" size="icon" aria-label="View" title="View" onClick={() => open(t, 'tenant', true)}><FileText className="h-4 w-4" /></Button>
                    <Button
                      requires="POST /config-templates/:id/copy"
                      variant="ghost"
                      size="icon"
                      aria-label="Copy to edit"
                      title="Copy to edit: this tenant's phones get the copy"
                      disabled={copy.isPending}
                      onClick={() => copy.mutate(t.id)}
                    >
                      <Copy className="h-4 w-4" />
                    </Button>
                    <ResyncButton onClick={() => resync.mutate(t)} pending={resync.isPending} />
                  </>
                ) : (
                  <>
                    <Button requires="PATCH /config-templates/:id" variant="ghost" size="icon" aria-label="Edit" onClick={() => open(t, 'tenant')}><Pencil className="h-4 w-4" /></Button>
                    <ResyncButton onClick={() => resync.mutate(t)} pending={resync.isPending} />
                    {t.overrides ? (
                      <Button
                        requires="DELETE /config-templates/:id"
                        variant="ghost"
                        size="icon"
                        aria-label="Restore"
                        title="Restore the platform's: delete this copy"
                        onClick={() => { if (confirm(`Delete this copy of "${t.name}" and use the platform's again?`)) remove.mutate({ scope: 'tenant', id: t.id }) }}
                      >
                        <RotateCcw className="h-4 w-4" />
                      </Button>
                    ) : (
                      <Button
                        requires="DELETE /config-templates/:id"
                        variant="ghost"
                        size="icon"
                        aria-label="Delete"
                        onClick={() => { if (confirm(`Delete the template "${t.name}"?`)) remove.mutate({ scope: 'tenant', id: t.id }) }}
                      >
                        <Trash2 className="h-4 w-4" />
                      </Button>
                    )}
                  </>
                )}
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      <Dialog open={!!draft} onOpenChange={(o) => { if (!o) { setDraft(null); setPreview(null) } }}>
        <DialogContent className="max-w-4xl">
          <DialogHeader>
            <DialogTitle>
              {draft?.readOnly
                ? `${draft.name} (the platform's)`
                : draft?.id
                  ? `Edit ${draft.name}`
                  : draft?.scope === 'platform' ? 'New platform template' : 'New template'}
            </DialogTitle>
            <DialogDescription>
              {draft?.readOnly ? (
                <>Read-only: copy it to change it for this tenant.</>
              ) : (
                <>
                  Jinja: <span className="font-mono">{'{{ sip_username }}'}</span>,{' '}
                  <span className="font-mono">{'{% for account in accounts %}'}</span>,{' '}
                  <span className="font-mono">{'{% for key in line_keys %}'}</span>; an older{' '}
                  <span className="font-mono">{'${name}'}</span> still works. Values are escaped for XML vendors.
                </>
              )}
            </DialogDescription>
          </DialogHeader>
          {draft && (
            <div className="space-y-3">
              <div className="grid grid-cols-3 gap-3">
                <div className="space-y-1">
                  <Label htmlFor="t-name">Name</Label>
                  <Input id="t-name" readOnly={draft.readOnly} value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
                </div>
                <div className="space-y-1">
                  <Label>Vendor</Label>
                  <Select disabled={draft.readOnly} value={draft.vendor} onValueChange={(v) => setDraft({ ...draft, vendor: v })}>
                    <SelectTrigger><SelectValue /></SelectTrigger>
                    <SelectContent>
                      {VENDORS.map((v) => <SelectItem key={v} value={v}>{v}</SelectItem>)}
                    </SelectContent>
                  </Select>
                </div>
                <div className="space-y-1">
                  <Label htmlFor="t-pattern">Model pattern</Label>
                  <Input
                    id="t-pattern"
                    readOnly={draft.readOnly}
                    placeholder="T5*, VVX ?50 — empty for any"
                    value={draft.model_pattern}
                    onChange={(e) => setDraft({ ...draft, model_pattern: e.target.value })}
                  />
                </div>
              </div>
              <div className="space-y-1">
                <Label htmlFor="t-desc">Description</Label>
                <Input id="t-desc" readOnly={draft.readOnly} value={draft.description} onChange={(e) => setDraft({ ...draft, description: e.target.value })} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="t-body">Body</Label>
                <textarea
                  id="t-body"
                  rows={14}
                  spellCheck={false}
                  readOnly={draft.readOnly}
                  value={draft.template_body}
                  onChange={(e) => setDraft({ ...draft, template_body: e.target.value })}
                  className="flex w-full rounded-md border border-input bg-background px-3 py-2 font-mono text-xs ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2"
                />
              </div>
              {preview?.content !== undefined && (
                <div className="space-y-1">
                  <p className="text-sm font-medium">With sample values</p>
                  <pre className="max-h-64 overflow-auto rounded-md bg-muted p-3 font-mono text-xs">{preview.content}</pre>
                </div>
              )}
              {preview?.error && <p className="text-sm text-destructive">{preview.error}</p>}
              {save.isError && <p className="text-sm text-destructive">{(save.error as Error).message}</p>}
              <div className="flex justify-end gap-2">
                <Button variant="outline" disabled={tryIt.isPending} onClick={() => tryIt.mutate(draft)}>
                  <Eye className="mr-2 h-4 w-4" /> Try with sample values
                </Button>
                {draft.readOnly ? (
                  <Button
                    requires="POST /config-templates/:id/copy"
                    disabled={copy.isPending}
                    onClick={() => { copy.mutate(draft.id!); setDraft(null) }}
                  >
                    <Copy className="mr-2 h-4 w-4" /> Copy to edit
                  </Button>
                ) : (
                  <Button disabled={save.isPending || !draft.name.trim()} onClick={() => save.mutate(draft)}>Save</Button>
                )}
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </div>
  )
}

function ResyncButton({ onClick, pending }: { onClick: () => void; pending: boolean }) {
  return (
    <Button
      requires="POST /config-templates/:id/resync"
      variant="ghost"
      size="icon"
      aria-label="Tell its phones to fetch again"
      title="Tell its phones to fetch again"
      disabled={pending}
      onClick={onClick}
    >
      <RefreshCw className="h-4 w-4" />
    </Button>
  )
}
