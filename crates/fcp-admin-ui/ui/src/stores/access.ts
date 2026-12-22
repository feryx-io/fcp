import { create } from 'zustand'
import { auth } from '@/api/endpoints'

/**
 * What the signed-in person may do (docs/DEEP_TESTING_2.md D7a): every API
 * route they may call, as `METHOD template` (`PUT /users/:username`), from
 * `GET /auth/access`, which answers from the same table the API enforces.
 * The admin portal shows a page only to someone who may read it, and a
 * button only to someone who may make the call it makes.
 */
interface AccessState {
  routes: Set<string> | null
  load: () => Promise<void>
  clear: () => void
}

export const useAccessStore = create<AccessState>()((set) => ({
  routes: null,
  load: async () => {
    try {
      const access = await auth.access()
      set({ routes: new Set(access.routes) })
    } catch {
      // Not told: show nothing that needs a permission; the API refuses
      // anyway.
      set({ routes: new Set() })
    }
  },
  clear: () => set({ routes: null }),
}))

/** Whether `routes` allows any of `wanted` (`'POST /users'`). */
export function allows(routes: Set<string> | null, wanted: string | string[] | undefined): boolean {
  if (wanted === undefined) return true
  if (!routes) return false
  const list = Array.isArray(wanted) ? wanted : [wanted]
  return list.some((route) => routes.has(route))
}

/**
 * `can('POST /users')`: whether the signed-in person may call the route.
 * A list is any of them.
 */
export function useCan(): (wanted: string | string[] | undefined) => boolean {
  const routes = useAccessStore((s) => s.routes)
  return (wanted) => allows(routes, wanted)
}
