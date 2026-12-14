//! Échéances (F-50) et rappels (F-51).
//!
//! Une échéance est la valeur d'un champ de type date marqué « échéance » sur un
//! document actif (vue `deadline_items`). Elle peut être traitée, ou reportée à une
//! nouvelle date ; l'action vaut pour la date du champ : si celle-ci change, c'est
//! une nouvelle échéance.
//!
//! Rappels : chaque compte actif ayant une adresse e-mail reçoit, au rythme qu'il a
//! choisi (quotidien, hebdomadaire ou jamais), un récapitulatif des échéances entrées
//! dans leur délai de rappel. Une échéance n'est rappelée qu'une fois par compte et
//! par date effective. Les échéances dépassées depuis plus de [`RECENT_DAYS`] jours ne
//! sont jamais rappelées (fonds importé : pas de rafale de rappels).

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::mail::{self, Mailer, Outgoing};
use crate::{Error, Result};

/// Échéance dépassée depuis plus de ce nombre de jours : plus de rappel.
pub const RECENT_DAYS: i64 = 7;
/// Échéances en retard affichées sur l'accueil : dépassées depuis au plus ces jours.
pub const OVERDUE_DAYS: i64 = 30;
/// Heure locale (TZ) d'envoi des récapitulatifs.
pub const DIGEST_HOUR: u32 = 7;

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Item {
    pub document_id: Uuid,
    pub title: String,
    pub field_id: Uuid,
    pub field_name: String,
    /// Date inscrite dans le champ.
    pub due_date: NaiveDate,
    /// Date retenue : la date du champ, ou celle du report.
    pub effective_date: NaiveDate,
    pub postponed_to: Option<NaiveDate>,
    pub done_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Délai de rappel (jours avant la date effective).
    pub remind_days: i32,
}

const COLUMNS: &str = "document_id, title, field_id, field_name, due_date, effective_date,
    postponed_to, done_at, remind_days";

/// Date du jour dans le fuseau de la configuration (variable TZ).
pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

fn days(n: i64) -> Days {
    Days::new(n.unsigned_abs())
}

#[derive(Debug, Serialize)]
pub struct Upcoming {
    /// En retard (non traitées, dépassées depuis au plus [`OVERDUE_DAYS`] jours).
    pub overdue: Vec<Item>,
    /// À venir dans la période demandée.
    pub upcoming: Vec<Item>,
    pub today: NaiveDate,
    pub days: i64,
}

/// Échéances non traitées en retard et à venir dans les `horizon` prochains jours.
pub async fn upcoming(pool: &PgPool, today: NaiveDate, horizon: i64) -> Result<Upcoming> {
    let horizon = horizon.clamp(1, 366);
    let overdue = sqlx::query_as::<_, Item>(&format!(
        "SELECT {COLUMNS} FROM deadline_items WHERE done_at IS NULL
           AND effective_date < $1 AND effective_date >= $2
         ORDER BY effective_date, lower(title) LIMIT 100"
    ))
    .bind(today)
    .bind(today - days(OVERDUE_DAYS))
    .fetch_all(pool)
    .await?;
    let upcoming = sqlx::query_as::<_, Item>(&format!(
        "SELECT {COLUMNS} FROM deadline_items WHERE done_at IS NULL
           AND effective_date >= $1 AND effective_date <= $2
         ORDER BY effective_date, lower(title) LIMIT 200"
    ))
    .bind(today)
    .bind(today + days(horizon))
    .fetch_all(pool)
    .await?;
    Ok(Upcoming {
        overdue,
        upcoming,
        today,
        days: horizon,
    })
}

/// Échéances d'un document (traitées comprises).
pub async fn for_document(pool: &PgPool, document: Uuid) -> Result<Vec<Item>> {
    Ok(sqlx::query_as::<_, Item>(&format!(
        "SELECT {COLUMNS} FROM deadline_items WHERE document_id = $1 ORDER BY lower(field_name)"
    ))
    .bind(document)
    .fetch_all(pool)
    .await?)
}

async fn item(pool: &PgPool, document: Uuid, field: Uuid) -> Result<Item> {
    sqlx::query_as::<_, Item>(&format!(
        "SELECT {COLUMNS} FROM deadline_items WHERE document_id = $1 AND field_id = $2"
    ))
    .bind(document)
    .bind(field)
    .fetch_optional(pool)
    .await?
    .ok_or(Error::NotFound)
}

/// Suite donnée à une échéance.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Traitée : plus de rappel, retirée des listes.
    Done,
    /// Reportée : rappel et listes à la nouvelle date.
    Postpone { to: NaiveDate },
    /// Annule l'action précédente.
    Reopen,
}

pub async fn act(
    pool: &PgPool,
    document: Uuid,
    field: Uuid,
    action: &Action,
    user: Uuid,
    today: NaiveDate,
) -> Result<Item> {
    let it = item(pool, document, field).await?;
    match action {
        Action::Done => {
            sqlx::query(
                "INSERT INTO deadline_actions (document_id, field_id, due_date, done_at, updated_by)
                 VALUES ($1, $2, $3, now(), $4)
                 ON CONFLICT (document_id, field_id) DO UPDATE SET due_date = $3, done_at = now(),
                     postponed_to = NULL, updated_by = $4, updated_at = now()",
            )
            .bind(document)
            .bind(field)
            .bind(it.due_date)
            .bind(user)
            .execute(pool)
            .await?;
        }
        Action::Postpone { to } => {
            if *to <= today || *to <= it.due_date {
                return Err(Error::Validation(
                    "la nouvelle date doit suivre l'échéance et la date du jour".into(),
                ));
            }
            if *to > today + days(3660) {
                return Err(Error::Validation("report : dix ans au plus".into()));
            }
            sqlx::query(
                "INSERT INTO deadline_actions (document_id, field_id, due_date, postponed_to, updated_by)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (document_id, field_id) DO UPDATE SET due_date = $3, done_at = NULL,
                     postponed_to = $4, updated_by = $5, updated_at = now()",
            )
            .bind(document)
            .bind(field)
            .bind(it.due_date)
            .bind(to)
            .bind(user)
            .execute(pool)
            .await?;
        }
        Action::Reopen => {
            sqlx::query("DELETE FROM deadline_actions WHERE document_id = $1 AND field_id = $2")
                .bind(document)
                .bind(field)
                .execute(pool)
                .await?;
        }
    }
    item(pool, document, field).await
}

// --- Récapitulatifs par e-mail --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Digest {
    Off,
    Daily,
    Weekly,
}

impl Digest {
    fn as_str(self) -> &'static str {
        match self {
            Digest::Off => "off",
            Digest::Daily => "daily",
            Digest::Weekly => "weekly",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "off" => Digest::Off,
            "daily" => Digest::Daily,
            _ => Digest::Weekly,
        }
    }
}

pub async fn digest(pool: &PgPool, user: Uuid) -> Result<Digest> {
    let s: String = sqlx::query_scalar("SELECT deadline_digest FROM users WHERE id = $1")
        .bind(user)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)?;
    Ok(Digest::parse(&s))
}

pub async fn set_digest(pool: &PgPool, user: Uuid, d: Digest) -> Result<()> {
    sqlx::query("UPDATE users SET deadline_digest = $2 WHERE id = $1")
        .bind(user)
        .bind(d.as_str())
        .execute(pool)
        .await?;
    Ok(())
}

/// Échéances à rappeler à `user` : entrées dans leur délai de rappel au plus tard
/// `today + lookahead` (jusqu'au prochain récapitulatif), non traitées, dépassées
/// depuis au plus [`RECENT_DAYS`] jours, et pas encore rappelées à ce compte.
pub async fn due_for(
    pool: &PgPool,
    user: Uuid,
    today: NaiveDate,
    lookahead: i64,
) -> Result<Vec<Item>> {
    Ok(sqlx::query_as::<_, Item>(&format!(
        "SELECT {COLUMNS} FROM deadline_items i WHERE done_at IS NULL
           AND effective_date - remind_days <= $2
           AND effective_date >= $3
           AND NOT EXISTS (SELECT 1 FROM deadline_reminders r WHERE r.user_id = $1
                           AND r.document_id = i.document_id AND r.field_id = i.field_id
                           AND r.effective_date = i.effective_date)
         ORDER BY effective_date, lower(title) LIMIT 200"
    ))
    .bind(user)
    .bind(today + days(lookahead))
    .bind(today - days(RECENT_DAYS))
    .fetch_all(pool)
    .await?)
}

/// Lundi de la semaine de `d`.
fn monday(d: NaiveDate) -> NaiveDate {
    d - days(i64::from(d.weekday().num_days_from_monday()))
}

/// Récapitulatif à envoyer maintenant ? Retourne la période couverte (jours d'avance).
fn due_now(kind: Digest, last: Option<NaiveDate>, now: NaiveDateTime) -> Option<i64> {
    let today = now.date();
    if now.time() < NaiveTime::from_hms_opt(DIGEST_HOUR, 0, 0)? {
        return None;
    }
    match kind {
        Digest::Off => None,
        Digest::Daily => last.is_none_or(|l| l < today).then_some(0),
        // Une fois par semaine, à partir du lundi ; couvre la semaine qui vient.
        Digest::Weekly => last.is_none_or(|l| l < monday(today)).then_some(6),
    }
}

fn describe(it: &Item, today: NaiveDate) -> String {
    let delta = (it.effective_date - today).num_days();
    let when = match delta {
        0 => "aujourd'hui".to_owned(),
        1 => "demain".to_owned(),
        d if d > 1 => format!("dans {d} jours"),
        -1 => "hier".to_owned(),
        d => format!("dépassée de {} jours", -d),
    };
    let postponed = if it.postponed_to.is_some() {
        format!(" (reportée, prévue le {})", it.due_date.format("%d.%m.%Y"))
    } else {
        String::new()
    };
    let title = it
        .title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "- {} ({when}) · {} · {title}{postponed}",
        it.effective_date.format("%d.%m.%Y"),
        it.field_name
    )
}

/// Envoie les récapitulatifs dus. Sans serveur SMTP, rien n'est fait (ni envoyé, ni
/// marqué). Retourne le nombre de messages envoyés.
pub async fn send_digests(
    pool: &PgPool,
    mailer: &Mailer,
    instance: &str,
    now: NaiveDateTime,
) -> Result<usize> {
    if !mailer.configured(pool).await? {
        return Ok(0);
    }
    // Un seul worker à la fois : sinon, deux récapitulatifs identiques.
    Ok(crate::lock::exclusive(
        pool,
        crate::lock::DEADLINES,
        all_digests(pool, mailer, instance, now),
    )
    .await?
    .unwrap_or(0))
}

async fn all_digests(
    pool: &PgPool,
    mailer: &Mailer,
    instance: &str,
    now: NaiveDateTime,
) -> Result<usize> {
    let users: Vec<(Uuid, String, String, Option<NaiveDate>)> = sqlx::query_as(
        "SELECT id, email, deadline_digest, deadline_digest_at FROM users
         WHERE NOT disabled AND deadline_digest <> 'off'
           AND email IS NOT NULL AND email <> '' ORDER BY username",
    )
    .fetch_all(pool)
    .await?;
    let mut sent = 0;
    for (user, email, kind, last) in users {
        // Une erreur de base sur un compte n'empêche pas les rappels des suivants.
        match digest_for(pool, mailer, instance, now, user, &email, &kind, last).await {
            Ok(true) => sent += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(erreur = %e, "récapitulatif des échéances non traité"),
        }
    }
    Ok(sent)
}

/// Récapitulatif d'un compte : `true` s'il a été envoyé.
#[allow(clippy::too_many_arguments)]
async fn digest_for(
    pool: &PgPool,
    mailer: &Mailer,
    instance: &str,
    now: NaiveDateTime,
    user: Uuid,
    email: &str,
    kind: &str,
    last: Option<NaiveDate>,
) -> Result<bool> {
    let today = now.date();
    let Some(lookahead) = due_now(Digest::parse(kind), last, now) else {
        return Ok(false);
    };
    let Ok(to) = mail::parse_address(email) else {
        tracing::warn!("adresse e-mail invalide : récapitulatif des échéances ignoré");
        return Ok(false);
    };
    let items = due_for(pool, user, today, lookahead).await?;
    let mut sent = false;
    if !items.is_empty() {
        let mut text = String::from("Échéances à suivre :\n\n");
        for it in &items {
            text.push_str(&describe(it, today));
            text.push('\n');
        }
        text.push_str(
            "\nChaque échéance n'est rappelée qu'une fois. Sur la fiche du document, \
             marquez-la « traitée » ou reportez-la.\nLa liste complète est sur l'accueil \
             de Gedeon ; le rythme de ces messages se règle dans Mon compte.\n",
        );
        text.push_str(&format!("\n-- \n{instance}\n"));
        let subject = format!(
            "[{}] {} échéance{} à suivre",
            instance
                .chars()
                .filter(|c| !c.is_control())
                .take(80)
                .collect::<String>(),
            items.len(),
            if items.len() > 1 { "s" } else { "" }
        );
        let result = mailer
            .send(
                pool,
                Outgoing {
                    to: vec![to],
                    reply_to: None,
                    subject,
                    text,
                    attachments: Vec::new(),
                },
            )
            .await;
        match result {
            Ok(()) => sent = true,
            // Adresse refusée par le serveur : pas de nouvel essai avant le prochain
            // récapitulatif (le jour est marqué comme traité, sans rappel enregistré).
            Err(e) if mail::is_permanent(&e) => {
                tracing::warn!(erreur = %e, "récapitulatif des échéances refusé par le serveur");
            }
            // Nouvel essai au passage suivant du worker.
            Err(e) => {
                tracing::warn!(erreur = %e, "récapitulatif des échéances non envoyé");
                return Ok(false);
            }
        }
    }
    // Rappels et date du récapitulatif ensemble : tout ou rien.
    let mut tx = pool.begin().await?;
    if sent {
        for it in &items {
            sqlx::query(
                "INSERT INTO deadline_reminders (user_id, document_id, field_id, effective_date)
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(user)
            .bind(it.document_id)
            .bind(it.field_id)
            .bind(it.effective_date)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("UPDATE users SET deadline_digest_at = $2 WHERE id = $1")
        .bind(user)
        .bind(today)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn rythme_des_recapitulatifs() {
        // 2026-12-14 est un lundi.
        assert_eq!(due_now(Digest::Daily, None, at("2026-12-14 06:59")), None);
        assert_eq!(
            due_now(Digest::Daily, None, at("2026-12-14 07:00")),
            Some(0)
        );
        assert_eq!(
            due_now(Digest::Daily, Some(d("2026-12-14")), at("2026-12-14 20:00")),
            None
        );
        assert_eq!(
            due_now(Digest::Daily, Some(d("2026-12-13")), at("2026-12-14 08:00")),
            Some(0)
        );
        assert_eq!(
            due_now(Digest::Weekly, None, at("2026-12-16 08:00")),
            Some(6)
        );
        assert_eq!(
            due_now(
                Digest::Weekly,
                Some(d("2026-12-14")),
                at("2026-12-20 08:00")
            ),
            None
        );
        assert_eq!(
            due_now(
                Digest::Weekly,
                Some(d("2026-12-14")),
                at("2026-12-21 07:30")
            ),
            Some(6)
        );
        // Worker arrêté le lundi : le récapitulatif part dès son retour.
        assert_eq!(
            due_now(
                Digest::Weekly,
                Some(d("2026-12-07")),
                at("2026-12-17 09:00")
            ),
            Some(6)
        );
        assert_eq!(due_now(Digest::Off, None, at("2026-12-14 08:00")), None);
        assert_eq!(monday(d("2026-12-20")), d("2026-12-14"));
    }

    #[test]
    fn libelles() {
        let it = Item {
            document_id: Uuid::nil(),
            title: "Contrat\r\nassurance".into(),
            field_id: Uuid::nil(),
            field_name: "Résiliation".into(),
            due_date: d("2026-12-20"),
            effective_date: d("2026-12-24"),
            postponed_to: Some(d("2026-12-24")),
            done_at: None,
            remind_days: 7,
        };
        let s = describe(&it, d("2026-12-14"));
        assert_eq!(
            s,
            "- 24.12.2026 (dans 10 jours) · Résiliation · Contrat assurance (reportée, prévue le 20.12.2026)"
        );
        assert!(describe(&it, d("2026-12-27")).contains("dépassée de 3 jours"));
    }
}
