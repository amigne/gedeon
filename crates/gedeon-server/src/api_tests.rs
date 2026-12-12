//! Tests d'intégration de l'API sur une vraie base PostgreSQL.
//!
//! Chaque test reçoit une base neuve créée par `sqlx::test` à partir de
//! `DATABASE_URL` (ex. `postgres://gedeon:dev@localhost:55432/gedeon`).

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use gedeon_core::accounts::{self, NewUser, Role};
use gedeon_core::config::ServerConfig;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use crate::app::{router, tests::test_state};

const PASSWORD: &str = "une phrase de passe solide";

struct Client {
    app: Router,
    cookie: Option<String>,
    csrf: Option<String>,
}

struct Reply {
    status: StatusCode,
    body: Value,
    set_cookie: Option<String>,
}

impl Client {
    fn new(pool: &PgPool) -> Self {
        Self {
            app: router(test_state(pool.clone()), None, &ServerConfig::default()),
            cookie: None,
            csrf: None,
        }
    }

    async fn send(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Value>,
        with_csrf: bool,
    ) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"));
        if let Some(c) = &self.cookie {
            req = req.header(header::COOKIE, c);
        }
        if with_csrf {
            if let Some(t) = &self.csrf {
                req = req.header("x-csrf-token", t);
            }
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let set_cookie = res
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().to_owned());
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply {
            status,
            body,
            set_cookie,
        }
    }

    async fn get(&mut self, path: &str) -> Reply {
        self.send("GET", path, None, true).await
    }

    async fn post(&mut self, path: &str, body: Value) -> Reply {
        self.send("POST", path, Some(body), true).await
    }

    async fn login(&mut self, username: &str, password: &str, totp: Option<&str>) -> Reply {
        let r = self
            .post(
                "/auth/login",
                json!({ "username": username, "password": password, "totp": totp }),
            )
            .await;
        if r.status == StatusCode::OK {
            let cookie = r.set_cookie.as_deref().expect("cookie de session");
            self.cookie = Some(cookie.split(';').next().unwrap().to_owned());
            self.csrf = Some(r.body["csrf_token"].as_str().unwrap().to_owned());
        }
        r
    }
}

async fn user(pool: &PgPool, username: &str, role: Role) -> accounts::User {
    accounts::create(
        pool,
        NewUser {
            username: username.into(),
            display_name: username.into(),
            email: None,
            role,
            password: PASSWORD.into(),
        },
    )
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn connexion_session_et_deconnexion(pool: PgPool) {
    user(&pool, "alice", Role::Admin).await;
    let mut c = Client::new(&pool);

    assert_eq!(c.get("/auth/me").await.status, StatusCode::UNAUTHORIZED);
    let r = c.login("alice", "mauvais mot de passe", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.body["error"], "invalid_credentials");
    // Identifiant inconnu : même réponse.
    let r = c.login("inconnu", PASSWORD, None).await;
    assert_eq!(r.body["error"], "invalid_credentials");

    let r = c.login("Alice", PASSWORD, None).await;
    assert_eq!(r.status, StatusCode::OK);
    let cookie = r.set_cookie.unwrap();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert_eq!(r.body["user"]["username"], "alice");
    assert!(r.body["user"].get("password_hash").is_none());

    let me = c.get("/auth/me").await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["user"]["role"], "admin");

    // Sans jeton CSRF, une requête modifiant l'état est refusée.
    let r = c.send("POST", "/auth/logout", None, false).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.body["error"], "csrf");

    let r = c.send("POST", "/auth/logout", None, true).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(c.get("/auth/me").await.status, StatusCode::UNAUTHORIZED);

    let log = sqlx::query_scalar::<_, String>("SELECT action FROM audit_log ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(
        log,
        [
            "auth.login_failed",
            "auth.login_failed",
            "auth.login",
            "auth.logout"
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn droits_par_role(pool: PgPool) {
    user(&pool, "admin", Role::Admin).await;
    user(&pool, "lecteur", Role::Reader).await;

    let mut reader = Client::new(&pool);
    reader.login("lecteur", PASSWORD, None).await;
    assert_eq!(reader.get("/users").await.status, StatusCode::FORBIDDEN);
    assert_eq!(reader.get("/audit").await.status, StatusCode::FORBIDDEN);

    let mut admin = Client::new(&pool);
    admin.login("admin", PASSWORD, None).await;
    let r = admin.get("/users").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body.as_array().unwrap().len(), 2);

    let r = admin
        .post(
            "/users",
            json!({ "username": "editeur", "display_name": "Éditeur", "role": "editor",
                    "password": "un autre mot de passe" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let r = admin
        .post(
            "/users",
            json!({ "username": "editeur", "display_name": "x", "role": "editor",
                    "password": "un autre mot de passe" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = admin
        .post(
            "/users",
            json!({ "username": "court", "display_name": "x", "role": "reader", "password": "court" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "../../migrations")]
async fn verrouillage_apres_echecs(pool: PgPool) {
    user(&pool, "bob", Role::Reader).await;
    let mut c = Client::new(&pool);
    for _ in 0..accounts::MAX_FAILED_LOGINS {
        c.login("bob", "mauvais mot de passe", None).await;
    }
    // Même le bon mot de passe est refusé pendant le verrouillage.
    let r = c.login("bob", PASSWORD, None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    let bob = accounts::find_by_username(&pool, "bob")
        .await
        .unwrap()
        .unwrap();
    accounts::unlock(&pool, bob.id).await.unwrap();
    assert_eq!(c.login("bob", PASSWORD, None).await.status, StatusCode::OK);
}

fn totp_code(secret_b32: &str, offset_steps: i64) -> String {
    let secret = totp_rs::Secret::Encoded(secret_b32.into())
        .to_bytes()
        .unwrap();
    let totp = totp_rs::TOTP::new(
        totp_rs::Algorithm::SHA1,
        6,
        1,
        30,
        secret,
        None,
        "test".into(),
    )
    .unwrap();
    let now = chrono::Utc::now().timestamp() + offset_steps * 30;
    totp.generate(u64::try_from(now).unwrap())
}

#[sqlx::test(migrations = "../../migrations")]
async fn double_authentification(pool: PgPool) {
    user(&pool, "carol", Role::Editor).await;
    let mut c = Client::new(&pool);
    c.login("carol", PASSWORD, None).await;

    let r = c
        .post("/auth/totp/setup", json!({ "password": "faux" }))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = c
        .post("/auth/totp/setup", json!({ "password": PASSWORD }))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body["qr_svg"].as_str().unwrap().contains("<svg"));
    let secret = r.body["secret"].as_str().unwrap().to_owned();

    let r = c
        .post("/auth/totp/confirm", json!({ "code": "000000" }))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Code du pas précédent : laisse le code courant disponible pour la connexion.
    let r = c
        .post(
            "/auth/totp/confirm",
            json!({ "code": totp_code(&secret, -1) }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(c.get("/auth/me").await.body["user"]["totp_enabled"], true);

    let mut other = Client::new(&pool);
    let r = other.login("carol", PASSWORD, None).await;
    assert_eq!(r.body["error"], "totp_required");
    let code = totp_code(&secret, 0);
    assert_eq!(
        other.login("carol", PASSWORD, Some(&code)).await.status,
        StatusCode::OK
    );
    // Un code déjà utilisé ne peut pas resservir.
    let mut third = Client::new(&pool);
    assert_eq!(
        third.login("carol", PASSWORD, Some(&code)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn dernier_administrateur_protege(pool: PgPool) {
    let admin = user(&pool, "admin", Role::Admin).await;
    let mut c = Client::new(&pool);
    c.login("admin", PASSWORD, None).await;
    let r = c
        .send(
            "PATCH",
            &format!("/users/{}", admin.id),
            Some(json!({ "role": "reader" })),
            true,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = c
        .send(
            "PATCH",
            &format!("/users/{}", admin.id),
            Some(json!({ "disabled": true })),
            true,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "../../migrations")]
async fn changement_de_mot_de_passe_ferme_les_autres_sessions(pool: PgPool) {
    user(&pool, "dave", Role::Reader).await;
    let mut a = Client::new(&pool);
    let mut b = Client::new(&pool);
    a.login("dave", PASSWORD, None).await;
    b.login("dave", PASSWORD, None).await;

    let r = a
        .post(
            "/auth/password",
            json!({ "current_password": PASSWORD, "new_password": "nouvelle phrase de passe" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(a.get("/auth/me").await.status, StatusCode::OK);
    assert_eq!(b.get("/auth/me").await.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn compte_desactive(pool: PgPool) {
    user(&pool, "admin", Role::Admin).await;
    let eve = user(&pool, "eve", Role::Reader).await;
    let mut e = Client::new(&pool);
    e.login("eve", PASSWORD, None).await;

    let mut admin = Client::new(&pool);
    admin.login("admin", PASSWORD, None).await;
    let r = admin
        .send(
            "PATCH",
            &format!("/users/{}", eve.id),
            Some(json!({ "disabled": true })),
            true,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(e.get("/auth/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        e.login("eve", PASSWORD, None).await.status,
        StatusCode::UNAUTHORIZED
    );
}
