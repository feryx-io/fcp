import { useState } from 'react'
import { AlertCircle } from 'lucide-react'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { ConfigTemplate, DeviceTemplate, PhoneModel } from '@/types'

/** The vendors a phone can be (docs/PROVISIONING.md §5). */
export const PHONE_VENDORS = ['yealink', 'polycom', 'grandstream', 'cisco', 'fanvil', 'snom']

const NO_VENDOR = '__none__'
const NO_MODEL = '__no_model__'
const OTHER = '__other__'
const AUTOMATIC = '__automatic__'

/** A device's vendor, model and template, as its form holds them: an empty
 * `phone_model_id` is no catalog entry, an empty `config_template_id` is
 * "automatic". */
export interface PhoneModelValue {
  vendor: string
  phone_model_id: string
  model: string
  config_template_id: string
}

/**
 * Vendor, then Model from the tenant's catalog (docs/PHONE_MODELS.md §5):
 * current models first, then discontinued ones, then "Other…" for text the
 * catalog does not know. Then the template the device gets.
 */
export function PhoneModelFields({
  idPrefix,
  value,
  onChange,
  catalog,
  templates,
  current,
  vendorHint,
  provisioned = false,
}: {
  idPrefix: string
  value: PhoneModelValue
  onChange: (patch: Partial<PhoneModelValue>) => void
  catalog: PhoneModel[]
  templates: ConfigTemplate[]
  /** The saved device: its model (kept even if hidden) and its template. */
  current?: { phone_model_id?: string | null; template?: DeviceTemplate | null }
  /** What an unset vendor means. */
  vendorHint: string
  /** The device fetches a configuration (it has a MAC): a missing template matters. */
  provisioned?: boolean
}) {
  const [other, setOther] = useState(!value.phone_model_id && !!value.model)
  const chosen = catalog.find((m) => m.id === value.phone_model_id)
  const ofVendor = catalog.filter((m) => !value.vendor || m.vendor === value.vendor)
  const offered = ofVendor.filter((m) => !m.hidden && !m.discontinued)
  const discontinued = ofVendor.filter(
    (m) => (m.discontinued && !m.hidden) || (m.hidden && m.id === current?.phone_model_id),
  )
  const label = (m: PhoneModel) => (value.vendor ? m.name : `${m.vendor} ${m.name}`)
  const modelSelect = value.phone_model_id ? value.phone_model_id : other ? OTHER : NO_MODEL

  const vendorTemplates = templates.filter(
    (t) => !value.vendor || t.vendor === value.vendor || t.vendor === 'generic',
  )
  // What "automatic" resolves to, when the saved device is what the form shows.
  const unchanged =
    !!current &&
    (current.phone_model_id ?? '') === value.phone_model_id &&
    !value.config_template_id
  const automatic =
    unchanged && current?.template && current.template.source !== 'device'
      ? current.template.name
      : null
  const noTemplate = provisioned && unchanged && current?.template === null

  return (
    <>
      <div className="grid grid-cols-2 gap-4">
        <div className="space-y-2">
          <Label htmlFor={`${idPrefix}-vendor`}>Vendor</Label>
          <Select
            value={value.vendor || NO_VENDOR}
            onValueChange={(v) => {
              const vendor = v === NO_VENDOR ? '' : v
              // A model of another vendor is let go, its name kept as text.
              if (chosen && vendor && chosen.vendor !== vendor) {
                setOther(true)
                onChange({ vendor, phone_model_id: '' })
              } else {
                onChange({ vendor })
              }
            }}
          >
            <SelectTrigger id={`${idPrefix}-vendor`}><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value={NO_VENDOR}>{vendorHint}</SelectItem>
              {PHONE_VENDORS.map((v) => <SelectItem key={v} value={v}>{v}</SelectItem>)}
            </SelectContent>
          </Select>
        </div>
        <div className="space-y-2">
          <Label htmlFor={`${idPrefix}-phone_model`}>Model</Label>
          <Select
            value={modelSelect}
            onValueChange={(v) => {
              if (v === OTHER) {
                setOther(true)
                onChange({ phone_model_id: '' })
              } else if (v === NO_MODEL) {
                setOther(false)
                onChange({ phone_model_id: '', model: '' })
              } else {
                const m = catalog.find((e) => e.id === v)
                if (!m) return
                setOther(false)
                onChange({ phone_model_id: m.id, vendor: m.vendor, model: m.name })
              }
            }}
          >
            <SelectTrigger id={`${idPrefix}-phone_model`}><SelectValue placeholder="Pick a model" /></SelectTrigger>
            <SelectContent>
              <SelectItem value={NO_MODEL}>Not set</SelectItem>
              {offered.map((m) => <SelectItem key={m.id} value={m.id}>{label(m)}</SelectItem>)}
              {discontinued.map((m) => (
                <SelectItem key={m.id} value={m.id}>
                  {label(m)} ({m.hidden ? 'hidden' : 'discontinued'})
                </SelectItem>
              ))}
              <SelectItem value={OTHER}>Other…</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>
      {other && !value.phone_model_id && (
        <div className="space-y-2">
          <Label htmlFor={`${idPrefix}-model`}>Model, as the phone names it</Label>
          <Input
            id={`${idPrefix}-model`}
            value={value.model}
            onChange={(e) => onChange({ model: e.target.value })}
            placeholder="e.g. VVX 250"
          />
          <p className="flex items-start gap-1 text-xs text-amber-600 dark:text-amber-400">
            <AlertCircle className="mt-0.5 h-3 w-3 shrink-0" />
            A model the catalog does not list may match no template, and the phone then gets no configuration. Add it on the Phone models page to be sure.
          </p>
        </div>
      )}
      <div className="space-y-2">
        <Label htmlFor={`${idPrefix}-template`}>Template</Label>
        <Select
          value={value.config_template_id || AUTOMATIC}
          onValueChange={(v) => onChange({ config_template_id: v === AUTOMATIC ? '' : v })}
        >
          <SelectTrigger id={`${idPrefix}-template`}><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value={AUTOMATIC}>
              {automatic ? `Automatic: ${automatic}` : 'Automatic (the model’s, or by vendor and pattern)'}
            </SelectItem>
            {vendorTemplates.map((t) => <SelectItem key={t.id} value={t.id}>{t.name}</SelectItem>)}
          </SelectContent>
        </Select>
        {noTemplate && (
          <p className="flex items-start gap-1 text-xs text-destructive">
            <AlertCircle className="mt-0.5 h-3 w-3 shrink-0" />
            No template for this model: the phone will get no configuration.
          </p>
        )}
      </div>
    </>
  )
}
