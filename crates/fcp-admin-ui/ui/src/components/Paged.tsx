/**
 * A list read a page at a time by cursor, its pager, and buttons that save
 * everything its filters match (the `{data, next_cursor, total}` lists of
 * docs/DEVELOPER_SURFACE.md phase 2c).
 */
import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ChevronLeft, ChevronRight, Download } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { Page } from '@/types'

const PAGE_SIZES = [10, 25, 50, 100]

/**
 * A list read a page at a time by cursor: the size chosen, the cursors of
 * the pages seen so far (to go back), and the page shown. Starts again at
 * the first page when `key` (the filters) or the size changes.
 */
export function usePaged<T>(key: unknown[], fetch: (cursor: string | undefined, size: number) => Promise<Page<T>>) {
  const [size, setSize] = useState(25)
  const [cursors, setCursors] = useState<(string | undefined)[]>([undefined])
  const index = cursors.length - 1
  const keyText = JSON.stringify(key)
  useEffect(() => { setCursors([undefined]) }, [keyText, size])
  const page = useQuery({
    queryKey: [...key, size, cursors[index]],
    queryFn: () => fetch(cursors[index], size),
    placeholderData: (previous) => previous,
  })
  return {
    rows: page.data?.data ?? [],
    loading: page.isLoading,
    pager: {
      index,
      size,
      total: page.data?.total ?? null,
      hasNext: !!page.data?.next_cursor,
      onSize: setSize,
      onPrev: () => setCursors((c) => (c.length > 1 ? c.slice(0, -1) : c)),
      onNext: () => {
        const next = page.data?.next_cursor
        if (next) setCursors((c) => [...c, next])
      },
    },
  }
}

type PagerProps = {
  index: number
  size: number
  total: number | null
  hasNext: boolean
  onSize: (n: number) => void
  onPrev: () => void
  onNext: () => void
}

/** Rows per page, where we are, and back and forward. */
export function Pager({ index, size, total, hasNext, onSize, onPrev, onNext, label }: PagerProps & { label: string }) {
  const pages = total != null ? Math.max(1, Math.ceil(total / size)) : null
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 text-sm">
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground">Rows per page</span>
        <Select value={String(size)} onValueChange={(v) => onSize(Number(v))}>
          <SelectTrigger className="h-8 w-20" aria-label={`${label}: rows per page`}><SelectValue /></SelectTrigger>
          <SelectContent>
            {PAGE_SIZES.map((n) => <SelectItem key={n} value={String(n)}>{n}</SelectItem>)}
          </SelectContent>
        </Select>
      </div>
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground" role="status">
          Page {index + 1}{pages != null ? ` of ${pages}` : ''}{total != null ? ` · ${total} in all` : ''}
        </span>
        <Button size="sm" variant="outline" onClick={onPrev} disabled={index === 0} aria-label={`${label}: previous page`}>
          <ChevronLeft className="h-4 w-4" />
        </Button>
        <Button size="sm" variant="outline" onClick={onNext} disabled={!hasNext} aria-label={`${label}: next page`}>
          <ChevronRight className="h-4 w-4" />
        </Button>
      </div>
    </div>
  )
}

/** Save everything the list's filters match, as CSV or JSON Lines. */
export function ExportButtons({ label, onExport }: { label: string; onExport: (format: 'csv' | 'jsonl') => Promise<void> }) {
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const run = async (format: 'csv' | 'jsonl') => {
    setBusy(true)
    setError('')
    try {
      await onExport(format)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The export failed')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex items-center gap-2">
      <Button size="sm" variant="outline" disabled={busy} onClick={() => run('csv')} aria-label={`Export ${label} as CSV`}>
        <Download className="mr-1 h-4 w-4" /> CSV
      </Button>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => run('jsonl')} aria-label={`Export ${label} as JSON Lines`}>
        <Download className="mr-1 h-4 w-4" /> JSON
      </Button>
      {error && <span className="text-sm text-destructive" role="alert">{error}</span>}
    </div>
  )
}
