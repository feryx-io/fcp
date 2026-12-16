import { useState, useEffect } from 'react'
import { Link, Outlet, useLocation } from 'react-router-dom'
import {
  Archive, LayoutDashboard, Users, UsersRound, Phone, MonitorSmartphone, Link2, Building2, MapPin, Settings, LogOut, Moon, Sun, Monitor, Menu, ChevronLeft, PhoneCall, FileText, Headphones, Voicemail, Radio, RadioTower, Activity, Server, Shield, Workflow, Globe, Key, ScrollText, Scale, Search, X, FileAudio, Video, Disc, Siren, Coins, Cable, CalendarClock, ShieldCheck, BedDouble, Webhook, KeyRound, Palette, HeartPulse, CircleParking, Mic, FileSearch, Hash, HardDrive, ShieldAlert, Mail, Cloud, Lock, SlidersHorizontal, BellRing,
} from 'lucide-react'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem,
  DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { TooltipProvider, Tooltip, TooltipTrigger, TooltipContent } from '@/components/ui/tooltip'
import { useAuthStore } from '@/stores/auth'
import { TenantContextPicker } from '@/components/TenantSelector'
import { AppMark } from '@/components/AppMark'
import { nextTheme, themeLabel, useThemeStore, type Theme } from '@/stores/theme'
import { useWebSocketStore } from '@/stores/websocket'
import { ToastContainer } from '@/components/ToastContainer'
import { CommandPalette } from '@/components/CommandPalette'
import { me } from '@/api/endpoints'
import { RestartBanner } from '@/components/RestartBanner'

interface NavItem {
  label: string
  href: string
  icon: React.ElementType
  section?: string
  /** The platform's own, for a platform administrator only. */
  platformOnly?: boolean
}

const navItems: NavItem[] = [
  { label: 'Dashboard', href: '/admin', icon: LayoutDashboard },
  // Management
  { label: 'Users', href: '/admin/users', icon: Users, section: 'Management' },
  { label: 'Groups', href: '/admin/groups', icon: UsersRound, section: 'Management' },
  { label: 'Extensions', href: '/admin/extensions', icon: Phone, section: 'Management' },
  { label: 'Devices', href: '/admin/devices', icon: MonitorSmartphone, section: 'Management' },
  { label: 'Phone templates', href: '/admin/templates', icon: FileText, section: 'Management' },
  { label: 'Firmware', href: '/admin/firmware', icon: Disc, section: 'Management' },
  { label: 'Branding', href: '/admin/branding', icon: Palette, section: 'Management' },
  { label: 'Phone Numbers', href: '/admin/phone-numbers', icon: Phone, section: 'Management' },
  { label: 'Line Bindings', href: '/admin/line-bindings', icon: Link2, section: 'Management' },
  { label: 'Tenants', href: '/admin/tenants', icon: Building2, section: 'Management' },
  { label: 'Locations', href: '/admin/locations', icon: MapPin, section: 'Management' },
  // Operations
  { label: 'Registrations', href: '/admin/registrations', icon: MonitorSmartphone, section: 'Operations' },
  { label: 'Active Calls', href: '/admin/calls', icon: PhoneCall, section: 'Operations' },
  { label: 'Call History', href: '/admin/cdrs', icon: FileText, section: 'Operations' },
  { label: 'Queues', href: '/admin/queues', icon: Headphones, section: 'Operations' },
  { label: 'Conferences', href: '/admin/conferences', icon: Video, section: 'Operations' },
  { label: 'Voicemail', href: '/admin/voicemail', icon: Voicemail, section: 'Operations' },
  { label: 'Recordings', href: '/admin/recordings', icon: Disc, section: 'Operations' },
  { label: 'Presence', href: '/admin/presence', icon: Radio, section: 'Operations' },
  { label: 'Hoteling', href: '/admin/hoteling', icon: BedDouble, section: 'Operations' },
  { label: 'Hunt & Pickup Groups', href: '/admin/call-groups', icon: Users, section: 'Operations' },
  { label: 'Account Codes', href: '/admin/account-codes', icon: KeyRound, section: 'Operations' },
  { label: 'Parking', href: '/admin/parking', icon: CircleParking, section: 'Operations' },
  { label: 'Audio Prompts', href: '/admin/prompts', icon: FileAudio, section: 'Operations' },
  { label: 'Speech', href: '/admin/speech', icon: Mic, section: 'Operations' },
  { label: 'Events', href: '/admin/events', icon: Activity, section: 'Operations' },
  { label: 'Emergency', href: '/admin/emergency', icon: Siren, section: 'Operations' },
  // Advanced
  { label: 'SIP Trunks', href: '/admin/trunks', icon: Server, section: 'Advanced' },
  { label: 'Providers', href: '/admin/providers', icon: Cloud, section: 'Advanced' },
  { label: 'Routing Rules', href: '/admin/routing', icon: Shield, section: 'Advanced' },
  { label: 'Dial Plan', href: '/admin/dial-plan', icon: Hash, section: 'Advanced' },
  { label: 'Schedules', href: '/admin/schedules', icon: CalendarClock, section: 'Advanced' },
  { label: 'Classes of Service', href: '/admin/classes-of-service', icon: ShieldCheck, section: 'Advanced' },
  { label: 'Least-Cost Routes', href: '/admin/lcr', icon: Coins, section: 'Advanced' },
  { label: 'IVR Flows', href: '/admin/flows', icon: Workflow, section: 'Advanced' },
  { label: 'Flow Traces', href: '/admin/flow-traces', icon: Activity, section: 'Advanced' },
  { label: 'API Tokens', href: '/admin/tokens', icon: Key, section: 'Advanced' },
  { label: 'Webhooks', href: '/admin/webhooks', icon: Webhook, section: 'Advanced' },
  { label: 'Single Sign-On', href: '/admin/sso', icon: KeyRound, section: 'Advanced' },
  // System (docs/SERVICES.md §3)
  { label: 'Services', href: '/admin/services', icon: HeartPulse, section: 'System', platformOnly: true },
  { label: 'Cluster', href: '/admin/cluster', icon: Globe, section: 'System', platformOnly: true },
  { label: 'Backups', href: '/admin/backups', icon: Archive, section: 'System' },
  { label: 'Storage', href: '/admin/storage', icon: HardDrive, section: 'System' },
  { label: 'Encryption', href: '/admin/encryption', icon: Lock, section: 'System', platformOnly: true },
  { label: 'Sign-in security', href: '/admin/sign-in-security', icon: ShieldAlert, section: 'System', platformOnly: true },
  { label: 'SNMP', href: '/admin/snmp', icon: RadioTower, section: 'System', platformOnly: true },
  { label: 'Email', href: '/admin/email', icon: Mail, section: 'System' },
  { label: 'Sites', href: '/admin/sites', icon: Cable, section: 'System' },
  { label: 'Configuration', href: '/admin/configuration', icon: SlidersHorizontal, section: 'System', platformOnly: true },
  { label: 'Platform Trunks', href: '/admin/platform-trunks', icon: Server, section: 'System', platformOnly: true },
  { label: 'Header Rules', href: '/admin/header-rules', icon: FileText, section: 'System', platformOnly: true },
  { label: 'Push Apps', href: '/admin/push-apps', icon: BellRing, section: 'System', platformOnly: true },
  { label: 'SIPREC', href: '/admin/siprec', icon: Disc, section: 'System', platformOnly: true },
  { label: 'Platform Webhooks', href: '/admin/platform-webhooks', icon: Webhook, section: 'System', platformOnly: true },
  { label: 'Platform LCR', href: '/admin/platform-lcr', icon: Coins, section: 'System', platformOnly: true },
  { label: 'Logs', href: '/admin/logs', icon: FileSearch, section: 'System' },
  { label: 'Audit Log', href: '/admin/audit', icon: ScrollText, section: 'System' },
  { label: 'Compliance', href: '/admin/compliance', icon: Scale, section: 'System' },
]

const themeIcon = (theme: Theme) => {
  switch (theme) {
    case 'dark': return Sun
    case 'light': return Moon
    case 'feryx': return Palette
    default: return Monitor
  }
}

export function AdminLayout() {
  const [collapsed, setCollapsed] = useState(false)
  const [mobileOpen, setMobileOpen] = useState(false)
  const location = useLocation()
  const { user, logout } = useAuthStore()
  const { theme, setTheme } = useThemeStore()
  const { connected, connect, disconnect } = useWebSocketStore()
  const [headerAvatarUrl, setHeaderAvatarUrl] = useState<string | null>(null)

  // Connect WebSocket on mount
  useEffect(() => {
    connect()
    return () => disconnect()
  }, [connect, disconnect])

  // Fetch avatar for header
  useEffect(() => {
    me.getProfile().then((p) => {
      if (p.has_profile_picture) {
        me.fetchAvatar().then(setHeaderAvatarUrl).catch(() => {})
      }
    }).catch(() => {})
  }, [])

  // Close mobile drawer on navigation
  useEffect(() => {
    setMobileOpen(false)
  }, [location.pathname])

  const isActive = (href: string) => {
    if (href === '/admin') return location.pathname === '/admin'
    return location.pathname.startsWith(href)
  }

  // Group nav items by section
  const sections: { label: string | null; items: NavItem[] }[] = []
  let currentSection: string | null | undefined = undefined
  // A tenant's administrator never sees the platform's own pages.
  const platformAdmin = user?.role === 'super_admin'
  navItems.filter((item) => platformAdmin || !item.platformOnly).forEach((item) => {
    const section = item.section ?? null
    if (section !== currentSection) {
      sections.push({ label: section, items: [] })
      currentSection = section
    }
    sections[sections.length - 1].items.push(item)
  })

  const ThemeIcon = themeIcon(theme)
  // A System page: where the restart banner is shown.
  const systemPage = navItems.some((item) => item.section === 'System' && isActive(item.href))

  const sidebarContent = (
    <>
      {/* Navigation */}
      <nav className="flex-1 overflow-y-auto p-2" aria-label="Main navigation">
        {sections.map((section, sectionIdx) => (
          <div key={sectionIdx}>
            {section.label && !collapsed && (
              <p className="text-xs font-semibold text-muted-foreground uppercase tracking-wider px-3 pt-4 pb-1">
                {section.label}
              </p>
            )}
            {section.label && collapsed && sectionIdx > 0 && (
              <div className="my-2 border-t" />
            )}
            {section.items.map((item) => {
              const Icon = item.icon
              const active = isActive(item.href)

              if (collapsed && !mobileOpen) {
                return (
                  <Tooltip key={item.href}>
                    <TooltipTrigger asChild>
                      <Link
                        to={item.href}
                        aria-current={active ? 'page' : undefined}
                        className={cn(
                          'flex items-center justify-center rounded-md p-2 my-1 transition-colors',
                          active
                            ? 'nav-active bg-primary text-primary-foreground'
                            : 'text-muted-foreground hover:bg-accent hover:text-accent-foreground',
                        )}
                      >
                        <Icon className="h-5 w-5" />
                      </Link>
                    </TooltipTrigger>
                    <TooltipContent side="right">{item.label}</TooltipContent>
                  </Tooltip>
                )
              }

              return (
                <Link
                  key={item.href}
                  to={item.href}
                  aria-current={active ? 'page' : undefined}
                  className={cn(
                    'flex items-center gap-3 rounded-md px-3 py-2 my-1 text-sm font-medium transition-colors',
                    active
                      ? 'nav-active bg-primary text-primary-foreground'
                      : 'text-muted-foreground hover:bg-accent hover:text-accent-foreground',
                  )}
                >
                  <Icon className="h-5 w-5" />
                  {item.label}
                </Link>
              )
            })}
          </div>
        ))}
      </nav>

      {/* Footer */}
      <div className="border-t p-2">
        {collapsed && !mobileOpen ? (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                className="w-full"
                aria-label={`Switch theme (current: ${themeLabel(theme)})`}
                onClick={() => setTheme(nextTheme(theme))}
              >
                <ThemeIcon className="h-4 w-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">Theme: {themeLabel(theme)}</TooltipContent>
          </Tooltip>
        ) : (
          <Button
            variant="ghost"
            className="w-full justify-start gap-2"
            aria-label={`Switch theme (current: ${themeLabel(theme)})`}
            onClick={() => setTheme(nextTheme(theme))}
          >
            <ThemeIcon className="h-4 w-4" />
            {themeLabel(theme)} Mode
          </Button>
        )}
      </div>
    </>
  )

  return (
    <TooltipProvider>
      {/* Skip to content link */}
      <a
        href="#main-content"
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-[70] focus:rounded-md focus:bg-primary focus:px-4 focus:py-2 focus:text-primary-foreground"
      >
        Skip to content
      </a>

      <div className="flex h-screen overflow-hidden">
        {/* Mobile overlay */}
        {mobileOpen && (
          <div
            className="fixed inset-0 z-40 bg-black/50 md:hidden"
            onClick={() => setMobileOpen(false)}
            aria-hidden="true"
          />
        )}

        {/* Sidebar — desktop */}
        <aside
          className={cn(
            'hidden md:flex flex-col border-r bg-card transition-all duration-200',
            collapsed ? 'w-16' : 'w-64',
          )}
        >
          {/* Logo */}
          <div className="flex h-14 items-center border-b px-4">
            {!collapsed && (
              <Link to="/admin" className="flex items-center gap-2">
                <AppMark className="h-6 w-6" />
                <span className="text-lg font-bold">FCP Admin</span>
              </Link>
            )}
            <Button
              variant="ghost"
              size="icon"
              className={cn('ml-auto', collapsed && 'mx-auto')}
              aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
              onClick={() => setCollapsed(!collapsed)}
            >
              {collapsed ? <Menu className="h-4 w-4" /> : <ChevronLeft className="h-4 w-4" />}
            </Button>
          </div>
          {sidebarContent}
        </aside>

        {/* Sidebar — mobile drawer */}
        <aside
          className={cn(
            'fixed inset-y-0 left-0 z-50 flex w-64 flex-col border-r bg-card transition-transform duration-200 md:hidden',
            mobileOpen ? 'translate-x-0' : '-translate-x-full',
          )}
        >
          <div className="flex h-14 items-center justify-between border-b px-4">
            <Link to="/admin" className="flex items-center gap-2">
              <AppMark className="h-6 w-6" />
              <span className="text-lg font-bold">FCP Admin</span>
            </Link>
            <Button
              variant="ghost"
              size="icon"
              aria-label="Close menu"
              onClick={() => setMobileOpen(false)}
            >
              <X className="h-4 w-4" />
            </Button>
          </div>
          {sidebarContent}
        </aside>

        {/* Main content */}
        <div className="flex flex-1 flex-col overflow-hidden">
          {/* Header */}
          <header className="flex h-14 items-center justify-between border-b bg-card px-4 md:px-6">
            <div className="flex items-center gap-3">
              {/* Mobile menu button */}
              <Button
                variant="ghost"
                size="icon"
                className="md:hidden"
                aria-label="Open menu"
                onClick={() => setMobileOpen(true)}
              >
                <Menu className="h-5 w-5" />
              </Button>
              <Breadcrumbs />
            </div>
            <div className="flex items-center gap-2 md:gap-4">
              <TenantContextPicker />
              {/* Search hint */}
              <button
                className="hidden md:flex items-center gap-2 text-xs text-muted-foreground bg-muted rounded-md px-3 py-1.5 hover:bg-accent transition-colors"
                aria-label="Open search (Ctrl+K)"
                onClick={() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true }))}
              >
                <Search className="h-3 w-3" />
                Search...
                <kbd className="bg-background rounded px-1 py-0.5 text-[10px]">⌘K</kbd>
              </button>
              {/* WebSocket indicator */}
              <span
                className={cn(
                  'h-2 w-2 rounded-full',
                  connected ? 'bg-green-500' : 'bg-muted-foreground',
                )}
                role="status"
                aria-label={connected ? 'Live connection active' : 'Disconnected'}
              />
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="ghost" className="gap-2" aria-label="User menu">
                    {headerAvatarUrl ? (
                      <img src={headerAvatarUrl} alt="" className="h-8 w-8 rounded-full object-cover" />
                    ) : (
                      <div className="flex h-8 w-8 items-center justify-center rounded-full bg-primary text-primary-foreground text-xs font-bold">
                        {(user?.display_name || user?.username || 'U').charAt(0).toUpperCase()}
                      </div>
                    )}
                    <span className="hidden md:inline">{user?.username}</span>
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuLabel>
                    {user?.display_name || user?.username}
                    <p className="text-xs font-normal text-muted-foreground">{user?.role}</p>
                  </DropdownMenuLabel>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem asChild>
                    <Link to="/admin/settings">
                      <Settings className="mr-2 h-4 w-4" />
                      Settings
                    </Link>
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={logout}>
                    <LogOut className="mr-2 h-4 w-4" />
                    Log out
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </header>

          {/* Page content */}
          <main id="main-content" className="flex-1 overflow-y-auto p-4 md:p-6">
            {platformAdmin && systemPage && <RestartBanner />}
            <Outlet />
          </main>
        </div>

        {/* Toast notifications */}
        <ToastContainer />

        {/* Command palette (Cmd+K) */}
        <CommandPalette />
      </div>
    </TooltipProvider>
  )
}

function Breadcrumbs() {
  const location = useLocation()
  const segments = location.pathname.split('/').filter(Boolean)

  const breadcrumbs = segments.map((segment, index) => {
    const href = '/' + segments.slice(0, index + 1).join('/')
    const label = segment
      .replace(/-/g, ' ')
      .replace(/\b\w/g, (c) => c.toUpperCase())
    return { href, label }
  })

  return (
    <nav aria-label="Breadcrumb" className="flex items-center gap-1 text-sm text-muted-foreground">
      {breadcrumbs.map((crumb, i) => (
        <span key={crumb.href} className="flex items-center gap-1">
          {i > 0 && <span aria-hidden="true">/</span>}
          {i === breadcrumbs.length - 1 ? (
            <span className="font-medium text-foreground" aria-current="page">{crumb.label}</span>
          ) : (
            <Link to={crumb.href} className="hover:text-foreground transition-colors">
              {crumb.label}
            </Link>
          )}
        </span>
      ))}
    </nav>
  )
}
