import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Eye, EyeOff, Pencil, Plus, RotateCcw, Trash2 } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent } from '@/components/ui/card'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { configTemplates, phoneModels } from '@/api/endpoints'
import { useIsPlatformAdmin } from '@/components/TenantSelector'
import type { ConfigTemplate, PhoneModel, PhoneModelRequest } from '@/types'

const VENDORS = ['yealink', 'polycom', 'grandstream', 'cisco', 'fanvil', 'snom']
const AUTOMATIC = '__automatic__'
const ALL = '__all__'

export type Scope = 'tenant' | 'platform'

/** Phone models (docs/PHONE_MODELS.md): the catalog a device's model is
 * picked from. The platform's models are offered to every tenant; a tenant
 * adds its own, and hides a platform model or gives it a template of its
 * own. A platform administrator also edits the platform's catalog. */
export function PhoneModelsPage() {
  const queryClient = useQueryClient()
  const platformAdmin = useIsPlatformAdmin()
  const [scope, setScope] = useState<Scope>('tenant')
  const [vendor, setVendor] = useState<string>(ALL)
  const [editing, setEditing] = useState<{ scope: Scope; model: PhoneModel | null } | null>(null)
  const [overriding, setOverriding] = useState<PhoneModel | null>(null)
  const [error, setError] = useState<string | null>(null)

  const { data: catalog = [] } = useQuery({ queryKey: ['phone-models'], queryFn: phoneModels.list })
  const { data: platform = [] } = useQuery({
    queryKey: ['phone-models', 'platform'],
    queryFn: phoneModels.platform.list,
    enabled: platformAdmin && scope === 'platform',
  })
  const { data: templates = [] } = useQuery({ queryKey: ['config-templates'], queryFn: configTemplates.list })
  // A platform model names a platform template (docs/PHONE_MODELS.md §3.4).
  const { data: platformTemplates = [] } = useQuery({
    queryKey: ['config-templates', 'platform'],
    queryFn: configTemplates.platform.list,
    enabled: platformAdmin && scope === 'platform',
  })
  const refresh = () => {
    setError(null)
    queryClient.invalidateQueries({ queryKey: ['phone-models'] })
  }
  const fail = (e: unknown) => setError((e as Error).message)

  const remove = useMutation({
    mutationFn: ({ scope, id }: { scope: Scope; id: string }) =>
      scope === 'platform' ? phoneModels.platform.delete(id) : phoneModels.delete(id),
    onSuccess: refresh,
    onError: fail,
  })
  const hide = useMutation({
    mutationFn: (m: PhoneModel) => phoneModels.override(m.id, { hidden: !m.hidden, template_id: overrideTemplate(m) }),
    onSuccess: refresh,
    onError: fail,
  })
  const restore = useMutation({ mutationFn: phoneModels.restore, onSuccess: refresh, onError: fail })

  const rows = (scope === 'platform' ? platform : catalog).filter((m) => vendor === ALL || m.vendor === vendor)
  // A tenant's copy answers for the platform template it stands in for.
  const templateName = (id?: string | null) =>
    id
      ? (scope === 'platform' ? platformTemplates : templates).find((t) => t.id === id || t.overrides === id)?.name ?? id
      : null

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-3xl font-bold tracking-tight">Phone models</h1>
          <p className="text-muted-foreground">
            The phones a device can be. A device's model picks its template, line keys, BLF and video.
          </p>
        </div>
        <Button
          onClick={() => setEditing({ scope, model: null })}
          requires={scope === 'platform' ? 'POST /system/phone-models' : 'POST /phone-models'}
        >
          <Plus className="mr-2 h-4 w-4" /> {scope === 'platform' ? 'Add platform model' : 'Add model'}
        </Button>
      </div>

      <div className="flex flex-wrap items-center gap-3">
        {platformAdmin && (
          <Select value={scope} onValueChange={(v) => setScope(v as Scope)}>
            <SelectTrigger className="w-56" aria-label="Catalog"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="tenant">This tenant's catalog</SelectItem>
              <SelectItem value="platform">The platform's catalog</SelectItem>
            </SelectContent>
          </Select>
        )}
        <Select value={vendor} onValueChange={setVendor}>
          <SelectTrigger className="w-44" aria-label="Vendor"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value={ALL}>Every vendor</SelectItem>
            {VENDORS.map((v) => <SelectItem key={v} value={v}>{v}</SelectItem>)}
          </SelectContent>
        </Select>
        {scope === 'platform' && (
          <p className="text-sm text-muted-foreground">A change here reaches every tenant at once.</p>
        )}
      </div>

      {error && <p className="text-sm text-destructive" role="alert">{error}</p>}

      <Card>
        <CardContent className="p-4">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Model</TableHead>
                <TableHead>Also called</TableHead>
                <TableHead>Line keys</TableHead>
                <TableHead>Can</TableHead>
                <TableHead>Template</TableHead>
                <TableHead>Devices</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.length === 0 && (
                <TableRow><TableCell colSpan={7} className="text-muted-foreground">No models.</TableCell></TableRow>
              )}
              {rows.map((m) => (
                <TableRow key={m.id} className={m.hidden ? 'opacity-60' : undefined}>
                  <TableCell>
                    <span className="text-muted-foreground">{m.vendor}</span> <span className="font-medium">{m.name}</span>{' '}
                    {scope === 'tenant' && (m.platform ? <Badge variant="secondary">Platform</Badge> : <Badge variant="outline">Tenant</Badge>)}{' '}
                    {m.hidden && <Badge variant="warning">Hidden</Badge>}{' '}
                    {m.discontinued && <Badge variant="outline">Discontinued</Badge>}
                  </TableCell>
                  <TableCell className="max-w-xs truncate text-xs text-muted-foreground" title={m.aliases.join(', ')}>
                    {m.aliases.join(', ') || '-'}
                  </TableCell>
                  <TableCell>{m.line_keys}</TableCell>
                  <TableCell className="space-x-1 whitespace-nowrap">
                    {m.blf && <Badge variant="secondary">BLF</Badge>}
                    {m.video && <Badge variant="secondary">Video</Badge>}
                    {m.sidecar && <Badge variant="secondary">Sidecar</Badge>}
                  </TableCell>
                  <TableCell className="text-sm">
                    {templateName(m.template_id) ?? <span className="text-muted-foreground">Automatic</span>}
                  </TableCell>
                  <TableCell>{m.devices}</TableCell>
                  <TableCell className="whitespace-nowrap text-right">
                    {scope === 'tenant' && m.platform ? (
                      <>
                        <Button size="sm" variant="ghost" onClick={() => setOverriding(m)} requires="PUT /phone-models/:id/override">
                          Template…
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={m.hidden ? 'Show' : 'Hide'}
                          title={m.hidden ? 'Offer it again' : 'Offer it to no new device'}
                          disabled={hide.isPending}
                          onClick={() => hide.mutate(m)}
                          requires="PUT /phone-models/:id/override"
                        >
                          {m.hidden ? <Eye className="h-4 w-4" /> : <EyeOff className="h-4 w-4" />}
                        </Button>
                        {m.override_id && (
                          <Button
                            size="sm"
                            variant="ghost"
                            aria-label="Restore"
                            title="The platform's model as it is"
                            onClick={() => restore.mutate(m.id)}
                            requires="DELETE /phone-models/:id/override"
                          >
                            <RotateCcw className="h-4 w-4" />
                          </Button>
                        )}
                      </>
                    ) : (
                      <>
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label="Edit"
                          onClick={() => setEditing({ scope, model: m })}
                          requires={scope === 'platform' ? 'PUT /system/phone-models/:id' : 'PUT /phone-models/:id'}
                        >
                          <Pencil className="h-4 w-4" />
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label="Delete"
                          disabled={m.devices > 0}
                          title={m.devices > 0 ? 'Devices are this model: mark it discontinued instead' : undefined}
                          requires={scope === 'platform' ? 'DELETE /system/phone-models/:id' : 'DELETE /phone-models/:id'}
                          onClick={() => { if (confirm(`Delete ${m.vendor} ${m.name}?`)) remove.mutate({ scope, id: m.id }) }}
                        >
                          <Trash2 className="h-4 w-4" />
                        </Button>
                      </>
                    )}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>

      {editing && (
        <ModelDialog
          scope={editing.scope}
          model={editing.model}
          templates={editing.scope === 'platform' ? platformTemplates : templates}
          onClose={() => setEditing(null)}
          onSaved={() => { setEditing(null); refresh() }}
        />
      )}
      {overriding && (
        <OverrideDialog
          model={overriding}
          templates={templates.filter((t) => t.vendor === overriding.vendor || t.vendor === 'generic')}
          onClose={() => setOverriding(null)}
          onSaved={() => { setOverriding(null); refresh() }}
        />
      )}
    </div>
  )
}

/** The tenant's template on an overridden platform model, kept when it is
 * hidden or shown. */
function overrideTemplate(m: PhoneModel): string | null {
  return m.override_id ? m.template_id ?? null : null
}

/** A model made or changed; `seed` fills a new one, as "Add to catalog"
 * does with what a phone reported (docs/PHONE_MODELS.md §3.5). */
export function ModelDialog({
  scope,
  model,
  seed,
  templates,
  onClose,
  onSaved,
}: {
  scope: Scope
  model: PhoneModel | null
  seed?: { vendor?: string | null; name?: string; aliases?: string[] }
  templates: ConfigTemplate[]
  onClose: () => void
  onSaved: () => void
}) {
  const [vendor, setVendor] = useState(model?.vendor ?? seed?.vendor ?? 'yealink')
  const [name, setName] = useState(model?.name ?? seed?.name ?? '')
  const [aliases, setAliases] = useState((model?.aliases ?? seed?.aliases ?? []).join(', '))
  const [lineKeys, setLineKeys] = useState(String(model?.line_keys ?? 1))
  const [blf, setBlf] = useState(model?.blf ?? false)
  const [video, setVideo] = useState(model?.video ?? false)
  const [sidecar, setSidecar] = useState(model?.sidecar ?? false)
  const [discontinued, setDiscontinued] = useState(model?.discontinued ?? false)
  const [template, setTemplate] = useState(model?.template_id ?? AUTOMATIC)
  const [error, setError] = useState<string | null>(null)
  const save = useMutation({
    mutationFn: () => {
      const body: PhoneModelRequest = {
        vendor,
        name: name.trim(),
        aliases: aliases.split(',').map((a) => a.trim()).filter(Boolean),
        line_keys: Number(lineKeys) || 1,
        blf,
        video,
        sidecar,
        discontinued,
        template_id: template !== AUTOMATIC ? template : null,
      }
      if (scope === 'platform') {
        return model ? phoneModels.platform.update(model.id, body) : phoneModels.platform.create(body)
      }
      return model ? phoneModels.update(model.id, body) : phoneModels.create(body)
    },
    onSuccess: onSaved,
    onError: (e) => setError((e as Error).message),
  })
  const vendorTemplates = templates.filter((t) => t.vendor === vendor || t.vendor === 'generic')

  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{model ? `Edit ${model.name}` : scope === 'platform' ? 'Add a platform model' : 'Add a model'}</DialogTitle>
          <DialogDescription>
            {scope === 'platform'
              ? 'Offered to every tenant. Its line keys, BLF and video are a new device’s defaults.'
              : 'Offered to this tenant alone. Its line keys, BLF and video are a new device’s defaults.'}
          </DialogDescription>
        </DialogHeader>
        <form
          className="space-y-3"
          onSubmit={(e) => { e.preventDefault(); save.mutate() }}
        >
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1">
              <Label htmlFor="pm-vendor">Vendor</Label>
              <Select value={vendor} onValueChange={setVendor}>
                <SelectTrigger id="pm-vendor"><SelectValue /></SelectTrigger>
                <SelectContent>
                  {VENDORS.map((v) => <SelectItem key={v} value={v}>{v}</SelectItem>)}
                </SelectContent>
              </Select>
            </div>
            <div className="space-y-1">
              <Label htmlFor="pm-name">Name</Label>
              <Input id="pm-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="VVX 250" required />
            </div>
          </div>
          <div className="space-y-1">
            <Label htmlFor="pm-aliases">Also called</Label>
            <Input
              id="pm-aliases"
              value={aliases}
              onChange={(e) => setAliases(e.target.value)}
              placeholder="Poly VVX 250, VVX_250"
            />
            <p className="text-xs text-muted-foreground">
              Other spellings, separated by commas: what a phone reports and what people type. Case, spaces, - and _ are ignored.
            </p>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1">
              <Label htmlFor="pm-keys">Line keys</Label>
              <Input id="pm-keys" type="number" min={1} max={255} value={lineKeys} onChange={(e) => setLineKeys(e.target.value)} />
            </div>
            {(
              <div className="space-y-1">
                <Label htmlFor="pm-template">Template</Label>
                <Select value={template} onValueChange={setTemplate}>
                  <SelectTrigger id="pm-template"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value={AUTOMATIC}>Automatic (by vendor and pattern)</SelectItem>
                    {vendorTemplates.map((t) => <SelectItem key={t.id} value={t.id}>{t.name}</SelectItem>)}
                  </SelectContent>
                </Select>
              </div>
            )}
          </div>
          <div className="grid grid-cols-2 gap-2 text-sm">
            <label className="flex items-center gap-2"><Switch checked={blf} onCheckedChange={setBlf} /> BLF</label>
            <label className="flex items-center gap-2"><Switch checked={video} onCheckedChange={setVideo} /> Video</label>
            <label className="flex items-center gap-2"><Switch checked={sidecar} onCheckedChange={setSidecar} /> Takes a sidecar</label>
            <label className="flex items-center gap-2"><Switch checked={discontinued} onCheckedChange={setDiscontinued} /> Discontinued</label>
          </div>
          {error && <p className="text-sm text-destructive" role="alert">{error}</p>}
          <div className="flex justify-end gap-2">
            <Button type="button" variant="outline" onClick={onClose}>Cancel</Button>
            <Button type="submit" disabled={save.isPending || !name.trim()}>Save</Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function OverrideDialog({
  model,
  templates,
  onClose,
  onSaved,
}: {
  model: PhoneModel
  templates: ConfigTemplate[]
  onClose: () => void
  onSaved: () => void
}) {
  const [template, setTemplate] = useState(overrideTemplate(model) ?? AUTOMATIC)
  const [error, setError] = useState<string | null>(null)
  const save = useMutation({
    mutationFn: () =>
      phoneModels.override(model.id, {
        hidden: model.hidden,
        template_id: template === AUTOMATIC ? null : template,
      }),
    onSuccess: onSaved,
    onError: (e) => setError((e as Error).message),
  })
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose() }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{model.vendor} {model.name}: this tenant's template</DialogTitle>
          <DialogDescription>
            The template this tenant's devices of the model get when a device names none. The platform's model is unchanged for other tenants.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-1">
          <Label htmlFor="ov-template">Template</Label>
          <Select value={template} onValueChange={setTemplate}>
            <SelectTrigger id="ov-template"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value={AUTOMATIC}>Automatic (by vendor and pattern)</SelectItem>
              {templates.map((t) => <SelectItem key={t.id} value={t.id}>{t.name}</SelectItem>)}
            </SelectContent>
          </Select>
        </div>
        {error && <p className="text-sm text-destructive" role="alert">{error}</p>}
        <div className="flex justify-end gap-2">
          <Button variant="outline" onClick={onClose}>Cancel</Button>
          <Button onClick={() => save.mutate()} disabled={save.isPending}>Save</Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
