/**
 * Dial plan (docs/LOCATION_DIAL_PLANS.md L1): the tenant's operator and
 * default extension length, each location's length, operator on 0, site
 * code and outside prefix, the hybrid site that serves it (L4), and "Try a
 * number".
 */
import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Hash } from 'lucide-react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { dialPlan, sites as sitesApi } from '@/api/endpoints'
import type { DialPlanPreview, LocationDialPlanView, TenantDialPlanView } from '@/types'
import { TenantScope } from '@/components/TenantSelector'

const num = (v: string) => (v.trim() === '' ? null : Number(v.replace(/\D/g, '')) || null)
const str = (v: string) => (v.trim() === '' ? null : v.trim())

function TenantCard({ plan }: { plan: TenantDialPlanView }) {
  const queryClient = useQueryClient()
  const [numbering, setNumbering] = useState(plan.numbering || 'tenant')
  const [prefix, setPrefix] = useState(plan.site_prefix ?? '')
  const [operator, setOperator] = useState(plan.operator ?? '')
  const [length, setLength] = useState(plan.default_extension_length?.toString() ?? '')
  const [note, setNote] = useState<string | null>(null)
  useEffect(() => {
    setNumbering(plan.numbering || 'tenant')
    setPrefix(plan.site_prefix ?? '')
    setOperator(plan.operator ?? '')
    setLength(plan.default_extension_length?.toString() ?? '')
  }, [plan])
  const save = useMutation({
    mutationFn: () => dialPlan.put({
      numbering, site_prefix: str(prefix), operator: str(operator), default_extension_length: num(length),
    }),
    onSuccess: () => { setNote('Saved.'); queryClient.invalidateQueries({ queryKey: ['dial-plan'] }) },
    onError: (e) => setNote((e as Error).message),
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>The tenant</CardTitle>
        <CardDescription>
          {numbering === 'location'
            ? "Each location numbers its own extensions; another location is dialed by the site prefix, its site code and the extension."
            : 'Extensions are unique across the tenant.'}{' '}
          0 rings a location's operator, else this one.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="space-y-1">
            <Label htmlFor="dp-numbering">Numbering</Label>
            <Select value={numbering} onValueChange={setNumbering}>
              <SelectTrigger id="dp-numbering"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="tenant">Unique across the tenant</SelectItem>
                <SelectItem value="location">By location, with site codes</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className="space-y-1">
            <Label htmlFor="dp-prefix">Site prefix</Label>
            <Input id="dp-prefix" inputMode="numeric" placeholder={numbering === 'location' ? 'e.g. 8' : 'Only by location'} value={prefix} onChange={(e) => setPrefix(e.target.value)} />
          </div>
          <div className="space-y-1">
            <Label htmlFor="dp-operator">Operator</Label>
            <Input id="dp-operator" className="font-mono" placeholder="queue:reception or ext:100" value={operator} onChange={(e) => setOperator(e.target.value)} />
          </div>
          <div className="space-y-1">
            <Label htmlFor="dp-length">Default extension length</Label>
            <Input id="dp-length" inputMode="numeric" placeholder="Any" value={length} onChange={(e) => setLength(e.target.value)} />
          </div>
        </div>
        <div className="flex items-center gap-3">
          <Button requires="PUT /dial-plan" onClick={() => save.mutate()} disabled={save.isPending}>Save</Button>
          {note && <span className="text-sm text-muted-foreground">{note}</span>}
        </div>
      </CardContent>
    </Card>
  )
}

type SiteChoice = { id: string; name: string }

function LocationRow({ id, name, plan, sites }: { id: string; name: string; plan: LocationDialPlanView; sites: SiteChoice[] }) {
  const queryClient = useQueryClient()
  const [d, setD] = useState({
    length: plan.extension_length?.toString() ?? '',
    operator: plan.operator ?? '',
    site: plan.site_code ?? '',
    outside: plan.outside_prefix ?? '',
    served: plan.served_by ?? 'any',
  })
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    setD({
      length: plan.extension_length?.toString() ?? '',
      operator: plan.operator ?? '',
      site: plan.site_code ?? '',
      outside: plan.outside_prefix ?? '',
      served: plan.served_by ?? 'any',
    })
  }, [plan])
  const save = useMutation({
    mutationFn: () => dialPlan.putLocation(id, {
      extension_length: num(d.length), operator: str(d.operator), site_code: str(d.site), outside_prefix: str(d.outside),
      served_by: d.served === 'any' ? null : d.served,
    }),
    onSuccess: () => { setError(null); queryClient.invalidateQueries({ queryKey: ['dial-plan'] }) },
    onError: (e) => setError((e as Error).message),
  })
  return (
    <TableRow>
      <TableCell className="font-medium">{name}{error && <div className="text-xs text-destructive">{error}</div>}</TableCell>
      <TableCell><Input aria-label={`${name} extension length`} className="w-20" value={d.length} onChange={(e) => setD({ ...d, length: e.target.value })} /></TableCell>
      <TableCell><Input aria-label={`${name} operator`} className="font-mono" value={d.operator} onChange={(e) => setD({ ...d, operator: e.target.value })} /></TableCell>
      <TableCell><Input aria-label={`${name} site code`} className="w-20" value={d.site} onChange={(e) => setD({ ...d, site: e.target.value })} /></TableCell>
      <TableCell><Input aria-label={`${name} outside prefix`} className="w-16" value={d.outside} onChange={(e) => setD({ ...d, outside: e.target.value })} /></TableCell>
      <TableCell>
        <Select value={d.served} onValueChange={(v) => setD({ ...d, served: v })}>
          <SelectTrigger aria-label={`${name} served by`} className="w-40"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="any">Wherever the call is</SelectItem>
            <SelectItem value="cloud">The cloud</SelectItem>
            {sites.map((s) => <SelectItem key={s.id} value={s.id}>{s.name}</SelectItem>)}
          </SelectContent>
        </Select>
      </TableCell>
      <TableCell><Button requires="PUT /locations/:id/dial-plan" size="sm" variant="outline" aria-label={`Save ${name}`} onClick={() => save.mutate()}>Save</Button></TableCell>
    </TableRow>
  )
}

function TryCard({ locations }: { locations: { location_id: string; name: string }[] }) {
  const [dial, setDial] = useState('')
  const [from, setFrom] = useState<string>('none')
  const [answer, setAnswer] = useState<DialPlanPreview | null>(null)
  const ask = useMutation({
    mutationFn: () => dialPlan.preview(dial, from === 'none' ? undefined : from),
    onSuccess: setAnswer,
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>Try a number</CardTitle>
        <CardDescription>What a string reaches by the dial plan, dialed from a location.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="grid gap-2 sm:grid-cols-[1fr_1fr_auto] sm:items-end">
          <div className="space-y-1">
            <Label htmlFor="try-dial">Dialed</Label>
            <Input id="try-dial" className="font-mono" value={dial} onChange={(e) => setDial(e.target.value)} />
          </div>
          <div className="space-y-1">
            <Label htmlFor="try-from">From</Label>
            <Select value={from} onValueChange={setFrom}>
              <SelectTrigger id="try-from"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="none">No location</SelectItem>
                {locations.map((l) => <SelectItem key={l.location_id} value={l.location_id}>{l.name}</SelectItem>)}
              </SelectContent>
            </Select>
          </div>
          <Button onClick={() => ask.mutate()} disabled={!dial.trim()}>Try</Button>
        </div>
        {answer && (
          <p className="text-sm" role="status">
            <span className="font-medium">{answer.reaches}</span>
            {answer.target && <span className="ml-1 font-mono">{answer.target}</span>}: {answer.why}
          </p>
        )}
      </CardContent>
    </Card>
  )
}

export function DialPlanPage() {
  const plans = useQuery({ queryKey: ['dial-plan'], queryFn: dialPlan.get })
  // The tenant's hybrid sites, any of which may serve a location (L4).
  const siteList = useQuery({ queryKey: ['sites'], queryFn: () => sitesApi.list(), retry: false })
  const siteChoices: SiteChoice[] = (siteList.data ?? []).map((s) => ({ id: s.id, name: s.name }))
  const d = plans.data
  return (
    <div className="space-y-6">
      <div>
        <h1 className="flex items-center gap-2 text-3xl font-bold tracking-tight"><Hash className="h-7 w-7" /> Dial plan</h1>
        <p className="text-muted-foreground">Who 0 reaches, how long extensions are, and how an outside line is dialed, by location.</p>
      </div>
      <TenantScope what="the dial plan">
        {d && (
          <>
            <TenantCard plan={d.tenant} />
            <Card>
              <CardHeader>
                <CardTitle>Locations</CardTitle>
                <CardDescription>A location's own operator, extension length and outside prefix apply to its people alone.</CardDescription>
              </CardHeader>
              <CardContent className="overflow-x-auto">
                {d.locations.length === 0 ? (
                  <p className="text-sm text-muted-foreground">No locations yet.</p>
                ) : (
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Location</TableHead><TableHead>Length</TableHead><TableHead>Operator</TableHead>
                        <TableHead>Site code</TableHead><TableHead>Outside prefix</TableHead><TableHead>Served by</TableHead><TableHead />
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {d.locations.map((l) => <LocationRow key={l.location_id} id={l.location_id} name={l.name} plan={l.plan} sites={siteChoices} />)}
                    </TableBody>
                  </Table>
                )}
              </CardContent>
            </Card>
            <TryCard locations={d.locations} />
          </>
        )}
      </TenantScope>
    </div>
  )
}
