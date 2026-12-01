import { useState } from 'react'
import { ArrowDown, ArrowUp, Phone, Plus, Smartphone, Trash2, X } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from '@/components/ui/select'
import type { FindMeStep } from '@/types'

/** The most steps a find-me may have (`fcp_core::calling::MAX_FIND_ME_STEPS`). */
export const MAX_FIND_ME_STEPS = 5

const RING_CHOICES = [10, 15, 20, 25, 30, 45, 60]

/** Someone or something the person may add by name. */
export interface Dialable {
  name: string
  /** What is dialled to reach them: an extension, or a site code and one. */
  dial: string
}

export interface FindMeValue {
  enabled: boolean
  steps: FindMeStep[]
}

/** A target as the API shows it, for people: `number:+1…` is `+1…`, `ext:2001` is `2001`. */
export function targetText(target: string): string {
  if (target.startsWith('number:')) return target.slice('number:'.length)
  if (target.startsWith('ext:')) return target.slice('ext:'.length)
  return target
}

/**
 * What a typed target is, or why it will not do: the user's own phones,
 * someone from the directory by name, an extension, or a number in
 * international form. Voicemail, flows and queues cannot be rung by a step.
 */
export function parseTarget(typed: string, dialable: Dialable[]): { target: string } | { error: string } {
  const text = typed.trim()
  if (!text) return { error: 'Type an extension, a name or a number.' }
  const lower = text.toLowerCase()
  if (lower === 'devices' || lower === 'my phones') return { target: 'devices' }
  const named = dialable.find((d) => d.name.toLowerCase() === lower)
  if (named) return { target: named.dial }
  if (/^(voicemail|flow:|queue:)/.test(lower)) {
    return { error: 'A find-me step rings people and phones: not voicemail, a flow or a queue.' }
  }
  const compact = text.replace(/[\s().-]/g, '')
  if (/^\+[1-9]\d{6,14}$/.test(compact)) return { target: compact }
  // An extension, or a site code and one (docs/LOCATION_DIAL_PLANS.md).
  if (/^\d{2,8}$/.test(compact)) return { target: compact }
  if (/^\d+$/.test(compact)) {
    return { error: 'Give an outside number in international form, starting with + and the country code.' }
  }
  if (/^sips?:/.test(lower)) return { target: text }
  return { error: `"${text}" is not an extension, a number or someone in the directory.` }
}

/** How a target reads in a sentence. */
function described(target: string, dialable: Dialable[]): string {
  if (target === 'devices') return 'your phones'
  const text = targetText(target)
  const named = dialable.find((d) => d.dial === text)
  return named ? `${named.name} (${text})` : text
}

function sentence(value: FindMeValue, dialable: Dialable[], noAnswerSecs?: number | null): string {
  const steps = value.steps.filter((s) => s.targets.length > 0)
  if (!value.enabled || steps.length === 0) return 'Find me is off: an unanswered call goes to your no-answer forward or voicemail.'
  const first = noAnswerSecs ? `ring for ${noAnswerSecs} seconds` : 'ring for the usual time'
  const parts = steps.map((s) => {
    const who = s.targets.map((t) => described(t, dialable))
    const list = who.length > 1 ? `${who.slice(0, -1).join(', ')} and ${who[who.length - 1]}` : who[0]
    const confirm = s.confirm ? ', whoever answers pressing 1 to take it' : ''
    return `then ${list} ${who.length > 1 ? 'ring' : 'rings'} for ${s.ring_secs ?? 20} seconds${confirm}`
  })
  return `Your phones ${first}, ${parts.join(', ')}; if nobody answers, the call goes to your no-answer forward or voicemail.`
}

/**
 * A user's find-me (docs/ENTERPRISE_CALLING.md §3.4): steps rung one after
 * another once the user's own phones have rung unanswered. Each step's
 * targets ring together; a confirming step connects only whoever presses 1.
 */
export function FindMeEditor({
  value,
  onChange,
  dialable = [],
  noAnswerSecs,
}: {
  value: FindMeValue
  onChange: (value: FindMeValue) => void
  /** People and extensions to pick by name. */
  dialable?: Dialable[]
  /** The user's ring time before the first step, when they set one. */
  noAnswerSecs?: number | null
}) {
  const [typed, setTyped] = useState<Record<number, string>>({})
  const [errors, setErrors] = useState<Record<number, string>>({})
  const steps = value.steps
  const setSteps = (next: FindMeStep[]) => onChange({ ...value, steps: next })
  const updateStep = (i: number, patch: Partial<FindMeStep>) =>
    setSteps(steps.map((s, j) => (j === i ? { ...s, ...patch } : s)))
  const move = (i: number, by: number) => {
    const j = i + by
    if (j < 0 || j >= steps.length) return
    const next = [...steps]
    ;[next[i], next[j]] = [next[j], next[i]]
    setSteps(next)
  }
  const addTarget = (i: number, text: string) => {
    const parsed = parseTarget(text, dialable)
    if ('error' in parsed) {
      setErrors((e) => ({ ...e, [i]: parsed.error }))
      return
    }
    const current = steps[i].targets.map(targetText)
    if (!current.includes(parsed.target)) updateStep(i, { targets: [...steps[i].targets, parsed.target] })
    setTyped((t) => ({ ...t, [i]: '' }))
    setErrors((e) => ({ ...e, [i]: '' }))
  }

  return (
    <div className="space-y-3" data-testid="find-me">
      <div className="flex items-center justify-between gap-4">
        <div>
          <Label className="text-sm font-medium">Find Me</Label>
          <p className="text-xs text-muted-foreground">
            When your phones are not answered, ring other phones and numbers one step after another before the
            no-answer forward.
          </p>
        </div>
        <Switch
          aria-label="Find Me"
          checked={value.enabled}
          onCheckedChange={(enabled) =>
            onChange({
              enabled,
              steps: enabled && steps.length === 0 ? [{ targets: [], ring_secs: 20, confirm: false }] : steps,
            })}
        />
      </div>

      {value.enabled && (
        <div className="space-y-3">
          {steps.map((step, i) => (
            <div key={i} className="space-y-3 rounded-md border p-3" aria-label={`Step ${i + 1}`} role="group">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-sm font-medium">Step {i + 1}</span>
                <div className="flex items-center gap-1">
                  <Button type="button" variant="ghost" size="icon" aria-label={`Move step ${i + 1} up`}
                    disabled={i === 0} onClick={() => move(i, -1)}>
                    <ArrowUp className="h-4 w-4" />
                  </Button>
                  <Button type="button" variant="ghost" size="icon" aria-label={`Move step ${i + 1} down`}
                    disabled={i === steps.length - 1} onClick={() => move(i, 1)}>
                    <ArrowDown className="h-4 w-4" />
                  </Button>
                  <Button type="button" variant="ghost" size="icon" aria-label={`Remove step ${i + 1}`}
                    onClick={() => setSteps(steps.filter((_, j) => j !== i))}>
                    <Trash2 className="h-4 w-4" />
                  </Button>
                </div>
              </div>

              <div className="flex flex-wrap gap-2" aria-label={`Step ${i + 1} rings`}>
                {step.targets.length === 0 && (
                  <span className="text-xs text-destructive">Add who this step rings; a step with no one is left out.</span>
                )}
                {step.targets.map((t) => (
                  <Badge key={t} variant="secondary" className="gap-1">
                    {t === 'devices' ? <Smartphone className="h-3 w-3" /> : <Phone className="h-3 w-3" />}
                    {described(t, dialable)}
                    <button type="button" aria-label={`Remove ${described(t, dialable)}`}
                      onClick={() => updateStep(i, { targets: step.targets.filter((x) => x !== t) })}>
                      <X className="h-3 w-3" />
                    </button>
                  </Badge>
                ))}
              </div>

              <div className="flex flex-wrap items-start gap-2">
                <div className="space-y-1">
                  <Input
                    className="w-72"
                    aria-label={`Add to step ${i + 1}`}
                    placeholder="An extension, a name or +number"
                    list={dialable.length ? `find-me-people-${i}` : undefined}
                    value={typed[i] ?? ''}
                    onChange={(e) => setTyped((t) => ({ ...t, [i]: e.target.value }))}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') {
                        e.preventDefault()
                        addTarget(i, typed[i] ?? '')
                      }
                    }}
                  />
                  {dialable.length > 0 && (
                    <datalist id={`find-me-people-${i}`}>
                      {dialable.map((d) => <option key={`${d.name}-${d.dial}`} value={d.name}>{d.dial}</option>)}
                    </datalist>
                  )}
                  {errors[i] && <p className="text-xs text-destructive">{errors[i]}</p>}
                </div>
                <Button type="button" variant="outline" size="sm" onClick={() => addTarget(i, typed[i] ?? '')}>
                  <Plus className="mr-1 h-4 w-4" /> Add
                </Button>
                {!step.targets.includes('devices') && (
                  <Button type="button" variant="outline" size="sm" onClick={() => addTarget(i, 'devices')}>
                    <Smartphone className="mr-1 h-4 w-4" /> My phones
                  </Button>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-4">
                <div className="flex items-center gap-2">
                  <Label className="text-xs" htmlFor={`find-me-secs-${i}`}>Ring for</Label>
                  <Select value={String((step.ring_secs ?? 20))} onValueChange={(v) => updateStep(i, { ring_secs: parseInt(v, 10) })}>
                    <SelectTrigger id={`find-me-secs-${i}`} className="w-28" aria-label={`Step ${i + 1} ring time`}>
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {[...new Set([...RING_CHOICES, (step.ring_secs ?? 20)])].sort((a, b) => a - b).map((s) => (
                        <SelectItem key={s} value={String(s)}>{s} seconds</SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <label className="flex items-center gap-2 text-xs">
                  <Switch
                    aria-label={`Step ${i + 1} asks to press 1`}
                    checked={step.confirm}
                    onCheckedChange={(confirm) => updateStep(i, { confirm })}
                  />
                  Ask whoever answers to press 1 (so a mobile&apos;s voicemail does not take the call)
                </label>
              </div>
            </div>
          ))}

          {steps.length < MAX_FIND_ME_STEPS && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => setSteps([...steps, { targets: [], ring_secs: 20, confirm: false }])}
            >
              <Plus className="mr-1 h-4 w-4" /> Add step
            </Button>
          )}
        </div>
      )}
      <p className="text-xs text-muted-foreground" data-testid="find-me-summary">
        {sentence(value, dialable, noAnswerSecs)}
      </p>
    </div>
  )
}
