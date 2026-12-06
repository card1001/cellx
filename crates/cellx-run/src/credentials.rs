//! Secrets of saved connections: the OS credential store, then (for runs
//! without a window) environment variables. Either way a secret is tied to
//! the origin it was entered for and is given out only for that origin: a
//! project file names the address, so a changed or shared project must not
//! be able to send a saved secret somewhere else.

use crate::{RefreshError, Result};

/// The service name the app has always used for connection secrets.
pub const CREDENTIAL_SERVICE: &str = "com.cellx.desktop.remote-connector";

/// Prefix of the environment variables a headless run reads:
/// `CELLX_SECRET_<KEY>` holds the secret, `CELLX_SECRET_<KEY>_ORIGIN` the
/// origin it may be sent to.
pub const ENV_PREFIX: &str = "CELLX_SECRET_";

type EnvLookup = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Where secrets are looked up, in order.
pub struct Credentials {
    os_store: bool,
    env: Option<EnvLookup>,
}

impl Credentials {
    /// The app: the OS credential store only.
    pub fn os_store() -> Self {
        Credentials { os_store: true, env: None }
    }

    /// A run without a window: the OS credential store, then the process's
    /// environment variables. Nobody is there to type a password.
    pub fn os_store_then_env() -> Self {
        Credentials { os_store: true, env: Some(Box::new(|name| std::env::var(name).ok())) }
    }

    /// Environment-like variables only, from `lookup` (tests, or a server
    /// where the OS store is not used).
    pub fn env_only(lookup: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Credentials { os_store: false, env: Some(Box::new(lookup)) }
    }

    /// The secret saved under `key` for `origin`. `Ok(None)`: none saved
    /// (the connection is used without one).
    pub fn secret_for(&self, key: Option<&str>, origin: &str) -> Result<Option<String>> {
        let Some(key) = key else { return Ok(None) };
        let stored = if self.os_store { read_os_store(key) } else { Stored::Missing };
        let env = self.env.as_ref().map(|lookup| (env_name(key), lookup.as_ref() as &dyn Fn(&str) -> Option<String>));
        resolve(stored, origin, env.as_ref().map(|(name, lookup)| (name.as_str(), *lookup)))
    }
}

/// What the OS credential store gave back for a key.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stored {
    Missing,
    Value(String),
    /// The store could not be used; the message says why.
    Unavailable(String),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredToken {
    origin: String,
    token: String,
}

fn entry(key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(CREDENTIAL_SERVICE, key)
        .map_err(|e| RefreshError::Credential(format!("OS 자격증명 저장소를 사용할 수 없습니다: {e}")))
}

fn read_os_store(key: &str) -> Stored {
    let entry = match entry(key) {
        Ok(entry) => entry,
        Err(e) => return Stored::Unavailable(e.to_string()),
    };
    match entry.get_password() {
        Ok(value) => Stored::Value(value),
        Err(keyring::Error::NoEntry) => Stored::Missing,
        Err(e) => Stored::Unavailable(format!("OS 자격증명을 읽을 수 없습니다: {e}")),
    }
}

/// The OS store first; when it has nothing usable and `env` is given, the
/// environment variable. An environment variable that is set but incomplete
/// or for another origin is an error of its own, so a mistake there is not
/// hidden behind the store's message.
fn resolve(stored: Stored, origin: &str, env: Option<(&str, &dyn Fn(&str) -> Option<String>)>) -> Result<Option<String>> {
    let from_store = match stored {
        Stored::Missing => Ok(None),
        Stored::Unavailable(message) => Err(RefreshError::Credential(message)),
        Stored::Value(raw) => stored_secret(&raw, origin).map(Some),
    };
    let Some((name, lookup)) = env else { return from_store };
    if let Ok(Some(secret)) = from_store {
        return Ok(Some(secret));
    }
    match env_secret(name, origin, lookup)? {
        Some(secret) => Ok(Some(secret)),
        None => from_store,
    }
}

fn stored_secret(raw: &str, origin: &str) -> Result<String> {
    let stored: StoredToken = serde_json::from_str(raw)
        .map_err(|_| RefreshError::Credential("저장된 토큰 형식이 올바르지 않습니다. 연결을 다시 만들고 토큰을 입력하세요.".to_string()))?;
    if stored.origin != origin {
        return Err(RefreshError::Credential(format!(
            "저장된 자격 증명은 {}용입니다. 다른 주소({origin})로는 보내지 않습니다. 이 주소가 맞다면 연결을 다시 만들고 다시 입력하세요.",
            stored.origin
        )));
    }
    Ok(stored.token)
}

fn env_secret(name: &str, origin: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<Option<String>> {
    let Some(secret) = lookup(name).filter(|value| !value.is_empty()) else { return Ok(None) };
    let origin_name = format!("{name}_ORIGIN");
    let Some(allowed) = lookup(&origin_name).map(|value| value.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty()) else {
        return Err(RefreshError::Credential(format!(
            "환경 변수 {name}이(가) 있지만 {origin_name}이(가) 없습니다. 이 비밀을 보낼 곳을 {origin_name}={origin} 처럼 적으세요."
        )));
    };
    if allowed != origin {
        return Err(RefreshError::Credential(format!(
            "환경 변수 {name}은(는) {allowed}용입니다. 다른 주소({origin})로는 보내지 않습니다."
        )));
    }
    Ok(Some(secret))
}

/// `CELLX_SECRET_` and the key in capitals, every character other than an
/// ASCII letter or digit as `_`: `rest-api-sales` → `CELLX_SECRET_REST_API_SALES`.
pub fn env_name(key: &str) -> String {
    let key: String = key.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("{ENV_PREFIX}{key}")
}

/// Keeps `secret` in the OS credential store under `key`, tied to `origin`:
/// [`Credentials::secret_for`] gives it back only for that same origin.
pub fn store_secret(key: &str, origin: &str, secret: &str) -> Result<()> {
    let stored = serde_json::to_string(&StoredToken { origin: origin.to_string(), token: secret.to_string() })
        .map_err(|e| RefreshError::Credential(e.to_string()))?;
    entry(key)?
        .set_password(&stored)
        .map_err(|e| RefreshError::Credential(format!("OS 자격증명 저장소에 토큰을 저장하지 못했습니다: {e}")))
}

pub fn delete_secret(key: &str) -> Result<()> {
    match entry(key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(RefreshError::Credential(format!("OS 자격증명을 삭제하지 못했습니다: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const ORIGIN: &str = "https://api.example.com";

    fn token(origin: &str, token: &str) -> Stored {
        Stored::Value(serde_json::to_string(&StoredToken { origin: origin.into(), token: token.into() }).unwrap())
    }

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |name| map.get(name).cloned()
    }

    fn message(result: Result<Option<String>>) -> String {
        match result {
            Err(RefreshError::Credential(m)) => m,
            other => panic!("expected a credential error, got {other:?}"),
        }
    }

    #[test]
    fn env_names_are_capitals_digits_and_underscores() {
        assert_eq!(env_name("rest-api-sales"), "CELLX_SECRET_REST_API_SALES");
        assert_eq!(env_name("db-주문.v2"), "CELLX_SECRET_DB____V2");
    }

    #[test]
    fn os_store_only_keeps_the_app_rules() {
        assert_eq!(resolve(Stored::Missing, ORIGIN, None).unwrap(), None);
        assert_eq!(resolve(token(ORIGIN, "t"), ORIGIN, None).unwrap().as_deref(), Some("t"));
        let other = message(resolve(token("https://evil.test", "t"), ORIGIN, None));
        assert!(other.contains("https://evil.test용") && other.contains(ORIGIN), "{other}");
        assert!(message(resolve(Stored::Value("not json".into()), ORIGIN, None)).contains("형식"));
        assert_eq!(message(resolve(Stored::Unavailable("no store".into()), ORIGIN, None)), "no store");
    }

    #[test]
    fn env_is_used_only_after_the_store_and_only_for_its_origin() {
        let name = "CELLX_SECRET_K";
        let env = vars(&[(name, "from-env"), ("CELLX_SECRET_K_ORIGIN", "https://api.example.com/")]);
        let with = |stored| resolve(stored, ORIGIN, Some((name, &env)));
        // The store wins when it has a secret for this origin.
        assert_eq!(with(token(ORIGIN, "from-store")).unwrap().as_deref(), Some("from-store"));
        // Nothing in the store, the store unavailable (cron without a keyring),
        // or the store's secret for another origin: the variable is used.
        assert_eq!(with(Stored::Missing).unwrap().as_deref(), Some("from-env"));
        assert_eq!(with(Stored::Unavailable("no D-Bus".into())).unwrap().as_deref(), Some("from-env"));
        assert_eq!(with(token("https://old.example.com", "x")).unwrap().as_deref(), Some("from-env"));
    }

    #[test]
    fn env_without_or_with_another_origin_is_refused() {
        let name = "CELLX_SECRET_K";
        let missing = vars(&[(name, "s")]);
        let m = message(resolve(Stored::Missing, ORIGIN, Some((name, &missing))));
        assert!(m.contains("CELLX_SECRET_K_ORIGIN=https://api.example.com"), "{m}");

        let other = vars(&[(name, "s"), ("CELLX_SECRET_K_ORIGIN", "https://evil.test")]);
        let m = message(resolve(Stored::Missing, ORIGIN, Some((name, &other))));
        assert!(m.contains("https://evil.test용"), "{m}");
        // A port is part of the origin.
        let port = vars(&[(name, "s"), ("CELLX_SECRET_K_ORIGIN", "https://api.example.com:8443")]);
        assert!(resolve(Stored::Missing, ORIGIN, Some((name, &port))).is_err());
    }

    #[test]
    fn no_env_variable_falls_back_to_the_store_result() {
        let none = vars(&[]);
        assert_eq!(resolve(Stored::Missing, ORIGIN, Some(("CELLX_SECRET_K", &none))).unwrap(), None);
        assert_eq!(message(resolve(Stored::Unavailable("no store".into()), ORIGIN, Some(("CELLX_SECRET_K", &none)))), "no store");
    }

    #[test]
    fn env_only_reads_the_named_variables() {
        let creds = Credentials::env_only(vars(&[
            ("CELLX_SECRET_DB_ORDERS", "pw"),
            ("CELLX_SECRET_DB_ORDERS_ORIGIN", "postgres://app@db.example.com:5432"),
        ]));
        assert_eq!(creds.secret_for(Some("db-orders"), "postgres://app@db.example.com:5432").unwrap().as_deref(), Some("pw"));
        assert!(creds.secret_for(Some("db-orders"), "postgres://app@other:5432").is_err());
        assert_eq!(creds.secret_for(Some("db-other"), "postgres://app@db.example.com:5432").unwrap(), None);
        assert_eq!(creds.secret_for(None, "x").unwrap(), None);
    }
}
