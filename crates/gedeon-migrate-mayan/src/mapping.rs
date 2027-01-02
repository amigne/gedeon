//! Application des règles de correspondance à un document Mayan.
//!
//! Fonctions pures (aucun accès réseau ni base) : le résultat liste les valeurs
//! candidates avec leur provenance ; le choix final et la détection des conflits
//! sont faits par le planificateur.

use std::collections::{BTreeSet, HashMap};

use chrono::{Datelike, Duration, NaiveDate};
use gedeon_core::catalog::FieldKind;
use gedeon_core::text::fold;
use regex::Regex;
use serde::Serialize;

use crate::config::{
    DateFallback, MappingConfig, MatchKind, MetaTarget, TitleSource, UnmatchedCabinets,
    UnmatchedMetadata, UnmatchedTags, ValueRule,
};
use crate::mayan::MayanDoc;

/// Provenance d'une valeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    DocumentType,
    Metadata,
    Tag,
    Cabinet,
    Title,
    Created,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate<T> {
    pub value: T,
    pub origin: Origin,
    /// Élément Mayan à l'origine de la valeur (« tag #facture »…).
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldValue {
    pub name: String,
    pub kind: FieldKind,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Folder {
    pub title: String,
    pub date: Option<NaiveDate>,
}

/// Élément Mayan sans règle de correspondance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmatchedKind {
    DocumentType,
    Metadata,
    Tag,
    Cabinet,
    Code,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Mapped {
    pub title: String,
    /// Titre peu informatif (nom de fichier de scanner…).
    pub generic_title: bool,
    pub categories: Vec<Candidate<String>>,
    pub correspondents: Vec<Candidate<String>>,
    pub dates: Vec<Candidate<NaiveDate>>,
    pub notes: Vec<String>,
    pub fields: Vec<FieldValue>,
    pub tags: BTreeSet<String>,
    pub folders: BTreeSet<Folder>,
    /// Problèmes de données (date illisible ou aberrante…).
    pub issues: Vec<String>,
    #[serde(skip)]
    pub unmatched: Vec<(UnmatchedKind, String)>,
}

/// Variantes de noms de correspondants → nom retenu (casse et accents ignorés).
#[derive(Debug, Default, Clone)]
pub struct Aliases(HashMap<String, String>);

impl Aliases {
    pub fn add(&mut self, canonical: &str, alias: &str) {
        let canonical = clean(canonical, 200);
        if canonical.is_empty() {
            return;
        }
        for v in [canonical.as_str(), alias] {
            let k = fold(&clean(v, 200));
            if !k.is_empty() {
                self.0.entry(k).or_insert_with(|| canonical.clone());
            }
        }
    }

    pub fn canonical(&self, name: &str) -> String {
        let name = clean(name, 200);
        self.0.get(&fold(&name)).cloned().unwrap_or(name)
    }
}

/// Espaces normalisés, longueur limitée (en caractères).
pub fn clean(s: &str, max: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

struct CompiledRule<'a> {
    rule: &'a ValueRule,
    regex: Option<Regex>,
    folded: String,
}

pub struct Rules<'a> {
    cfg: &'a MappingConfig,
    tags: Vec<CompiledRule<'a>>,
    cabinets: Vec<CompiledRule<'a>>,
    titles: Vec<(&'a crate::config::TitleRule, Regex)>,
    generic: Vec<Regex>,
    codes: HashMap<String, &'a str>,
    metadata: HashMap<String, &'a crate::config::MetadataRule>,
    pub aliases: Aliases,
    today: NaiveDate,
}

impl<'a> Rules<'a> {
    /// Compile les règles (déjà validées au chargement de la configuration).
    pub fn new(cfg: &'a MappingConfig, today: NaiveDate) -> anyhow::Result<Self> {
        let compile = |rules: &'a [ValueRule]| -> anyhow::Result<Vec<CompiledRule<'a>>> {
            rules
                .iter()
                .map(|rule| {
                    Ok(CompiledRule {
                        rule,
                        regex: match rule.kind {
                            MatchKind::Regex => Some(Regex::new(&rule.pattern)?),
                            _ => None,
                        },
                        folded: fold(&rule.pattern),
                    })
                })
                .collect()
        };
        let mut aliases = Aliases::default();
        for (canonical, variants) in &cfg.correspondents {
            aliases.add(canonical, canonical);
            for v in variants {
                aliases.add(canonical, v);
            }
        }
        Ok(Self {
            cfg,
            tags: compile(&cfg.tags)?,
            cabinets: compile(&cfg.cabinets)?,
            titles: cfg
                .titles
                .iter()
                .map(|t| Ok((t, Regex::new(&t.pattern)?)))
                .collect::<anyhow::Result<_>>()?,
            generic: cfg
                .dedup
                .generic_titles
                .iter()
                .map(|g| Regex::new(g))
                .collect::<Result<_, _>>()?,
            codes: cfg
                .codes
                .iter()
                .map(|(k, v)| (k.to_uppercase(), v.as_str()))
                .collect(),
            metadata: cfg
                .metadata
                .iter()
                .map(|(k, v)| (fold(k.trim()), v))
                .collect(),
            aliases,
            today,
        })
    }

    pub fn is_generic(&self, title: &str) -> bool {
        self.generic.iter().any(|g| g.is_match(title.trim()))
    }

    /// Reads a date with the configured formats (or `YYYY.MM`: first of the month). `%Y` also
    /// reads two digits, as a year of the first century: a later format may read them better
    /// (#403).
    pub fn parse_date(&self, raw: &str) -> Option<NaiveDate> {
        let s = raw.trim();
        let mut ancient = None;
        for f in &self.cfg.dates.formats {
            match NaiveDate::parse_from_str(s, f) {
                Ok(d) if d.year() >= 1000 => return Some(d),
                Ok(d) => ancient = ancient.or(Some(d)),
                Err(_) => {}
            }
        }
        if ancient.is_some() {
            return ancient;
        }
        let parts: Vec<&str> = s.split(['.', '-', '/']).collect();
        if let [y, m] = parts.as_slice()
            && y.len() == 4
        {
            return NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, 1);
        }
        None
    }

    /// Date lue et plausible ; sinon le problème est noté.
    fn checked_date(&self, raw: &str, what: &str, issues: &mut Vec<String>) -> Option<NaiveDate> {
        match self.parse_date(raw) {
            None => {
                issues.push(format!("{what} : date illisible « {} »", raw.trim()));
                None
            }
            Some(d)
                if d.year() < self.cfg.dates.min_year || d > self.today + Duration::days(366) =>
            {
                issues.push(format!(
                    "{what} : date aberrante « {} » ignorée",
                    raw.trim()
                ));
                None
            }
            Some(d) => Some(d),
        }
    }

    pub fn map(&self, doc: &MayanDoc) -> Mapped {
        let mut m = Mapped::default();
        let filename = doc.file.as_ref().map(|f| f.filename.as_str()).unwrap_or("");
        m.title = clean(&doc.label, 300);
        if m.title.is_empty() {
            m.title = clean(
                std::path::Path::new(filename)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
                300,
            );
        }
        if m.title.is_empty() {
            m.title = format!("Document Mayan {}", doc.id);
        }

        // Type de document.
        match self.cfg.document_types.get(&doc.doc_type) {
            Some(rule) => {
                if let Some(c) = rule.category.as_deref().map(|c| clean(c, 100))
                    && !c.is_empty()
                {
                    m.categories.push(Candidate {
                        value: c,
                        origin: Origin::DocumentType,
                        from: format!("type « {} »", doc.doc_type),
                    });
                }
                for t in &rule.tags {
                    add_tag(&mut m, t);
                }
            }
            None => m
                .unmatched
                .push((UnmatchedKind::DocumentType, doc.doc_type.clone())),
        }

        // Métadonnées.
        for (name, value) in &doc.metadata {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            let Some(rule) = self.metadata.get(&fold(name.trim())) else {
                m.unmatched.push((UnmatchedKind::Metadata, name.clone()));
                if self.cfg.import.unmatched_metadata == UnmatchedMetadata::Notes {
                    m.notes.push(format!("{name} : {value}"));
                }
                continue;
            };
            let from = format!("métadonnée « {name} »");
            match rule.target {
                MetaTarget::Date => {
                    if let Some(d) = self.checked_date(value, &from, &mut m.issues) {
                        m.dates.push(Candidate {
                            value: d,
                            origin: Origin::Metadata,
                            from,
                        });
                    }
                }
                MetaTarget::Correspondent => {
                    let c = self.aliases.canonical(value);
                    if !c.is_empty() {
                        m.correspondents.push(Candidate {
                            value: c,
                            origin: Origin::Metadata,
                            from,
                        });
                    }
                }
                MetaTarget::Field => {
                    let field = clean(rule.field.as_deref().unwrap_or(name), 100);
                    let kind = rule.kind.unwrap_or(FieldKind::Text);
                    let value = if kind == FieldKind::Date {
                        match self.checked_date(value, &from, &mut m.issues) {
                            Some(d) => d.to_string(),
                            None => continue,
                        }
                    } else {
                        value.to_owned()
                    };
                    if !m.fields.iter().any(|f| fold(&f.name) == fold(&field)) {
                        m.fields.push(FieldValue {
                            name: field,
                            kind,
                            value,
                        });
                    }
                }
                MetaTarget::Notes => m.notes.push(format!("{name} : {value}")),
                MetaTarget::Tag => add_tag(&mut m, value),
                MetaTarget::Ignore => {}
            }
        }
        let description = doc.description.trim();
        if !description.is_empty() {
            m.notes.push(description.to_owned());
        }

        // Tags et cabinets.
        for tag in &doc.tags {
            if !self.apply_value_rules(&self.tags, tag, Origin::Tag, &mut m) {
                m.unmatched.push((UnmatchedKind::Tag, tag.clone()));
                if self.cfg.import.unmatched_tags == UnmatchedTags::Tag {
                    add_tag(&mut m, tag);
                }
            }
        }
        for cabinet in &doc.cabinets {
            if !self.apply_value_rules(&self.cabinets, cabinet, Origin::Cabinet, &mut m) {
                m.unmatched.push((UnmatchedKind::Cabinet, cabinet.clone()));
                match self.cfg.import.unmatched_cabinets {
                    UnmatchedCabinets::Folder => add_folder(&mut m, cabinet, None),
                    UnmatchedCabinets::Tag => add_tag(&mut m, cabinet),
                    UnmatchedCabinets::Ignore => {}
                }
            }
        }

        // Analyse du titre, puis du nom de fichier.
        let label_generic = self.is_generic(&m.title);
        'rules: for (rule, re) in &self.titles {
            let sources: &[(&str, bool)] = match rule.source {
                TitleSource::Label => &[(doc.label.as_str(), true)],
                TitleSource::Filename => &[(filename, false)],
                TitleSource::Both => &[(doc.label.as_str(), true), (filename, false)],
            };
            for (text, is_label) in sources {
                let Some(caps) = re.captures(text.trim()) else {
                    continue;
                };
                let from = if *is_label {
                    "titre".to_owned()
                } else {
                    "nom de fichier".to_owned()
                };
                if let Some(t) = caps.name("title") {
                    let t = if rule.underscores {
                        t.as_str().replace('_', " ")
                    } else {
                        t.as_str().to_owned()
                    };
                    let t = clean(&t, 300);
                    // Le titre tiré du nom de fichier ne remplace qu'un titre peu informatif.
                    if !t.is_empty() && (*is_label || label_generic) {
                        m.title = t;
                    }
                }
                if let Some(d) = caps.name("date")
                    && let Some(d) = self.checked_date(d.as_str(), &from, &mut m.issues)
                {
                    m.dates.push(Candidate {
                        value: d,
                        origin: Origin::Title,
                        from: from.clone(),
                    });
                }
                if let Some(code) = caps.name("code") {
                    let code = code.as_str().trim();
                    match self.codes.get(&code.to_uppercase()) {
                        Some(c) => m.categories.push(Candidate {
                            value: clean(c, 100),
                            origin: Origin::Title,
                            from: format!("{from} (code {code})"),
                        }),
                        None => m.unmatched.push((UnmatchedKind::Code, code.to_owned())),
                    }
                }
                if let Some(c) = caps.name("correspondent") {
                    let c = self.aliases.canonical(c.as_str());
                    if !c.is_empty() {
                        m.correspondents.push(Candidate {
                            value: c,
                            origin: Origin::Title,
                            from: from.clone(),
                        });
                    }
                }
                break 'rules;
            }
        }

        if self.cfg.import.date_fallback == DateFallback::Created {
            m.dates.push(Candidate {
                value: doc.created.date_naive(),
                origin: Origin::Created,
                from: "date de création Mayan".into(),
            });
        }
        let tag = self.cfg.import.tag.clone();
        add_tag(&mut m, &tag);
        m.generic_title = self.is_generic(&m.title);
        m
    }

    /// Applique la première règle qui correspond ; `false` si aucune.
    fn apply_value_rules(
        &self,
        rules: &[CompiledRule<'_>],
        value: &str,
        origin: Origin,
        m: &mut Mapped,
    ) -> bool {
        let what = match origin {
            Origin::Cabinet => "cabinet",
            _ => "tag",
        };
        for r in rules {
            let mut vars: HashMap<String, String> = HashMap::new();
            vars.insert("0".into(), value.to_owned());
            let matched = match r.rule.kind {
                MatchKind::Exact => fold(value.trim()) == r.folded.trim(),
                MatchKind::Prefix => {
                    let ok = value
                        .to_lowercase()
                        .starts_with(&r.rule.pattern.to_lowercase());
                    if ok {
                        let rest: String =
                            value.chars().skip(r.rule.pattern.chars().count()).collect();
                        vars.insert("rest".into(), rest.trim().to_owned());
                    }
                    ok
                }
                MatchKind::Regex => match r.regex.as_ref().and_then(|re| re.captures(value)) {
                    Some(caps) => {
                        if let Some(re) = &r.regex {
                            for name in re.capture_names().flatten() {
                                if let Some(v) = caps.name(name) {
                                    vars.insert(name.to_owned(), v.as_str().to_owned());
                                }
                            }
                        }
                        true
                    }
                    None => false,
                },
            };
            if !matched {
                continue;
            }
            if r.rule.ignore {
                return true;
            }
            let from = format!("{what} « {value} »");
            if let Some(t) = &r.rule.tag {
                add_tag(m, &expand(t, &vars));
            }
            if let Some(c) = &r.rule.category {
                let c = clean(&expand(c, &vars), 100);
                if !c.is_empty() {
                    m.categories.push(Candidate {
                        value: c,
                        origin,
                        from: from.clone(),
                    });
                }
            }
            if let Some(c) = &r.rule.correspondent {
                let c = self.aliases.canonical(&expand(c, &vars));
                if !c.is_empty() {
                    m.correspondents.push(Candidate {
                        value: c,
                        origin,
                        from: from.clone(),
                    });
                }
            }
            if let Some(f) = &r.rule.folder {
                let date = r.rule.folder_date.as_ref().and_then(|d| {
                    let raw = expand(d, &vars);
                    if raw.trim().is_empty() {
                        None
                    } else {
                        self.checked_date(&raw, &from, &mut m.issues)
                    }
                });
                add_folder(m, &expand(f, &vars), date);
            }
            return true;
        }
        false
    }
}

fn add_tag(m: &mut Mapped, name: &str) {
    let t = clean(name, 100);
    if !t.is_empty() && !m.tags.iter().any(|x| fold(x) == fold(&t)) {
        m.tags.insert(t);
    }
}

fn add_folder(m: &mut Mapped, title: &str, date: Option<NaiveDate>) {
    let title = clean(title, 300);
    if !title.is_empty() && !m.folders.iter().any(|f| fold(&f.title) == fold(&title)) {
        m.folders.insert(Folder { title, date });
    }
}

/// Remplace `${nom}` par la variable correspondante (vide si absente).
pub fn expand(template: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                if let Some(v) = vars.get(&after[..end]) {
                    out.push_str(v);
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mayan::MayanFile;
    use chrono::{TimeZone, Utc};

    const CONFIG: &str = r##"
[mayan]
url = "https://mayan.example.org"
token_file = "/t"

[import]
unmatched_cabinets = "tag"

[document_types]
"Invoices" = { category = "Facture" }
"Inbox" = {}

[metadata]
"Date" = { target = "date" }
"Company" = { target = "correspondent" }
"Invoice number" = { target = "field", field = "Numéro de facture" }
"Due" = { target = "field", field = "Échéance", kind = "date" }
"Junk" = { target = "ignore" }

[[tags]]
match = "regex"
pattern = '^\+tax(?P<year>\d{4})$'
tag = "Impôts:${year}"

[[tags]]
pattern = "#Invoice"
category = "Facture"

[[tags]]
match = "prefix"
pattern = "@@"
tag = "Personne:${rest}"

[[tags]]
match = "regex"
pattern = '^(?P<date>\d{4}\.\d{2}\.\d{2}) - (?P<name>.+)$'
folder = "${name}"
folder_date = "${date}"

[[tags]]
pattern = "obsolete"
ignore = true

[[cabinets]]
pattern = "Assurances"
category = "Assurance"

[[titles]]
pattern = '^(?P<date>\d{4}\.\d{2}\.\d{2})_(?P<code>[A-Z]{3})_(?P<title>.+?)(?:\.\w{3,4})?$'
underscores = true

[[titles]]
source = "label"
pattern = '^(?P<correspondent>[^:]+?) : .+$'

[codes]
FAC = "Facture"
CTR = "Contrat"

[correspondents]
"Électricité du Lac SA" = ["EDL", "Electricite du lac"]
"##;

    fn doc() -> MayanDoc {
        MayanDoc {
            id: 7,
            label: "Courrier".into(),
            description: String::new(),
            created: Utc.with_ymd_and_hms(2020, 5, 4, 10, 0, 0).unwrap(),
            doc_type: "Inbox".into(),
            file: Some(MayanFile {
                id: 70,
                filename: "scan.pdf".into(),
                mimetype: "application/pdf".into(),
                size: 10,
                checksum: "ab".into(),
            }),
            version_id: Some(700),
            metadata: vec![],
            tags: vec![],
            cabinets: vec![],
            file_count: 1,
        }
    }

    fn with<F: FnOnce(&Rules<'_>)>(f: F) {
        let cfg: MappingConfig = toml::from_str(CONFIG).unwrap();
        let rules = Rules::new(&cfg, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()).unwrap();
        f(&rules);
    }

    #[test]
    fn type_metadonnees_et_champs() {
        with(|r| {
            let mut d = doc();
            d.doc_type = "Invoices".into();
            d.metadata = vec![
                ("Date".into(), "27.11.2025".into()),
                ("Company".into(), "electricité du LAC".into()),
                ("Invoice number".into(), "F-1".into()),
                ("Due".into(), "31.12.2025".into()),
                ("Junk".into(), "x".into()),
                ("Other".into(), "valeur".into()),
                ("Empty".into(), "  ".into()),
            ];
            d.description = "Remarque".into();
            let m = r.map(&d);
            assert_eq!(m.categories[0].value, "Facture");
            assert_eq!(m.categories[0].origin, Origin::DocumentType);
            assert_eq!(m.correspondents[0].value, "Électricité du Lac SA");
            assert_eq!(
                m.dates[0].value,
                NaiveDate::from_ymd_opt(2025, 11, 27).unwrap()
            );
            assert_eq!(m.fields.len(), 2);
            assert_eq!(m.fields[1].value, "2025-12-31");
            assert_eq!(m.notes, vec!["Other : valeur", "Remarque"]);
            assert!(m.tags.contains("from:mayan"));
            assert_eq!(m.unmatched, vec![(UnmatchedKind::Metadata, "Other".into())]);
        });
    }

    #[test]
    fn tags_et_cabinets() {
        with(|r| {
            let mut d = doc();
            d.doc_type = "Unknown".into();
            d.tags = vec![
                "+tax2019".into(),
                "#invoice".into(),
                "@@Alice".into(),
                "2015.07.17 - Concert".into(),
                "obsolete".into(),
                "libre".into(),
            ];
            d.cabinets = vec!["Assurances".into(), "Maison/Travaux".into()];
            let m = r.map(&d);
            let tags: Vec<&str> = m.tags.iter().map(String::as_str).collect();
            assert_eq!(
                tags,
                vec![
                    "Impôts:2019",
                    "Maison/Travaux",
                    "Personne:Alice",
                    "from:mayan",
                    "libre"
                ]
            );
            assert_eq!(m.categories.len(), 2);
            assert_eq!(m.categories[1].value, "Assurance");
            let f: Vec<_> = m.folders.iter().collect();
            assert_eq!(f[0].title, "Concert");
            assert_eq!(f[0].date, NaiveDate::from_ymd_opt(2015, 7, 17));
            let kinds: Vec<_> = m.unmatched.iter().map(|u| u.0).collect();
            assert_eq!(
                kinds,
                vec![
                    UnmatchedKind::DocumentType,
                    UnmatchedKind::Tag,
                    UnmatchedKind::Cabinet
                ]
            );
        });
    }

    #[test]
    fn analyse_des_titres() {
        with(|r| {
            let mut d = doc();
            d.label = "2014.05.19_FAC_Primes_assurance.pdf".into();
            let m = r.map(&d);
            assert_eq!(m.title, "Primes assurance");
            assert_eq!(m.categories[0].value, "Facture");
            assert_eq!(
                m.dates[0].value,
                NaiveDate::from_ymd_opt(2014, 5, 19).unwrap()
            );

            // Nom de fichier analysé, titre conservé car informatif.
            let mut d = doc();
            d.label = "Retouches vêtements".into();
            d.file.as_mut().unwrap().filename = "2014.11.18_XYZ_retouches.pdf".into();
            let m = r.map(&d);
            assert_eq!(m.title, "Retouches vêtements");
            assert_eq!(m.dates[0].origin, Origin::Title);
            assert_eq!(m.unmatched, vec![(UnmatchedKind::Code, "XYZ".into())]);

            let mut d = doc();
            d.label = "EDL : Facture mars".into();
            let m = r.map(&d);
            assert_eq!(m.correspondents[0].value, "Électricité du Lac SA");
            assert_eq!(m.title, "EDL : Facture mars");
        });
    }

    #[test]
    fn dates_aberrantes_et_titres_generiques() {
        with(|r| {
            let mut d = doc();
            d.metadata = vec![
                ("Date".into(), "01.01.1820".into()),
                ("Date".into(), "n.a.".into()),
            ];
            d.label = String::new();
            let m = r.map(&d);
            assert!(m.dates.is_empty());
            assert_eq!(m.issues.len(), 2);
            assert_eq!(m.title, "scan");
            assert!(m.generic_title);
            assert!(r.is_generic("BRN000000000000_20240101_120000.pdf"));
            assert!(r.is_generic("20240101120000_001"));
            assert!(!r.is_generic("Facture électricité mars 2024"));
            assert_eq!(r.parse_date("2012.04"), NaiveDate::from_ymd_opt(2012, 4, 1));
            // Two-digit years (#403).
            let day = NaiveDate::from_ymd_opt;
            assert_eq!(r.parse_date("15.03.19"), day(2019, 3, 15));
            assert_eq!(r.parse_date("15.03.98"), day(1998, 3, 15));
            assert_eq!(r.parse_date("15.03.2019"), day(2019, 3, 15));
        });
    }

    #[test]
    fn modeles() {
        let mut v = HashMap::new();
        v.insert("a".to_owned(), "1".to_owned());
        assert_eq!(expand("x${a}y${b}z", &v), "x1yz");
        assert_eq!(expand("x${a", &v), "x${a");
    }
}
