import { useState } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import type { ColumnDef } from '@tanstack/react-table'
import { Plus, MoreHorizontal, ArrowUpDown, Workflow, Pencil } from 'lucide-react'
import { useNavigate } from 'react-router-dom'
import { useForm } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import { z } from 'zod'
import { DataTable } from '@/components/DataTable'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription,
} from '@/components/ui/dialog'
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { flows } from '@/api/endpoints'
import { useIsPlatformAdmin } from '@/components/TenantSelector'
import { useTenantStore } from '@/stores/tenant'
import { useCan } from '@/stores/access'
import type { FlowResponse } from '@/types'

const createFlowSchema = z.object({
  id: z.string().min(1, 'ID is required').regex(/^[a-z0-9-]+$/, 'Lowercase letters, numbers, and hyphens only'),
  name: z.string().min(1, 'Name is required'),
  description: z.string().optional(),
})

type CreateFlowForm = z.infer<typeof createFlowSchema>

export function FlowsPage() {
  const [dialogOpen, setDialogOpen] = useState(false)
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const can = useCan()

  const { data, isLoading } = useQuery({
    queryKey: ['flows'],
    queryFn: () => flows.list(),
  })

  const flowList = data ?? []

  const createMutation = useMutation({
    mutationFn: flows.create,
    onSuccess: (flow) => {
      queryClient.invalidateQueries({ queryKey: ['flows'] })
      setDialogOpen(false)
      navigate(`/admin/flows/${flow.id}`)
    },
  })

  const deleteMutation = useMutation({
    mutationFn: flows.delete,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['flows'] }),
    // A flow a number or a queue still runs is refused: say why.
    onError: (err) => alert(`Failed to delete the flow: ${(err as Error).message}`),
  })

  const columns: ColumnDef<FlowResponse>[] = [
    {
      accessorKey: 'name',
      header: ({ column }) => (
        <Button variant="ghost" onClick={() => column.toggleSorting(column.getIsSorted() === 'asc')}>
          Name <ArrowUpDown className="ml-2 h-4 w-4" />
        </Button>
      ),
      cell: ({ row }) => (
        <div>
          <button
            className="font-medium text-primary hover:underline"
            onClick={() => navigate(`/admin/flows/${row.original.id}`)}
          >
            {row.original.name}
          </button>
          {row.original.description && (
            <p className="text-xs text-muted-foreground">{row.original.description}</p>
          )}
        </div>
      ),
    },
    {
      accessorKey: 'id',
      header: 'ID',
      cell: ({ row }) => <span className="font-mono text-xs">{row.original.id}</span>,
    },
    {
      accessorKey: 'version',
      header: 'Version',
      cell: ({ row }) => <Badge variant="outline">v{row.original.version}</Badge>,
    },
    {
      accessorKey: 'enabled',
      header: 'Status',
      cell: ({ row }) => (
        <Badge variant={row.original.enabled ? 'success' : 'secondary'}>
          {row.original.enabled ? 'Active' : 'Disabled'}
        </Badge>
      ),
    },
    {
      accessorKey: 'nodes',
      header: 'Nodes',
      cell: ({ row }) => {
        const count = Object.keys(row.original.nodes || {}).length
        return <span className="text-sm">{count}</span>
      },
    },
    {
      accessorKey: 'updated_at',
      header: 'Last Updated',
      cell: ({ row }) => row.original.updated_at
        ? new Date(row.original.updated_at).toLocaleDateString()
        : '-',
    },
    {
      id: 'actions',
      cell: ({ row }) => (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon" aria-label="Actions">
              <MoreHorizontal className="h-4 w-4" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onClick={() => navigate(`/admin/flows/${row.original.id}`)}>
              <Pencil className="mr-2 h-4 w-4" />
              Edit Flow
            </DropdownMenuItem>
            {can('DELETE /flows/:id') && (
              <DropdownMenuItem
                className="text-destructive"
                onClick={() => {
                  if (confirm(`Delete flow "${row.original.name}"?`)) {
                    deleteMutation.mutate(row.original.id)
                  }
                }}
              >
                Delete
              </DropdownMenuItem>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      ),
    },
  ]

  const {
    register, handleSubmit, reset,
    formState: { errors },
  } = useForm<CreateFlowForm>({ resolver: zodResolver(createFlowSchema) })

  const onSubmit = (data: CreateFlowForm) => {
    createMutation.mutate({
      id: data.id,
      name: data.name,
      description: data.description,
      initial_node: 'start',
      // A flow the engine takes: a node's next is a node, so the greeting
      // leads to a hangup (a null next was refused, and no flow could be
      // made here).
      nodes: {
        start: { type: 'say', label: 'Start', text: 'Welcome', next: 'end' },
        end: { type: 'hangup', label: 'End' },
      },
    })
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-3xl font-bold tracking-tight">IVR Flows</h1>
          <p className="text-muted-foreground">Build and manage interactive voice response flows</p>
        </div>
        <Button onClick={() => { reset(); setDialogOpen(true) }} requires="POST /flows">
          <Plus className="mr-2 h-4 w-4" />
          New Flow
        </Button>
      </div>

      <UntenantedFlows />

      {isLoading ? (
        <div className="flex h-32 items-center justify-center text-muted-foreground">Loading...</div>
      ) : (
        <DataTable columns={columns} data={flowList} searchKey="name" searchPlaceholder="Search flows..." />
      )}

      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Workflow className="h-5 w-5" />
              Create New Flow
            </DialogTitle>
            <DialogDescription>Create a new IVR flow. You can edit it visually after creation.</DialogDescription>
          </DialogHeader>
          <form onSubmit={handleSubmit(onSubmit)} className="space-y-4">
            <div className="space-y-2">
              <Label htmlFor="flow-id">Flow ID *</Label>
              <Input id="flow-id" placeholder="e.g., main-menu" {...register('id')} />
              {errors.id && <p className="text-sm text-destructive">{errors.id.message}</p>}
            </div>
            <div className="space-y-2">
              <Label htmlFor="flow-name">Display Name *</Label>
              <Input id="flow-name" placeholder="e.g., Main Menu" {...register('name')} />
              {errors.name && <p className="text-sm text-destructive">{errors.name.message}</p>}
            </div>
            <div className="space-y-2">
              <Label htmlFor="flow-desc">Description</Label>
              <Input id="flow-desc" placeholder="Optional description" {...register('description')} />
            </div>
            {createMutation.error && <p className="text-sm text-destructive">{(createMutation.error as Error).message}</p>}
            <div className="flex justify-end gap-2">
              <Button type="button" variant="outline" onClick={() => setDialogOpen(false)}>Cancel</Button>
              <Button type="submit" disabled={createMutation.isPending}>
                {createMutation.isPending ? 'Creating...' : 'Create & Edit'}
              </Button>
            </div>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  )
}

/**
 * Flows from before tenancy that nothing tied to one tenant: a platform
 * administrator gives each to the tenant picked in the top bar. Nothing
 * shows when there are none.
 */
function UntenantedFlows() {
  const isPlatformAdmin = useIsPlatformAdmin()
  const { selectedTenantId } = useTenantStore()
  const queryClient = useQueryClient()
  const { data = [] } = useQuery({
    queryKey: ['flows', 'untenanted'],
    queryFn: flows.untenanted,
    enabled: isPlatformAdmin,
  })
  const assign = useMutation({
    mutationFn: (id: string) => flows.assign(id, selectedTenantId ?? ''),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['flows'] }),
  })
  if (!isPlatformAdmin || data.length === 0) return null
  return (
    <div className="rounded-lg border border-amber-300 bg-amber-50 p-4 dark:border-amber-800 dark:bg-amber-950/40 space-y-2">
      <p className="text-sm font-medium">Flows without a tenant</p>
      <p className="text-xs text-muted-foreground">
        Made before flows had tenants, and named by no single tenant. Calls of any tenant may still run them
        until each is given to its tenant.
      </p>
      <ul className="space-y-1">
        {data.map((f) => (
          <li key={f.id} className="flex items-center justify-between gap-2 text-sm">
            <span><span className="font-mono">{f.id}</span> {f.name}</span>
            <Button
              size="sm"
              variant="outline"
              disabled={!selectedTenantId || assign.isPending}
              requires="POST /flows/:id/assign"
              onClick={() => assign.mutate(f.id)}
            >
              Give to this tenant
            </Button>
          </li>
        ))}
      </ul>
      {assign.error && <p className="text-sm text-destructive">{(assign.error as Error).message}</p>}
    </div>
  )
}
