//! Inventaire de la structure Mayan et squelette de fichier de correspondances.

use std::fmt::Write;

use futures_util::StreamExt;

use crate::config::MayanConfig;
use crate::mayan::{Client, Named};

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

async fn with_counts(
    client: &Client,
    items: Vec<Named>,
    path: impl Fn(i64) -> String,
    concurrency: usize,
) -> Vec<(Named, Option<u64>)> {
    let mut out: Vec<(Named, Option<u64>)> = futures_util::stream::iter(items)
        .map(|n| {
            let p = path(n.id);
            async move {
                let c = client.count(&p).await.ok();
                (n, c)
            }
        })
        .buffer_unordered(concurrency)
        .collect()
        .await;
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.label.cmp(&b.0.label)));
    out
}

/// Produit un fichier de correspondances à compléter, listant les types, métadonnées,
/// tags et cabinets de Mayan avec leur nombre de documents.
pub async fn skeleton(client: &Client, mayan: &MayanConfig) -> anyhow::Result<String> {
    let n = mayan.concurrency;
    let types = with_counts(
        client,
        client.list("document_types/").await?,
        |id| format!("document_types/{id}/documents/"),
        n,
    )
    .await;
    let metadata: Vec<Named> = client.list("metadata_types/").await?;
    let mut metadata: Vec<(String, String)> = metadata
        .into_iter()
        .map(|m| (m.name.clone().unwrap_or_else(|| m.label.clone()), m.label))
        .collect();
    metadata.sort();
    let tags = with_counts(
        client,
        client.list("tags/").await?,
        |id| format!("tags/{id}/documents/"),
        n,
    )
    .await;
    let cabinets = with_counts(
        client,
        client.list("cabinets/").await?,
        |id| format!("cabinets/{id}/documents/"),
        n,
    )
    .await;
    let total = client.count("documents/").await?;

    let mut s = String::new();
    let _ = writeln!(
        s,
        "# Fichier de correspondances Mayan → Gedeon (généré par « gedeon-migrate-mayan inventory »).\n\
         # Il décrit VOTRE installation : ne le versionnez pas. Syntaxe détaillée :\n\
         # config/mayan.example.toml. {total} documents dans Mayan.\n"
    );
    let _ = writeln!(
        s,
        "[mayan]\nurl = {}\ntoken_file = {}",
        quote(&mayan.url),
        quote(&mayan.token_file.to_string_lossy())
    );
    if let Some(ca) = &mayan.ca_file {
        let _ = writeln!(s, "ca_file = {}", quote(&ca.to_string_lossy()));
    }
    if let Some(ip) = &mayan.connect_address {
        let _ = writeln!(s, "connect_address = \"{ip}\"");
    }
    let _ = writeln!(s, "concurrency = {}\n", mayan.concurrency);
    let _ = writeln!(
        s,
        "[import]\ntag = \"from:mayan\"\nunmatched_tags = \"tag\"          # tag | ignore\n\
         unmatched_cabinets = \"folder\"   # folder | tag | ignore\n\
         unmatched_metadata = \"notes\"    # notes | ignore\n\
         date_fallback = \"none\"          # none | created\n"
    );

    let _ = writeln!(
        s,
        "# Type de document → catégorie Gedeon (laisser {{}} pour aucune catégorie).\n[document_types]"
    );
    for (t, c) in &types {
        let _ = writeln!(
            s,
            "{} = {{}}{}",
            quote(&t.label),
            c.map(|c| format!("  # {c} documents")).unwrap_or_default()
        );
    }

    let _ = writeln!(
        s,
        "\n# Métadonnée → cible : date | correspondent | field (+ field = \"Nom\", kind = \"text\") | notes | tag | ignore\n[metadata]"
    );
    for (name, label) in &metadata {
        let comment = if label != name && !label.is_empty() {
            format!("  # {label}")
        } else {
            String::new()
        };
        let _ = writeln!(s, "{} = {{ target = \"notes\" }}{comment}", quote(name));
    }

    let _ = writeln!(
        s,
        "\n# Tags Mayan (nombre de documents). Sans règle, un tag devient une étiquette du même nom.\n\
         # Exemples de règles : voir config/mayan.example.toml.\n#"
    );
    for (t, c) in &tags {
        let _ = writeln!(
            s,
            "#   {}{}",
            quote(&t.label),
            c.map(|c| format!("  ({c})")).unwrap_or_default()
        );
    }
    let _ = writeln!(
        s,
        "\n# Cabinets Mayan (nombre de documents). Sans règle, un cabinet devient un dossier.\n#"
    );
    for (t, c) in &cabinets {
        let path = t.full_path.clone().unwrap_or_else(|| t.label.clone());
        let _ = writeln!(
            s,
            "#   {}{}",
            quote(&path),
            c.map(|c| format!("  ({c})")).unwrap_or_default()
        );
    }
    Ok(s)
}
