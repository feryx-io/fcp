import { TenantScope } from '@/components/TenantSelector'
import { lazy, Suspense } from 'react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom'
import { AdminLayout } from '@/layouts/AdminLayout'
import { UserLayout } from '@/layouts/UserLayout'
import { useAuthStore } from '@/stores/auth'

// Lazy-loaded pages
const LoginPage = lazy(() => import('@/pages/LoginPage').then((m) => ({ default: m.LoginPage })))
const ChangePasswordPage = lazy(() => import('@/pages/ChangePasswordPage').then((m) => ({ default: m.ChangePasswordPage })))
const DashboardPage = lazy(() => import('@/pages/DashboardPage').then((m) => ({ default: m.DashboardPage })))
const UsersPage = lazy(() => import('@/pages/UsersPage').then((m) => ({ default: m.UsersPage })))
const ExtensionsPage = lazy(() => import('@/pages/ExtensionsPage').then((m) => ({ default: m.ExtensionsPage })))
const DevicesPage = lazy(() => import('@/pages/DevicesPage').then((m) => ({ default: m.DevicesPage })))
const PhoneNumbersPage = lazy(() => import('@/pages/PhoneNumbersPage').then((m) => ({ default: m.PhoneNumbersPage })))
const LineBindingsPage = lazy(() => import('@/pages/LineBindingsPage').then((m) => ({ default: m.LineBindingsPage })))
const TenantsPage = lazy(() => import('@/pages/TenantsPage').then((m) => ({ default: m.TenantsPage })))
const LocationsPage = lazy(() => import('@/pages/LocationsPage').then((m) => ({ default: m.LocationsPage })))
const ActiveCallsPage = lazy(() => import('@/pages/ActiveCallsPage').then((m) => ({ default: m.ActiveCallsPage })))
const CDRsPage = lazy(() => import('@/pages/CDRsPage').then((m) => ({ default: m.CDRsPage })))
const QueuesPage = lazy(() => import('@/pages/QueuesPage').then((m) => ({ default: m.QueuesPage })))
const VoicemailPage = lazy(() => import('@/pages/VoicemailPage').then((m) => ({ default: m.VoicemailPage })))
const PresencePage = lazy(() => import('@/pages/PresencePage').then((m) => ({ default: m.PresencePage })))
const ConferencesPage = lazy(() => import('@/pages/ConferencesPage').then((m) => ({ default: m.ConferencesPage })))
const TrunksPage = lazy(() => import('@/pages/TrunksPage').then((m) => ({ default: m.TrunksPage })))
const RoutingPage = lazy(() => import('@/pages/RoutingPage').then((m) => ({ default: m.RoutingPage })))
const CallGroupsPage = lazy(() => import('@/pages/CallGroupsPage').then((m) => ({ default: m.CallGroupsPage })))
const AccountCodesPage = lazy(() => import('@/pages/AccountCodesPage').then((m) => ({ default: m.AccountCodesPage })))
const ParkingPage = lazy(() => import('@/pages/ParkingPage').then((m) => ({ default: m.ParkingPage })))
const HotelingPage = lazy(() => import('@/pages/HotelingPage').then((m) => ({ default: m.HotelingPage })))
const ClassesOfServicePage = lazy(() => import('@/pages/ClassesOfServicePage').then((m) => ({ default: m.ClassesOfServicePage })))
const GroupsPage = lazy(() => import('@/pages/GroupsPage').then((m) => ({ default: m.GroupsPage })))
const TemplatesPage = lazy(() => import('@/pages/TemplatesPage').then((m) => ({ default: m.TemplatesPage })))
const BrandingPage = lazy(() => import('@/pages/BrandingPage').then((m) => ({ default: m.BrandingPage })))
const FirmwarePage = lazy(() => import('@/pages/FirmwarePage').then((m) => ({ default: m.FirmwarePage })))
const PhoneModelsPage = lazy(() => import('@/pages/PhoneModelsPage').then((m) => ({ default: m.PhoneModelsPage })))
const SchedulesPage = lazy(() => import('@/pages/SchedulesPage').then((m) => ({ default: m.SchedulesPage })))
const LcrRoutesPage = lazy(() => import('@/pages/LcrRoutesPage').then((m) => ({ default: m.LcrRoutesPage })))
const FlowsPage = lazy(() => import('@/pages/FlowsPage').then((m) => ({ default: m.FlowsPage })))
const FlowBuilderPage = lazy(() => import('@/pages/FlowBuilderPage').then((m) => ({ default: m.FlowBuilderPage })))
const FlowTracesPage = lazy(() => import('@/pages/FlowTracesPage').then((m) => ({ default: m.FlowTracesPage })))
const RegistrationsPage = lazy(() => import('@/pages/RegistrationsPage').then((m) => ({ default: m.RegistrationsPage })))
const EventsPage = lazy(() => import('@/pages/EventsPage').then((m) => ({ default: m.EventsPage })))
const SitesPage = lazy(() => import('@/pages/SitesPage').then((m) => ({ default: m.SitesPage })))
const ServicesPage = lazy(() => import('@/pages/ServicesPage').then((m) => ({ default: m.ServicesPage })))
const DialPlanPage = lazy(() => import('@/pages/DialPlanPage').then((m) => ({ default: m.DialPlanPage })))
const SnmpPage = lazy(() => import('@/pages/SnmpPage').then((m) => ({ default: m.SnmpPage })))
const StoragePage = lazy(() => import('@/pages/StoragePage').then((m) => ({ default: m.StoragePage })))
const EncryptionPage = lazy(() => import('@/pages/EncryptionPage').then((m) => ({ default: m.EncryptionPage })))
const HeaderRulesPage = lazy(() => import('@/pages/HeaderRulesPage').then((m) => ({ default: m.HeaderRulesPage })))
const PushAppsPage = lazy(() => import('@/pages/PushAppsPage').then((m) => ({ default: m.PushAppsPage })))
const SiprecPage = lazy(() => import('@/pages/SiprecPage').then((m) => ({ default: m.SiprecPage })))
const PlatformWebhooksPage = lazy(() => import('@/pages/PlatformWebhooksPage').then((m) => ({ default: m.PlatformWebhooksPage })))
const PlatformLcrPage = lazy(() => import('@/pages/PlatformLcrPage').then((m) => ({ default: m.PlatformLcrPage })))
const SignInSecurityPage = lazy(() => import('@/pages/SignInSecurityPage').then((m) => ({ default: m.SignInSecurityPage })))
const ProvidersPage = lazy(() => import('@/pages/ProvidersPage').then((m) => ({ default: m.ProvidersPage })))
const EmailPage = lazy(() => import('@/pages/EmailPage').then((m) => ({ default: m.EmailPage })))
const BackupsPage = lazy(() => import('@/pages/BackupsPage').then((m) => ({ default: m.BackupsPage })))
const SpeechPage = lazy(() => import('@/pages/SpeechPage').then((m) => ({ default: m.SpeechPage })))
const LogsPage = lazy(() => import('@/pages/LogsPage').then((m) => ({ default: m.LogsPage })))
const ServicePage = lazy(() => import('@/pages/ServicesPage').then((m) => ({ default: m.ServicePage })))
const ClusterPage = lazy(() => import('@/pages/ClusterPage').then((m) => ({ default: m.ClusterPage })))
const AuditLogPage = lazy(() => import('@/pages/AuditLogPage').then((m) => ({ default: m.AuditLogPage })))
const CompliancePage = lazy(() => import('@/pages/CompliancePage').then((m) => ({ default: m.CompliancePage })))
const EmergencyPage = lazy(() => import('@/pages/EmergencyPage').then((m) => ({ default: m.EmergencyPage })))
const RecordingsPage = lazy(() => import('@/pages/RecordingsPage').then((m) => ({ default: m.RecordingsPage })))
const WebhooksPage = lazy(() => import('@/pages/WebhooksPage').then((m) => ({ default: m.WebhooksPage })))
const IdentityProvidersPage = lazy(() => import('@/pages/IdentityProvidersPage').then((m) => ({ default: m.IdentityProvidersPage })))
const ApiTokensPage = lazy(() => import('@/pages/ApiTokensPage').then((m) => ({ default: m.ApiTokensPage })))
const SettingsPage = lazy(() => import('@/pages/SettingsPage').then((m) => ({ default: m.SettingsPage })))
const ConfigurationPage = lazy(() => import('@/pages/ConfigurationPage').then((m) => ({ default: m.ConfigurationPage })))
const PromptsPage = lazy(() => import('@/pages/PromptsPage').then((m) => ({ default: m.PromptsPage })))
const SipLadderPage = lazy(() => import('@/pages/SipLadderPage').then((m) => ({ default: m.SipLadderPage })))

// User portal pages
const UserDashboardPage = lazy(() => import('@/pages/user/UserDashboardPage').then((m) => ({ default: m.UserDashboardPage })))
const UserVoicemailPage = lazy(() => import('@/pages/user/UserVoicemailPage').then((m) => ({ default: m.UserVoicemailPage })))
const UserCallingPage = lazy(() => import('@/pages/user/UserCallingPage').then((m) => ({ default: m.UserCallingPage })))
const UserContactsPage = lazy(() => import('@/pages/user/UserContactsPage').then((m) => ({ default: m.UserContactsPage })))
const UserDevicesPage = lazy(() => import('@/pages/user/UserDevicesPage').then((m) => ({ default: m.UserDevicesPage })))
const UserApiTokensPage = lazy(() => import('@/pages/user/UserApiTokensPage').then((m) => ({ default: m.UserApiTokensPage })))
const UserSettingsPage = lazy(() => import('@/pages/user/UserSettingsPage').then((m) => ({ default: m.UserSettingsPage })))
const UserConferencesPage = lazy(() => import('@/pages/user/UserConferencesPage').then((m) => ({ default: m.UserConferencesPage })))

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 1,
      refetchOnWindowFocus: false,
      staleTime: 30_000,
    },
  },
})

function PageLoader() {
  return (
    <div className="flex h-32 items-center justify-center text-muted-foreground">
      <div className="h-6 w-6 animate-spin rounded-full border-2 border-primary border-t-transparent" />
    </div>
  )
}

function ProtectedRoute({ children }: { children: React.ReactNode }) {
  const { isAuthenticated, user, restoring } = useAuthStore()
  if (restoring) return <PageLoader />
  if (!isAuthenticated) return <Navigate to="/login" replace />
  // End users cannot access admin routes
  if (user?.role === 'end_user') return <Navigate to="/user" replace />
  return <>{children}</>
}

function UserProtectedRoute({ children }: { children: React.ReactNode }) {
  const { isAuthenticated, restoring } = useAuthStore()
  if (restoring) return <PageLoader />
  if (!isAuthenticated) return <Navigate to="/login" replace />
  return <>{children}</>
}

function DefaultRedirect() {
  const { isAuthenticated, user, restoring } = useAuthStore()
  if (restoring) return <PageLoader />
  if (!isAuthenticated) return <Navigate to="/login" replace />
  if (user?.role === 'end_user') return <Navigate to="/user" replace />
  return <Navigate to="/admin" replace />
}

// A reload keeps you signed in: the session's cookie is asked once, at
// start (docs/IDENTITY_AND_DEVICES.md phase 1).
void useAuthStore.getState().restore()

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <Suspense fallback={<PageLoader />}>
          <Routes>
            <Route path="/login" element={<LoginPage />} />
            <Route path="/change-password" element={<ChangePasswordPage />} />
            {/* Backward compat: redirect old login path */}
            <Route path="/admin/login" element={<Navigate to="/login" replace />} />
            <Route
              path="/admin"
              element={
                <ProtectedRoute>
                  <AdminLayout />
                </ProtectedRoute>
              }
            >
              <Route index element={<Suspense fallback={<PageLoader />}><DashboardPage /></Suspense>} />
              {/* Management */}
              <Route path="users" element={<Suspense fallback={<PageLoader />}><UsersPage /></Suspense>} />
              <Route path="extensions" element={<Suspense fallback={<PageLoader />}><ExtensionsPage /></Suspense>} />
              <Route path="devices" element={<Suspense fallback={<PageLoader />}><DevicesPage /></Suspense>} />
              <Route path="phone-numbers" element={<Suspense fallback={<PageLoader />}><PhoneNumbersPage /></Suspense>} />
              <Route path="line-bindings" element={<Suspense fallback={<PageLoader />}><LineBindingsPage /></Suspense>} />
              <Route path="tenants" element={<Suspense fallback={<PageLoader />}><TenantsPage /></Suspense>} />
              <Route path="locations" element={<Suspense fallback={<PageLoader />}><LocationsPage /></Suspense>} />
              <Route path="emergency" element={<Suspense fallback={<PageLoader />}><EmergencyPage /></Suspense>} />
              {/* Operations */}
              <Route path="registrations" element={<Suspense fallback={<PageLoader />}><RegistrationsPage /></Suspense>} />
              <Route path="calls" element={<Suspense fallback={<PageLoader />}><ActiveCallsPage /></Suspense>} />
              <Route path="cdrs" element={<Suspense fallback={<PageLoader />}><CDRsPage /></Suspense>} />
              <Route path="queues" element={<Suspense fallback={<PageLoader />}><QueuesPage /></Suspense>} />
              <Route path="voicemail" element={<Suspense fallback={<PageLoader />}><VoicemailPage /></Suspense>} />
              <Route path="presence" element={<Suspense fallback={<PageLoader />}><PresencePage /></Suspense>} />
              <Route path="conferences" element={<Suspense fallback={<PageLoader />}><ConferencesPage /></Suspense>} />
              <Route path="prompts" element={<Suspense fallback={<PageLoader />}><PromptsPage /></Suspense>} />
              <Route path="events" element={<Suspense fallback={<PageLoader />}><EventsPage /></Suspense>} />
              {/* Advanced */}
              <Route path="trunks" element={<Suspense fallback={<PageLoader />}><TenantScope what="Trunks"><TrunksPage /></TenantScope></Suspense>} />
              <Route path="providers" element={<Suspense fallback={<PageLoader />}><ProvidersPage /></Suspense>} />
              <Route path="routing" element={<Suspense fallback={<PageLoader />}><TenantScope what="Routing rules"><RoutingPage /></TenantScope></Suspense>} />
              <Route path="schedules" element={<Suspense fallback={<PageLoader />}><TenantScope what="Schedules"><SchedulesPage /></TenantScope></Suspense>} />
              <Route path="groups" element={<Suspense fallback={<PageLoader />}><GroupsPage /></Suspense>} />
              <Route path="templates" element={<Suspense fallback={<PageLoader />}><TemplatesPage /></Suspense>} />
              <Route path="firmware" element={<Suspense fallback={<PageLoader />}><FirmwarePage /></Suspense>} />
              <Route path="phone-models" element={<Suspense fallback={<PageLoader />}><TenantScope what="Phone models"><PhoneModelsPage /></TenantScope></Suspense>} />
              <Route path="branding" element={<Suspense fallback={<PageLoader />}><BrandingPage /></Suspense>} />
              <Route path="classes-of-service" element={<Suspense fallback={<PageLoader />}><TenantScope what="Classes of service"><ClassesOfServicePage /></TenantScope></Suspense>} />
              <Route path="hoteling" element={<Suspense fallback={<PageLoader />}><HotelingPage /></Suspense>} />
              <Route path="call-groups" element={<Suspense fallback={<PageLoader />}><TenantScope what="Hunt and pickup groups"><CallGroupsPage /></TenantScope></Suspense>} />
              <Route path="account-codes" element={<Suspense fallback={<PageLoader />}><TenantScope what="Account codes"><AccountCodesPage /></TenantScope></Suspense>} />
              <Route path="parking" element={<Suspense fallback={<PageLoader />}><TenantScope what="Parking lots"><ParkingPage /></TenantScope></Suspense>} />
              <Route path="lcr" element={<Suspense fallback={<PageLoader />}><TenantScope what="Least-cost routes"><LcrRoutesPage /></TenantScope></Suspense>} />
              <Route path="flows" element={<Suspense fallback={<PageLoader />}><TenantScope what="Flows"><FlowsPage /></TenantScope></Suspense>} />
              <Route path="flows/:id" element={<Suspense fallback={<PageLoader />}><TenantScope what="Flows"><FlowBuilderPage /></TenantScope></Suspense>} />
              <Route path="flow-traces" element={<Suspense fallback={<PageLoader />}><FlowTracesPage /></Suspense>} />
              <Route path="services" element={<Suspense fallback={<PageLoader />}><ServicesPage /></Suspense>} />
              <Route path="backups" element={<Suspense fallback={<PageLoader />}><BackupsPage /></Suspense>} />
              <Route path="dial-plan" element={<Suspense fallback={<PageLoader />}><DialPlanPage /></Suspense>} />
              <Route path="storage" element={<Suspense fallback={<PageLoader />}><StoragePage /></Suspense>} />
              <Route path="snmp" element={<Suspense fallback={<PageLoader />}><SnmpPage /></Suspense>} />
              <Route path="encryption" element={<Suspense fallback={<PageLoader />}><EncryptionPage /></Suspense>} />
              <Route path="sign-in-security" element={<Suspense fallback={<PageLoader />}><SignInSecurityPage /></Suspense>} />
              <Route path="email" element={<Suspense fallback={<PageLoader />}><EmailPage /></Suspense>} />
              <Route path="speech" element={<Suspense fallback={<PageLoader />}><SpeechPage /></Suspense>} />
              <Route path="logs" element={<Suspense fallback={<PageLoader />}><LogsPage /></Suspense>} />
              <Route path="services/:id" element={<Suspense fallback={<PageLoader />}><ServicePage /></Suspense>} />
              <Route path="cluster" element={<Suspense fallback={<PageLoader />}><ClusterPage /></Suspense>} />
              <Route path="sites" element={<Suspense fallback={<PageLoader />}><SitesPage /></Suspense>} />
              <Route path="compliance" element={<Suspense fallback={<PageLoader />}><CompliancePage /></Suspense>} />
              <Route path="audit" element={<Suspense fallback={<PageLoader />}><AuditLogPage /></Suspense>} />
              <Route path="recordings" element={<Suspense fallback={<PageLoader />}><RecordingsPage /></Suspense>} />
              <Route path="tokens" element={<Suspense fallback={<PageLoader />}><ApiTokensPage /></Suspense>} />
              <Route path="webhooks" element={<Suspense fallback={<PageLoader />}><WebhooksPage /></Suspense>} />
              <Route path="sso" element={<Suspense fallback={<PageLoader />}><IdentityProvidersPage /></Suspense>} />
              <Route path="settings" element={<Suspense fallback={<PageLoader />}><SettingsPage /></Suspense>} />
              <Route path="configuration" element={<Suspense fallback={<PageLoader />}><ConfigurationPage /></Suspense>} />
              <Route path="platform-trunks" element={<Suspense fallback={<PageLoader />}><TrunksPage platform /></Suspense>} />
              <Route path="push-apps" element={<Suspense fallback={<PageLoader />}><PushAppsPage /></Suspense>} />
              <Route path="header-rules" element={<Suspense fallback={<PageLoader />}><HeaderRulesPage /></Suspense>} />
              <Route path="siprec" element={<Suspense fallback={<PageLoader />}><SiprecPage /></Suspense>} />
              <Route path="recording-servers" element={<Suspense fallback={<PageLoader />}><SiprecPage tenant /></Suspense>} />
              <Route path="platform-webhooks" element={<Suspense fallback={<PageLoader />}><PlatformWebhooksPage /></Suspense>} />
              <Route path="platform-lcr" element={<Suspense fallback={<PageLoader />}><PlatformLcrPage /></Suspense>} />
              <Route path="system-settings" element={<Navigate to="/admin/configuration" replace />} />
              <Route path="calls/:callId/sip-trace" element={<Suspense fallback={<PageLoader />}><SipLadderPage /></Suspense>} />
            </Route>
            {/* User portal routes */}
            <Route
              path="/user"
              element={
                <UserProtectedRoute>
                  <UserLayout />
                </UserProtectedRoute>
              }
            >
              <Route index element={<Suspense fallback={<PageLoader />}><UserDashboardPage /></Suspense>} />
              <Route path="voicemail" element={<Suspense fallback={<PageLoader />}><UserVoicemailPage /></Suspense>} />
              <Route path="calling" element={<Suspense fallback={<PageLoader />}><UserCallingPage /></Suspense>} />
              <Route path="contacts" element={<Suspense fallback={<PageLoader />}><UserContactsPage /></Suspense>} />
              <Route path="devices" element={<Suspense fallback={<PageLoader />}><UserDevicesPage /></Suspense>} />
              <Route path="api-tokens" element={<Suspense fallback={<PageLoader />}><UserApiTokensPage /></Suspense>} />
              <Route path="conferences" element={<Suspense fallback={<PageLoader />}><UserConferencesPage /></Suspense>} />
              <Route path="settings" element={<Suspense fallback={<PageLoader />}><UserSettingsPage /></Suspense>} />
            </Route>
            <Route path="*" element={<DefaultRedirect />} />
          </Routes>
        </Suspense>
      </BrowserRouter>
    </QueryClientProvider>
  )
}
