import { useState } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useForm } from 'react-hook-form'
import {
  Users, Phone, Clock, TrendingUp, ChevronRight, Plus, Pencil, Trash2, RefreshCw,
} from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter,
} from '@/components/ui/dialog'
import {
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from '@/components/ui/select'
import { queues, queueConfigs, schedules, groups } from '@/api/endpoints'
import { formatDuration } from '@/lib/utils'
import type { QueueStatsResponse, QueueConfigResponse, CreateQueueConfigRequest } from '@/types'

const agentStateBadge = (state: string) => {
  switch (state) {
    case 'available': return 'success' as const
    case 'on_call': case 'busy': return 'warning' as const
    case 'paused': case 'wrap_up': return 'secondary' as const
    case 'offline': return 'destructive' as const
    default: return 'outline' as const
  }
}

interface QueueFormData {
  name: string
  extension: string
  strategy: string
  max_wait_time_secs: number
  max_queue_depth: number
  overflow_destination: string
  moh_class: string
  announce_position: boolean
  announce_interval_secs: number
  retry_on_no_answer: boolean
  agents: string
  priority: number
  required_skills: string
  record_calls: boolean
  callback_enabled: boolean
  timezone: string
  enabled: boolean
  schedule_id: string
  closed_target: string
  agent_group_id: string
  // What a node's [queue.queues.*] set (docs/CONFIGURATION_IN_DATABASE.md C9b).
  display_name: string
  overflow_destinations: string
  announce_eta: boolean
  announcement_language: string
  entry_prompt: string
  connect_prompt: string
  callback_digit: string
  callback_max_attempts: number
  callback_retry_delay_secs: number
  /** One `digit=destination` a line. */
  dtmf_exit_options: string
  /** One `agent=weight` a line. */
  agent_weights: string
  /** One `agent=priority` a line. */
  agent_priorities: string
  /** One `agent=skill, skill` a line. */
  agent_skills: string
  priority_escalation_secs: number
  /** One `days HH:MM-HH:MM` a line, days 0 (Monday) to 6, comma-separated. */
  hours: string
  closed_destination: string
  recording_format: string
  sla_warning_threshold_pct: number
  campaign_enabled: boolean
  campaign_dial_ratio: number
  campaign_abandon_timeout_secs: number
}

type QueueOptions = QueueConfigResponse['options']

/** `key=value` lines as a map; blank lines left out. */
function linesToMap(text: string): Record<string, string> {
  const out: Record<string, string> = {}
  for (const line of text.split('\n')) {
    const at = line.indexOf('=')
    if (at < 0) continue
    const key = line.slice(0, at).trim()
    if (key) out[key] = line.slice(at + 1).trim()
  }
  return out
}

function mapToLines(map: Record<string, unknown> | undefined, show = (v: unknown) => String(v)): string {
  return Object.entries(map ?? {}).map(([k, v]) => `${k}=${show(v)}`).join('\n')
}

function numbers(map: Record<string, string>): Record<string, number> {
  return Object.fromEntries(Object.entries(map).map(([k, v]) => [k, Number(v)]))
}

function list(text: string): string[] {
  return text.split(',').map((s) => s.trim()).filter(Boolean)
}

/** `0,1,2,3,4 09:00-17:00` lines as hours. */
function linesToHours(text: string): QueueOptions['hours'] {
  return text.split('\n').map((l) => l.trim()).filter(Boolean).map((line) => {
    const [days = '', span = ''] = line.split(/\s+/)
    const [opens = '', closes = ''] = span.split('-')
    return { days: days.split(',').filter(Boolean).map(Number), opens, closes }
  })
}

function hoursToLines(hours: QueueOptions['hours'] | undefined): string {
  return (hours ?? []).map((h) => `${h.days.join(',')} ${h.opens}-${h.closes}`).join('\n')
}

const defaultFormValues: QueueFormData = {
  name: '',
  extension: '',
  strategy: 'round_robin',
  max_wait_time_secs: 300,
  max_queue_depth: 50,
  overflow_destination: '',
  moh_class: '',
  announce_position: true,
  announce_interval_secs: 30,
  retry_on_no_answer: true,
  agents: '',
  priority: 0,
  required_skills: '',
  record_calls: false,
  callback_enabled: false,
  timezone: 'UTC',
  enabled: true,
  schedule_id: '',
  closed_target: '',
  agent_group_id: '',
  display_name: '',
  overflow_destinations: '',
  announce_eta: false,
  announcement_language: '',
  entry_prompt: '',
  connect_prompt: '',
  callback_digit: '',
  callback_max_attempts: 3,
  callback_retry_delay_secs: 60,
  dtmf_exit_options: '',
  agent_weights: '',
  agent_priorities: '',
  agent_skills: '',
  priority_escalation_secs: 0,
  hours: '',
  closed_destination: '',
  recording_format: 'wav',
  sla_warning_threshold_pct: 0,
  campaign_enabled: false,
  campaign_dial_ratio: 1,
  campaign_abandon_timeout_secs: 30,
}

function configToForm(c: QueueConfigResponse): QueueFormData {
  return {
    name: c.name,
    extension: c.extension,
    strategy: c.strategy,
    max_wait_time_secs: c.max_wait_time_secs,
    max_queue_depth: c.max_queue_depth,
    overflow_destination: c.overflow_destination ?? '',
    moh_class: c.moh_class ?? '',
    announce_position: c.announce_position,
    announce_interval_secs: c.announce_interval_secs,
    retry_on_no_answer: c.retry_on_no_answer,
    agents: c.agents.join(', '),
    priority: c.priority,
    required_skills: c.required_skills.join(', '),
    record_calls: c.record_calls,
    callback_enabled: c.callback_enabled,
    timezone: c.timezone,
    enabled: c.enabled,
    schedule_id: c.schedule_id ?? '',
    closed_target: c.closed_target ?? '',
    agent_group_id: c.agent_group_id ?? '',
    display_name: c.options.display_name ?? '',
    overflow_destinations: (c.options.overflow_destinations ?? []).join(', '),
    announce_eta: c.options.announce_eta ?? false,
    announcement_language: c.options.announcement_language ?? '',
    entry_prompt: c.options.entry_prompt ?? '',
    connect_prompt: c.options.connect_prompt ?? '',
    callback_digit: c.options.callback_digit ?? '',
    callback_max_attempts: c.options.callback_max_attempts ?? 3,
    callback_retry_delay_secs: c.options.callback_retry_delay_secs ?? 60,
    dtmf_exit_options: mapToLines(c.options.dtmf_exit_options),
    agent_weights: mapToLines(c.options.agent_weights),
    agent_priorities: mapToLines(c.options.agent_priorities),
    agent_skills: mapToLines(c.options.agent_skills, (v) => (v as string[]).join(', ')),
    priority_escalation_secs: c.options.priority_escalation_secs ?? 0,
    hours: hoursToLines(c.options.hours),
    closed_destination: c.options.closed_destination ?? '',
    recording_format: c.options.recording_format ?? 'wav',
    sla_warning_threshold_pct: c.options.sla_warning_threshold_pct ?? 0,
    campaign_enabled: c.options.campaign_enabled ?? false,
    campaign_dial_ratio: c.options.campaign_dial_ratio ?? 1,
    campaign_abandon_timeout_secs: c.options.campaign_abandon_timeout_secs ?? 30,
  }
}

function formToRequest(f: QueueFormData): CreateQueueConfigRequest {
  return {
    name: f.name,
    extension: f.extension,
    strategy: f.strategy,
    max_wait_time_secs: f.max_wait_time_secs,
    max_queue_depth: f.max_queue_depth,
    overflow_destination: f.overflow_destination || undefined,
    moh_class: f.moh_class || undefined,
    announce_position: f.announce_position,
    announce_interval_secs: f.announce_interval_secs,
    retry_on_no_answer: f.retry_on_no_answer,
    agents: f.agents ? f.agents.split(',').map((s) => s.trim()).filter(Boolean) : [],
    priority: f.priority,
    required_skills: f.required_skills ? f.required_skills.split(',').map((s) => s.trim()).filter(Boolean) : [],
    record_calls: f.record_calls,
    callback_enabled: f.callback_enabled,
    timezone: f.timezone,
    enabled: f.enabled,
    schedule_id: f.schedule_id,
    closed_target: f.closed_target,
    agent_group_id: f.agent_group_id,
    // Replaced whole: what the form shows is what the queue does.
    options: {
      display_name: f.display_name || null,
      overflow_destinations: list(f.overflow_destinations),
      announce_eta: f.announce_eta,
      announcement_language: f.announcement_language || null,
      entry_prompt: f.entry_prompt || null,
      connect_prompt: f.connect_prompt || null,
      callback_digit: f.callback_digit || null,
      callback_max_attempts: f.callback_max_attempts,
      callback_retry_delay_secs: f.callback_retry_delay_secs,
      dtmf_exit_options: linesToMap(f.dtmf_exit_options),
      agent_weights: numbers(linesToMap(f.agent_weights)),
      agent_priorities: numbers(linesToMap(f.agent_priorities)),
      agent_skills: Object.fromEntries(Object.entries(linesToMap(f.agent_skills)).map(([k, v]) => [k, list(v)])),
      priority_escalation_secs: f.priority_escalation_secs,
      hours: linesToHours(f.hours),
      closed_destination: f.closed_destination || null,
      recording_format: f.recording_format,
      sla_warning_threshold_pct: f.sla_warning_threshold_pct,
      campaign_enabled: f.campaign_enabled,
      campaign_dial_ratio: f.campaign_dial_ratio,
      campaign_abandon_timeout_secs: f.campaign_abandon_timeout_secs,
    },
  }
}

export function QueuesPage() {
  const queryClient = useQueryClient()
  const [selectedQueue, setSelectedQueue] = useState<string | null>(null)
  const [createOpen, setCreateOpen] = useState(false)
  const [editConfig, setEditConfig] = useState<QueueConfigResponse | null>(null)
  const [deleteConfig, setDeleteConfig] = useState<QueueConfigResponse | null>(null)
  const [tab, setTab] = useState<'live' | 'config'>('config')

  const createForm = useForm<QueueFormData>({ defaultValues: defaultFormValues })
  const editForm = useForm<QueueFormData>({ defaultValues: defaultFormValues })

  // Live queue data (runtime)
  const { data: queueList = [], isLoading: liveLoading } = useQuery({
    queryKey: ['queues'],
    queryFn: queues.list,
    refetchInterval: 5000,
  })

  // Queue configs (database)
  const { data: configs = [], isLoading: configLoading, isFetching, refetch } = useQuery({
    queryKey: ['queue-configs'],
    queryFn: queueConfigs.list,
  })

  const { data: queueStats } = useQuery({
    queryKey: ['queue-stats', selectedQueue],
    queryFn: () => queues.stats(selectedQueue!),
    enabled: !!selectedQueue,
    refetchInterval: 3000,
  })

  const { data: agents = [] } = useQuery({
    queryKey: ['queue-agents', selectedQueue],
    queryFn: () => queues.agents(selectedQueue!),
    enabled: !!selectedQueue,
    refetchInterval: 5000,
  })

  const createMutation = useMutation({
    mutationFn: (data: CreateQueueConfigRequest) => queueConfigs.create(data),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['queue-configs'] }); setCreateOpen(false); createForm.reset() },
  })

  const updateMutation = useMutation({
    mutationFn: ({ id, data }: { id: string; data: Partial<CreateQueueConfigRequest> }) => queueConfigs.update(id, data),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['queue-configs'] }); setEditConfig(null) },
  })

  const deleteMutation = useMutation({
    mutationFn: (id: string) => queueConfigs.delete(id),
    onSuccess: () => { queryClient.invalidateQueries({ queryKey: ['queue-configs'] }); setDeleteConfig(null) },
  })

  const pauseAgentMutation = useMutation({
    mutationFn: ({ name, agentId }: { name: string; agentId: string }) => queues.pauseAgent(name, agentId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['queue-agents'] }),
  })

  const resumeAgentMutation = useMutation({
    mutationFn: ({ name, agentId }: { name: string; agentId: string }) => queues.resumeAgent(name, agentId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['queue-agents'] }),
  })

  const logoutAgentMutation = useMutation({
    mutationFn: ({ name, agentId }: { name: string; agentId: string }) => queues.logoutAgent(name, agentId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['queue-agents'] }),
  })

  const openEdit = (config: QueueConfigResponse) => {
    editForm.reset(configToForm(config))
    setEditConfig(config)
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-3xl font-bold tracking-tight">Queues</h1>
          <p className="text-muted-foreground">Configure and monitor ACD queues</p>
        </div>
        <div className="flex gap-2">
          <div className="flex border rounded-lg">
            <Button variant={tab === 'config' ? 'default' : 'ghost'} size="sm" onClick={() => setTab('config')}>Configuration</Button>
            <Button variant={tab === 'live' ? 'default' : 'ghost'} size="sm" onClick={() => setTab('live')}>Live Status</Button>
          </div>
          {tab === 'config' && (
            <>
              <Button variant="outline" onClick={() => refetch()} disabled={isFetching}>
                <RefreshCw className={`mr-2 h-4 w-4 ${isFetching ? 'animate-spin' : ''}`} /> Refresh
              </Button>
              <Button requires="POST /queue-configs" onClick={() => { createForm.reset(); setCreateOpen(true) }}>
                <Plus className="mr-2 h-4 w-4" /> Add Queue
              </Button>
            </>
          )}
        </div>
      </div>

      {/* Config Tab */}
      {tab === 'config' && (
        configLoading ? (
          <div className="flex h-32 items-center justify-center text-muted-foreground">Loading...</div>
        ) : configs.length === 0 ? (
          <div className="flex flex-col h-48 items-center justify-center text-muted-foreground gap-4">
            <Users className="h-12 w-12 opacity-30" />
            <p>No queues configured yet</p>
            <Button requires="POST /queue-configs" onClick={() => { createForm.reset(); setCreateOpen(true) }}>
              <Plus className="mr-2 h-4 w-4" /> Create Your First Queue
            </Button>
          </div>
        ) : (
          <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
            {configs.map((c) => (
              <Card key={c.id} className={`hover:border-primary/30 transition-colors ${!c.enabled ? 'opacity-60' : ''}`}>
                <CardHeader className="pb-2">
                  <CardTitle className="flex items-center justify-between text-base">
                    <span>{c.name}</span>
                    <div className="flex items-center gap-1">
                      <Badge variant={c.enabled ? 'success' : 'secondary'}>{c.enabled ? 'Active' : 'Disabled'}</Badge>
                    </div>
                  </CardTitle>
                  <p className="text-xs text-muted-foreground font-mono">Ext: {c.extension}</p>
                </CardHeader>
                <CardContent className="space-y-3">
                  <div className="grid grid-cols-3 gap-2 text-center text-sm">
                    <div>
                      <p className="text-lg font-bold">{c.agents.length}</p>
                      <p className="text-xs text-muted-foreground">Agents</p>
                    </div>
                    <div>
                      <Badge variant="outline" className="text-xs">{c.strategy.replace('_', ' ')}</Badge>
                      <p className="text-xs text-muted-foreground mt-1">Strategy</p>
                    </div>
                    <div>
                      <p className="text-lg font-bold">{c.max_queue_depth}</p>
                      <p className="text-xs text-muted-foreground">Max Depth</p>
                    </div>
                  </div>
                  <div className="flex items-center justify-between text-xs text-muted-foreground">
                    <div className="flex items-center gap-2">
                      <span>Wait: {c.max_wait_time_secs}s</span>
                      {c.record_calls && <Badge variant="secondary" className="text-xs">REC</Badge>}
                      {c.callback_enabled && <Badge variant="secondary" className="text-xs">CB</Badge>}
                    </div>
                    <div className="flex items-center gap-1">
                      <Button requires="PATCH /queue-configs/:id" variant="ghost" size="icon" className="h-7 w-7" title="Edit" onClick={() => openEdit(c)}>
                        <Pencil className="h-3.5 w-3.5" />
                      </Button>
                      <Button requires="DELETE /queue-configs/:id" variant="ghost" size="icon" className="h-7 w-7 text-destructive" title="Delete" onClick={() => setDeleteConfig(c)}>
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
        )
      )}

      {/* Live Tab */}
      {tab === 'live' && (
        liveLoading ? (
          <div className="flex h-32 items-center justify-center text-muted-foreground">Loading...</div>
        ) : queueList.length === 0 ? (
          <div className="flex h-32 items-center justify-center text-muted-foreground">No queues active</div>
        ) : (
          <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
            {queueList.map((q) => (
              <Card key={q.name} className="cursor-pointer hover:border-primary/50 transition-colors" onClick={() => setSelectedQueue(q.name)}>
                <CardHeader className="pb-2">
                  <CardTitle className="flex items-center justify-between text-base">
                    <span>{q.display_name || q.name}</span>
                    <ChevronRight className="h-4 w-4 text-muted-foreground" />
                  </CardTitle>
                  <p className="text-xs text-muted-foreground font-mono">{q.extension}</p>
                </CardHeader>
                <CardContent>
                  <div className="grid grid-cols-3 gap-2 text-center">
                    <div>
                      <p className="text-2xl font-bold">{q.calls_waiting}</p>
                      <p className="text-xs text-muted-foreground">Waiting</p>
                    </div>
                    <div>
                      <p className="text-2xl font-bold">{q.agents_configured}</p>
                      <p className="text-xs text-muted-foreground">Agents</p>
                    </div>
                    <div>
                      <Badge variant="outline" className="text-xs">{q.strategy}</Badge>
                      <p className="text-xs text-muted-foreground mt-1">Strategy</p>
                    </div>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
        )
      )}

      {/* Create Dialog */}
      <Dialog open={createOpen} onOpenChange={setCreateOpen}>
        <DialogContent className="max-w-2xl max-h-[85vh] overflow-y-auto">
          <DialogHeader>
            <DialogTitle>Create Queue</DialogTitle>
            <DialogDescription>Configure a new ACD queue.</DialogDescription>
          </DialogHeader>
          <QueueForm form={createForm} onSubmit={(d) => createMutation.mutate(formToRequest(d))} isSubmitting={createMutation.isPending} error={createMutation.error} />
        </DialogContent>
      </Dialog>

      {/* Edit Dialog */}
      <Dialog open={!!editConfig} onOpenChange={() => setEditConfig(null)}>
        <DialogContent className="max-w-2xl max-h-[85vh] overflow-y-auto">
          <DialogHeader>
            <DialogTitle>Edit Queue: {editConfig?.name}</DialogTitle>
            <DialogDescription>Update queue configuration.</DialogDescription>
          </DialogHeader>
          <QueueForm
            form={editForm}
            onSubmit={(d) => editConfig && updateMutation.mutate({ id: editConfig.id, data: formToRequest(d) })}
            isSubmitting={updateMutation.isPending}
            submitLabel="Save Changes"
            error={updateMutation.error}
          />
        </DialogContent>
      </Dialog>

      {/* Delete Dialog */}
      <Dialog open={!!deleteConfig} onOpenChange={() => setDeleteConfig(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete Queue</DialogTitle>
            <DialogDescription>Delete <strong>{deleteConfig?.name}</strong>? This cannot be undone.</DialogDescription>
          </DialogHeader>
          {deleteMutation.error && <p className="text-sm text-destructive">{deleteMutation.error.message}</p>}
          <DialogFooter>
            <Button variant="outline" onClick={() => setDeleteConfig(null)}>Cancel</Button>
            <Button variant="destructive" onClick={() => deleteConfig && deleteMutation.mutate(deleteConfig.id)}>Delete</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Live Queue Detail Dialog */}
      <Dialog open={!!selectedQueue} onOpenChange={() => setSelectedQueue(null)}>
        <DialogContent className="max-w-2xl max-h-[80vh] overflow-y-auto">
          <DialogHeader>
            <DialogTitle>Queue: {selectedQueue}</DialogTitle>
            <DialogDescription>Real-time queue statistics and agent management.</DialogDescription>
          </DialogHeader>

          {queueStats && <QueueStatsPanel stats={queueStats} />}

          <div className="space-y-3 mt-4">
            <h3 className="font-semibold text-sm">Agents ({agents.length})</h3>
            {agents.length === 0 ? (
              <p className="text-sm text-muted-foreground">No agents logged in</p>
            ) : (
              <div className="space-y-2">
                {agents.map((agent) => (
                  <div key={agent.id} className="flex items-center justify-between p-3 rounded-lg border">
                    <div className="flex items-center gap-3">
                      <Badge variant={agentStateBadge(agent.state)}>{agent.state}</Badge>
                      <div>
                        <p className="text-sm font-medium">{agent.extension}</p>
                        <p className="text-xs text-muted-foreground">{agent.calls_handled} calls | Priority: {agent.priority}</p>
                      </div>
                    </div>
                    <div className="flex gap-1">
                      {agent.state === 'available' && (
                        <Button requires="POST /queues/:name/agents/:id/pause" variant="outline" size="sm" onClick={() => pauseAgentMutation.mutate({ name: selectedQueue!, agentId: agent.id })}>Pause</Button>
                      )}
                      {agent.state === 'paused' && (
                        <Button requires="POST /queues/:name/agents/:id/resume" variant="outline" size="sm" onClick={() => resumeAgentMutation.mutate({ name: selectedQueue!, agentId: agent.id })}>Resume</Button>
                      )}
                      <Button requires="DELETE /queues/:name/agents/:id" variant="outline" size="sm" className="text-destructive" onClick={() => {
                        if (confirm(`Log out agent ${agent.extension}?`)) logoutAgentMutation.mutate({ name: selectedQueue!, agentId: agent.id })
                      }}>Logout</Button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </DialogContent>
      </Dialog>
    </div>
  )
}

function QueueForm({ form, onSubmit, isSubmitting, submitLabel = 'Create Queue', error }: {
  form: ReturnType<typeof useForm<QueueFormData>>
  onSubmit: (data: QueueFormData) => void
  isSubmitting: boolean
  submitLabel?: string
  /** Why the API refused the last save. */
  error?: Error | null
}) {
  const { data: scheduleList = [] } = useQuery({ queryKey: ['schedules'], queryFn: schedules.list })
  const { data: groupList = [] } = useQuery({ queryKey: ['groups'], queryFn: groups.list })
  const { register, handleSubmit, watch, setValue } = form

  return (
    <form onSubmit={handleSubmit(onSubmit)} className="space-y-6">
      {/* Basic */}
      <div className="space-y-4">
        <h3 className="text-sm font-semibold text-muted-foreground uppercase tracking-wide">Basic</h3>
        <div className="grid grid-cols-2 gap-4">
          <div>
            <Label htmlFor="name">Queue Name</Label>
            <Input id="name" placeholder="e.g. Sales" {...register('name')} />
          </div>
          <div>
            <Label htmlFor="extension">Extension</Label>
            <Input id="extension" placeholder="e.g. 6000" {...register('extension')} />
          </div>
          <div>
            <Label>Distribution Strategy</Label>
            <Select value={watch('strategy')} onValueChange={(v) => setValue('strategy', v)}>
              <SelectTrigger><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="round_robin">Round Robin</SelectItem>
                <SelectItem value="longest_idle">Longest Idle</SelectItem>
                <SelectItem value="fewest_calls">Fewest Calls</SelectItem>
                <SelectItem value="random">Random</SelectItem>
                <SelectItem value="linear">Linear</SelectItem>
                <SelectItem value="skills_based">Skills Based</SelectItem>
                <SelectItem value="weighted">Weighted</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className="flex items-end">
            <div className="flex items-center gap-2">
              <Switch id="enabled" checked={watch('enabled')} onCheckedChange={(v) => setValue('enabled', v)} />
              <Label htmlFor="enabled">Enabled</Label>
            </div>
          </div>
        </div>
      </div>

      {/* Agents */}
      <div className="space-y-4">
        <h3 className="text-sm font-semibold text-muted-foreground uppercase tracking-wide">Agents</h3>
        <div>
          <Label htmlFor="agents">Agent Extensions (comma-separated)</Label>
          <Input id="agents" placeholder="e.g. 1001, 1002, 1003" {...register('agents')} />
        </div>
        <div className="space-y-2">
          <Label htmlFor="agent_group_id">And the members of</Label>
          <select
            id="agent_group_id"
            className="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm"
            {...register('agent_group_id')}
          >
            <option value="">No group</option>
            {groupList.map((g) => (
              <option key={g.id} value={g.id}>{g.name}</option>
            ))}
          </select>
          <p className="text-xs text-muted-foreground">
            A group's members may log in to the queue with the agent login code (*50).
          </p>
        </div>
        <div className="grid grid-cols-2 gap-4">
          <div>
            <Label htmlFor="priority">Queue Priority (lower = higher)</Label>
            <Input id="priority" type="number" {...register('priority', { valueAsNumber: true })} />
          </div>
          <div>
            <Label htmlFor="required_skills">Required Skills (comma-separated)</Label>
            <Input id="required_skills" placeholder="e.g. billing, english" {...register('required_skills')} />
          </div>
        </div>
      </div>

      {/* Queue Behavior */}
      <div className="space-y-4">
        <h3 className="text-sm font-semibold text-muted-foreground uppercase tracking-wide">Queue Behavior</h3>
        <div className="grid grid-cols-3 gap-4">
          <div>
            <Label htmlFor="max_wait_time_secs">Max Wait (seconds)</Label>
            <Input id="max_wait_time_secs" type="number" {...register('max_wait_time_secs', { valueAsNumber: true })} />
          </div>
          <div>
            <Label htmlFor="max_queue_depth">Max Queue Depth</Label>
            <Input id="max_queue_depth" type="number" {...register('max_queue_depth', { valueAsNumber: true })} />
          </div>
          <div>
            <Label htmlFor="overflow_destination">Overflow Destination</Label>
            <Input id="overflow_destination" placeholder="e.g. voicemail:6000" {...register('overflow_destination')} />
          </div>
          <div className="space-y-2">
            <Label htmlFor="schedule_id">Hours</Label>
            <select
              id="schedule_id"
              className="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm"
              {...register('schedule_id')}
            >
              <option value="">Always open</option>
              {scheduleList.map((sch) => (
                <option key={sch.id} value={sch.id}>{sch.name}</option>
              ))}
            </select>
          </div>
          <div className="space-y-2">
            <Label htmlFor="closed_target">When closed</Label>
            <Input id="closed_target" placeholder="voicemail, an extension, flow:<id>" {...register('closed_target')} />
          </div>
        </div>
        <div className="flex items-center gap-6">
          <div className="flex items-center gap-2">
            <Switch id="retry_on_no_answer" checked={watch('retry_on_no_answer')} onCheckedChange={(v) => setValue('retry_on_no_answer', v)} />
            <Label htmlFor="retry_on_no_answer">Retry on No Answer</Label>
          </div>
          <div className="flex items-center gap-2">
            <Switch id="record_calls" checked={watch('record_calls')} onCheckedChange={(v) => setValue('record_calls', v)} />
            <Label htmlFor="record_calls">Record Calls</Label>
          </div>
          <div className="flex items-center gap-2">
            <Switch id="callback_enabled" checked={watch('callback_enabled')} onCheckedChange={(v) => setValue('callback_enabled', v)} />
            <Label htmlFor="callback_enabled">Callback</Label>
          </div>
        </div>
      </div>

      {/* Announcements */}
      <div className="space-y-4">
        <h3 className="text-sm font-semibold text-muted-foreground uppercase tracking-wide">Announcements</h3>
        <div className="grid grid-cols-3 gap-4">
          <div className="flex items-end">
            <div className="flex items-center gap-2">
              <Switch id="announce_position" checked={watch('announce_position')} onCheckedChange={(v) => setValue('announce_position', v)} />
              <Label htmlFor="announce_position">Announce Position</Label>
            </div>
          </div>
          <div>
            <Label htmlFor="announce_interval_secs">Announce Interval (secs)</Label>
            <Input id="announce_interval_secs" type="number" {...register('announce_interval_secs', { valueAsNumber: true })} />
          </div>
          <div>
            <Label htmlFor="moh_class">Music on Hold Class</Label>
            <Input id="moh_class" placeholder="default" {...register('moh_class')} />
          </div>
        </div>
      </div>

      {/* What a node's [queue.queues.*] set (docs/CONFIGURATION_IN_DATABASE.md C9b) */}
      <div className="space-y-4">
        <h3 className="text-sm font-semibold text-muted-foreground uppercase tracking-wide">More</h3>
        <div className="grid grid-cols-2 gap-4">
          <div>
            <Label htmlFor="display_name">Display Name</Label>
            <Input id="display_name" placeholder="the queue's name" {...register('display_name')} />
          </div>
          <div>
            <Label htmlFor="overflow_destinations">Then overflow to (comma-separated, in order)</Label>
            <Input id="overflow_destinations" placeholder="queue:support, voicemail:6000" {...register('overflow_destinations')} />
          </div>
          <div>
            <Label htmlFor="hours">Open hours (one a line: days HH:MM-HH:MM)</Label>
            <textarea id="hours" rows={2} className="flex w-full rounded-md border border-input bg-background px-3 py-2 text-sm font-mono" placeholder="0,1,2,3,4 09:00-17:00" {...register('hours')} />
            <p className="text-xs text-muted-foreground">Days 0 (Monday) to 6, in the queue's timezone; empty is always open.</p>
          </div>
          <div className="space-y-2">
            <div>
              <Label htmlFor="timezone">Timezone</Label>
              <Input id="timezone" placeholder="UTC" {...register('timezone')} />
            </div>
            <div>
              <Label htmlFor="closed_destination">Outside those hours</Label>
              <Input id="closed_destination" placeholder="voicemail:6000" {...register('closed_destination')} />
            </div>
          </div>
          <div>
            <Label htmlFor="dtmf_exit_options">Exit keys (one a line: digit=destination)</Label>
            <textarea id="dtmf_exit_options" rows={2} className="flex w-full rounded-md border border-input bg-background px-3 py-2 text-sm font-mono" placeholder="1=voicemail:6000" {...register('dtmf_exit_options')} />
          </div>
          <div className="grid grid-cols-3 gap-2">
            <div>
              <Label htmlFor="callback_digit">Callback key</Label>
              <Input id="callback_digit" placeholder="2" {...register('callback_digit')} />
            </div>
            <div>
              <Label htmlFor="callback_max_attempts">Attempts</Label>
              <Input id="callback_max_attempts" type="number" {...register('callback_max_attempts', { valueAsNumber: true })} />
            </div>
            <div>
              <Label htmlFor="callback_retry_delay_secs">Every (s)</Label>
              <Input id="callback_retry_delay_secs" type="number" {...register('callback_retry_delay_secs', { valueAsNumber: true })} />
            </div>
          </div>
          <div>
            <Label htmlFor="agent_weights">Agent weights (one a line: agent=weight)</Label>
            <textarea id="agent_weights" rows={2} className="flex w-full rounded-md border border-input bg-background px-3 py-2 text-sm font-mono" placeholder="1001=40" {...register('agent_weights')} />
          </div>
          <div>
            <Label htmlFor="agent_priorities">Agent priorities (one a line: agent=priority)</Label>
            <textarea id="agent_priorities" rows={2} className="flex w-full rounded-md border border-input bg-background px-3 py-2 text-sm font-mono" placeholder="1001=1" {...register('agent_priorities')} />
          </div>
          <div>
            <Label htmlFor="agent_skills">Agent skills (one a line: agent=skill, skill)</Label>
            <textarea id="agent_skills" rows={2} className="flex w-full rounded-md border border-input bg-background px-3 py-2 text-sm font-mono" placeholder="1001=spanish, billing" {...register('agent_skills')} />
          </div>
          <div>
            <Label htmlFor="priority_escalation_secs">Raise a waiting call's priority every (s, 0 never)</Label>
            <Input id="priority_escalation_secs" type="number" {...register('priority_escalation_secs', { valueAsNumber: true })} />
          </div>
          <div>
            <Label htmlFor="entry_prompt">Entry prompt</Label>
            <Input id="entry_prompt" placeholder="welcome.wav" {...register('entry_prompt')} />
          </div>
          <div>
            <Label htmlFor="connect_prompt">Connect prompt</Label>
            <Input id="connect_prompt" placeholder="connecting.wav" {...register('connect_prompt')} />
          </div>
          <div>
            <Label htmlFor="announcement_language">Announcement language</Label>
            <Input id="announcement_language" placeholder="en" {...register('announcement_language')} />
          </div>
          <div className="flex items-end">
            <div className="flex items-center gap-2">
              <Switch id="announce_eta" checked={watch('announce_eta')} onCheckedChange={(v) => setValue('announce_eta', v)} />
              <Label htmlFor="announce_eta">Announce the expected wait</Label>
            </div>
          </div>
          <div>
            <Label>Recording format</Label>
            <Select value={watch('recording_format')} onValueChange={(v) => setValue('recording_format', v)}>
              <SelectTrigger><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="wav">WAV</SelectItem>
                <SelectItem value="opus">Opus</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div>
            <Label htmlFor="sla_warning_threshold_pct">Warn under service level (%, 0 never)</Label>
            <Input id="sla_warning_threshold_pct" type="number" step="any" {...register('sla_warning_threshold_pct', { valueAsNumber: true })} />
          </div>
          <div className="flex items-end">
            <div className="flex items-center gap-2">
              <Switch id="campaign_enabled" checked={watch('campaign_enabled')} onCheckedChange={(v) => setValue('campaign_enabled', v)} />
              <Label htmlFor="campaign_enabled">Dial out (campaign)</Label>
            </div>
          </div>
          <div className="grid grid-cols-2 gap-2">
            <div>
              <Label htmlFor="campaign_dial_ratio">Calls per agent</Label>
              <Input id="campaign_dial_ratio" type="number" step="any" {...register('campaign_dial_ratio', { valueAsNumber: true })} />
            </div>
            <div>
              <Label htmlFor="campaign_abandon_timeout_secs">Wait for an agent (s)</Label>
              <Input id="campaign_abandon_timeout_secs" type="number" {...register('campaign_abandon_timeout_secs', { valueAsNumber: true })} />
            </div>
          </div>
        </div>
      </div>

      {error && <p className="text-sm text-destructive">{error.message}</p>}
      <DialogFooter>
        <Button type="submit" disabled={isSubmitting}>
          {isSubmitting ? 'Saving...' : submitLabel}
        </Button>
      </DialogFooter>
    </form>
  )
}

function QueueStatsPanel({ stats }: { stats: QueueStatsResponse }) {
  return (
    <div className="grid grid-cols-2 md:grid-cols-4 gap-4">
      <StatCard icon={Phone} label="Calls Waiting" value={stats.calls_waiting} highlight={stats.calls_waiting > 0} />
      <StatCard icon={Users} label="Agents Available" value={stats.agents_available} />
      <StatCard icon={Clock} label="Avg Wait" value={formatDuration(Math.round(stats.avg_wait_time_secs))} />
      <StatCard icon={Clock} label="Longest Wait" value={formatDuration(Math.round(stats.longest_wait_secs))} />
      <StatCard icon={TrendingUp} label="Handled Today" value={stats.calls_handled_today} />
      <StatCard icon={Phone} label="Abandoned Today" value={stats.calls_abandoned_today} />
      <StatCard icon={Users} label="On Call" value={stats.agents_on_call} />
      <StatCard icon={TrendingUp} label="Service Level" value={`${Math.round(stats.service_level_pct)}%`} />
    </div>
  )
}

function StatCard({ icon: Icon, label, value, highlight }: {
  icon: React.ElementType; label: string; value: string | number; highlight?: boolean
}) {
  return (
    <div className="rounded-lg border p-3 text-center">
      <Icon className={`h-4 w-4 mx-auto mb-1 ${highlight ? 'text-warning' : 'text-muted-foreground'}`} />
      <p className="text-xl font-bold">{value}</p>
      <p className="text-xs text-muted-foreground">{label}</p>
    </div>
  )
}
