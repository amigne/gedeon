//! Alertes aux administrateurs par e-mail : échec de sauvegarde, sauvegarde sans
//! réussite depuis plus de deux jours, source en défaut.
//!
//! Chaque incident est suivi en base (`alerts`) : un seul message à l'ouverture,
//! un seul à la résolution, quel que soit le nombre de vérifications entre les deux.
//! Les destinataires sont les administrateurs actifs ayant une adresse e-mail.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::mail::{self, Mailer, Outgoing};
use crate::{Error, Result};

/// Sauvegarde sans réussite depuis plus de ce délai : alerte.
const BACKUP_STALE: chrono::Duration = chrono::Duration::hours(48);
/// Source en échec depuis plus de ce délai (sans relève réussie), ou élément en échec
/// depuis plus de ce délai : alerte.
const SOURCE_FAILING: chrono::Duration = chrono::Duration::hours(1);

/// Incident en cours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incident {
    /// Identifiant stable de l'incident (ex. `backup:failed`, `source:<uuid>`).
    pub key: String,
    pub subject: String,
    pub detail: String,
}

/// Incidents constatés maintenant. `backup_enabled` : sauvegarde planifiée et
/// clé publique configurée.
pub async fn current(pool: &PgPool, backup_enabled: bool) -> Result<Vec<Incident>> {
    let mut out = Vec::new();
    if backup_enabled {
        let st = crate::backup::state(pool).await?;
        if let Some(err) = &st.last_error {
            out.push(Incident {
                key: "backup:failed".into(),
                subject: "Échec de la sauvegarde".into(),
                detail: format!(
                    "La dernière sauvegarde a échoué{}.\n\nErreur : {}",
                    st.last_run_at
                        .map(|t| format!(" ({})", t.format("%Y-%m-%d %H:%M UTC")))
                        .unwrap_or_default(),
                    clip(err)
                ),
            });
        }
        // Jamais réussie : le délai court depuis la première tentative (issue #171).
        let since = st.last_ok_at.or(st.first_run_at);
        if since.is_some_and(|t| Utc::now() - t > BACKUP_STALE) {
            let day = |t: DateTime<Utc>| t.format("%Y-%m-%d %H:%M UTC").to_string();
            out.push(Incident {
                key: "backup:stale".into(),
                subject: "Aucune sauvegarde réussie depuis plus de deux jours".into(),
                detail: match st.last_ok_at {
                    Some(ok) => format!("Dernière sauvegarde réussie : {}.", day(ok)),
                    None => format!(
                        "Aucune sauvegarde n'a encore réussi (première tentative : {}).",
                        st.first_run_at.map(day).unwrap_or_default()
                    ),
                },
            });
        }
    }
    let failing: Vec<(Uuid, String, String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT id, name, last_error, last_ok_at FROM sources
         WHERE enabled AND last_error IS NOT NULL
           AND coalesce(last_ok_at, created_at) < now() - $1::interval
         ORDER BY lower(name)",
    )
    .bind(SOURCE_FAILING)
    .fetch_all(pool)
    .await?;
    for (id, name, err, ok) in failing {
        out.push(Incident {
            key: format!("source:{id}"),
            subject: format!("Source « {} » en défaut", clip_line(&name)),
            detail: format!(
                "La source « {} » ne parvient plus à relever ses documents.\n\
                 Dernière relève réussie : {}.\n\nErreur : {}",
                clip_line(&name),
                ok.map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
                    .unwrap_or_else(|| "aucune".into()),
                clip(&err)
            ),
        });
    }
    // Fichier ou message en échec répété, alors que la source répond : incident à part, pour
    // qu'une vraie panne ensuite soit signalée (issue #204).
    let items: Vec<(Uuid, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, name, item_error, item_error_since FROM sources
         WHERE enabled AND item_error IS NOT NULL AND item_error_since < now() - $1::interval
         ORDER BY lower(name)",
    )
    .bind(SOURCE_FAILING)
    .fetch_all(pool)
    .await?;
    for (id, name, err, since) in items {
        out.push(Incident {
            key: format!("source-items:{id}"),
            subject: format!("Source « {} » : élément non importé", clip_line(&name)),
            detail: format!(
                "La source « {} » est relevée, mais au moins un fichier ou un message ne \
                 peut pas être importé ou retiré, depuis le {}.\n\nErreur : {}",
                clip_line(&name),
                since.format("%Y-%m-%d %H:%M UTC"),
                clip(&err)
            ),
        });
    }
    // Auto-confirmation suspendue par le garde-fou de l'échantillon (F-64, issue #95).
    let suspended: Option<(DateTime<Utc>, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT suspended_at, suspended_reason FROM classification_settings
         WHERE suspended_at IS NOT NULL",
    )
    .fetch_optional(pool)
    .await?;
    if let Some((at, reason)) = suspended {
        let cause = reason
            .as_ref()
            .and_then(|r| {
                let field = match r["field"].as_str()? {
                    "category" => "la catégorie",
                    "correspondent" => "le correspondant",
                    "date" => "la date",
                    other => other,
                };
                Some(format!(
                    "{} erreurs sur {} contrôles pour {field} (seuil : {} %)",
                    r["errors"].as_i64()?,
                    r["checks"].as_i64()?,
                    r["threshold"].as_i64()?
                ))
            })
            .unwrap_or_else(|| "trop d'erreurs parmi les derniers contrôles".into());
        out.push(Incident {
            key: format!("classification:suspended:{}", at.timestamp()),
            subject: "Auto-confirmation suspendue".into(),
            detail: format!(
                "L'auto-confirmation est suspendue depuis le {} : {cause}. Les documents \
                 auto-confirmés attendent une validation humaine ; ceux à contrôler restent \
                 à contrôler.\nUn administrateur peut la reprendre dans Paramètres, \
                 Classement automatique, après examen des mesures.",
                at.format("%Y-%m-%d %H:%M UTC")
            ),
        });
    }
    // Plafond de dépense de l'IA atteint pour le mois en cours.
    let ai_cap: Option<i32> = sqlx::query_scalar(
        "SELECT s.monthly_budget_cents FROM ai_usage u, ai_settings s
         WHERE u.month = $1 AND u.capped_at IS NOT NULL AND s.enabled",
    )
    .bind(crate::ai::current_month())
    .fetch_optional(pool)
    .await?;
    if let Some(cents) = ai_cap {
        out.push(Incident {
            key: format!("ai:budget:{}", crate::ai::current_month()),
            subject: "Plafond de dépense de l'IA atteint".into(),
            detail: format!(
                "Le plafond mensuel de l'IA ({:.2} $) est atteint : plus aucun appel \
                 (propositions, relectures, reprise du fonds) jusqu'au 1er du mois \
                 prochain.\nUn administrateur peut relever le plafond dans Paramètres, \
                 Classification par l'IA.",
                f64::from(cents) / 100.0
            ),
        });
    }
    Ok(out)
}

fn clip(s: &str) -> String {
    s.chars().take(500).collect()
}

/// Texte sur une ligne (objet d'e-mail) : caractères de contrôle remplacés.
fn clip_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(80)
        .collect()
}

/// Adresses des administrateurs actifs (les adresses invalides sont ignorées).
async fn recipients(pool: &PgPool) -> Result<Vec<lettre::Address>> {
    let emails: Vec<String> = sqlx::query_scalar(
        "SELECT email FROM users WHERE role = 'admin' AND NOT disabled
           AND email IS NOT NULL AND email <> '' ORDER BY username",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for e in emails {
        match mail::parse_address(&e) {
            Ok(a) => out.push(a),
            Err(_) => tracing::warn!("adresse e-mail d'administrateur invalide ignorée"),
        }
    }
    Ok(out)
}

/// Résultat d'une vérification (pour les journaux et les tests).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub opened: usize,
    pub resolved: usize,
}

/// Compare les incidents en cours à ceux déjà signalés et envoie les alertes
/// d'ouverture et de résolution. Sans serveur SMTP ou sans administrateur joignable,
/// rien n'est fait (les incidents seront signalés une fois l'envoi possible).
pub async fn check(
    pool: &PgPool,
    mailer: &Mailer,
    instance: &str,
    backup_enabled: bool,
) -> Result<Checked> {
    let done = Checked::default();
    if !mailer.configured(pool).await? {
        return Ok(done);
    }
    let to = recipients(pool).await?;
    if to.is_empty() {
        return Ok(done);
    }
    // Un seul worker à la fois : sinon, alertes en double.
    Ok(crate::lock::exclusive(
        pool,
        crate::lock::ALERTS,
        notify(pool, mailer, instance, backup_enabled, &to),
    )
    .await?
    .unwrap_or_default())
}

async fn notify(
    pool: &PgPool,
    mailer: &Mailer,
    instance: &str,
    backup_enabled: bool,
    to: &[lettre::Address],
) -> Result<Checked> {
    let mut done = Checked::default();
    let incidents = current(pool, backup_enabled).await?;
    let known: HashMap<String, (String, Option<DateTime<Utc>>)> =
        sqlx::query_as::<_, (String, String, Option<DateTime<Utc>>)>(
            "SELECT key, subject, notified_at FROM alerts",
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(k, s, n)| (k, (s, n)))
        .collect();

    for inc in &incidents {
        match known.get(&inc.key) {
            // Déjà signalé : rien de plus jusqu'à la résolution.
            Some((_, Some(_))) => continue,
            // Signalement précédent en échec : nouvel essai.
            Some((_, None)) => {}
            None => {
                sqlx::query(
                    "INSERT INTO alerts (key, subject) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                )
                .bind(&inc.key)
                .bind(&inc.subject)
                .execute(pool)
                .await?;
            }
        }
        let text = format!(
            "{}\n\nCe message n'est envoyé qu'une fois pour cet incident ; un autre suivra \
             à sa résolution.\nDétails : Gedeon, Paramètres.\n\n-- \n{instance}\n",
            inc.detail
        );
        match send(pool, mailer, to, instance, &inc.subject, text).await {
            Ok(()) => {
                sqlx::query("UPDATE alerts SET notified_at = now() WHERE key = $1")
                    .bind(&inc.key)
                    .execute(pool)
                    .await?;
                done.opened += 1;
                tracing::info!(incident = %inc.key, "alerte envoyée aux administrateurs");
            }
            // Nouvel essai à la prochaine vérification.
            Err(e) => tracing::warn!(incident = %inc.key, erreur = %e, "alerte non envoyée"),
        }
    }

    for (key, (subject, notified)) in &known {
        if incidents.iter().any(|i| &i.key == key) {
            continue;
        }
        if notified.is_some() {
            let text = format!(
                "Incident résolu : {subject}.\n\nAucune action n'est nécessaire.\n\n-- \n{instance}\n"
            );
            let title = format!("Résolu : {subject}");
            match send(pool, mailer, to, instance, &title, text).await {
                Ok(()) => done.resolved += 1,
                Err(e) => {
                    // Un seul essai : l'incident est clos de toute façon.
                    tracing::warn!(incident = %key, erreur = %e, "avis de résolution non envoyé");
                }
            }
        }
        sqlx::query("DELETE FROM alerts WHERE key = $1")
            .bind(key)
            .execute(pool)
            .await?;
    }
    Ok(done)
}

async fn send(
    pool: &PgPool,
    mailer: &Mailer,
    to: &[lettre::Address],
    instance: &str,
    subject: &str,
    text: String,
) -> Result<()> {
    let subject = format!("[{}] {subject}", clip_line(instance));
    let subject: String = subject.chars().take(mail::MAX_SUBJECT).collect();
    // Par groupes de MAX_RECIPIENTS administrateurs (limite d'un message).
    for group in to.chunks(mail::MAX_RECIPIENTS) {
        mailer
            .send(
                pool,
                Outgoing {
                    to: group.to_vec(),
                    reply_to: None,
                    subject: subject.clone(),
                    text: text.clone(),
                    attachments: Vec::new(),
                },
            )
            .await
            .map_err(|e| match e {
                Error::Validation(m) => Error::Mail(m),
                other => other,
            })?;
    }
    Ok(())
}
