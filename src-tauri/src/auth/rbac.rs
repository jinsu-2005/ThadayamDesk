//! Contract #3: Backend-enforced Investigating Officer (IO) & Administrator (ADMIN)
//! RBAC permission matrix (FR-1.2, FR-1.3).

use crate::contracts::UserRole;

pub const IO_ONLY_ACTIONS: &[&str] = &[
    "case:create",
    "case:list",
    "case:open",
    "case:assign_folder",
    "evidence:scan",
    "evidence:reclassify",
    "evidence:parse",
    "evidence:inspect_source",
    "analysis:run",
    "chat:send",
    "chat:history",
    "document:template_save",
    "document:generate",
    "document:list",
];

pub const ADMIN_ONLY_ACTIONS: &[&str] = &[
    "admin:users_manage",
    "admin:audit_view",
    "admin:audit_export",
    "admin:anonymised_export",
    "admin:model_update",
];

pub const SHARED_AUTH_ACTIONS: &[&str] = &["auth:login", "auth:logout", "auth:lock", "auth:unlock"];

/// Returns `true` if `role` is explicitly permitted to perform `action` under FR-1.2 / FR-1.3.
/// Unknown actions default-deny (`false`).
pub fn is_action_permitted(role: UserRole, action: &str) -> bool {
    if SHARED_AUTH_ACTIONS.contains(&action) {
        return true;
    }
    match role {
        UserRole::Io => IO_ONLY_ACTIONS.contains(&action),
        UserRole::Admin => ADMIN_ONLY_ACTIONS.contains(&action),
    }
}

/// Returns the required role for a known restricted action, or `None` for shared/unknown actions.
pub fn required_role_for_action(action: &str) -> Option<UserRole> {
    if IO_ONLY_ACTIONS.contains(&action) {
        Some(UserRole::Io)
    } else if ADMIN_ONLY_ACTIONS.contains(&action) {
        Some(UserRole::Admin)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_strict_io_and_admin_separation() {
        for action in IO_ONLY_ACTIONS {
            assert!(is_action_permitted(UserRole::Io, action));
            assert!(
                !is_action_permitted(UserRole::Admin, action),
                "ADMIN must be denied IO action {action}"
            );
        }
        for action in ADMIN_ONLY_ACTIONS {
            assert!(is_action_permitted(UserRole::Admin, action));
            assert!(
                !is_action_permitted(UserRole::Io, action),
                "IO must be denied ADMIN action {action}"
            );
        }
        assert!(!is_action_permitted(UserRole::Admin, "unknown:action"));
        assert!(!is_action_permitted(UserRole::Io, "unknown:action"));
    }
}
