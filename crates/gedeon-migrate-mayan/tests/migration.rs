//! Migration de bout en bout contre un faux serveur Mayan (API v4 simulée).

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use gedeon_core::storage::Storage;
use gedeon_migrate_mayan::config::MappingConfig;
use gedeon_migrate_mayan::mayan::Client;
use gedeon_migrate_mayan::{Options, Report, run};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Empreinte SHA-256, calculée par la zone de dépôt de Gedeon.
async fn sha256_hex(storage: &Storage, data: &[u8]) -> String {
    let staged = storage.stage_bytes(data, u64::MAX).await.unwrap();
    let hex = staged.sha256.iter().map(|b| format!("{b:02x}")).collect();
    staged.discard().await;
    hex
}

const TOKEN: &str = "jeton-de-test";

#[derive(Clone)]
struct Doc {
    id: i64,
    label: &'static str,
    doc_type: &'static str,
    filename: &'static str,
    data: Vec<u8>,
    checksum: String,
    metadata: Vec<(&'static str, &'static str)>,
    tags: Vec<&'static str>,
    cabinets: Vec<&'static str>,
    pages: Vec<&'static str>,
}

type Docs = Arc<Mutex<Vec<Doc>>>;

fn page(results: Vec<Value>, next: Option<String>) -> Value {
    json!({ "count": results.len(), "next": next, "previous": null, "results": results })
}

async fn mayan(State(docs): State<Docs>, req: Request) -> Response {
    let auth = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok());
    if auth != Some(&format!("Token {TOKEN}")) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let path = req.uri().path().trim_start_matches("/api/v4/").to_owned();
    let query = req.uri().query().unwrap_or("").to_owned();
    let docs = docs.lock().unwrap().clone();
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let find = |id: &str| docs.iter().find(|d| d.id.to_string() == id).cloned();
    let json_doc = |d: &Doc| {
        json!({
            "id": d.id, "label": d.label, "description": "",
            "datetime_created": "2019-03-04T10:00:00Z",
            "document_type": { "id": 1, "label": d.doc_type },
            "file_latest": { "id": d.id * 10, "filename": d.filename, "mimetype": "application/pdf",
                             "size": d.data.len(), "checksum": d.checksum },
            "version_active": { "id": d.id * 100 },
        })
    };
    let body = match parts.as_slice() {
        // Pagination : 2 documents par page, lien « next » avec une adresse interne.
        ["documents"] => {
            let p: usize = if query.contains("page=2") {
                2
            } else if query.contains("page=3") {
                3
            } else {
                1
            };
            let chunk: Vec<Value> = docs
                .iter()
                .skip((p - 1) * 2)
                .take(2)
                .map(json_doc)
                .collect();
            let next = (docs.len() > p * 2).then(|| {
                format!(
                    "http://mayan-interne:8000/api/v4/documents/?page={}&page_size=100",
                    p + 1
                )
            });
            let mut v = page(chunk, next);
            v["count"] = json!(docs.len());
            v
        }
        ["documents", id, "metadata"] => match find(id) {
            Some(d) => page(
                d.metadata
                    .iter()
                    .map(|(n, v)| json!({ "metadata_type": { "name": n }, "value": v }))
                    .collect(),
                None,
            ),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        ["documents", id, "tags"] => match find(id) {
            Some(d) => page(d.tags.iter().map(|t| json!({ "label": t })).collect(), None),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        ["documents", id, "cabinets"] => match find(id) {
            Some(d) => page(
                d.cabinets
                    .iter()
                    .map(|c| json!({ "label": c.rsplit('/').next(), "full_path": c }))
                    .collect(),
                None,
            ),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        ["documents", _, "files"] => page(vec![json!({ "id": 1 })], None),
        ["documents", id, "versions", _, "pages"] => match find(id) {
            Some(d) => page(
                (0..d.pages.len())
                    .rev()
                    .map(|i| json!({ "id": d.id * 1000 + i as i64, "page_number": i + 1 }))
                    .collect(),
                None,
            ),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        ["documents", id, "versions", _, "pages", p, "ocr"] => match find(id) {
            Some(d) => {
                let i: usize = (p.parse::<i64>().unwrap() - d.id * 1000) as usize;
                json!({ "content": d.pages[i] })
            }
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        ["documents", id, "files", _, "download"] => match find(id) {
            Some(d) => return Response::new(Body::from(d.data.clone())),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    axum::Json(body).into_response()
}

const MAPPING: &str = r##"
[mayan]
url = "URL"
token_file = "TOKEN_FILE"
concurrency = 3

[import]
date_fallback = "created"

[document_types]
"Invoices" = { category = "Facture" }
"Contracts" = { category = "Contrat" }
"Unsorted" = {}

[metadata]
"date" = { target = "date" }
"company" = { target = "correspondent" }
"invoice_number" = { target = "field", field = "Numéro de facture" }

[[tags]]
match = "regex"
pattern = '^\+tax(?P<year>\d{4})$'
tag = "Impôts:${year}"

[[tags]]
pattern = "#invoice"
category = "Facture"

[[tags]]
match = "prefix"
pattern = "@"
tag = "${rest}"

[[tags]]
match = "regex"
pattern = '^(?P<date>\d{4}\.\d{2}\.\d{2}) - (?P<name>.+)$'
folder = "${name}"
folder_date = "${date}"

[correspondents]
"Électricité du Lac SA" = ["EDL"]
"##;

fn pdf(n: u8) -> Vec<u8> {
    format!("%PDF-1.4\n% document {n}\n1 0 obj << >> endobj\ntrailer << >>\n%%EOF\n").into_bytes()
}

struct Env {
    _dir: tempfile::TempDir,
    storage: Storage,
    mapping: MappingConfig,
    client: Client,
    docs: Docs,
}

async fn setup() -> Env {
    setup_with("").await
}

/// Environnement dont le fichier de correspondances est complété par `extra`.
async fn setup_with(extra: &str) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path().join("data"));
    storage.init().await.unwrap();
    let a = pdf(1);
    let b = pdf(2);
    let c = b"Contrat de bail\nSigne le 01.01.2020\n".to_vec();
    let docs = vec![
        Doc {
            id: 1,
            label: "Facture électricité février",
            doc_type: "Invoices",
            filename: "facture.pdf",
            checksum: sha256_hex(&storage, &a).await,
            data: a.clone(),
            metadata: vec![
                ("date", "01.02.2024"),
                ("company", "edl"),
                ("invoice_number", "F-42"),
            ],
            tags: vec!["+tax2024", "#invoice"],
            cabinets: vec![],
            pages: vec!["Facture EDL", "Date : 01.02.2024 Total 120.00"],
        },
        Doc {
            id: 2,
            label: "scan.pdf",
            doc_type: "Unsorted",
            filename: "scan.pdf",
            checksum: sha256_hex(&storage, &a).await,
            data: a.clone(),
            metadata: vec![],
            tags: vec!["@Alice"],
            cabinets: vec![],
            pages: vec![],
        },
        Doc {
            id: 3,
            label: "Photos",
            doc_type: "Unsorted",
            filename: "photos.pdf",
            checksum: sha256_hex(&storage, &b).await,
            data: b.clone(),
            metadata: vec![],
            tags: vec!["2019.06.15 - Mariage"],
            cabinets: vec!["Maison/Travaux"],
            pages: vec![""],
        },
        Doc {
            id: 4,
            label: "Bail",
            doc_type: "Contracts",
            filename: "bail.txt",
            checksum: sha256_hex(&storage, &c).await,
            data: c,
            metadata: vec![("date", "01.01.1820")],
            tags: vec![],
            cabinets: vec![],
            pages: vec![],
        },
        Doc {
            id: 5,
            label: "Altéré",
            doc_type: "Unsorted",
            filename: "x.pdf",
            checksum: "0".repeat(64),
            data: pdf(5),
            metadata: vec![],
            tags: vec![],
            cabinets: vec![],
            pages: vec![],
        },
    ];
    let docs: Docs = Arc::new(Mutex::new(docs));
    let app = Router::new().fallback(mayan).with_state(docs.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let token = dir.path().join("token");
    std::fs::write(&token, format!("{TOKEN}\n")).unwrap();
    let raw = format!("{MAPPING}{extra}")
        .replace("URL", &format!("http://{addr}"))
        .replace("TOKEN_FILE", &token.to_string_lossy());
    let mapping: MappingConfig = toml::from_str(&raw).unwrap();
    let client = Client::new(&mapping.mayan).unwrap();
    Env {
        _dir: dir,
        storage,
        mapping,
        client,
        docs,
    }
}

async fn go(env: &Env, pool: &PgPool, dry_run: bool) -> Report {
    run(
        &env.client,
        Options {
            mapping: &env.mapping,
            pool,
            storage: &env.storage,
            max_file_size: 10 << 20,
            dry_run,
            limit: None,
            with_text: true,
            wait: false,
            stop: Arc::new(AtomicBool::new(false)),
            progress: false,
        },
    )
    .await
    .unwrap()
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn doc_by_ref(pool: &PgPool, mayan_id: i64) -> Uuid {
    sqlx::query_scalar(
        "SELECT document_id FROM document_external_refs WHERE system = 'mayan' AND external_id = $1",
    )
    .bind(mayan_id.to_string())
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn tags_of(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT t.name FROM tags t JOIN document_tags dt ON dt.tag_id = t.id
         WHERE dt.document_id = $1 ORDER BY t.name",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn migration_complete(pool: PgPool) {
    let env = setup().await;

    // Jeton refusé : erreur claire, rien d'écrit.
    {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("t");
        std::fs::write(&bad, "mauvais").unwrap();
        let mut cfg: MappingConfig = toml::from_str(
            &MAPPING
                .replace("URL", &env.mapping.mayan.url)
                .replace("TOKEN_FILE", &bad.to_string_lossy()),
        )
        .unwrap();
        cfg.mayan.concurrency = 1;
        let err = Client::new(&cfg.mayan)
            .unwrap()
            .documents()
            .await
            .err()
            .unwrap();
        assert!(err.to_string().contains("refuse l'accès"), "{err}");
    }

    // 1. Simulation : rapport complet, aucune écriture.
    let catalog_before = count(&pool, "categories").await;
    let r = go(&env, &pool, true).await;
    assert_eq!(r.mayan_documents, 5);
    assert_eq!(r.created, 4, "{}", r.summary());
    assert_eq!(r.duplicates_merged, 1);
    assert_eq!(r.duplicates[0].kept, 1);
    assert_eq!(r.duplicates[0].merged, vec![2]);
    assert!(r.catalog.correspondents >= 1);
    assert_eq!(count(&pool, "documents").await, 0);
    assert_eq!(count(&pool, "categories").await, catalog_before);
    assert_eq!(count(&pool, "document_external_refs").await, 0);
    let unrecognized = &r.unrecognized["cabinets"];
    assert_eq!(unrecognized["Maison/Travaux"], 1);
    // Estimation du coût de l'IA (désactivée ici : aucun appel prévu).
    let ai = r.ai.as_ref().unwrap();
    assert_eq!(ai.documents, 4);
    assert!(!ai.enabled);
    assert!(ai.max_micros >= ai.likely_micros && ai.likely_micros > 0);
    assert!(r.summary().contains("aucun appel"), "{}", r.summary());
    assert!(r.states.is_empty());

    // 2. Import.
    let r = go(&env, &pool, false).await;
    assert_eq!(r.created, 3, "{}", r.summary());
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
    assert_eq!(r.errors[0].mayan_ids, vec![5]);
    assert!(r.errors[0].message.contains("empreinte"));
    assert_eq!(count(&pool, "documents").await, 3);
    assert_eq!(count(&pool, "document_external_refs").await, 4);
    // Rapport final : états calculés après la lecture par Gedeon (ici, pas encore lus).
    assert_eq!(
        r.states.get("en cours de lecture"),
        Some(&3),
        "{:?}",
        r.states
    );

    // Document fusionné (Mayan 1 + 2).
    let d1 = doc_by_ref(&pool, 1).await;
    assert_eq!(doc_by_ref(&pool, 2).await, d1);
    let (title, status, source, date, content, notes): (
        String,
        String,
        String,
        Option<chrono::NaiveDate>,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT title, status::text, source, document_date, content, notes FROM documents WHERE id = $1",
    )
    .bind(d1)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(title, "Facture électricité février");
    // Plus de statut décidé par l'outil : non confirmé, l'état est calculé par Gedeon
    // après la lecture du document (F-64).
    assert_eq!(status, "unconfirmed");
    let cands: Vec<(String, String, String, f32)> = sqlx::query_as(
        "SELECT field, source::text, method, confidence FROM document_candidates
         WHERE document_id = $1 AND field IN ('category', 'correspondent', 'date')
         ORDER BY field",
    )
    .bind(d1)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(cands.len(), 3, "{cands:?}");
    for (_, source, method, confidence) in &cands {
        assert_eq!((source.as_str(), method.as_str()), ("import", "migration"));
        assert!((confidence - 0.75).abs() < 1e-6);
    }
    assert_eq!(source, "mayan");
    assert_eq!(date, chrono::NaiveDate::from_ymd_opt(2024, 2, 1));
    assert_eq!(
        content,
        "Facture EDL\n\u{c}\nDate : 01.02.2024 Total 120.00"
    );
    assert!(notes.contains("Doublons Mayan fusionnés"));
    assert_eq!(
        tags_of(&pool, d1).await,
        vec!["Alice", "from:mayan", "Impôts:2024"]
    );
    // Étiquette de provenance : technique, ignorée par le garde-fou (issue #88).
    let technical: Vec<String> =
        sqlx::query_scalar("SELECT name FROM tags WHERE technical ORDER BY name")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(technical, ["from:mayan"]);
    let (cat, corr): (String, String) = sqlx::query_as(
        "SELECT c.name, k.name FROM documents d JOIN categories c ON c.id = d.category_id
         JOIN correspondents k ON k.id = d.correspondent_id WHERE d.id = $1",
    )
    .bind(d1)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cat, "Facture");
    assert_eq!(corr, "Électricité du Lac SA");
    let field: Value = sqlx::query_scalar(
        "SELECT v.value FROM document_field_values v JOIN custom_fields f ON f.id = v.field_id
         WHERE v.document_id = $1 AND f.name = 'Numéro de facture'",
    )
    .bind(d1)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(field, json!("F-42"));
    // Ré-OCR planifié en basse priorité, texte Mayan conservé sur le fichier en attendant.
    let (kind, prio): (String, i16) =
        sqlx::query_as("SELECT kind, priority FROM jobs WHERE document_id = $1")
            .bind(d1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((kind.as_str(), prio), ("process_document", 100));
    let (rel, created): (String, chrono::DateTime<chrono::Utc>) =
        sqlx::query_as("SELECT storage_path, created_at FROM documents WHERE id = $1")
            .bind(d1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(rel.starts_with("2019/03/"));
    assert_eq!(created.to_rfc3339(), "2019-03-04T10:00:00+00:00");
    let meta: Value = serde_json::from_slice(
        &std::fs::read(
            env.storage
                .document_dir(&rel)
                .unwrap()
                .join("metadata.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(meta["external_refs"].as_array().unwrap().len(), 2);

    // Non classé dans Mayan → non confirmé ; tag d'événement et cabinet → dossiers.
    let d3 = doc_by_ref(&pool, 3).await;
    let status: String = sqlx::query_scalar("SELECT status::text FROM documents WHERE id = $1")
        .bind(d3)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "unconfirmed");
    // Sans date trouvée : la date de création Mayan, à confiance réduite (50 %).
    let (date, confidence): (chrono::NaiveDate, f32) = sqlx::query_as(
        "SELECT d.document_date, c.confidence FROM documents d
         JOIN document_candidates c ON c.document_id = d.id AND c.field = 'date'
         WHERE d.id = $1",
    )
    .bind(d3)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(date, chrono::NaiveDate::from_ymd_opt(2019, 3, 4).unwrap());
    assert!((confidence - 0.5).abs() < 1e-6, "{confidence}");
    let folders: Vec<(String, Option<chrono::NaiveDate>)> = sqlx::query_as(
        "SELECT f.title, f.folder_date FROM folders f JOIN folder_documents fd ON fd.folder_id = f.id
         WHERE fd.document_id = $1 ORDER BY f.title",
    )
    .bind(d3)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        folders,
        vec![
            ("Maison/Travaux".to_owned(), None),
            (
                "Mariage".to_owned(),
                chrono::NaiveDate::from_ymd_opt(2019, 6, 15)
            ),
        ]
    );

    // Date aberrante → non confirmé, la remarque reste dans les notes.
    let d4 = doc_by_ref(&pool, 4).await;
    let (status, notes): (String, String) =
        sqlx::query_as("SELECT status::text, notes FROM documents WHERE id = $1")
            .bind(d4)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "unconfirmed");
    assert!(notes.contains("aberrante"), "{notes}");

    // 3. Nouvelle exécution : rien de nouveau (idempotence).
    let r = go(&env, &pool, false).await;
    assert_eq!(r.created, 0);
    assert_eq!(r.already_imported, 3);
    assert_eq!(count(&pool, "documents").await, 3);

    // 4. Un doublon apparu depuis dans Mayan complète le document existant.
    {
        let mut docs = env.docs.lock().unwrap();
        let mut extra = docs[1].clone();
        extra.id = 6;
        extra.tags = vec!["@Bob"];
        docs.push(extra);
    }
    let r = go(&env, &pool, false).await;
    assert_eq!(r.created, 0);
    assert_eq!(r.completed, 1);
    assert_eq!(doc_by_ref(&pool, 6).await, d1);
    assert!(tags_of(&pool, d1).await.contains(&"Bob".to_owned()));

    // 5. Document purgé dans Gedeon : il n'est pas réimporté.
    sqlx::query("DELETE FROM documents WHERE id = $1")
        .bind(d3)
        .execute(&pool)
        .await
        .unwrap();
    let r = go(&env, &pool, false).await;
    assert_eq!(r.created, 0);
    assert_eq!(r.deleted_in_gedeon, 1);
    assert_eq!(count(&pool, "documents").await, 2);
}

async fn description(pool: &PgPool, name: &str) -> Option<Option<String>> {
    sqlx::query_scalar("SELECT description FROM categories WHERE lower(name) = lower($1)")
        .bind(name)
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn section_categories(pool: PgPool) {
    // Section facultative [categories] : catégories créées même sans document, et
    // description écrite seulement là où Gedeon n'en a pas encore.
    let env = setup_with(
        r#"
[categories]
"Information" = { description = "Communication collective non nominative, par exemple une circulaire d'école." }
"facture" = { description = "Demande de paiement   d'un fournisseur." }
"Courrier" = { description = "Ne remplace pas la description saisie dans Gedeon." }
"Quittance" = {}
"#,
    )
    .await;
    sqlx::query(
        "UPDATE categories SET description = 'Lettre personnelle.' WHERE name = 'Courrier'",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Simulation : comptée, rien d'écrit.
    let r = go(&env, &pool, true).await;
    assert_eq!(r.catalog.categories, 2, "{}", r.summary());
    assert_eq!(r.catalog.descriptions, 2, "{}", r.summary());
    assert!(
        r.summary()
            .contains("Descriptions de catégorie à écrire : 2")
    );
    assert_eq!(description(&pool, "Information").await, None);
    assert_eq!(description(&pool, "Facture").await, Some(None));

    // Import : Information et Quittance créées ; Facture complétée (casse ignorée,
    // espaces réduits) ; Courrier inchangée.
    let r = go(&env, &pool, false).await;
    assert_eq!(r.catalog.categories, 2, "{}", r.summary());
    assert_eq!(r.catalog.descriptions, 2, "{}", r.summary());
    assert_eq!(
        description(&pool, "Information").await,
        Some(Some(
            "Communication collective non nominative, par exemple une circulaire d'école.".into()
        ))
    );
    assert_eq!(
        description(&pool, "Facture").await,
        Some(Some("Demande de paiement d'un fournisseur.".into()))
    );
    assert_eq!(
        description(&pool, "Courrier").await,
        Some(Some("Lettre personnelle.".into()))
    );
    assert_eq!(description(&pool, "Quittance").await, Some(None));

    // Nouvelle exécution : rien à créer ni à compléter.
    let r = go(&env, &pool, false).await;
    assert_eq!(r.catalog.categories, 0, "{}", r.summary());
    assert_eq!(r.catalog.descriptions, 0, "{}", r.summary());
}

/// Corps de courriel enregistré par Mayan en texte brut Latin-1 (issue #2) : importé
/// comme fichier texte. Un document en échec ne laisse aucune trace : la relance le
/// reprend.
#[sqlx::test(migrations = "../../migrations")]
async fn corps_de_courriel_en_latin1_repris_a_la_relance(pool: PgPool) {
    let env = setup().await;
    let body = b"Bonjour,\r\nVeuillez trouver le re\xE7u d'ao\xFBt : 12 \x80.\r\n".to_vec();
    let checksum = sha256_hex(&env.storage, &body).await;
    {
        let mut docs = env.docs.lock().unwrap();
        docs.retain(|d| d.id == 4);
        docs.push(Doc {
            id: 7,
            label: "Message du 3 août",
            doc_type: "Unsorted",
            filename: "email_message.txt",
            checksum,
            data: body.clone(),
            metadata: vec![],
            tags: vec![],
            cabinets: vec![],
            pages: vec![],
        });
    }
    let options = |max_file_size| Options {
        mapping: &env.mapping,
        pool: &pool,
        storage: &env.storage,
        max_file_size,
        dry_run: false,
        limit: None,
        with_text: false,
        wait: false,
        stop: Arc::new(AtomicBool::new(false)),
        progress: false,
    };

    // 1. Échec (ici, fichier plus grand que la limite) : rien n'est créé.
    let r = run(&env.client, options(40)).await.unwrap();
    assert_eq!(r.created, 1, "{}", r.summary());
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
    assert_eq!(r.errors[0].mayan_ids, vec![7]);
    assert_eq!(count(&pool, "documents").await, 1);

    // 2. Relance : le document en échec est importé, l'autre n'est pas dupliqué.
    let r = run(&env.client, options(10 << 20)).await.unwrap();
    assert_eq!(r.created, 1, "{}", r.summary());
    assert_eq!(r.already_imported, 1);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    let id = doc_by_ref(&pool, 7).await;
    let (mime, size): (String, i64) =
        sqlx::query_as("SELECT mime_type, size FROM document_files WHERE document_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(mime, "text/plain");
    assert_eq!(size, i64::try_from(body.len()).unwrap());
}

/// Pool on the same database through a proxy that loses the answer to the first commit that
/// creates a document: PostgreSQL applies it, and the client only sees a closed connection.
async fn pool_losing_a_commit(pool: &PgPool) -> PgPool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let options = (*pool.connect_options()).clone();
    let server = (options.get_host().to_owned(), options.get_port());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let lost = Arc::new(AtomicBool::new(false));
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let mut db = tokio::net::TcpStream::connect(server.clone())
                .await
                .unwrap();
            let lost = lost.clone();
            tokio::spawn(async move {
                let has = |b: &[u8], what: &[u8]| b.windows(what.len()).any(|w| w == what);
                let mut creates = false;
                let (mut up, mut down) = (vec![0; 1 << 16], vec![0; 1 << 16]);
                loop {
                    tokio::select! {
                        n = client.read(&mut up) => {
                            let Ok(n @ 1..) = n else { return };
                            creates |= has(&up[..n], b"INSERT INTO documents (");
                            db.write_all(&up[..n]).await.unwrap();
                            if creates
                                && has(&up[..n], b"COMMIT")
                                && !lost.swap(true, std::sync::atomic::Ordering::SeqCst)
                            {
                                // Applied once the server has answered.
                                assert!(db.read(&mut down).await.unwrap() > 0);
                                return;
                            }
                        }
                        n = db.read(&mut down) => {
                            let Ok(n @ 1..) = n else { return };
                            if client.write_all(&down[..n]).await.is_err() { return }
                        }
                    }
                }
            });
        }
    });
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect_with(options.host("127.0.0.1").port(port))
        .await
        .unwrap()
}

/// The answer to the commit is lost: the document exists, its file must stay (#331).
#[sqlx::test(migrations = "../../migrations")]
async fn uncertain_commit_keeps_the_file(pool: PgPool) {
    let env = setup().await;
    env.docs.lock().unwrap().retain(|d| d.id == 4);

    let r = go(&env, &pool_losing_a_commit(&pool).await, false).await;
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
    let id = doc_by_ref(&pool, 4).await;
    let (dir, name): (String, String) = sqlx::query_as(
        "SELECT d.storage_path, f.stored_name FROM documents d
         JOIN document_files f ON f.document_id = d.id WHERE d.id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let path = env.storage.file_path(&dir, &name).unwrap();
    assert!(path.is_file(), "{}", path.display());

    let r = go(&env, &pool, false).await;
    assert_eq!((r.already_imported, r.created), (1, 0), "{}", r.summary());
}

/// The only identical file is in the trash: the Mayan document is imported as a new one, which
/// stays when the trash is purged (#332).
#[sqlx::test(migrations = "../../migrations")]
async fn identical_file_in_the_trash_is_not_completed(pool: PgPool) {
    let env = setup().await;
    env.docs.lock().unwrap().retain(|d| d.id == 4);
    go(&env, &pool, false).await;
    let trashed = doc_by_ref(&pool, 4).await;
    // As if the document had been added by hand, then moved to the trash.
    for sql in [
        "DELETE FROM document_external_refs WHERE document_id = $1",
        "UPDATE documents SET deleted_at = now() WHERE id = $1",
    ] {
        sqlx::query(sql).bind(trashed).execute(&pool).await.unwrap();
    }

    let r = go(&env, &pool, true).await;
    assert_eq!((r.created, r.completed), (1, 0), "{}", r.summary());
    let r = go(&env, &pool, false).await;
    assert_eq!((r.created, r.completed), (1, 0), "{}", r.summary());
    assert_ne!(doc_by_ref(&pool, 4).await, trashed);

    // Once restored, or with another active copy, the existing document is completed as before.
    let active = doc_by_ref(&pool, 4).await;
    sqlx::query("DELETE FROM document_external_refs WHERE document_id = $1")
        .bind(active)
        .execute(&pool)
        .await
        .unwrap();
    let r = go(&env, &pool, false).await;
    assert_eq!((r.created, r.completed), (0, 1), "{}", r.summary());
    assert_eq!(doc_by_ref(&pool, 4).await, active);
}

/// A correspondent merged into another one between two imports is not created again: the next
/// documents go to the one that replaced it (#403).
#[sqlx::test(migrations = "../../migrations")]
async fn merged_correspondent_is_followed(pool: PgPool) {
    let env = setup().await;
    let all = env.docs.lock().unwrap().clone();
    env.docs.lock().unwrap().retain(|d| d.id == 1);
    go(&env, &pool, false).await;
    let imported: Uuid = sqlx::query_scalar("SELECT id FROM correspondents")
        .fetch_one(&pool)
        .await
        .unwrap();
    let kept = Uuid::now_v7();
    sqlx::query("INSERT INTO correspondents (id, name) VALUES ($1, 'Lake Energy')")
        .bind(kept)
        .execute(&pool)
        .await
        .unwrap();
    gedeon_core::catalog::merge_correspondents(&pool, imported, kept)
        .await
        .unwrap();

    *env.docs.lock().unwrap() = all
        .into_iter()
        .filter(|d| [1, 3].contains(&d.id))
        .map(|mut d| {
            d.metadata = vec![("company", "EDL")];
            d
        })
        .collect();
    let r = go(&env, &pool, false).await;
    assert_eq!(r.created, 1, "{}", r.summary());
    assert_eq!(count(&pool, "correspondents").await, 1);
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT correspondent_id FROM documents WHERE id = $1")
            .bind(doc_by_ref(&pool, 3).await)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(found, Some(kept));
}
