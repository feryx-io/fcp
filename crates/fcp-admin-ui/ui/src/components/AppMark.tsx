import { Boxes } from 'lucide-react'
import { cn } from '@/lib/utils'
import feryxEmblem from '@/assets/feryx-emblem.png'
import feryxWordmark from '@/assets/feryx-wordmark.png'

/**
 * The app's mark beside its name: the cube, or under the Feryx theme the
 * Feryx emblem. Both are rendered and the theme's CSS shows one, so the
 * choice follows the theme without a re-render.
 */
export function AppMark({ className }: { className?: string }) {
  return (
    <>
      <Boxes className={cn('not-feryx text-primary', className)} aria-hidden />
      <img src={feryxEmblem} alt="" aria-hidden className={cn('feryx-only w-auto', className)} />
    </>
  )
}

/** The sign-in page's mark: the cube, or the Feryx wordmark. */
export function SignInMark() {
  return (
    <>
      <Boxes className="not-feryx h-12 w-12 text-primary" aria-hidden />
      <img src={feryxWordmark} alt="Feryx" className="feryx-only h-8 w-auto" />
    </>
  )
}
