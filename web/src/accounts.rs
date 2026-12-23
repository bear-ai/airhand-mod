//! Optional per-user console accounts. The database is outside the static root.
use crate::http::{App, Conn};
use airhand_link::secure::{Identity, hex};
use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode as S, header::SET_COOKIE},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};
use ring::{
    hmac, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{num::NonZeroU32, path::PathBuf, sync::Arc, time::Duration};

const COST: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
fn random() -> [u8; 32] {
    let mut b = [0; 32];
    SystemRandom::new().fill(&mut b).expect("system RNG");
    b
}
fn hash(pass: &str) -> Vec<u8> {
    let salt = random();
    let mut out = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        COST,
        &salt,
        pass.as_bytes(),
        &mut out,
    );
    [salt, out].concat()
}
fn valid(h: &[u8], pass: &str) -> bool {
    h.len() == 64
        && pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            COST,
            &h[..32],
            pass.as_bytes(),
            &h[32..],
        )
        .is_ok()
}
fn cookie(h: &HeaderMap) -> String {
    h.get_all("cookie")
        .iter()
        .filter_map(|x| x.to_str().ok())
        .flat_map(|x| x.split(';'))
        .find_map(|x| x.trim().strip_prefix("ah_session="))
        .unwrap_or("")
        .to_owned()
}
fn digest(token: &str) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, token.as_bytes())
        .as_ref()
        .to_vec()
}
pub struct Accounts {
    path: PathBuf,
    limit: Arc<tokio::sync::Semaphore>,
}
#[derive(Clone)]
pub struct Login {
    pub name: String,
    pub id: String,
    token: Vec<u8>,
}
impl Login {
    pub fn identity(&self, original: &Identity) -> Identity {
        if self.name == "airhand" {
            return original.clone();
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, original.private());
        Identity::from_private(
            hmac::sign(&key, self.id.as_bytes())
                .as_ref()
                .try_into()
                .unwrap(),
        )
    }
    pub async fn expired(&self, a: &Accounts) {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if !matches!(a.lookup(self.token.clone()).await, Ok(Some(_))) {
                return;
            }
        }
    }
}
impl Accounts {
    pub fn open(path: PathBuf, password: Option<&str>) -> anyhow::Result<Self> {
        let db = Connection::open(&path)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS users(name TEXT PRIMARY KEY,id TEXT UNIQUE NOT NULL,pw BLOB NOT NULL,enabled INTEGER NOT NULL DEFAULT 1);
 CREATE TABLE IF NOT EXISTS sessions(token BLOB PRIMARY KEY,name TEXT NOT NULL,expires INTEGER NOT NULL);
 CREATE INDEX IF NOT EXISTS owner ON sessions(name);
 CREATE TABLE IF NOT EXISTS attempts(name TEXT PRIMARY KEY,n INTEGER,start INTEGER);")?;
        if !db
            .prepare("SELECT 1 FROM users WHERE name='airhand'")?
            .exists([])?
        {
            let pass = password
                .filter(|x| !x.is_empty())
                .ok_or_else(|| anyhow::anyhow!("initial AIRHAND_WEB_PASSWORD required"))?;
            db.execute(
                "INSERT OR IGNORE INTO users(name,id,pw) VALUES('airhand','admin',?)",
                [hash(pass)],
            )?;
        }
        Ok(Self {
            path,
            limit: Arc::new(tokio::sync::Semaphore::new(3)),
        })
    }
    async fn lookup(&self, token: Vec<u8>) -> Result<Option<Login>, S> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move||{
 let db=Connection::open(path)?;
 db.query_row("SELECT name,id FROM sessions JOIN users USING(name) WHERE token=? AND expires>unixepoch() AND enabled=1",[&token],|r|Ok(Login{name:r.get(0)?,id:r.get(1)?,token:token.clone()})).optional()
 }).await.map_err(|_|S::INTERNAL_SERVER_ERROR)?.map_err(|_|S::SERVICE_UNAVAILABLE)
    }
}
#[derive(serde::Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Action {
    op: String,
    name: String,
    password: String,
    current: String,
}
fn execute(
    db: &mut Connection,
    me: Option<Login>,
    a: Action,
) -> anyhow::Result<(Value, Option<String>)> {
    let name = a.name.trim().to_ascii_lowercase();
    let pass = &a.password;
    let err = |msg: &str| Ok((json!({"error":msg}), None));
    if a.op == "login" {
        let fail = "用户名或密码错误，连续失败请稍后重试";
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM attempts WHERE start<=unixepoch()-60", [])?;
        let Some(pw) = tx
            .query_row(
                "SELECT pw FROM users WHERE name=? AND enabled=1",
                [&name],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?
        else {
            drop(tx);
            let _ = valid(&[0; 64], pass);
            return err(fail);
        };
        if tx
            .prepare("SELECT 1 FROM attempts WHERE name=? AND n>=6")?
            .exists([&name])?
        {
            return err(fail);
        }
        tx.execute(
            "INSERT INTO attempts VALUES(?,1,unixepoch()) ON CONFLICT(name) DO UPDATE SET n=n+1",
            [&name],
        )?;
        tx.commit()?;
        if !valid(&pw, pass) {
            return err(fail);
        }
        let token = hex(&random());
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM sessions WHERE expires<=unixepoch()", [])?;
        if tx.execute("INSERT INTO sessions SELECT ?,name,unixepoch()+43200 FROM users WHERE name=? AND pw=? AND enabled=1",params![digest(&token),name,pw])?!=1{return err(fail)}
        tx.execute("DELETE FROM attempts WHERE name=?", [&name])?;
        tx.commit()?;
        return Ok((json!({"ok":true}), Some(token)));
    }
    let Some(me) = me else {
        return err("请重新登录");
    };
    let admin = me.name == "airhand";
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if !tx
        .prepare("SELECT 1 FROM sessions WHERE token=? AND expires>unixepoch()")?
        .exists([&me.token])?
    {
        return err("请重新登录");
    }
    let mut clear = false;
    match a.op.as_str() {
        "list" => {}
        "logout" => {
            tx.execute("DELETE FROM sessions WHERE token=?", [me.token])?;
            clear = true;
        }
        "password" | "create" | "reset" => {
            if pass.chars().count() < 12 || pass.len() > 256 || pass.trim().is_empty() {
                return err("新密码至少 12 个字符，最多 256 字节");
            }
            if a.op == "password" {
                let pw: Vec<u8> =
                    tx.query_row("SELECT pw FROM users WHERE name=?", [&me.name], |r| {
                        r.get(0)
                    })?;
                if !valid(&pw, &a.current) {
                    return err("当前密码错误");
                }
                clear = true;
            } else if !admin || name == "airhand" {
                return err("无权操作");
            }
            if a.op == "create" {
                if !(2..=32).contains(&name.len())
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                {
                    return err("用户名限 2–32 位英文字母、数字、点、下划线和短横线");
                }
                if tx.execute(
                    "INSERT OR IGNORE INTO users(name,id,pw) VALUES(?,?,?)",
                    params![name, hex(&random()), hash(pass)],
                )? == 0
                {
                    return err("用户名已存在");
                }
            } else {
                let target = if clear { &me.name } else { &name };
                if tx.execute(
                    "UPDATE users SET pw=? WHERE name=?",
                    params![hash(pass), target],
                )? == 0
                {
                    return err("用户不存在");
                }
                tx.execute("DELETE FROM sessions WHERE name=?", [target])?;
                tx.execute("DELETE FROM attempts WHERE name=?", [target])?;
            }
        }
        "disable" | "enable" | "delete" if admin && name != "airhand" => {
            if a.op == "delete" {
                tx.execute("DELETE FROM users WHERE name=?", [&name])?;
            } else {
                tx.execute(
                    "UPDATE users SET enabled=? WHERE name=?",
                    params![a.op == "enable", name],
                )?;
            }
            tx.execute("DELETE FROM sessions WHERE name=?", [&name])?;
        }
        _ => return err("无权操作"),
    }
    let mut users = vec![];
    if admin && !clear {
        let mut q = tx.prepare("SELECT name,enabled FROM users ORDER BY name")?;
        for u in q.query_map([], |r| {
            Ok(json!({"name":r.get::<_,String>(0)?,"enabled":r.get::<_,bool>(1)?}))
        })? {
            users.push(u?)
        }
    }
    tx.commit()?;
    Ok((
        json!({"name":me.name,"admin":admin,"users":users,"signedOut":clear}),
        clear.then(String::new),
    ))
}
pub async fn handle(app: Arc<App>, mut req: Request, next: Next) -> Result<Response, S> {
    let a = app.accounts.as_ref().unwrap();
    let path = req.uri().path().to_owned();
    if path == "/account.js" {
        return Ok((
            [("content-type", "text/javascript; charset=utf-8")],
            include_str!("account.js"),
        )
            .into_response());
    }
    let me = a.lookup(digest(&cookie(req.headers()))).await?;
    if path == "/account-api" {
        if req.method() != "POST"
            || !crate::console::same_origin(req.headers())
            || !req.headers().contains_key("x-airhand-account")
        {
            return Err(S::FORBIDDEN);
        }
        let secure = req.extensions().get::<Conn>().is_some_and(|c| c.tls)
            || req
                .headers()
                .get("x-forwarded-proto")
                .is_some_and(|v| v == "https");
        let bytes = axum::body::to_bytes(req.into_body(), 4096)
            .await
            .map_err(|_| S::BAD_REQUEST)?;
        let action: Action = serde_json::from_slice(&bytes).map_err(|_| S::BAD_REQUEST)?;
        if me.is_none() && action.op != "login" {
            return Err(S::UNAUTHORIZED);
        }
        if action.op == "login" && me.is_some() {
            return Err(S::CONFLICT);
        }
        let path = a.path.clone();
        let permit = a
            .limit
            .clone()
            .try_acquire_owned()
            .map_err(|_| S::TOO_MANY_REQUESTS)?;
        let (body, token) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            execute(&mut Connection::open(path)?, me, action)
        })
        .await
        .map_err(|_| S::INTERNAL_SERVER_ERROR)?
        .map_err(|_| S::SERVICE_UNAVAILABLE)?;
        let mut res = (
            [
                ("content-type", "application/json"),
                ("cache-control", "no-store"),
            ],
            body.to_string(),
        )
            .into_response();
        if let Some(t) = token {
            let age = if t.is_empty() { 0 } else { 43200 };
            let flag = if secure { "; Secure" } else { "" };
            res.headers_mut().append(
                SET_COOKIE,
                format!("ah_session={t}; Max-Age={age}; Path=/; HttpOnly; SameSite=Strict{flag}")
                    .parse()
                    .unwrap(),
            );
        }
        return Ok(res);
    }
    if path == "/account" || (me.is_none() && (path == "/" || path == "/index.html")) {
        return Ok(Html(include_str!("account.html")).into_response());
    }
    let Some(me) = me else {
        return Err(S::UNAUTHORIZED);
    };
    let root = path == "/" || path == "/index.html";
    let scope = me.id.clone();
    req.extensions_mut().insert(me);
    let mut res = next.run(req).await;
    if root {
        res.headers_mut().append(
            SET_COOKIE,
            format!("ah_scope={scope}; Path=/; SameSite=Strict")
                .parse()
                .unwrap(),
        );
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_isolation_and_revocation() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE users(name TEXT PRIMARY KEY,id TEXT UNIQUE,pw BLOB,enabled INTEGER DEFAULT 1);
        CREATE TABLE sessions(token BLOB PRIMARY KEY,name TEXT,expires INTEGER);
        CREATE TABLE attempts(name TEXT PRIMARY KEY,n INTEGER,start INTEGER);
        INSERT INTO users VALUES ('airhand','admin',NULL,1),('guest','abc',NULL,1);
        INSERT INTO sessions VALUES(X'01','airhand',unixepoch()+60),(X'02','guest',unixepoch()+60);").unwrap();
        let admin = Login {
            name: "airhand".into(),
            id: "admin".into(),
            token: vec![1],
        };
        let guest = Login {
            name: "guest".into(),
            id: "abc".into(),
            token: vec![2],
        };
        let original = Identity::generate();
        assert_eq!(admin.identity(&original).private(), original.private());
        assert_ne!(guest.identity(&original).private(), original.private());
        let run = |db: &mut Connection, user: Login, op: &str, name: &str| {
            execute(
                db,
                Some(user),
                Action {
                    op: op.into(),
                    name: name.into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .0
        };
        assert!(run(&mut db, guest.clone(), "delete", "airhand")["error"].is_string());
        assert!(run(&mut db, admin.clone(), "disable", "airhand")["error"].is_string());
        assert_eq!(run(&mut db, admin, "disable", "guest")["admin"], true);
        assert!(run(&mut db, guest, "list", "")["error"].is_string());
    }
}
