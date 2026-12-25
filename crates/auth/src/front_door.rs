//! Front-door identity mode (Vesta fork).
//!
//! When `MOLTIS_FRONT_DOOR_OWNER` and `MOLTIS_FRONT_DOOR_SECRET_FILE` are set, this
//! instance belongs to one user and only accepts requests relayed by the front door
//! that started it: a direct loopback connection carrying the instance secret and the
//! signed-in user's name, which must be the owner. Password, passkey, API key and
//! onboarding sign-in are all off in this mode.

use std::sync::OnceLock;

use axum::http::HeaderMap;

pub const OWNER_ENV: &str = "MOLTIS_FRONT_DOOR_OWNER";
pub const SECRET_FILE_ENV: &str = "MOLTIS_FRONT_DOOR_SECRET_FILE";
pub const USER_HEADER: &str = "x-vesta-user";
pub const SECRET_HEADER: &str = "x-vesta-secret";

/// What the family UI calls under `/api/`, as in the front door's own list.
const API_PATHS: &[&str] = &[
    "/api/auth/status",
    "/api/bootstrap",
    "/api/gon",
    "/api/mcp",
    "/api/public/identity",
    "/api/sessions",
];

/// False for the admin routes a front-door instance refuses even to its owner.
pub fn serves(path: &str) -> bool {
    if path == "/graphql" || path == "/metrics" {
        return false;
    }
    !path.starts_with("/api/") || API_PATHS.contains(&path) || path.starts_with("/api/sessions/")
}

/// The owner and secret of a front-door instance.
pub struct FrontDoor {
    owner: String,
    secret: String,
}

impl std::fmt::Debug for FrontDoor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrontDoor")
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

/// Outcome of a front-door check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontDoorCheck {
    Allowed,
    /// Not from the front door: no secret, a wrong one, or not a direct loopback call.
    Unauthorized,
    /// From the front door, for another user than the owner.
    Forbidden,
}

impl FrontDoor {
    /// Fails on an empty owner or a secret shorter than 32 characters.
    pub fn new(owner: impl Into<String>, secret: impl Into<String>) -> Result<Self, String> {
        let owner = owner.into();
        let secret = secret.into().trim().to_owned();
        if owner.is_empty() {
            return Err("front door owner is empty".into());
        }
        if secret.len() < 32 {
            return Err("front door secret is shorter than 32 characters".into());
        }
        Ok(Self { owner, secret })
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The instance secret, which the front door also accepts back from this instance.
    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// `is_local`: a direct loopback connection with no proxy header.
    pub fn check(&self, headers: &HeaderMap, is_local: bool) -> FrontDoorCheck {
        let secret = headers
            .get(SECRET_HEADER)
            .map(|v| v.as_bytes())
            .unwrap_or_default();
        if !is_local || !constant_time_eq(secret, self.secret.as_bytes()) {
            return FrontDoorCheck::Unauthorized;
        }
        match headers.get(USER_HEADER).and_then(|v| v.to_str().ok()) {
            Some(user) if user == self.owner => FrontDoorCheck::Allowed,
            _ => FrontDoorCheck::Forbidden,
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

static FRONT_DOOR: OnceLock<Option<FrontDoor>> = OnceLock::new();

/// The front door of this process, read once from the environment. A set but unreadable
/// configuration is fatal: falling back to the normal sign-in would open the instance.
#[allow(clippy::panic)]
pub fn get() -> Option<&'static FrontDoor> {
    FRONT_DOOR
        .get_or_init(|| match from_env() {
            Ok(front_door) => front_door,
            Err(e) => panic!("front door configuration: {e}"),
        })
        .as_ref()
}

/// Sets the front door of this process instead of reading the environment (tests,
/// embedding). False when it was already set or read.
pub fn install(front_door: FrontDoor) -> bool {
    FRONT_DOOR.set(Some(front_door)).is_ok()
}

/// True when this process runs behind a front door.
pub fn enabled() -> bool {
    get().is_some()
}

fn from_env() -> Result<Option<FrontDoor>, String> {
    let owner = std::env::var(OWNER_ENV).ok();
    let secret_file = std::env::var(SECRET_FILE_ENV).ok();
    match (owner, secret_file) {
        (None, None) => Ok(None),
        (Some(owner), Some(file)) => {
            let secret = std::fs::read_to_string(&file)
                .map_err(|e| format!("reading {SECRET_FILE_ENV} {file}: {e}"))?;
            FrontDoor::new(owner, secret).map(Some)
        },
        _ => Err(format!(
            "{OWNER_ENV} and {SECRET_FILE_ENV} must be set together"
        )),
    }
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn headers(secret: Option<&str>, user: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(s) = secret {
            h.insert(SECRET_HEADER, s.parse().unwrap());
        }
        if let Some(u) = user {
            h.insert(USER_HEADER, u.parse().unwrap());
        }
        h
    }

    #[test]
    fn only_the_family_ui_routes_are_served() {
        for path in [
            "/",
            "/ws/chat",
            "/assets/app.js",
            "/api/gon",
            "/api/sessions",
            "/api/sessions/main/upload",
            "/api/sessions/main/speech",
        ] {
            assert!(serves(path), "{path}");
        }
        for path in [
            "/api/",
            "/api/config",
            "/api/config/validate",
            "/api/gon/",
            "/api/mcp/x",
            "/api/sessionsx",
            "/graphql",
            "/metrics",
        ] {
            assert!(!serves(path), "{path}");
        }
    }

    #[test]
    fn no_secret_is_unauthorized() {
        let fd = FrontDoor::new("romain", SECRET).unwrap();
        assert_eq!(
            fd.check(&headers(None, Some("romain")), true),
            FrontDoorCheck::Unauthorized
        );
        assert_eq!(
            fd.check(&headers(Some("nope"), Some("romain")), true),
            FrontDoorCheck::Unauthorized
        );
    }

    #[test]
    fn right_secret_from_a_remote_peer_is_unauthorized() {
        let fd = FrontDoor::new("romain", SECRET).unwrap();
        assert_eq!(
            fd.check(&headers(Some(SECRET), Some("romain")), false),
            FrontDoorCheck::Unauthorized
        );
    }

    #[test]
    fn wrong_or_missing_user_is_forbidden() {
        let fd = FrontDoor::new("romain", SECRET).unwrap();
        assert_eq!(
            fd.check(&headers(Some(SECRET), Some("alice")), true),
            FrontDoorCheck::Forbidden
        );
        assert_eq!(
            fd.check(&headers(Some(SECRET), None), true),
            FrontDoorCheck::Forbidden
        );
    }

    #[test]
    fn owner_with_secret_is_allowed() {
        let fd = FrontDoor::new("romain", format!("{SECRET}\n")).unwrap();
        assert_eq!(
            fd.check(&headers(Some(SECRET), Some("romain")), true),
            FrontDoorCheck::Allowed
        );
    }

    #[test]
    fn short_secret_or_empty_owner_is_refused() {
        assert!(FrontDoor::new("romain", "short").is_err());
        assert!(FrontDoor::new("", SECRET).is_err());
    }
}
