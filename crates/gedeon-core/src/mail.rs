//! Envoi d'e-mails (SMTP) : réglages, validation des adresses et envoi.
//!
//! Les réglages sont saisis par un administrateur et stockés en base ; le mot de
//! passe est chiffré avec la clé maîtresse et n'est jamais renvoyé par l'API ni
//! écrit dans les journaux. La connexion est toujours chiffrée : TLS implicite
//! (port 465) ou STARTTLS obligatoire (port 587), jamais en clair.

use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, Utc};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::crypto::{Redacted, SecretBox, Slot};
use crate::{Error, Result};

/// Destinataires au plus par envoi.
pub const MAX_RECIPIENTS: usize = 10;
/// Longueur maximale de l'objet, en caractères.
pub const MAX_SUBJECT: usize = 200;
/// Longueur maximale du message, en caractères.
pub const MAX_TEXT: usize = 10_000;
/// Délai maximal d'un envoi complet (connexion, authentification, transfert).
const SEND_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    /// TLS dès la connexion (port 465).
    #[default]
    Implicit,
    /// Connexion en clair puis STARTTLS, obligatoire : l'envoi échoue si le
    /// serveur ne le propose pas.
    Starttls,
}

impl TlsMode {
    fn as_str(self) -> &'static str {
        match self {
            TlsMode::Implicit => "implicit",
            TlsMode::Starttls => "starttls",
        }
    }

    fn parse(s: &str) -> Result<Self> {
        match s {
            "implicit" => Ok(TlsMode::Implicit),
            "starttls" => Ok(TlsMode::Starttls),
            _ => Err(Error::Validation(
                "mode TLS : « implicit » ou « starttls »".into(),
            )),
        }
    }
}

#[derive(FromRow)]
struct Row {
    host: String,
    port: i32,
    tls: String,
    from_address: String,
    from_name: String,
    username: String,
    secret: Option<Vec<u8>>,
    max_total_mb: i32,
    updated_at: Option<DateTime<Utc>>,
}

impl Row {
    fn configured(&self) -> bool {
        !self.host.is_empty() && !self.from_address.is_empty()
    }
}

/// Réglages tels que présentés aux administrateurs (sans le mot de passe).
#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    /// Serveur et expéditeur renseignés : l'envoi est possible.
    pub configured: bool,
    pub host: String,
    pub port: u16,
    pub tls: TlsMode,
    pub from_address: String,
    pub from_name: String,
    pub username: String,
    pub has_password: bool,
    pub max_total_mb: u32,
    pub updated_at: Option<DateTime<Utc>>,
}

impl From<&Row> for Settings {
    fn from(r: &Row) -> Self {
        Self {
            configured: r.configured(),
            host: r.host.clone(),
            port: u16::try_from(r.port).unwrap_or(465),
            tls: TlsMode::parse(&r.tls).unwrap_or_default(),
            from_address: r.from_address.clone(),
            from_name: r.from_name.clone(),
            username: r.username.clone(),
            has_password: r.secret.is_some(),
            max_total_mb: u32::try_from(r.max_total_mb).unwrap_or(15),
            updated_at: r.updated_at,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsInput {
    pub host: String,
    pub port: u16,
    pub tls: TlsMode,
    pub from_address: String,
    #[serde(default)]
    pub from_name: String,
    /// Identifiant vide : pas d'authentification.
    #[serde(default)]
    pub username: String,
    /// Absent : inchangé.
    #[serde(default)]
    pub password: Option<String>,
    pub max_total_mb: u32,
}

// Écrit à la main : le mot de passe n'apparaît jamais dans une trace.
impl std::fmt::Debug for SettingsInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsInput")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("from_address", &self.from_address)
            .field("from_name", &self.from_name)
            .field("username", &self.username)
            .field("password", &Redacted(&self.password))
            .field("max_total_mb", &self.max_total_mb)
            .finish()
    }
}

async fn row(pool: &PgPool) -> Result<Row> {
    Ok(sqlx::query_as::<_, Row>(
        "SELECT host, port, tls, from_address, from_name, username, secret, max_total_mb,
                updated_at FROM smtp_settings",
    )
    .fetch_one(pool)
    .await?)
}

pub async fn settings(pool: &PgPool) -> Result<Settings> {
    Ok(Settings::from(&row(pool).await?))
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !host.starts_with(['-', '.'])
}

/// Texte d'une ligne d'en-tête : aucun caractère de contrôle (CR, LF, tabulation…),
/// ce qui interdit toute injection d'en-tête.
fn header_text(value: &str, what: &str, max: usize) -> Result<String> {
    let v = value.trim();
    if v.chars().any(char::is_control) {
        return Err(Error::Validation(format!(
            "{what} : retours à la ligne et caractères de contrôle interdits"
        )));
    }
    if v.chars().count() > max {
        return Err(Error::Validation(format!(
            "{what} : {max} caractères au plus"
        )));
    }
    Ok(v.to_owned())
}

/// Objet d'un envoi : obligatoire, sur une ligne, [`MAX_SUBJECT`] caractères au plus.
pub fn check_subject(value: &str) -> Result<String> {
    let v = header_text(value, "objet", MAX_SUBJECT)?;
    if v.is_empty() {
        return Err(Error::Validation("indiquez un objet".into()));
    }
    Ok(v)
}

/// Message d'un envoi : [`MAX_TEXT`] caractères au plus.
pub fn check_text(value: &str) -> Result<()> {
    if value.chars().count() > MAX_TEXT {
        return Err(Error::Validation(format!(
            "message : {MAX_TEXT} caractères au plus"
        )));
    }
    Ok(())
}

/// Adresse e-mail simple (`nom@domaine.tld`), sans nom affiché ni caractère de contrôle.
pub fn parse_address(raw: &str) -> Result<Address> {
    let a = raw.trim();
    let bad = || Error::Validation(format!("adresse e-mail invalide : « {} »", shorten(a)));
    if a.is_empty()
        || a.len() > 254
        || a.chars()
            .any(|c| c.is_control() || c.is_whitespace() || "<>,;\"".contains(c))
    {
        return Err(bad());
    }
    let addr = Address::from_str(a).map_err(|_| bad())?;
    let domain = addr.domain();
    if !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') {
        return Err(bad());
    }
    Ok(addr)
}

fn shorten(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).take(60).collect();
    s
}

/// Destinataires : de 1 à [`MAX_RECIPIENTS`] adresses, doublons retirés.
pub fn parse_recipients(raw: &[String]) -> Result<Vec<Address>> {
    let mut out: Vec<Address> = Vec::new();
    for r in raw {
        // Saisie libre : plusieurs adresses séparées par des virgules ou des points-virgules.
        for part in r.split([',', ';']) {
            if part.trim().is_empty() {
                continue;
            }
            let a = parse_address(part)?;
            if !out
                .iter()
                .any(|o| AsRef::<str>::as_ref(o).eq_ignore_ascii_case(a.as_ref()))
            {
                if out.len() == MAX_RECIPIENTS {
                    return Err(Error::Validation(format!(
                        "{MAX_RECIPIENTS} destinataires au plus"
                    )));
                }
                out.push(a);
            }
        }
    }
    if out.is_empty() {
        return Err(Error::Validation(
            "indiquez au moins un destinataire".into(),
        ));
    }
    Ok(out)
}

pub async fn save(pool: &PgPool, secrets: &SecretBox, input: &SettingsInput) -> Result<Settings> {
    let current = row(pool).await?;
    let host = input.host.trim().to_ascii_lowercase();
    if !valid_host(&host) {
        return Err(Error::Validation("serveur SMTP invalide".into()));
    }
    if input.port == 0 {
        return Err(Error::Validation("port invalide".into()));
    }
    let from_address = parse_address(&input.from_address)?.to_string();
    let from_name = header_text(&input.from_name, "nom de l'expéditeur", 100)?;
    let username = header_text(&input.username, "identifiant", 200)?;
    if !(1..=50).contains(&input.max_total_mb) {
        return Err(Error::Validation(
            "taille maximale d'un envoi : de 1 à 50 Mo".into(),
        ));
    }
    let secret = if username.is_empty() {
        None
    } else {
        match input.password.as_deref() {
            Some(p) => {
                if p.is_empty() || p.len() > 1000 {
                    return Err(Error::Validation("mot de passe SMTP invalide".into()));
                }
                Some(secrets.seal(p.as_bytes(), Slot::SmtpPassword)?)
            }
            // Le mot de passe enregistré ne suit pas un changement de serveur ou
            // d'identifiant : sinon, il partirait vers un serveur qu'il ne vise pas.
            None if current.host == host
                && current.port == i32::from(input.port)
                && current.username == username =>
            {
                current.secret.clone()
            }
            None => None,
        }
    };
    if !username.is_empty() && secret.is_none() {
        return Err(Error::Validation(if current.secret.is_some() {
            "serveur ou identifiant modifié : ressaisissez le mot de passe SMTP".into()
        } else {
            "mot de passe SMTP requis avec un identifiant".into()
        }));
    }
    sqlx::query(
        "UPDATE smtp_settings SET host = $1, port = $2, tls = $3, from_address = $4,
         from_name = $5, username = $6, secret = $7, max_total_mb = $8, updated_at = now()",
    )
    .bind(&host)
    .bind(i32::from(input.port))
    .bind(input.tls.as_str())
    .bind(&from_address)
    .bind(&from_name)
    .bind(&username)
    .bind(secret)
    .bind(i32::try_from(input.max_total_mb).unwrap_or(15))
    .execute(pool)
    .await?;
    settings(pool).await
}

// --- Envoi ---------------------------------------------------------------------------

/// Pièce jointe d'un message.
pub struct OutAttachment {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

/// Message à envoyer. L'objet et les noms de fichiers sont contrôlés à l'envoi.
pub struct Outgoing {
    pub to: Vec<Address>,
    pub reply_to: Option<Address>,
    pub subject: String,
    pub text: String,
    pub attachments: Vec<OutAttachment>,
}

/// Expéditeur des messages : lit les réglages en base à chaque envoi (une
/// modification s'applique aussitôt, sans redémarrage).
#[derive(Clone)]
pub struct Mailer {
    secrets: SecretBox,
    /// Autorité de certification supplémentaire (PEM), pour un serveur à certificat interne.
    ca_file: Option<PathBuf>,
}

impl Mailer {
    pub fn new(secrets: SecretBox, ca_file: Option<PathBuf>) -> Self {
        Self { secrets, ca_file }
    }

    /// Envoi possible (serveur et expéditeur renseignés).
    pub async fn configured(&self, pool: &PgPool) -> Result<bool> {
        Ok(row(pool).await?.configured())
    }

    /// Taille totale maximale des pièces jointes, en octets.
    pub async fn max_total_bytes(&self, pool: &PgPool) -> Result<u64> {
        let mb = u64::try_from(row(pool).await?.max_total_mb).unwrap_or(15);
        Ok(mb * 1024 * 1024)
    }

    pub async fn send(&self, pool: &PgPool, out: Outgoing) -> Result<()> {
        let r = row(pool).await?;
        if !r.configured() {
            return Err(Error::Validation(
                "l'envoi d'e-mails n'est pas configuré (Paramètres, rubrique E-mail)".into(),
            ));
        }
        let message = build_message(&r, out)?;
        let transport = self.transport(&r).await?;
        tokio::time::timeout(SEND_TIMEOUT, transport.send(message))
            .await
            .map_err(|_| Error::Mail("délai dépassé".into()))?
            .map_err(smtp_error)?;
        Ok(())
    }

    async fn transport(&self, r: &Row) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
        let mut params = TlsParameters::builder(r.host.clone());
        if let Some(ca) = &self.ca_file {
            let pem = tokio::fs::read(ca).await?;
            let cert = Certificate::from_pem(&pem)
                .map_err(|e| Error::Mail(format!("smtp.ca_file illisible : {e}")))?;
            params = params.add_root_certificate(cert);
        }
        let params = params
            .build_rustls()
            .map_err(|e| Error::Mail(format!("TLS : {e}")))?;
        let tls = match TlsMode::parse(&r.tls)? {
            TlsMode::Implicit => Tls::Wrapper(params),
            TlsMode::Starttls => Tls::Required(params),
        };
        let domain = r
            .from_address
            .rsplit_once('@')
            .map(|(_, d)| d.to_owned())
            .unwrap_or_else(|| "localhost".into());
        let mut b = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&r.host)
            .port(u16::try_from(r.port).unwrap_or(465))
            .tls(tls)
            .timeout(Some(Duration::from_secs(30)))
            .hello_name(ClientId::Domain(domain));
        if !r.username.is_empty() {
            let secret = r
                .secret
                .as_deref()
                .ok_or_else(|| Error::Mail("mot de passe SMTP manquant".into()))?;
            let password = String::from_utf8(self.secrets.open(secret, Slot::SmtpPassword)?)
                .map_err(|_| Error::Mail("mot de passe SMTP illisible".into()))?;
            b = b.credentials(Credentials::new(r.username.clone(), password));
        }
        Ok(b.build())
    }
}

const PERMANENT: &str = "refus définitif du serveur";

/// Refus définitif du serveur SMTP (code 5xx) : renvoyer le même message échouerait
/// de nouveau.
pub fn is_permanent(e: &Error) -> bool {
    matches!(e, Error::Mail(m) if m.starts_with(PERMANENT))
}

fn smtp_error(e: lettre::transport::smtp::Error) -> Error {
    // Les erreurs de lettre ne contiennent ni identifiant ni mot de passe.
    let detail = if e.is_permanent() {
        format!("{PERMANENT} ({e})")
    } else if e.is_transient() {
        format!("refus du serveur ({e})")
    } else if e.is_timeout() {
        "délai dépassé".into()
    } else if e.is_tls() {
        format!("TLS : {e}")
    } else {
        e.to_string()
    };
    Error::Mail(detail.chars().take(500).collect())
}

/// Nom de pièce jointe sûr : sans caractère de contrôle ni séparateur de chemin.
pub fn attachment_name(name: &str) -> String {
    crate::archive::safe_component(name, "piece-jointe")
}

fn build_message(r: &Row, out: Outgoing) -> Result<Message> {
    let subject = check_subject(&out.subject)?;
    check_text(&out.text)?;
    if out.to.is_empty() || out.to.len() > MAX_RECIPIENTS {
        return Err(Error::Validation(format!(
            "de 1 à {MAX_RECIPIENTS} destinataires"
        )));
    }
    let from_addr = parse_address(&r.from_address)?;
    let from_name = header_text(&r.from_name, "nom de l'expéditeur", 100)?;
    let from = Mailbox::new((!from_name.is_empty()).then_some(from_name), from_addr);
    let domain = from.email.domain().to_owned();
    let mut b = Message::builder()
        .from(from)
        .subject(subject)
        .date_now()
        .message_id(Some(format!("<{}@{domain}>", Uuid::now_v7())))
        .user_agent(format!("Gedeon {}", env!("CARGO_PKG_VERSION")));
    for to in out.to {
        b = b.to(Mailbox::new(None, to));
    }
    if let Some(rt) = out.reply_to {
        b = b.reply_to(Mailbox::new(None, rt));
    }
    // Fins de ligne normalisées (le transport SMTP exige CRLF).
    let text = out.text.replace("\r\n", "\n").replace('\r', "\n");
    let built = if out.attachments.is_empty() {
        b.header(ContentType::TEXT_PLAIN).body(text)
    } else {
        let mut mp = MultiPart::mixed().singlepart(SinglePart::plain(text));
        for a in out.attachments {
            let ctype = ContentType::parse(&a.mime)
                .unwrap_or_else(|_| ContentType::parse("application/octet-stream").unwrap());
            mp = mp.singlepart(Attachment::new(attachment_name(&a.name)).body(a.data, ctype));
        }
        b.multipart(mp)
    };
    built.map_err(|e| Error::Validation(format!("message invalide : {e}")))
}

/// Envois récents d'un compte (succès et échecs), pour la limitation de débit.
pub async fn recent_sends(pool: &PgPool, user_id: Uuid, within: chrono::Duration) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE user_id = $1
           AND action IN ('documents.email', 'documents.email_failed')
           AND at > now() - $2::interval",
    )
    .bind(user_id)
    .bind(within)
    .fetch_one(pool)
    .await?)
}

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresses() {
        assert!(parse_address("alice@example.org").is_ok());
        assert!(parse_address(" Alice.Morel+ged@example.co.uk ").is_ok());
        for bad in [
            "",
            "alice",
            "alice@localhost",
            "alice@example.org\r\nBcc: x@evil.org",
            "Alice <alice@example.org>",
            "a@b@example.org",
            "alice@exa mple.org",
            "alice@example.org,bob@example.org",
        ] {
            assert!(parse_address(bad).is_err(), "{bad:?}");
        }
        let r = parse_recipients(&["a@example.org, b@example.org; A@example.org".into()]).unwrap();
        assert_eq!(r.len(), 2);
        assert!(parse_recipients(&[]).is_err());
        let many: Vec<String> = (0..11).map(|i| format!("u{i}@example.org")).collect();
        assert!(parse_recipients(&many).is_err());
        let ten: Vec<String> = (0..MAX_RECIPIENTS)
            .map(|i| format!("a{i}@example.org"))
            .collect();
        assert_eq!(parse_recipients(&ten).unwrap().len(), MAX_RECIPIENTS);
        let twice = [ten.clone(), ten].concat();
        assert_eq!(parse_recipients(&twice).unwrap().len(), MAX_RECIPIENTS);
    }

    #[test]
    fn en_tetes_sans_injection() {
        assert!(header_text("Facture\r\nBcc: x@evil.org", "objet", 200).is_err());
        assert!(header_text("Facture\nX", "objet", 200).is_err());
        assert!(header_text("Facture\tX", "objet", 200).is_err());
        assert_eq!(
            header_text("  Facture électricité ", "objet", 200).unwrap(),
            "Facture électricité"
        );
        assert!(header_text(&"é".repeat(201), "objet", 200).is_err());
        assert_eq!(
            attachment_name("a\r\nContent-Type: text/html\r\n.pdf"),
            "a__Content-Type_ text_html__.pdf"
        );
    }

    fn sample_row() -> Row {
        Row {
            host: "smtp.example.org".into(),
            port: 465,
            tls: "implicit".into(),
            from_address: "ged@example.org".into(),
            from_name: "Gedeon".into(),
            username: String::new(),
            secret: None,
            max_total_mb: 15,
            updated_at: None,
        }
    }

    #[test]
    fn message_construit() {
        let out = Outgoing {
            to: vec![parse_address("alice@example.org").unwrap()],
            reply_to: None,
            subject: "Facture électricité".into(),
            text: "Bonjour\nVoici.".into(),
            attachments: vec![OutAttachment {
                name: "facture\r\nX-Injecte: oui.pdf".into(),
                mime: "application/pdf".into(),
                data: b"%PDF-1.4".to_vec(),
            }],
        };
        let m = build_message(&sample_row(), out).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("From: Gedeon <ged@example.org>"));
        assert!(raw.contains("To: alice@example.org"));
        assert!(!raw.contains("\r\nX-Injecte"), "{raw}");
        let bad = Outgoing {
            to: vec![parse_address("alice@example.org").unwrap()],
            reply_to: None,
            subject: "Objet\r\nBcc: x@evil.org".into(),
            text: String::new(),
            attachments: vec![],
        };
        assert!(build_message(&sample_row(), bad).is_err());
    }
}
