/**
 * "Restart needed" on every System page (docs/CONFIGURATION_IN_DATABASE.md
 * §2.6): the nodes up now whose beacons say settings are waiting for their
 * next start, each with the keys, leading to System › Configuration where
 * each can be drained and restarted. A platform administrator's only.
 */
import { Link } from 'react-router-dom'
import { useQuery } from '@tanstack/react-query'
import { RotateCw } from 'lucide-react'
import { services, type ServiceView } from '@/api/endpoints'

/** The platform's own nodes up now with keys waiting for a restart. */
export function waitingNodes(list: ServiceView[] | undefined): ServiceView[] {
  return (list ?? []).filter(
    (s) =>
      !s.site_id &&
      !['down', 'stopped', 'stopping'].includes(s.state) &&
      (s.settings?.pending_restart.length ?? 0) > 0,
  )
}

export function RestartBanner() {
  const list = useQuery({
    queryKey: ['services', 'list'],
    queryFn: services.list,
    refetchInterval: 15_000,
  })
  const waiting = waitingNodes(list.data)
  if (waiting.length === 0) return null
  return (
    <div
      role="alert"
      aria-label="Restart needed"
      className="mb-4 rounded-md border border-yellow-500/50 bg-yellow-50 p-3 text-sm dark:bg-yellow-950/30"
    >
      <div className="flex items-start gap-2">
        <RotateCw className="mt-0.5 h-4 w-4 shrink-0" />
        <div className="flex-1 space-y-1">
          <p className="font-semibold">Restart needed</p>
          <ul className="space-y-0.5">
            {waiting.map((s) => (
              <li key={s.id}>
                <Link
                  className="font-mono underline"
                  to={`/admin/configuration?tab=nodes&node=${encodeURIComponent(s.id)}`}
                >
                  {s.id}
                </Link>{' '}
                ({s.kind}{s.restarting ? ', restarting' : ''}): {s.settings?.pending_restart.join(', ')}
              </li>
            ))}
          </ul>
          <p className="text-muted-foreground">
            These settings were saved but take effect at each node&apos;s next start.{' '}
            <Link className="underline" to="/admin/configuration?tab=nodes">
              Drain and restart them from Configuration
            </Link>
            , one node of a kind at a time.
          </p>
        </div>
      </div>
    </div>
  )
}
