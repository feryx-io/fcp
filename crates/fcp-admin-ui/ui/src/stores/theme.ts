import { create } from 'zustand'
import { persist } from 'zustand/middleware'

/** Light, dark, the OS's choice, or Feryx (feryx.io's palette, always dark). */
export type Theme = 'light' | 'dark' | 'system' | 'feryx'

export const THEMES: readonly Theme[] = ['light', 'dark', 'system', 'feryx']

export const themeLabel = (theme: Theme): string => {
  switch (theme) {
    case 'dark': return 'Dark'
    case 'light': return 'Light'
    case 'feryx': return 'Feryx'
    default: return 'System'
  }
}

/** The theme the sidebar's button moves to. */
export const nextTheme = (current: Theme): Theme =>
  THEMES[(THEMES.indexOf(current) + 1) % THEMES.length]

/** Light or dark, for what takes only those (the flow canvases). */
export const colorMode = (theme: Theme): 'light' | 'dark' | 'system' =>
  theme === 'feryx' ? 'dark' : theme

interface ThemeState {
  theme: Theme
  setTheme: (theme: Theme) => void
}

function applyTheme(theme: Theme) {
  const root = document.documentElement
  const dark =
    theme === 'dark' ||
    theme === 'feryx' ||
    (theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches)
  root.classList.toggle('dark', dark)
  root.classList.toggle('feryx', theme === 'feryx')
}

export const useThemeStore = create<ThemeState>()(
  persist(
    (set) => ({
      theme: 'system',
      setTheme: (theme: Theme) => {
        set({ theme })
        applyTheme(theme)
      },
    }),
    {
      name: 'fcp-theme',
    },
  ),
)

// Apply theme on page load
applyTheme(useThemeStore.getState().theme)

// Re-apply when OS preference changes (for 'system' mode)
window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
  applyTheme(useThemeStore.getState().theme)
})
