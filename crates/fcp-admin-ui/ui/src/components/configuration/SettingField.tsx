/**
 * One setting on System › Configuration: its description, its marks, the
 * value in effect and where it comes from, a control drawn from its schema
 * for the layer the page edits it at, removal back to the layer below, a
 * secret's Replace, and (by service) its per-node values.
 */
import { useEffect, useMemo, useRef, useState } from 'react'
import { Plus, RotateCcw, Trash2 } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { EffectiveSetting, SettingKey, SettingLayer } from '@/api/endpoints'
import {
  type Draft, type Shape, draftId, fromText, shapeOf, show, sourceLabel, toText,
} from '@/lib/settingsForm'
import { cn } from '@/lib/utils'

/** Where the page writes a key: a layer and its target. */
export type EditAt = { layer: SettingLayer; target: string; service: string }

export type Drafts = {
  map: Map<string, Draft>
  set: (d: Draft) => void
  drop: (id: string) => void
}

const NONE = '__none'

/** The control for a value, as text in and out. */
function Control({ id, shape, text, onText, secret, label }: {
  id: string; shape: Shape; text: string; onText: (t: string) => void; secret?: boolean; label: string
}) {
  if (shape.type === 'boolean' && !shape.nullable) {
    return (
      <Switch id={id} aria-label={label} checked={text === 'true'} onCheckedChange={(v) => onText(v ? 'true' : 'false')} />
    )
  }
  if (shape.type === 'enum' || shape.type === 'boolean') {
    const options = shape.type === 'enum' ? shape.options : ['true', 'false']
    return (
      <Select value={text === '' ? NONE : text} onValueChange={(v) => onText(v === NONE ? '' : v)}>
        <SelectTrigger id={id} aria-label={label} className="w-64"><SelectValue /></SelectTrigger>
        <SelectContent>
          {shape.nullable && <SelectItem value={NONE}>none</SelectItem>}
          {options.map((o) => <SelectItem key={o} value={o}>{o}</SelectItem>)}
        </SelectContent>
      </Select>
    )
  }
  if (shape.type === 'json' || shape.type === 'strings') {
    return (
      <textarea
        id={id}
        aria-label={label}
        className="min-h-24 w-full rounded-md border border-input bg-background p-2 font-mono text-xs"
        placeholder={shape.type === 'strings' ? 'One per line' : 'JSON'}
        value={text}
        onChange={(e) => onText(e.target.value)}
      />
    )
  }
  return (
    <Input
      id={id}
      aria-label={label}
      type={secret ? 'password' : 'text'}
      autoComplete={secret ? 'new-password' : 'off'}
      inputMode={shape.type === 'integer' || shape.type === 'number' ? 'numeric' : undefined}
      placeholder={shape.nullable ? 'none' : undefined}
      className="max-w-md font-mono"
      value={text}
      onChange={(e) => onText(e.target.value)}
    />
  )
}

function Marks({ k, readsStore, pinned, drift }: {
  k: SettingKey; readsStore: boolean; pinned?: boolean; drift?: boolean
}) {
  return (
    <span className="flex flex-wrap items-center gap-1">
      {k.apply === 'restart' ? (
        <Badge variant="warning" title={k.restart_reason ?? undefined}>
          {k.restart_because === 'not_yet_live' ? 'restart (not yet live)' : `restart (${k.restart_because ?? 'restart'})`}
        </Badge>
      ) : (
        <Badge
          variant="success"
          title={readsStore
            ? (k.for_new ? `Taken without a restart, for new ${k.for_new}: what is running keeps the value it started with` : 'Taken without a restart')
            : 'Live once this service reads the store; until then at its next start'}
        >
          {k.for_new ? `live, for new ${k.for_new}` : 'live'}
        </Badge>
      )}
      <Badge variant="outline">{k.scope}</Badge>
      {k.secret && <Badge variant="secondary">secret</Badge>}
      {k.lifeline && <Badge variant="destructive" title="The admin's own listener or access: typed back to save">lifeline</Badge>}
      {pinned && <Badge variant="destructive" title="Its environment or command line sets it: that wins over the store">pinned</Badge>}
      {drift && <Badge variant="warning" title="Its file still sets it: not applied">drift</Badge>}
    </span>
  )
}

/** A value's editor at one layer: the control, its error, Remove. */
function Editor({ k, defs, eff, at, drafts, labelPrefix, compact }: {
  k: SettingKey
  defs: Record<string, unknown>
  /** What is in effect where the edit is made. */
  eff: EffectiveSetting | undefined
  at: EditAt
  drafts: Drafts
  labelPrefix?: string
  compact?: boolean
}) {
  const shape = useMemo(() => shapeOf(k, defs), [k, defs])
  // A shared platform setting is written under its stored name (§2.10).
  const key = at.layer === 'platform' ? (k.stored_as ?? k.key) : k.key
  const id = draftId({ ...at, key })
  const draft = drafts.map.get(id)
  const setHere = !!eff?.source && eff.source.layer === at.layer &&
    (at.layer === 'platform' || eff.source.target === at.target)
  const base = eff?.value !== undefined && eff?.value !== null ? eff.value : (eff?.set ? null : k.default ?? null)
  const baseText = k.secret ? '' : toText(shape, base)
  const [text, setText] = useState(draft && !draft.remove && !k.secret ? toText(shape, draft.value) : baseText)
  const [reference, setReference] = useState(draft?.reference ?? '')
  const [replacing, setReplacing] = useState(!!draft && !draft.remove && k.secret)
  const [error, setError] = useState<string | null>(null)
  const label = `${labelPrefix ?? ''}${k.key}`
  const before = k.secret
    ? (eff?.reference ? `reference ${eff.reference}` : eff?.set ? 'set' : 'not set')
    : show(eff?.set ? eff.value ?? null : k.default ?? null)

  // Back to what is in effect once the draft goes from outside (saved, or
  // undone); not while the person is typing.
  const typing = useRef(false)
  useEffect(() => {
    if (!draft && !typing.current) { setText(baseText); setReference(''); setReplacing(false); setError(null) }
    typing.current = false
  }, [draft, baseText])
  const dropHere = () => {
    if (drafts.map.has(id)) typing.current = true
    drafts.drop(id)
  }

  const onText = (t: string) => {
    setText(t)
    if (k.secret && t === '') { setError(null); dropHere(); return }
    const parsed = fromText(shape, t)
    if ('error' in parsed) { setError(`Expected ${parsed.error}`); dropHere(); return }
    setError(null)
    if (!k.secret && JSON.stringify(parsed.value) === JSON.stringify(base)) { dropHere(); return }
    drafts.set({ ...at, key, secret: k.secret, value: parsed.value, before })
  }
  const onReference = (r: string) => {
    setReference(r)
    setText('')
    if (r.trim() === '') { dropHere(); return }
    drafts.set({ ...at, key, secret: k.secret, reference: r.trim(), before })
  }
  const remove = () => drafts.set({ ...at, key, secret: k.secret, remove: true, before })

  if (draft?.remove) {
    return (
      <div className="flex items-center gap-2 text-sm">
        <span className="text-muted-foreground">Removed here when saved: back to the layer below.</span>
        <Button size="sm" variant="ghost" onClick={() => drafts.drop(id)}><RotateCcw className="mr-1 h-3 w-3" />Undo</Button>
      </div>
    )
  }

  return (
    <div className={cn('space-y-1', compact && 'flex items-center gap-2 space-y-0')}>
      <div className="flex flex-wrap items-center gap-2">
        {k.secret && !replacing ? (
          <Button size="sm" variant="outline" onClick={() => setReplacing(true)} aria-label={`Replace ${label}`}>
            {eff?.set ? 'Replace' : 'Set'}
          </Button>
        ) : (
          <>
            <Control id={`setting-${id}`} shape={k.secret && shape.type !== 'json' && shape.type !== 'strings' ? { type: 'string', nullable: false } : shape}
              text={text} onText={onText} secret={k.secret} label={label} />
            {k.secret && (
              <Input
                aria-label={`${label} reference`}
                placeholder="or gcp-sm://… / aws-sm://…"
                className="max-w-xs font-mono"
                value={reference}
                onChange={(e) => onReference(e.target.value)}
              />
            )}
          </>
        )}
        {draft && <Badge variant="secondary">changed</Badge>}
        {setHere && (
          <Button size="sm" variant="ghost" onClick={remove} aria-label={`Remove ${label}`} title="Back to the layer below">
            <Trash2 className="h-3 w-3" />
          </Button>
        )}
        {draft && (
          <Button size="sm" variant="ghost" onClick={() => drafts.drop(id)} aria-label={`Undo ${label}`}>
            <RotateCcw className="h-3 w-3" />
          </Button>
        )}
      </div>
      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  )
}

/** One setting, whole. */
export function SettingField({ k, defs, eff, at, drafts, readsStore, kind, nodes, pinned, drift, readOnly }: {
  k: SettingKey
  defs: Record<string, unknown>
  eff: EffectiveSetting | undefined
  /** Where the page edits it; with `readOnly`, nowhere. */
  at: EditAt
  drafts: Drafts
  readsStore: boolean
  /** The kind, for per-node values. */
  kind?: string
  /** The kind's nodes the admin knows, for a per-node value. */
  nodes?: string[]
  pinned?: boolean
  drift?: boolean
  readOnly?: string
}) {
  const [adding, setAdding] = useState<string | null>(null)
  const value = k.secret
    ? (eff?.reference ? `reference ${eff.reference}` : eff?.set ? 'set' : 'not set')
    : show(eff?.set ? eff?.value ?? null : k.default ?? null)
  const perNode = !readOnly && at.layer === 'service' && k.scope === 'node' && kind
  const own = eff?.nodes ?? []
  const free = (nodes ?? []).filter((n) => !own.some((o) => o.node === n))
  return (
    <div className="space-y-2 border-b py-3 last:border-0" data-setting={k.key}>
      <div className="flex flex-wrap items-center gap-2">
        <code className="text-sm font-semibold">{k.key}</code>
        <Marks k={k} readsStore={readsStore} pinned={pinned} drift={drift} />
      </div>
      <p className="text-sm text-muted-foreground">{k.description}</p>
      {k.apply === 'restart' && k.restart_reason && (
        <p className="text-xs text-muted-foreground">Restart: {k.restart_reason}</p>
      )}
      <p className="text-sm" data-testid={`effective-${k.key}`}>
        <span className="text-muted-foreground">In effect: </span>
        <span className="font-mono">{value}</span>
        <span className="text-muted-foreground"> · from </span>
        <span className="font-medium">{pinned ? 'pinned (its environment wins)' : sourceLabel(eff)}</span>
      </p>
      {readOnly ? (
        <p className="text-xs text-muted-foreground">{readOnly}</p>
      ) : (
        <Editor k={k} defs={defs} eff={eff} at={at} drafts={drafts} />
      )}
      {perNode && (
        <div className="space-y-2 rounded-md bg-muted/40 p-2">
          <p className="text-xs font-medium text-muted-foreground">Per node</p>
          {own.map((o) => (
            <div key={o.node} className="flex flex-wrap items-center gap-2 text-sm">
              <span className="w-40 font-mono">{o.node}</span>
              <Editor
                k={k} defs={defs} drafts={drafts} labelPrefix={`${o.node} `}
                at={{ layer: 'node', target: o.node, service: kind }}
                eff={{ key: k.key, secret: k.secret, value: o.value, reference: o.reference, set: true, source: { layer: 'node', target: o.node } }}
              />
            </div>
          ))}
          {adding && !own.some((o) => o.node === adding) && (
            <div className="flex flex-wrap items-center gap-2 text-sm">
              <span className="w-40 font-mono">{adding}</span>
              <Editor
                k={k} defs={defs} drafts={drafts} labelPrefix={`${adding} `}
                at={{ layer: 'node', target: adding, service: kind }}
                eff={eff}
              />
            </div>
          )}
          {free.length > 0 && (!adding || own.some((o) => o.node === adding)) && (
            <Select onValueChange={(n) => setAdding(n)}>
              <SelectTrigger className="w-64" aria-label={`Set ${k.key} on a node`}>
                <span className="flex items-center gap-1 text-muted-foreground"><Plus className="h-3 w-3" />Set on a node</span>
              </SelectTrigger>
              <SelectContent>
                {free.map((n) => <SelectItem key={n} value={n}>{n}</SelectItem>)}
              </SelectContent>
            </Select>
          )}
          {own.length === 0 && free.length === 0 && (
            <p className="text-xs text-muted-foreground">No node of this kind has been seen yet.</p>
          )}
        </div>
      )}
    </div>
  )
}
