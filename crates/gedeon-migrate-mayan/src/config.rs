//! Fichier de correspondances (TOML) : accès à Mayan et règles de conversion.
//!
//! Ce fichier décrit une installation particulière ; il n'est jamais versionné.
//! Un exemple fictif est fourni dans `config/mayan.example.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use gedeon_core::catalog::FieldKind;
use regex::Regex;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappingConfig {
    pub mayan: MayanConfig,
    #[serde(default)]
    pub import: ImportConfig,
    #[serde(default)]
    pub check: CheckConfig,
    #[serde(default)]
    pub dates: DatesConfig,
    #[serde(default)]
    pub dedup: DedupConfig,
    /// Type de document Mayan → catégorie (et étiquettes).
    #[serde(default)]
    pub document_types: BTreeMap<String, TypeRule>,
    /// Métadonnée Mayan → date, correspondant, champ, notes…
    #[serde(default)]
    pub metadata: BTreeMap<String, MetadataRule>,
    /// Règles appliquées aux tags, dans l'ordre (la première qui correspond l'emporte).
    #[serde(default)]
    pub tags: Vec<ValueRule>,
    /// Règles appliquées aux cabinets (chemin complet), dans l'ordre.
    #[serde(default)]
    pub cabinets: Vec<ValueRule>,
    /// Analyse des titres et noms de fichiers (expressions à groupes nommés).
    #[serde(default)]
    pub titles: Vec<TitleRule>,
    /// Codes lus dans les titres (groupe `code`) → catégorie.
    #[serde(default)]
    pub codes: BTreeMap<String, String>,
    /// Nom retenu d'un correspondant → variantes rencontrées.
    #[serde(default)]
    pub correspondents: BTreeMap<String, Vec<String>>,
    /// Catégories créées (même sans document) ou complétées, avec leur description.
    #[serde(default)]
    pub categories: BTreeMap<String, CategoryRule>,
}

/// Catégorie déclarée dans la section `[categories]`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryRule {
    /// Ce que recouvre la catégorie (300 caractères au plus), transmis à l'IA.
    /// Écrite seulement si la catégorie n'a pas encore de description dans Gedeon.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MayanConfig {
    /// Adresse de Mayan (ex. https://mayan.example.org), sans /api/v4.
    pub url: String,
    /// Fichier contenant le jeton d'API (compte en lecture seule recommandé).
    pub token_file: PathBuf,
    /// Certificat(s) d'autorité supplémentaire(s), au format PEM (autorité privée).
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
    /// Adresse IP à joindre à la place de celle du nom de l'URL (tunnel SSH,
    /// DNS interne absent) ; le certificat reste vérifié pour le nom de l'URL.
    #[serde(default)]
    pub connect_address: Option<std::net::IpAddr>,
    /// Requêtes simultanées vers Mayan.
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    /// Délai maximal d'une requête (secondes).
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

fn default_concurrency() -> usize {
    4
}

fn default_timeout() -> u64 {
    300
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmatchedTags {
    /// Le tag est repris tel quel comme étiquette.
    Tag,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmatchedCabinets {
    /// Le cabinet devient un dossier (titre = chemin complet).
    Folder,
    /// Le cabinet devient une étiquette (chemin complet).
    Tag,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmatchedMetadata {
    /// « Nom : valeur » ajouté aux notes du document.
    Notes,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFallback {
    /// Pas de date : Gedeon en proposera une après lecture du texte.
    None,
    /// Date de création du document dans Mayan.
    Created,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImportConfig {
    /// Étiquette ajoutée à chaque document importé (vide : aucune).
    pub tag: String,
    pub unmatched_tags: UnmatchedTags,
    pub unmatched_cabinets: UnmatchedCabinets,
    pub unmatched_metadata: UnmatchedMetadata,
    /// Importe le texte OCR de Mayan (recherche disponible dès la fin de la migration).
    pub mayan_text: bool,
    pub date_fallback: DateFallback,
}

impl Default for ImportConfig {
    fn default() -> Self {
        Self {
            tag: "from:mayan".into(),
            unmatched_tags: UnmatchedTags::Tag,
            unmatched_cabinets: UnmatchedCabinets::Folder,
            unmatched_metadata: UnmatchedMetadata::Notes,
            mayan_text: true,
            date_fallback: DateFallback::None,
        }
    }
}

/// Ancien contrôle de cohérence avec le texte : accepté pour ne pas invalider les
/// fichiers existants, mais **ignoré** depuis F-64 (Gedeon compare lui-même ses
/// propres candidats à ceux de l'import).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CheckConfig {
    pub category: bool,
    pub correspondent: bool,
    pub date: bool,
}

impl Default for CheckConfig {
    fn default() -> Self {
        Self {
            category: true,
            correspondent: true,
            date: true,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatesConfig {
    /// Formats reconnus (syntaxe strftime), essayés dans l'ordre.
    pub formats: Vec<String>,
    /// Dates antérieures à cette année signalées comme aberrantes.
    pub min_year: i32,
}

impl Default for DatesConfig {
    fn default() -> Self {
        Self {
            formats: [
                "%d.%m.%Y", "%Y-%m-%d", "%Y.%m.%d", "%d/%m/%Y", "%d-%m-%Y", "%Y%m%d", "%d.%m.%y",
            ]
            .map(String::from)
            .to_vec(),
            min_year: 1900,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DedupConfig {
    /// Titres jugés peu informatifs (nom de fichier de scanner…) : lors de la fusion
    /// de doublons, un autre titre est préféré.
    pub generic_titles: Vec<String>,
}

impl Default for DedupConfig {
    fn default() -> Self {
        Self {
            generic_titles: vec![
                r"(?i)^(scan|img|image|document|doc|file|fichier)[\s_\-]*\(?\d*\)?(\.\w{2,4})?$"
                    .into(),
                r"(?i)\.(pdf|jpe?g|png|tiff?|heic|docx?|odt|txt)$".into(),
                r"^[A-Za-z]*[0-9_\-]{8,}[A-Za-z0-9_\-]*$".into(),
            ],
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeRule {
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetaTarget {
    Date,
    Correspondent,
    Field,
    Notes,
    Tag,
    Ignore,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataRule {
    pub target: MetaTarget,
    /// Nom du champ personnalisé (cible `field`).
    #[serde(default)]
    pub field: Option<String>,
    /// Type du champ créé s'il n'existe pas (texte par défaut).
    #[serde(default)]
    pub kind: Option<FieldKind>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    /// Valeur identique (casse et accents ignorés).
    #[default]
    Exact,
    /// Valeur commençant par le motif (casse ignorée) ; `${rest}` = la suite.
    Prefix,
    /// Expression régulière ; groupes nommés utilisables dans les modèles.
    Regex,
}

/// Règle appliquée à un tag ou un cabinet. Les modèles acceptent `${0}` (valeur
/// entière), `${rest}` (préfixe) et `${nom}` (groupe nommé de l'expression).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueRule {
    #[serde(rename = "match", default)]
    pub kind: MatchKind,
    pub pattern: String,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub correspondent: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    /// Date du dossier (modèle, ex. « ${date} »).
    #[serde(default)]
    pub folder_date: Option<String>,
    /// La valeur est ignorée (aucune étiquette).
    #[serde(default)]
    pub ignore: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleSource {
    Label,
    Filename,
    /// Le titre Mayan, puis le nom de fichier si le titre ne correspond pas.
    #[default]
    Both,
}

/// Groupes nommés reconnus : `date`, `code`, `correspondent`, `title`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitleRule {
    #[serde(default)]
    pub source: TitleSource,
    pub pattern: String,
    /// Remplace les « _ » par des espaces dans le titre extrait.
    #[serde(default)]
    pub underscores: bool,
}

impl MappingConfig {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("lecture de {}", path.display()))?;
        let config: Self =
            toml::from_str(&raw).with_context(|| format!("analyse de {}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> anyhow::Result<()> {
        if !(self.mayan.url.starts_with("https://") || self.mayan.url.starts_with("http://")) {
            bail!("mayan.url doit commencer par https:// (ou http://)");
        }
        if !(1..=16).contains(&self.mayan.concurrency) {
            bail!("mayan.concurrency doit être compris entre 1 et 16");
        }
        for (name, rule) in &self.metadata {
            if rule.target == MetaTarget::Field
                && rule.field.as_deref().is_none_or(|f| f.trim().is_empty())
            {
                bail!("metadata « {name} » : cible field sans nom de champ (field = \"…\")");
            }
        }
        for (list, rules) in [("tags", &self.tags), ("cabinets", &self.cabinets)] {
            for r in rules {
                if r.kind == MatchKind::Regex {
                    Regex::new(&r.pattern)
                        .with_context(|| format!("{list} : expression « {} »", r.pattern))?;
                }
                let acts = r.ignore
                    || r.tag.is_some()
                    || r.category.is_some()
                    || r.correspondent.is_some()
                    || r.folder.is_some();
                if !acts {
                    bail!(
                        "{list} : la règle « {} » ne fait rien (tag, category, correspondent, folder ou ignore)",
                        r.pattern
                    );
                }
            }
        }
        for t in &self.titles {
            let re = Regex::new(&t.pattern)
                .with_context(|| format!("titles : expression « {} »", t.pattern))?;
            if !re
                .capture_names()
                .flatten()
                .any(|n| ["date", "code", "correspondent", "title"].contains(&n))
            {
                bail!(
                    "titles : « {} » n'a aucun groupe nommé (date, code, correspondent, title)",
                    t.pattern
                );
            }
        }
        for g in &self.dedup.generic_titles {
            Regex::new(g).with_context(|| format!("dedup.generic_titles : « {g} »"))?;
        }
        if self.dates.formats.is_empty() {
            bail!("dates.formats ne peut pas être vide");
        }
        let mut seen = std::collections::HashSet::new();
        for (name, rule) in &self.categories {
            let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
            if n.is_empty() || n.chars().count() > 100 {
                bail!("categories « {name} » : nom de 1 à 100 caractères");
            }
            if !seen.insert(gedeon_core::text::fold(&n)) {
                bail!("categories « {name} » : catégorie déclarée deux fois");
            }
            gedeon_core::catalog::clean_category_description(rule.description.as_deref())
                .map_err(|e| anyhow::anyhow!("categories « {name} » : {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> anyhow::Result<MappingConfig> {
        let c: MappingConfig = toml::from_str(s)?;
        c.validate()?;
        Ok(c)
    }

    const BASE: &str = "[mayan]\nurl = \"https://mayan.example.org\"\ntoken_file = \"/t\"\n";

    #[test]
    fn exemple_fourni_valide() {
        let raw = include_str!("../../../config/mayan.example.toml");
        let c: MappingConfig = toml::from_str(raw).unwrap();
        c.validate().unwrap();
        assert!(!c.tags.is_empty());
    }

    #[test]
    fn refus() {
        assert!(parse(BASE).is_ok());
        assert!(parse("[mayan]\nurl = \"ftp://x\"\ntoken_file = \"/t\"").is_err());
        assert!(parse(&format!("{BASE}[[tags]]\npattern = \"x\"\n")).is_err());
        assert!(
            parse(&format!(
                "{BASE}[[tags]]\nmatch = \"regex\"\npattern = \"(\"\ntag = \"x\"\n"
            ))
            .is_err()
        );
        assert!(parse(&format!("{BASE}[[titles]]\npattern = \"^a\"\n")).is_err());
        assert!(
            parse(&format!(
                "{BASE}[metadata]\n\"N\" = {{ target = \"field\" }}\n"
            ))
            .is_err()
        );
        assert!(parse(&format!("{BASE}[import]\ninconnu = 1\n")).is_err());
    }

    #[test]
    fn section_categories() {
        let c = parse(&format!(
            "{BASE}[categories]\n\"Information\" = {{ description = \"Circulaire d'école\" }}\n\"Quittance\" = {{}}\n"
        ))
        .unwrap();
        assert_eq!(
            c.categories["Information"].description.as_deref(),
            Some("Circulaire d'école")
        );
        assert!(c.categories["Quittance"].description.is_none());
        // Description trop longue, clé inconnue, nom en double (casse et accents
        // ignorés), nom vide : refusés.
        let long = "x".repeat(301);
        assert!(
            parse(&format!(
                "{BASE}[categories]\n\"Information\" = {{ description = \"{long}\" }}\n"
            ))
            .is_err()
        );
        assert!(
            parse(&format!(
                "{BASE}[categories]\n\"Information\" = {{ desc = \"x\" }}\n"
            ))
            .is_err()
        );
        assert!(
            parse(&format!(
                "{BASE}[categories]\n\"Relevé\" = {{}}\n\"releve\" = {{}}\n"
            ))
            .is_err()
        );
        assert!(parse(&format!("{BASE}[categories]\n\" \" = {{}}\n")).is_err());
    }
}
