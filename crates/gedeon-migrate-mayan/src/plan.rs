//! Planification : regroupement des doublons, choix des valeurs et conflits. Les
//! valeurs retenues deviennent des candidats `import` (F-64) ; l'état du document est
//! calculé par Gedeon après sa lecture (OCR, règles, IA).

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use gedeon_core::text::{count_words, fold};
use serde::Serialize;

use crate::mapping::{Candidate, FieldValue, Folder, Mapped, Origin, Rules};
use crate::mayan::MayanDoc;

pub struct Item {
    pub doc: MayanDoc,
    pub mapped: Mapped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteField {
    Category,
    Correspondent,
    Date,
    Info,
}

/// Conflit entre valeurs de Mayan (la valeur écartée devient aussi un candidat
/// `import`) ou remarque sans valeur (gardée dans les notes du document).
#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub field: NoteField,
    pub current: Option<String>,
    pub proposed: Option<String>,
    pub message: String,
}

impl Note {
    fn info(message: String) -> Self {
        Self {
            field: NoteField::Info,
            current: None,
            proposed: None,
            message,
        }
    }

    pub fn describe(&self) -> String {
        match (&self.current, &self.proposed) {
            (Some(c), Some(p)) => format!("{} : « {c} » / « {p} »", self.message),
            (None, Some(p)) => format!("{} : « {p} »", self.message),
            _ => self.message.clone(),
        }
    }
}

/// Document Gedeon à créer (un groupe de documents Mayan identiques).
#[derive(Debug, Clone, Serialize)]
pub struct Planned {
    /// Identifiants Mayan, document retenu en premier.
    pub mayan_ids: Vec<i64>,
    pub checksum: String,
    pub title: String,
    pub category: Option<String>,
    pub correspondent: Option<String>,
    pub date: Option<NaiveDate>,
    #[serde(skip)]
    pub date_origin: Option<Origin>,
    pub notes: String,
    pub fields: Vec<FieldValue>,
    pub tags: BTreeSet<String>,
    pub folders: BTreeSet<Folder>,
    pub review: Vec<Note>,
    #[serde(skip)]
    pub primary: MayanDoc,
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemError {
    pub mayan_ids: Vec<i64>,
    pub title: String,
    pub message: String,
}

fn score(m: &Mapped) -> usize {
    usize::from(!m.generic_title) * 3
        + usize::from(!m.categories.is_empty()) * 2
        + usize::from(!m.correspondents.is_empty()) * 2
        + usize::from(m.dates.iter().any(|d| d.origin != Origin::Created))
        + m.tags.len().min(3)
}

/// Valeur retenue (première candidate du document retenu, sinon des autres) et
/// conflits avec les autres valeurs proposées par Mayan.
fn choose<T: Clone + PartialEq + ToString>(
    group: &[Item],
    get: impl Fn(&Mapped) -> &Vec<Candidate<T>>,
    same: impl Fn(&T, &T) -> bool,
    field: NoteField,
    what: &str,
    review: &mut Vec<Note>,
) -> Option<Candidate<T>> {
    let all: Vec<&Candidate<T>> = group.iter().flat_map(|i| get(&i.mapped).iter()).collect();
    let chosen = all.first().map(|c| (*c).clone())?;
    let mut seen: Vec<T> = vec![chosen.value.clone()];
    for c in all.iter().skip(1) {
        if c.origin == Origin::Created || seen.iter().any(|s| same(s, &c.value)) {
            continue;
        }
        seen.push(c.value.clone());
        review.push(Note {
            field,
            current: Some(chosen.value.to_string()),
            proposed: Some(c.value.to_string()),
            message: format!(
                "{what} différent(e) dans Mayan ({} / {})",
                chosen.from, c.from
            ),
        });
    }
    Some(chosen)
}

/// Regroupe les documents identiques (même empreinte) et prépare les documents à créer.
pub fn plan(items: Vec<Item>, rules: &Rules<'_>) -> (Vec<Planned>, Vec<ItemError>) {
    let mut errors = Vec::new();
    let mut groups: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for item in items {
        match item.doc.file.as_ref().map(|f| f.checksum.clone()) {
            Some(c) if c.len() == 64 && c.bytes().all(|b| b.is_ascii_hexdigit()) => {
                groups.entry(c).or_default().push(item)
            }
            _ => errors.push(ItemError {
                mayan_ids: vec![item.doc.id],
                title: item.mapped.title.clone(),
                message: "aucun fichier exploitable (empreinte absente)".into(),
            }),
        }
    }
    let mut out: Vec<Planned> = groups
        .into_iter()
        .map(|(checksum, mut group)| {
            group.sort_by(|a, b| {
                score(&b.mapped)
                    .cmp(&score(&a.mapped))
                    .then(a.doc.id.cmp(&b.doc.id))
            });
            merge(checksum, group, rules)
        })
        .collect();
    out.sort_by_key(|p| p.primary.id);
    (out, errors)
}

/// Même correspondant : même nom retenu, ou un nom contenu dans l'autre
/// (« Exemple SA » et « Exemple »).
fn same_correspondent(rules: &Rules<'_>, a: &str, b: &str) -> bool {
    let (a, b) = (
        fold(&rules.aliases.canonical(a)),
        fold(&rules.aliases.canonical(b)),
    );
    a == b || count_words(&a, &b) > 0 || count_words(&b, &a) > 0
}

fn merge(checksum: String, group: Vec<Item>, rules: &Rules<'_>) -> Planned {
    let mut review = Vec::new();
    let first = &group[0].mapped;
    let title = if first.generic_title {
        group
            .iter()
            .map(|i| &i.mapped)
            .find(|m| !m.generic_title)
            .unwrap_or(first)
            .title
            .clone()
    } else {
        first.title.clone()
    };
    let same_name = |a: &String, b: &String| fold(a) == fold(b);
    let category = choose(
        &group,
        |m| &m.categories,
        same_name,
        NoteField::Category,
        "catégorie",
        &mut review,
    );
    let correspondent = choose(
        &group,
        |m| &m.correspondents,
        |a: &String, b: &String| same_correspondent(rules, a, b),
        NoteField::Correspondent,
        "correspondant",
        &mut review,
    );
    let date = choose(
        &group,
        |m| &m.dates,
        |a, b| a == b,
        NoteField::Date,
        "date",
        &mut review,
    );

    let mut notes: Vec<String> = Vec::new();
    let mut fields: Vec<FieldValue> = Vec::new();
    let mut tags = BTreeSet::new();
    let mut folders = BTreeSet::new();
    for item in &group {
        for n in &item.mapped.notes {
            if !notes.contains(n) {
                notes.push(n.clone());
            }
        }
        for f in &item.mapped.fields {
            if !fields.iter().any(|x| fold(&x.name) == fold(&f.name)) {
                fields.push(f.clone());
            }
        }
        for t in &item.mapped.tags {
            if !tags.iter().any(|x: &String| fold(x) == fold(t)) {
                tags.insert(t.clone());
            }
        }
        for f in &item.mapped.folders {
            if !folders
                .iter()
                .any(|x: &Folder| fold(&x.title) == fold(&f.title))
            {
                folders.insert(f.clone());
            }
        }
        for issue in &item.mapped.issues {
            review.push(Note::info(format!("Mayan n° {} : {issue}", item.doc.id)));
        }
    }
    if group.len() > 1 {
        let others: Vec<String> = group[1..].iter().map(|i| i.doc.id.to_string()).collect();
        notes.push(format!(
            "Doublons Mayan fusionnés : n° {} (conservé), {}",
            group[0].doc.id,
            others.join(", ")
        ));
    }
    Planned {
        mayan_ids: group.iter().map(|i| i.doc.id).collect(),
        checksum,
        title,
        category: category.map(|c| c.value),
        correspondent: correspondent.map(|c| c.value),
        date_origin: date.as_ref().map(|d| d.origin),
        date: date.map(|d| d.value),
        notes: notes.join("\n\n"),
        fields,
        tags,
        folders,
        review,
        primary: group[0].doc.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MappingConfig;
    use crate::mayan::MayanFile;
    use chrono::{TimeZone, Utc};

    const CONFIG: &str = r##"
[mayan]
url = "https://mayan.example.org"
token_file = "/t"

[document_types]
"Invoices" = { category = "Facture" }
"Contracts" = { category = "Contrat" }

[metadata]
"Date" = { target = "date" }
"Company" = { target = "correspondent" }

[[titles]]
source = "label"
pattern = '^(?P<correspondent>[^:]+?) : .+$'
"##;

    fn doc(id: i64, label: &str, ty: &str, sum: &str, meta: &[(&str, &str)]) -> MayanDoc {
        MayanDoc {
            id,
            label: label.into(),
            description: String::new(),
            created: Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap(),
            doc_type: ty.into(),
            file: Some(MayanFile {
                id: id * 10,
                filename: "scan.pdf".into(),
                mimetype: "application/pdf".into(),
                size: 1,
                checksum: sum.repeat(64 / sum.len()),
            }),
            version_id: None,
            metadata: meta
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect(),
            tags: vec![format!("t{id}")],
            cabinets: vec![],
            file_count: 1,
        }
    }

    #[test]
    fn doublons_fusionnes() {
        let cfg: MappingConfig = toml::from_str(CONFIG).unwrap();
        let rules = Rules::new(&cfg, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()).unwrap();
        let docs = vec![
            doc(1, "scan.pdf", "Other", "a", &[]),
            doc(
                2,
                "Facture électricité",
                "Invoices",
                "a",
                &[("Company", "EDL"), ("Date", "01.02.2020")],
            ),
            doc(3, "Contrat", "Contracts", "a", &[("Date", "03.02.2020")]),
            doc(4, "EDL SA : Seul", "Invoices", "b", &[("Company", "EDL")]),
            doc(5, "Inconnu", "Other", "c", &[]),
        ];
        let mut items: Vec<Item> = docs
            .into_iter()
            .map(|d| Item {
                mapped: rules.map(&d),
                doc: d,
            })
            .collect();
        items[4].doc.file = None;
        let (plans, errors) = plan(items, &rules);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].mayan_ids, vec![5]);
        assert_eq!(plans.len(), 2);

        let p = &plans[0];
        assert_eq!(p.mayan_ids, vec![2, 3, 1]);
        assert_eq!(p.title, "Facture électricité");
        assert_eq!(p.category.as_deref(), Some("Facture"));
        assert_eq!(p.correspondent.as_deref(), Some("EDL"));
        assert_eq!(p.date, NaiveDate::from_ymd_opt(2020, 2, 1));
        assert!(p.tags.contains("t1") && p.tags.contains("t2") && p.tags.contains("t3"));
        let fields: Vec<NoteField> = p.review.iter().map(|n| n.field).collect();
        assert_eq!(fields, vec![NoteField::Category, NoteField::Date]);
        assert!(
            p.notes
                .contains("Doublons Mayan fusionnés : n° 2 (conservé), 3, 1")
        );

        assert_eq!(plans[1].mayan_ids, vec![4]);
        assert!(plans[1].review.is_empty());
    }
}
