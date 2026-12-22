//! Opt-in, loopback-only administration. Configuration is replaced atomically.
use super::Pool;
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::Html,
    routing::get,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, RwLock},
};

pub(crate) struct Store {
    path: PathBuf,
    pub(super) current: RwLock<Arc<Pool>>,
    secret: String,
}
impl Store {
    pub(crate) fn load() -> Result<Option<Arc<Self>>> {
        let Ok(path) = std::env::var("AIRHAND_ROUTES_FILE") else {
            return Ok(None);
        };
        let path = PathBuf::from(path);
        let secret = std::env::var("AIRHAND_ADMIN_TOKEN").unwrap_or_default();
        let config = match std::fs::read(&path) {
            Ok(raw) => serde_json::from_slice(&raw)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && secret.len() >= 32 => {
                json!({"allowedFixedCodes":[],"nodes":[]})
            }
            Err(e) => return Err(e.into()),
        };
        Ok(Some(Arc::new(Self {
            path,
            secret,
            current: RwLock::new(Arc::new(Pool::parse(config)?)),
        })))
    }
    pub(crate) async fn start_admin(self: Arc<Self>) -> Result<()> {
        if self.secret.is_empty() {
            return Ok(());
        }
        ensure!(
            self.secret.len() >= 32 && self.secret.bytes().all(|x| x.is_ascii_graphic()),
            "invalid admin token"
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:9466").await?;
        let app=Router::new().route("/",get(async ||(
            [(header::CACHE_CONTROL,"no-store"),(header::CONTENT_SECURITY_POLICY,"default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")],
            Html(include_str!("routes.html"))
        ))).route("/config",get(show).put(save)).route("/usage",get(usage)).layer(DefaultBodyLimit::max(65536)).with_state(self);
        tokio::spawn(async move {
            if axum::serve(listener, app).await.is_err() {
                tracing::warn!("relay admin stopped")
            }
        });
        Ok(())
    }
    fn replace(&self, mut value: Value) -> Result<()> {
        let mut guard = self.current.write().unwrap();
        for node in value["nodes"].as_array_mut().context("nodes")? {
            if node["secret"] == "" {
                let old = guard
                    .nodes
                    .iter()
                    .find(|n| {
                        node["id"] == n.id && (n.id != "cloudflare" || node["keyId"] == n.addr)
                    })
                    .context("new secret required")?;
                let addr = if old.id == "cloudflare" {
                    "keyId"
                } else {
                    "address"
                };
                ensure!(node[addr] == old.addr, "new secret required");
                node["secret"] = Value::String(old.secret.clone());
            }
        }
        if value["analytics"]["token"] == "" {
            let old = guard
                .analytics
                .as_ref()
                .context("new analytics token required")?;
            ensure!(value["analytics"]["accountId"] == old.account);
            value["analytics"]["token"] = json!(old.token);
        }
        let mut pool = Pool::parse(value)?;
        pool.api = guard.api.clone();
        let mut tmp = tempfile::NamedTempFile::new_in(
            self.path
                .canonicalize()
                .unwrap_or(self.path.clone())
                .parent()
                .context("directory")?,
        )?;
        tmp.write_all(&serde_json::to_vec_pretty(&pool.config(true))?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        *guard = Arc::new(pool);
        Ok(())
    }
    fn authorized(&self, h: &HeaderMap) -> bool {
        let host = h
            .get(header::HOST)
            .and_then(|x| x.to_str().ok())
            .unwrap_or("");
        let ip = host.split(':').next().unwrap_or("");
        if !matches!(ip, "127.0.0.1" | "localhost") {
            return false;
        }
        let Some(token) = h
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
        else {
            return false;
        };
        use ring::hmac;
        let key = hmac::Key::new(hmac::HMAC_SHA256, self.secret.as_bytes());
        hmac::verify(
            &key,
            token.as_bytes(),
            hmac::sign(&key, self.secret.as_bytes()).as_ref(),
        )
        .is_ok()
    }
}
impl Pool {
    fn config(&self, private: bool) -> Value {
        let nodes: Vec<_> = self
            .nodes
            .iter()
            .map(|n| {
                let mut row = json!({"id":n.id});
                row[if n.id == "cloudflare" {
                    "keyId"
                } else {
                    "address"
                }] = json!(n.addr);
                if private {
                    row["secret"] = json!(n.secret)
                }
                row
            })
            .collect();
        let analytics = self.analytics.as_ref().map(|a| {
            if private {
                json!({"accountId":a.account,"token":a.token})
            } else {
                json!({"accountId":a.account})
            }
        });
        json!({"allowedFixedCodes":self.codes,"nodes":nodes,"activeKey":self.active,"analytics":analytics})
    }
}
async fn show(
    State(s): State<Arc<Store>>,
    h: HeaderMap,
) -> Result<([(header::HeaderName, &'static str); 1], Json<Value>), StatusCode> {
    if !s.authorized(&h) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let mut v = s.current.read().unwrap().config(false);
    v["cloudflareSessions"] = json!(super::cloudflare_for_sessions());
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(v)))
}
async fn save(State(s): State<Arc<Store>>, h: HeaderMap, body: axum::body::Bytes) -> StatusCode {
    if !s.authorized(&h) {
        return StatusCode::UNAUTHORIZED;
    }
    match tokio::task::spawn_blocking(move || s.replace(serde_json::from_slice(&body)?)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT,
        _ => StatusCode::BAD_REQUEST,
    }
}

#[cfg(test)]
impl Store {
    pub(crate) fn fixture(path: PathBuf) -> Self {
        Self {
            path,
            current: RwLock::new(Arc::new(
                Pool::parse(json!({"allowedFixedCodes":[],"nodes":[]})).unwrap(),
            )),
            secret: "a".repeat(32),
        }
    }
    pub(crate) fn allow(&self, code: u32) {
        self.replace(json!({"allowedFixedCodes":[code],"nodes":[{"id":"test","address":"203.0.113.1:3478","secret":"abcdefgh".repeat(4)}]})).unwrap()
    }
}

#[test]
fn credentials_are_write_only_and_validation_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::fixture(dir.path().join("pool.json"));
    store.allow(123456);
    let mut public = store.current.read().unwrap().config(false);
    assert!(!public.to_string().contains("abcdefgh"));
    public["nodes"][0]["secret"] = json!("");
    store.replace(public.clone()).unwrap();
    let before = std::fs::read(&store.path).unwrap();
    public["nodes"][0]["address"] = json!("203.0.113.2:3478");
    assert!(store.replace(public).is_err());
    assert_eq!(before, std::fs::read(&store.path).unwrap());
}

pub(super) struct Analytics {
    account: String,
    token: String,
}
impl Analytics {
    pub(super) fn parse(v: &Value) -> Result<Option<Self>> {
        if v.is_null() {
            return Ok(None);
        }
        let account = v["accountId"].as_str().context("account id")?;
        let token = v["token"].as_str().context("analytics token")?;
        ensure!(account.len() == 32 && account.bytes().all(|b| b.is_ascii_hexdigit()));
        ensure!((24..=512).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic()));
        Ok(Some(Self {
            account: account.to_owned(),
            token: token.to_owned(),
        }))
    }
    fn month(&self) -> Result<Value> {
        let now = time::OffsetDateTime::now_utc().date();
        let start = now.replace_day(1)?.to_string();
        let end = now.to_string();
        // Only the validated account tag and internally generated ISO dates are interpolated.
        let query = r#"query TurnByKey {
          viewer { accounts(filter:{accountTag:"ACCOUNT"}) {
            callsTurnUsageAdaptiveGroups(limit:10000, filter:{date_geq:"START",date_leq:"END"}) {
              dimensions { keyId }
              sum { ingressBytes egressBytes }
            }
          } }
        }"#
        .replace("ACCOUNT", &self.account)
        .replace("START", &start)
        .replace("END", &end);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(std::time::Duration::from_secs(12)))
            .build()
            .into();
        let v: Value = agent
            .post("https://api.cloudflare.com/client/v4/graphql")
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(json!({"query":query}))?
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_json()?;
        let mut totals = Self::aggregate(&v)?;
        totals["from"] = json!(start);
        totals["to"] = json!(end);
        Ok(totals)
    }

    fn aggregate(v: &Value) -> Result<Value> {
        ensure!(v["errors"].is_null() || v["errors"].as_array().is_some_and(Vec::is_empty));
        let accounts = v["data"]["viewer"]["accounts"]
            .as_array()
            .context("no account")?;
        ensure!(accounts.len() == 1);
        let rows = accounts[0]["callsTurnUsageAdaptiveGroups"]
            .as_array()
            .context("no TURN data")?;
        ensure!(rows.len() < 10000);
        let mut by_key = std::collections::BTreeMap::<String, [u64; 2]>::new();
        let mut totals = [0u64; 2];
        for row in rows {
            let id = row["dimensions"]["keyId"].as_str().context("missing key")?;
            let counts = by_key.entry(id.to_owned()).or_default();
            for (i, field) in ["ingressBytes", "egressBytes"].iter().enumerate() {
                let n = row["sum"][*field].as_u64().context("invalid byte count")?;
                counts[i] = counts[i].checked_add(n).context("overflow")?;
                totals[i] = totals[i].checked_add(n).context("overflow")?;
            }
        }
        Ok(json!({"keys":by_key,"total":totals}))
    }
}

async fn usage(
    State(s): State<Arc<Store>>,
    h: HeaderMap,
) -> Result<([(header::HeaderName, &'static str); 1], Json<Value>), StatusCode> {
    if !s.authorized(&h) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    static QUERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = QUERY
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let pool = s.current.read().unwrap().clone();
    if pool.analytics.is_none() {
        return Err(StatusCode::PRECONDITION_FAILED);
    }
    let v = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        pool.analytics.as_ref().unwrap().month()
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::BAD_GATEWAY)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(v)))
}
#[test]
fn account_usage_is_not_a_per_key_allowance() {
    let data = json!({"data":{"viewer":{"accounts":[{"callsTurnUsageAdaptiveGroups":[
        {"dimensions":{"keyId":"first"},"sum":{"ingressBytes":101,"egressBytes":201}},
        {"dimensions":{"keyId":"second"},"sum":{"ingressBytes":102,"egressBytes":202}}
    ]}]}}});
    let u = Analytics::aggregate(&data).unwrap();
    assert_eq!(u["keys"]["first"], json!([101, 201]));
    assert_eq!(u["total"], json!([203, 403]));
    assert!(Analytics::aggregate(&json!({"errors":[{"message":"denied"}]})).is_err());
}
#[test]
fn multiple_cloudflare_secrets_are_bound_to_key_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::fixture(dir.path().join("pool.json"));
    store
        .replace(json!({"allowedFixedCodes":[123456],"nodes":[
        {"id":"cloudflare","keyId":"a","secret":"first".repeat(8)},
        {"id":"cloudflare","keyId":"b","secret":"second".repeat(8)}
    ],"analytics":{"accountId":"a".repeat(32),"token":"private".repeat(6)}}))
        .unwrap();
    let mut v = store.current.read().unwrap().config(false);
    assert!(!v.to_string().contains("private"));
    v["nodes"].as_array_mut().unwrap().reverse();
    for n in v["nodes"].as_array_mut().unwrap() {
        n["secret"] = json!("");
    }
    v["analytics"]["token"] = json!("");
    v["activeKey"] = json!("b");
    store.replace(v).unwrap();
    let p = store.current.read().unwrap();
    assert_eq!(p.active.as_deref(), Some("b"));
    assert_eq!(p.nodes[0].secret, "second".repeat(8));
    assert_eq!(p.nodes[1].secret, "first".repeat(8));
}
