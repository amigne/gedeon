//! Accès sûr à un dossier surveillé (F-02) : aucun lien symbolique suivi (#28).
//!
//! Le dossier est ouvert une fois, puis toutes les opérations (liste, contrôle,
//! ouverture, retrait, mise de côté) se font relativement à son descripteur, avec
//! `O_NOFOLLOW` : un lien posé à la place du dossier, d'un fichier ou de `erreurs/`
//! et `doublons/` n'est jamais suivi. Fonctions bloquantes : à appeler hors du
//! runtime asynchrone (`spawn_blocking`).

use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use crate::{Error, Result};

/// Taille et dates (contenu, puis inode) d'un fichier régulier, pour vérifier qu'il n'a
/// pas changé, ni été remplacé, entre deux contrôles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Snapshot {
    pub len: u64,
    pub mtime: i64,
    pub mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
}

impl Snapshot {
    /// Fichier régulier seulement (pas de lien, de dossier ni de tube).
    fn of(meta: &std::fs::Metadata) -> Option<Self> {
        meta.file_type().is_file().then(|| Self {
            len: meta.len(),
            mtime: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
            ctime: meta.ctime(),
            ctime_nsec: meta.ctime_nsec(),
        })
    }

    /// Date d'arrivée ou de dernier changement, pour trier.
    pub fn changed(&self) -> (i64, i64) {
        (self.ctime, self.ctime_nsec)
    }

    /// Âge de la dernière modification, en secondes (négatif : date future).
    pub fn age_secs(&self) -> i64 {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        now.saturating_sub(self.mtime)
    }
}

/// Entrée du dossier surveillé : nom brut (pour les appels système) et lisible.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: CString,
    pub display: String,
    pub snapshot: Snapshot,
}

/// Contenu du dossier surveillé.
#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub entries: Vec<Entry>,
    /// Entrées impossibles à examiner, avec l'erreur (issue #168).
    pub unreadable: Vec<(String, io::Error)>,
    /// Le dossier contient d'autres fichiers, au-delà du maximum demandé.
    pub truncated: bool,
}

/// Dossier surveillé ouvert.
#[derive(Debug)]
pub(crate) struct WatchDir {
    fd: OwnedFd,
}

fn io_err(e: Errno) -> io::Error {
    io::Error::from(e)
}

/// Ouvre un sous-dossier sans suivre de lien (`ELOOP`/`ENOTDIR` si c'en est un).
fn open_dir_nofollow<Fd: std::os::fd::AsFd>(at: Fd, name: &CStr) -> rustix::io::Result<OwnedFd> {
    rustix::fs::openat(
        at,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

impl WatchDir {
    /// Ouvre `root/sub`. Refusé si ce chemin contient un lien symbolique (au-delà de
    /// `root`, choisi par l'administrateur) ou sort de `root`. Le sous-dossier est
    /// ouvert composant par composant, chacun relativement au descripteur du précédent
    /// et sans suivre de lien (`O_NOFOLLOW` sur chaque composant) : un composant
    /// intermédiaire remplacé par un lien n'est jamais suivi, et aucune vérification
    /// préalable par chemin ne peut être déjouée entre le contrôle et l'ouverture
    /// (issue #64).
    pub fn open(root: &Path, sub: &Path) -> Result<Self> {
        let wanted = root.join(sub);
        let missing = || Error::Processing(format!("dossier introuvable : {}", wanted.display()));
        let refused = |e: Errno| {
            Error::Processing(if e == Errno::LOOP || e == Errno::NOTDIR {
                format!(
                    "dossier surveillé refusé : {} est (ou passe par) un lien symbolique",
                    wanted.display()
                )
            } else if e == Errno::NOENT {
                format!("dossier introuvable : {}", wanted.display())
            } else {
                format!(
                    "dossier surveillé refusé : {} ({})",
                    wanted.display(),
                    io_err(e)
                )
            })
        };
        let mut fd = rustix::fs::open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| missing())?;
        let mut components = 0;
        for c in sub.components() {
            let std::path::Component::Normal(name) = c else {
                return Err(Error::Processing(format!(
                    "dossier surveillé refusé : {} sort de la racine",
                    wanted.display()
                )));
            };
            let name = CString::new(name.as_encoded_bytes()).map_err(|_| missing())?;
            fd = open_dir_nofollow(&fd, &name).map_err(refused)?;
            components += 1;
        }
        if components == 0 {
            return Err(Error::Processing(format!(
                "dossier surveillé refusé : {} est la racine elle-même",
                wanted.display()
            )));
        }
        Ok(Self { fd })
    }

    /// Fichiers réguliers du dossier (liens, dossiers et noms ignorés écartés), au plus `max`.
    pub fn list(&self, max: usize, ignored: impl Fn(&str) -> bool) -> io::Result<Listing> {
        let mut out = Listing::default();
        for e in rustix::fs::Dir::read_from(&self.fd).map_err(io_err)? {
            let e = e.map_err(io_err)?;
            let display = e.file_name().to_string_lossy().into_owned();
            if display == "." || display == ".." || ignored(&display) {
                continue;
            }
            let name = e.file_name().to_owned();
            // Pas de lien symbolique : il pourrait désigner un fichier hors du dossier.
            let snapshot = match self.snapshot(&name) {
                Ok(Some(s)) => s,
                Ok(None) => continue,
                Err(e) => {
                    out.unreadable.push((display, e));
                    continue;
                }
            };
            if out.entries.len() == max {
                out.truncated = true;
                break;
            }
            out.entries.push(Entry {
                name,
                display,
                snapshot,
            });
        }
        Ok(out)
    }

    /// État actuel d'une entrée, sans suivre de lien ; `None` si ce n'est pas (ou
    /// plus) un fichier régulier.
    pub fn snapshot(&self, name: &CStr) -> io::Result<Option<Snapshot>> {
        match rustix::fs::openat(
            &self.fd,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => Ok(Snapshot::of(&std::fs::File::from(fd).metadata()?)),
            Err(Errno::NOENT) => Ok(None),
            Err(e) => Err(io_err(e)),
        }
    }

    /// Ouvre un fichier en lecture sans suivre de lien (`O_NOFOLLOW`, et `O_NONBLOCK`
    /// pour ne pas rester bloqué sur un tube), puis vérifie sur le descripteur ouvert
    /// qu'il s'agit toujours du fichier régulier contrôlé (taille et date identiques).
    /// `None` sinon : il a changé, il sera repris à la prochaine relève. Erreur : lecture
    /// refusée (droits), qui ne se résoudra pas toute seule.
    pub fn open_file(&self, name: &CStr, expected: Snapshot) -> io::Result<Option<std::fs::File>> {
        let fd = match rustix::fs::openat(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            // Disparu, ou remplacé par un lien ou un tube.
            Err(Errno::NOENT | Errno::LOOP | Errno::NXIO) => return Ok(None),
            Err(e) => return Err(io_err(e)),
        };
        let file = std::fs::File::from(fd);
        let now = Snapshot::of(&file.metadata()?);
        Ok((now == Some(expected)).then_some(file))
    }

    /// Retire un fichier du dossier.
    pub fn remove(&self, name: &CStr) -> io::Result<()> {
        rustix::fs::unlinkat(&self.fd, name, AtFlags::empty()).map_err(io_err)
    }

    /// Met un fichier de côté dans le sous-dossier `sub` (`erreurs`, `doublons`), sans
    /// écraser un fichier existant, avec un fichier texte `….erreur.txt` expliquant
    /// pourquoi. Refusé si `sub` est un lien symbolique.
    pub fn set_aside(
        &self,
        name: &CStr,
        display: &str,
        sub: &str,
        why: &str,
    ) -> std::result::Result<(), String> {
        let sub_c = CString::new(sub).map_err(|e| e.to_string())?;
        match rustix::fs::mkdirat(&self.fd, sub_c.as_c_str(), Mode::from_raw_mode(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(format!("{sub}/ : création impossible ({})", io_err(e))),
        }
        let dir = open_dir_nofollow(&self.fd, &sub_c).map_err(|e| match e {
            Errno::LOOP | Errno::NOTDIR => {
                format!("{sub}/ refusé : ce n'est pas un dossier (lien symbolique ?)")
            }
            e => format!("{sub}/ : ouverture impossible ({})", io_err(e)),
        })?;
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let mut candidates = vec![display.to_owned(), format!("{stamp}-{display}")];
        candidates.extend((2..=20).map(|n| format!("{stamp}-{n}-{display}")));
        for target in candidates {
            let target_c = CString::new(target.as_bytes()).map_err(|e| e.to_string())?;
            match rename_noreplace(&self.fd, name, &dir, &target_c) {
                Ok(()) => {
                    write_note(&dir, &format!("{target}.erreur.txt"), why);
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("déplacement dans {sub}/ impossible ({e})")),
            }
        }
        Err(format!(
            "déplacement dans {sub}/ impossible (noms déjà pris)"
        ))
    }
}

/// Renomme sans jamais écraser la cible : `renameat2(RENAME_NOREPLACE)`, ou, si le
/// système de fichiers ne le permet pas, lien physique (qui échoue si la cible existe)
/// puis suppression de l'original.
fn rename_noreplace(
    from_dir: &OwnedFd,
    from: &CStr,
    to_dir: &OwnedFd,
    to: &CStr,
) -> io::Result<()> {
    match rustix::fs::renameat_with(from_dir, from, to_dir, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            rustix::fs::linkat(from_dir, from, to_dir, to, AtFlags::empty()).map_err(io_err)?;
            rustix::fs::unlinkat(from_dir, from, AtFlags::empty()).map_err(io_err)
        }
        Err(e) => Err(io_err(e)),
    }
}

/// Écrit la note d'explication, sans suivre de lien posé à sa place.
fn write_note(dir: &OwnedFd, name: &str, why: &str) {
    use std::io::Write;
    let Ok(name) = CString::new(name) else {
        return;
    };
    if let Ok(fd) = rustix::fs::openat(
        dir,
        name.as_c_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o644),
    ) {
        let _ = std::fs::File::from(fd).write_all(format!("{why}\n").as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn names(dir: &WatchDir) -> Vec<String> {
        let mut n: Vec<_> = dir
            .list(100, |_| false)
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.display)
            .collect();
        n.sort();
        n
    }

    #[test]
    fn dossier_surveille_en_lien_refuse() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("doc.pdf"), b"%PDF").unwrap();
        symlink(elsewhere.path(), root.path().join("scan")).unwrap();
        let err = WatchDir::open(root.path(), Path::new("scan")).unwrap_err();
        assert!(err.to_string().contains("lien symbolique"), "{err}");
        // Lien sur un composant intermédiaire : refusé aussi.
        std::fs::create_dir(elsewhere.path().join("b")).unwrap();
        let err = WatchDir::open(root.path(), Path::new("scan/b")).unwrap_err();
        assert!(err.to_string().contains("lien symbolique"), "{err}");
        // Absent : introuvable.
        let err = WatchDir::open(root.path(), Path::new("absent")).unwrap_err();
        assert!(err.to_string().contains("introuvable"), "{err}");
        // Racine elle-même un lien (choix de l'administrateur) : acceptée.
        let real = tempfile::tempdir().unwrap();
        std::fs::create_dir(real.path().join("scan")).unwrap();
        let link_root = root.path().join("racine");
        symlink(real.path(), &link_root).unwrap();
        assert!(WatchDir::open(&link_root, Path::new("scan")).is_ok());
        // Sous-dossier à plusieurs composants, sans lien : accepté ; sortie de la
        // racine ou racine elle-même : refusées.
        std::fs::create_dir_all(real.path().join("scan/famille")).unwrap();
        assert!(WatchDir::open(real.path(), Path::new("scan/famille")).is_ok());
        assert!(WatchDir::open(real.path(), Path::new("scan/../scan")).is_err());
        assert!(WatchDir::open(real.path(), Path::new("")).is_err());
    }

    #[test]
    fn composant_intermediaire_remplace_pendant_l_ouverture() {
        // Course de l'issue #64 : un composant intermédiaire est échangé en boucle
        // contre un lien vers un autre dossier. Aucune ouverture ne doit aboutir hors
        // du vrai sous-dossier.
        let root = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(target.path().join("famille")).unwrap();
        std::fs::write(target.path().join("famille/document.pdf"), b"%PDF").unwrap();
        std::fs::create_dir_all(root.path().join("scans/famille")).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let swapper = {
            let (root, target, stop) = (
                root.path().to_owned(),
                target.path().to_owned(),
                stop.clone(),
            );
            std::thread::spawn(move || {
                let (real, link, tmp) = (root.join("scans"), root.join("lien"), root.join("vrai"));
                symlink(&target, &link).unwrap();
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    // scans ↔ lien, par renommages (le lien prend la place du dossier).
                    let _ = std::fs::rename(&real, &tmp);
                    let _ = std::fs::rename(&link, &real);
                    let _ = std::fs::rename(&real, &link);
                    let _ = std::fs::rename(&tmp, &real);
                }
            })
        };
        for _ in 0..2000 {
            if let Ok(dir) = WatchDir::open(root.path(), Path::new("scans/famille")) {
                let names = dir.list(10, |_| false).unwrap().entries;
                assert!(
                    names.iter().all(|e| e.display != "document.pdf"),
                    "lien suivi"
                );
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        swapper.join().unwrap();
    }

    #[test]
    fn liens_et_tubes_ignores() {
        let root = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        std::fs::create_dir(&scan).unwrap();
        std::fs::write(scan.join("a.pdf"), b"%PDF a").unwrap();
        std::fs::write(root.path().join("secret.txt"), b"secret").unwrap();
        symlink(root.path().join("secret.txt"), scan.join("lien.txt")).unwrap();
        std::fs::create_dir(scan.join("sous-dossier")).unwrap();
        let dir = WatchDir::open(root.path(), Path::new("scan")).unwrap();
        assert_eq!(names(&dir), ["a.pdf"]);
    }

    #[test]
    fn fichiers_illisibles_signales() {
        use std::os::unix::fs::PermissionsExt;
        let chmod = |p: &Path, mode| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let root = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        std::fs::create_dir(&scan).unwrap();
        std::fs::write(scan.join("a.pdf"), b"%PDF a").unwrap();
        let dir = WatchDir::open(root.path(), Path::new("scan")).unwrap();
        let entry = dir.list(10, |_| false).unwrap().entries.remove(0);
        chmod(&scan.join("a.pdf"), 0o000);
        let entry = Entry {
            snapshot: dir.snapshot(&entry.name).unwrap().unwrap(),
            ..entry
        };
        assert!(dir.open_file(&entry.name, entry.snapshot).is_err());
        // Dossier sans droit d'accès à ses fichiers : la relève entière échoue.
        chmod(&scan, 0o600);
        let listing = dir.list(10, |_| false);
        chmod(&scan, 0o700);
        assert!(listing.is_err());
    }

    #[test]
    fn fichier_remplace_par_un_lien_non_suivi() {
        let root = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        std::fs::create_dir(&scan).unwrap();
        std::fs::write(scan.join("a.pdf"), b"%PDF a").unwrap();
        std::fs::write(root.path().join("secret.pdf"), b"%PDF a").unwrap();
        let dir = WatchDir::open(root.path(), Path::new("scan")).unwrap();
        let entry = dir.list(10, |_| false).unwrap().entries.remove(0);
        assert!(
            dir.open_file(&entry.name, entry.snapshot)
                .unwrap()
                .is_some()
        );
        // Contrôle fait, puis le fichier est remplacé par un lien (même taille).
        std::fs::remove_file(scan.join("a.pdf")).unwrap();
        symlink(root.path().join("secret.pdf"), scan.join("a.pdf")).unwrap();
        assert!(
            dir.open_file(&entry.name, entry.snapshot)
                .unwrap()
                .is_none()
        );
        assert!(dir.snapshot(&entry.name).unwrap().is_none());
        // Remplacé par un autre fichier régulier (date différente) : non plus.
        std::fs::remove_file(scan.join("a.pdf")).unwrap();
        std::fs::write(scan.join("a.pdf"), b"%PDF b").unwrap();
        let f = std::fs::File::options()
            .write(true)
            .open(scan.join("a.pdf"))
            .unwrap();
        f.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        assert!(
            dir.open_file(&entry.name, entry.snapshot)
                .unwrap()
                .is_none()
        );
        // Tube nommé : ni listé ni ouvert (pas de blocage).
        std::fs::remove_file(scan.join("a.pdf")).unwrap();
        rustix::fs::mknodat(
            &dir.fd,
            c"a.pdf",
            rustix::fs::FileType::Fifo,
            Mode::from_raw_mode(0o644),
            0,
        )
        .unwrap();
        assert!(
            dir.open_file(&entry.name, entry.snapshot)
                .unwrap()
                .is_none()
        );
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn remplacement_de_meme_taille_et_meme_date_detecte() {
        let root = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        std::fs::create_dir(&scan).unwrap();
        let path = scan.join("a.pdf");
        let date = std::time::SystemTime::UNIX_EPOCH;
        let put = |content: &[u8]| {
            std::fs::write(&path, content).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(date).unwrap();
        };
        put(b"%PDF a");
        let dir = WatchDir::open(root.path(), Path::new("scan")).unwrap();
        let before = dir.snapshot(c"a.pdf").unwrap().unwrap();
        assert_eq!(dir.snapshot(c"a.pdf").unwrap(), Some(before));
        std::thread::sleep(std::time::Duration::from_millis(20));
        put(b"%PDF b");
        assert_ne!(dir.snapshot(c"a.pdf").unwrap(), Some(before));
    }

    #[test]
    fn mise_de_cote_sans_ecrasement() {
        let root = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        std::fs::create_dir(&scan).unwrap();
        let dir = WatchDir::open(root.path(), Path::new("scan")).unwrap();
        for (i, content) in ["un", "deux", "trois"].iter().enumerate() {
            std::fs::write(scan.join("a.txt"), content).unwrap();
            dir.set_aside(c"a.txt", "a.txt", "doublons", &format!("raison {i}"))
                .unwrap();
        }
        let mut kept: Vec<String> = std::fs::read_dir(scan.join("doublons"))
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        kept.sort();
        assert_eq!(
            kept,
            [
                "deux",
                "raison 0\n",
                "raison 1\n",
                "raison 2\n",
                "trois",
                "un"
            ]
        );
        assert!(!scan.join("a.txt").exists());
        // Le renommage sans écrasement refuse une cible existante.
        std::fs::write(scan.join("b.txt"), "nouveau").unwrap();
        std::fs::write(scan.join("doublons/b.txt"), "ancien").unwrap();
        let sub = open_dir_nofollow(&dir.fd, c"doublons").unwrap();
        let err = rename_noreplace(&dir.fd, c"b.txt", &sub, c"b.txt").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read_to_string(scan.join("doublons/b.txt")).unwrap(),
            "ancien"
        );
    }

    #[test]
    fn sous_dossier_de_mise_de_cote_en_lien_refuse() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        std::fs::create_dir(&scan).unwrap();
        symlink(elsewhere.path(), scan.join("erreurs")).unwrap();
        std::fs::write(scan.join("a.html"), "<html>").unwrap();
        let dir = WatchDir::open(root.path(), Path::new("scan")).unwrap();
        let err = dir
            .set_aside(c"a.html", "a.html", "erreurs", "refusé")
            .unwrap_err();
        assert!(err.contains("erreurs/ refusé"), "{err}");
        assert!(scan.join("a.html").exists(), "le fichier reste en place");
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        // Note d'explication remplacée par un lien : non suivie.
        std::fs::remove_file(scan.join("erreurs")).unwrap();
        std::fs::create_dir(scan.join("erreurs")).unwrap();
        let target = elsewhere.path().join("cible.txt");
        std::fs::write(&target, "intact").unwrap();
        symlink(&target, scan.join("erreurs/a.html.erreur.txt")).unwrap();
        dir.set_aside(c"a.html", "a.html", "erreurs", "refusé")
            .unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "intact");
    }
}
