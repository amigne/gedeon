//! Faux serveurs SMTP et IMAP pour les tests : écoute sur 127.0.0.1 (port choisi par le
//! système), avec un certificat généré à la volée, et conserve les messages reçus.
//! Aucun accès au réseau.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::Engine;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// TLS dès la connexion.
    Implicit,
    /// STARTTLS proposé puis exigé.
    Starttls,
    /// Serveur en clair, sans STARTTLS : tout client doit refuser d'envoyer.
    PlainOnly,
}

/// Message reçu par le faux serveur.
#[derive(Debug, Clone, Default)]
pub struct Received {
    pub from: String,
    pub to: Vec<String>,
    pub data: String,
    /// Identifiant et mot de passe reçus (AUTH PLAIN).
    pub auth: Option<(String, String)>,
}

impl Received {
    fn parsed(&self) -> Option<mail_parser::Message<'_>> {
        mail_parser::MessageParser::default().parse(self.data.as_bytes())
    }

    /// Objet décodé.
    pub fn subject(&self) -> String {
        self.parsed()
            .and_then(|m| m.subject().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Texte du message décodé.
    pub fn text(&self) -> String {
        self.parsed()
            .and_then(|m| m.body_text(0).map(|t| t.into_owned()))
            .unwrap_or_default()
    }

    /// Noms des pièces jointes décodés.
    pub fn attachment_names(&self) -> Vec<String> {
        use mail_parser::MimeHeaders;
        self.parsed()
            .map(|m| {
                m.attachments()
                    .filter_map(|a| a.attachment_name().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Certificat généré à la volée : dossier qui le contient, fichier PEM et accepteur TLS.
fn tls() -> (tempfile::TempDir, PathBuf, TlsAcceptor) {
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()])
        .expect("certificat de test");
    let dir = tempfile::tempdir().expect("dossier temporaire");
    let ca_file = dir.path().join("ca.pem");
    std::fs::write(&ca_file, cert.cert.pem()).expect("écriture du certificat");
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()));
    let chain = vec![CertificateDer::from(cert.cert.der().to_vec())];
    // ring : même fournisseur que le client (voir sources.rs).
    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions TLS")
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .expect("configuration TLS");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    (dir, ca_file, acceptor)
}

pub struct FakeSmtp {
    pub port: u16,
    /// Certificat de l'autorité (PEM) à déclarer comme `ca_file` du client.
    pub ca_file: PathBuf,
    pub received: Arc<Mutex<Vec<Received>>>,
    /// Commandes reçues en clair après l'accueil (doit rester vide en STARTTLS).
    pub plaintext_commands: Arc<Mutex<Vec<String>>>,
    _dir: tempfile::TempDir,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeSmtp {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeSmtp {
    /// Démarre le serveur ; `reject` : code de refus renvoyé à `MAIL FROM` (ex. 550).
    pub async fn start(mode: Mode, reject: Option<u16>) -> Self {
        let (dir, ca_file, acceptor) = tls();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("écoute");
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::new()));
        let plaintext = Arc::new(Mutex::new(Vec::new()));
        let (rec, plain) = (received.clone(), plaintext.clone());
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let (acceptor, rec, plain) = (acceptor.clone(), rec.clone(), plain.clone());
                tokio::spawn(async move {
                    let _ = handle(tcp, mode, reject, acceptor, rec, plain).await;
                });
            }
        });
        Self {
            port,
            ca_file,
            received,
            plaintext_commands: plaintext,
            _dir: dir,
            task,
        }
    }

    pub fn messages(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

async fn handle(
    tcp: TcpStream,
    mode: Mode,
    reject: Option<u16>,
    acceptor: TlsAcceptor,
    rec: Arc<Mutex<Vec<Received>>>,
    plain: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    match mode {
        Mode::Implicit => {
            let tls = acceptor.accept(tcp).await?;
            dialog(tls, true, reject, rec).await
        }
        Mode::Starttls | Mode::PlainOnly => {
            let mut s = BufReader::new(tcp);
            s.get_mut().write_all(b"220 fake ESMTP\r\n").await?;
            let mut line = String::new();
            loop {
                line.clear();
                if s.read_line(&mut line).await? == 0 {
                    return Ok(());
                }
                let cmd = line.trim_end().to_owned();
                let upper = cmd.to_ascii_uppercase();
                if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                    let reply: &[u8] = if mode == Mode::Starttls {
                        b"250-fake\r\n250 STARTTLS\r\n"
                    } else {
                        b"250-fake\r\n250 AUTH PLAIN\r\n"
                    };
                    s.get_mut().write_all(reply).await?;
                } else if upper == "STARTTLS" && mode == Mode::Starttls {
                    s.get_mut().write_all(b"220 go ahead\r\n").await?;
                    let tls = acceptor.accept(s.into_inner()).await?;
                    return dialog(tls, false, reject, rec).await;
                } else if upper == "QUIT" {
                    s.get_mut().write_all(b"221 bye\r\n").await?;
                    return Ok(());
                } else {
                    plain.lock().unwrap().push(cmd);
                    s.get_mut()
                        .write_all(b"530 must issue STARTTLS first\r\n")
                        .await?;
                }
            }
        }
    }
}

async fn dialog<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    greet: bool,
    reject: Option<u16>,
    rec: Arc<Mutex<Vec<Received>>>,
) -> std::io::Result<()> {
    let mut s = BufReader::new(stream);
    if greet {
        s.get_mut().write_all(b"220 fake ESMTP\r\n").await?;
    }
    let mut cur = Received::default();
    let mut auth = None;
    let mut line = String::new();
    loop {
        line.clear();
        if s.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let cmd = line.trim_end().to_owned();
        let upper = cmd.to_ascii_uppercase();
        let reply: String = if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            "250-fake\r\n250-AUTH PLAIN LOGIN\r\n250-8BITMIME\r\n250 SMTPUTF8\r\n".into()
        } else if let Some(b64) = upper.strip_prefix("AUTH PLAIN ").map(|_| &cmd[11..]) {
            let raw = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .unwrap_or_default();
            let parts: Vec<String> = raw
                .split(|b| *b == 0)
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect();
            if parts.len() == 3 && parts[2] == "mauvais" {
                "535 authentication failed\r\n".into()
            } else {
                auth = parts.get(1).cloned().zip(parts.get(2).cloned());
                "235 ok\r\n".into()
            }
        } else if upper.starts_with("MAIL FROM:") {
            match reject {
                Some(code) => format!("{code} rejected\r\n"),
                None => {
                    cur = Received {
                        from: cmd[10..].trim().to_owned(),
                        auth: auth.clone(),
                        ..Default::default()
                    };
                    "250 ok\r\n".into()
                }
            }
        } else if upper.starts_with("RCPT TO:") {
            cur.to.push(cmd[8..].trim().to_owned());
            "250 ok\r\n".into()
        } else if upper == "DATA" {
            s.get_mut().write_all(b"354 go\r\n").await?;
            let mut data = String::new();
            loop {
                line.clear();
                if s.read_line(&mut line).await? == 0 {
                    return Ok(());
                }
                if line == ".\r\n" {
                    break;
                }
                data.push_str(&line);
            }
            cur.data = data;
            rec.lock().unwrap().push(std::mem::take(&mut cur));
            "250 queued\r\n".into()
        } else if upper == "QUIT" {
            s.get_mut().write_all(b"221 bye\r\n").await?;
            return Ok(());
        } else {
            "250 ok\r\n".into()
        };
        s.get_mut().write_all(reply.as_bytes()).await?;
    }
}

/// Faux serveur IMAP, en TLS sur 127.0.0.1 : une boîte, juste ce qu'il faut à la relève.
pub struct FakeImap {
    pub port: u16,
    /// Certificat de l'autorité (PEM), pour `sources.imap_ca_file`.
    pub ca_file: PathBuf,
    /// Messages par UID : contenu, et déjà lu ou non.
    pub messages: Arc<Mutex<BTreeMap<u32, (String, bool)>>>,
    _dir: tempfile::TempDir,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeImap {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeImap {
    pub async fn start() -> Self {
        let (dir, ca_file, acceptor) = tls();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("écoute");
        let port = listener.local_addr().unwrap().port();
        let messages = Arc::new(Mutex::new(BTreeMap::new()));
        let shared = messages.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let (acceptor, shared) = (acceptor.clone(), shared.clone());
                tokio::spawn(async move {
                    if let Ok(stream) = acceptor.accept(tcp).await {
                        let _ = imap_dialog(stream, shared).await;
                    }
                });
            }
        });
        Self {
            port,
            ca_file,
            messages,
            _dir: dir,
            task,
        }
    }

    pub fn put(&self, uid: u32, message: &str) {
        self.messages
            .lock()
            .unwrap()
            .insert(uid, (message.to_owned(), false));
    }

    /// UID des messages non lus.
    pub fn unseen(&self) -> Vec<u32> {
        let all = self.messages.lock().unwrap();
        all.iter().filter(|(_, m)| !m.1).map(|(u, _)| *u).collect()
    }
}

async fn imap_dialog<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    messages: Arc<Mutex<BTreeMap<u32, (String, bool)>>>,
) -> std::io::Result<()> {
    let mut s = BufReader::new(stream);
    s.get_mut().write_all(b"* OK fake\r\n").await?;
    let mut line = String::new();
    loop {
        line.clear();
        if s.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let (tag, command) = line.trim_end().split_once(' ').unwrap_or_default();
        let upper = command.to_ascii_uppercase();
        let uid = |prefix: &str| -> Option<u32> {
            upper.strip_prefix(prefix)?.split(' ').next()?.parse().ok()
        };
        let data = {
            let mut all = messages.lock().unwrap();
            if upper.starts_with("SELECT") {
                format!("* {} EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n", all.len())
            } else if upper.starts_with("CAPABILITY") {
                "* CAPABILITY IMAP4rev1 UIDPLUS\r\n".into()
            } else if upper.starts_with("UID SEARCH") {
                let unseen: String = all
                    .iter()
                    .filter(|(_, m)| !m.1)
                    .map(|(u, _)| format!(" {u}"))
                    .collect();
                format!("* SEARCH{unseen}\r\n")
            } else if let Some(uid) = uid("UID FETCH ") {
                match all.get(&uid) {
                    Some((m, _)) if upper.contains("SIZE") => {
                        format!("* {uid} FETCH (UID {uid} RFC822.SIZE {})\r\n", m.len())
                    }
                    Some((m, _)) => {
                        format!(
                            "* {uid} FETCH (UID {uid} BODY[] {{{}}}\r\n{m})\r\n",
                            m.len()
                        )
                    }
                    None => String::new(),
                }
            } else {
                if let Some(uid) = uid("UID STORE ")
                    && upper.contains("\\SEEN")
                    && let Some(m) = all.get_mut(&uid)
                {
                    m.1 = true;
                }
                String::new()
            }
        };
        let reply = format!("{data}{tag} OK done\r\n");
        s.get_mut().write_all(reply.as_bytes()).await?;
        if upper == "LOGOUT" {
            return Ok(());
        }
    }
}
