/**
 * Contract #3: Investigating Officer (IO) & Administrator (ADMIN) RBAC Matrix
 * Enforced strictly in the Rust backend (FR-1.2, FR-1.3).
 */

export type UserRole = 'IO' | 'ADMIN';

export type PermissionAction =
  | 'auth:login'
  | 'auth:logout'
  | 'auth:lock'
  | 'auth:unlock'
  | 'case:create'
  | 'case:list'
  | 'case:open'
  | 'case:assign_folder'
  | 'evidence:scan'
  | 'evidence:reclassify'
  | 'evidence:parse'
  | 'evidence:inspect_source'
  | 'analysis:run'
  | 'chat:send'
  | 'chat:history'
  | 'document:template_save'
  | 'document:generate'
  | 'document:list'
  | 'admin:users_manage'
  | 'admin:audit_view'
  | 'admin:audit_export'
  | 'admin:anonymised_export'
  | 'admin:model_update';

export const ROLE_PERMISSIONS: Record<UserRole, ReadonlySet<PermissionAction>> = {
  IO: new Set<PermissionAction>([
    'auth:login',
    'auth:logout',
    'auth:lock',
    'auth:unlock',
    'case:create',
    'case:list',
    'case:open',
    'case:assign_folder',
    'evidence:scan',
    'evidence:reclassify',
    'evidence:parse',
    'evidence:inspect_source',
    'analysis:run',
    'chat:send',
    'chat:history',
    'document:template_save',
    'document:generate',
    'document:list',
  ]),
  ADMIN: new Set<PermissionAction>([
    'auth:login',
    'auth:logout',
    'auth:lock',
    'auth:unlock',
    'admin:users_manage',
    'admin:audit_view',
    'admin:audit_export',
    'admin:anonymised_export',
    'admin:model_update',
  ]),
};

/**
 * FR-1.3 Explicitly Prohibited Actions for ADMIN (must be denied at Rust backend):
 * - chat:send / chat:history
 * - evidence:parse / evidence:scan
 * - document:generate / document:template_save
 * - case:create / case:open / case:assign_folder
 */
export const ADMIN_FORBIDDEN_ACTIONS: readonly PermissionAction[] = [
  'case:create',
  'case:open',
  'case:assign_folder',
  'evidence:scan',
  'evidence:reclassify',
  'evidence:parse',
  'evidence:inspect_source',
  'analysis:run',
  'chat:send',
  'chat:history',
  'document:template_save',
  'document:generate',
  'document:list',
] as const;

export interface UserAccount {
  id: string;
  username: string;
  fullName: string;
  badgeNumber: string | null;
  role: UserRole;
  isActive: boolean;
  inactivityTimeoutMins: number;
  createdAt: string;
  lastLoginAt: string | null;
}

export interface SessionInfo {
  sessionToken: string;
  user: UserAccount;
  isLocked: boolean;
  inactivityTimeoutMins: number;
  lastActivityAt: string;
  expiresAt: string;
}
