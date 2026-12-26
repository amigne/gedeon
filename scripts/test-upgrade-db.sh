#!/bin/sh
# Tests de mise à jour de la base :
# 1. depuis la 0.0.1 : volume créé par postgres:18-alpine et l'image Gedeon 0.0.1, puis
#    relu par l'image pgvector de compose.yaml et migré par l'image testée. Vérifie que
#    les données sont intactes, que l'extension vector est installée et que tous les
#    index B-tree sont cohérents (amcheck) avec la collation glibc ;
# 2. changement de version de pgvector : volume créé par une image pgvector plus
#    ancienne, puis relu par celle de compose.yaml : l'extension est mise à jour
#    (ALTER EXTENSION vector UPDATE) au démarrage de Gedeon.
#
# Aucun port n'est publié : tout passe par un réseau Docker interne.
#
# Variables facultatives :
#   GEDEON_IMAGE      image à tester (obligatoire, par ex. gedeon:e2e construite par
#                     `docker build -t gedeon:e2e -f docker/Dockerfile .`)
#   GEDEON_OLD_IMAGE  image de départ (par défaut : ghcr.io/amigne/gedeon:0.0.1)
#   OLD_DB_IMAGE      base de départ (par défaut : postgres:18-alpine)
#   NEW_DB_IMAGE      base d'arrivée (par défaut : celle de compose.yaml)
#   OLD_VECTOR_IMAGE  pgvector plus ancien (par défaut : pgvector/pgvector:0.8.1-pg18-trixie)
set -eu

cd "$(dirname "$0")/.."
# Pas d'image par défaut : gedeon:local peut désigner une instance de l'utilisateur.
new_image=${GEDEON_IMAGE:?"GEDEON_IMAGE requis (image à tester, par ex. gedeon:e2e)"}
old_image=${GEDEON_OLD_IMAGE:-ghcr.io/amigne/gedeon:0.0.1}
old_db=${OLD_DB_IMAGE:-postgres:18-alpine}
new_db=${NEW_DB_IMAGE:-$(sed -n 's/^ *image: *\(pgvector\/[^ ]*\).*/\1/p' compose.yaml | head -1)}
old_vector=${OLD_VECTOR_IMAGE:-pgvector/pgvector:0.8.1-pg18-trixie}
id=gedeon-upgrade-$$
net=$id
vol=$id
password=upgrade-test
url="postgres://gedeon:$password@$id-db:5432/gedeon"

cleanup() {
    status=$?
    docker rm -f "$id-db" >/dev/null 2>&1 || true
    docker network rm "$net" >/dev/null 2>&1 || true
    docker volume rm "$vol" >/dev/null 2>&1 || true
    exit $status
}
trap cleanup EXIT INT TERM

start_db() {
    docker run -d --name "$id-db" --network "$net" -v "$vol:/var/lib/postgresql" \
        -e POSTGRES_DB=gedeon -e POSTGRES_USER=gedeon -e POSTGRES_PASSWORD=$password \
        "$1" >/dev/null
    i=0
    # pg_isready répond aussi pendant l'initialisation : on attend une vraie requête.
    until docker exec "$id-db" psql -U gedeon -d gedeon -Atc 'SELECT 1' >/dev/null 2>&1; do
        i=$((i + 1))
        [ "$i" -le 60 ] || { docker logs "$id-db"; echo "la base ne démarre pas" >&2; exit 1; }
        sleep 1
    done
    sleep 2
    docker exec "$id-db" psql -U gedeon -d gedeon -Atc 'SELECT 1' >/dev/null
}

psql() {
    docker exec -i "$id-db" psql -q -v ON_ERROR_STOP=1 -U gedeon -d gedeon -At "$@"
}

gedeon() {
    image=$1
    shift
    docker run --rm --network "$net" -e GEDEON_DATABASE__URL="$url" \
        -e GEDEON_SECURITY__SECRET_KEY="$(head -c 32 /dev/urandom | base64)" \
        "$image" "$@"
}

# Index B-tree incohérents (amcheck, avec vérification de toutes les lignes de la table).
corrupt_indexes() {
    psql <<'SQL'
SET client_min_messages = warning;
CREATE EXTENSION IF NOT EXISTS amcheck;
CREATE OR REPLACE FUNCTION pg_temp.check(idx regclass) RETURNS boolean LANGUAGE plpgsql AS $$
BEGIN
    PERFORM bt_index_check(idx, true);
    RETURN true;
EXCEPTION WHEN OTHERS THEN
    RETURN false;
END $$;
SELECT count(*) FROM pg_index i
  JOIN pg_class c ON c.oid = i.indexrelid
  JOIN pg_am a ON a.oid = c.relam AND a.amname = 'btree'
  JOIN pg_namespace n ON n.oid = c.relnamespace AND n.nspname = 'public'
 WHERE NOT pg_temp.check(c.oid);
SQL
}

docker network create --internal "$net" >/dev/null
docker volume create "$vol" >/dev/null

echo "== 1. Base 0.0.1 : $old_db + $old_image"
start_db "$old_db"
gedeon "$old_image" migrate >/dev/null
# Noms variés (majuscules, accents, ligatures) : leur ordre diffère entre musl et glibc.
psql <<'SQL' >/dev/null
INSERT INTO categories (id, name)
SELECT gen_random_uuid(), w || ' ' || g
  FROM unnest(ARRAY['Électricité', 'eau', 'Eau potable', 'école', 'Zèbre', 'zoo', 'Œuvre',
                    'œil', 'Ärzte', 'apéro', 'Assurance', 'âge', 'Impôts', 'impayé',
                    'Ça', 'cadastre', 'Été', 'étude', '_divers', '1er'])
       AS w, generate_series(1, 25) AS g;
INSERT INTO tags (id, name) SELECT gen_random_uuid(), 'T' || name FROM categories;
INSERT INTO correspondents (id, name) SELECT gen_random_uuid(), name FROM categories;
SQL
before=$(psql -c "SELECT count(*) FROM categories")
version_before=$(psql -c "SELECT max(version) FROM _sqlx_migrations")
psql -c "SELECT datlocprovider::text || ' ' || datcollate FROM pg_database WHERE datname = 'gedeon'" | sed 's/^/   collation : /'
echo "   $before catégories, migration $version_before, index incohérents : $(corrupt_indexes)"

echo "== 1 bis. Nouvelle image sur l'ancienne base : refus attendu, sans modification"
if gedeon "$new_image" migrate >/dev/null 2>&1; then
    echo "ÉCHEC : la migration aurait dû échouer sans l'extension vector" >&2
    exit 1
fi
[ "$(psql -c "SELECT max(version) FROM _sqlx_migrations")" = "$version_before" ] ||
    { echo "ÉCHEC : migrations partiellement appliquées" >&2; exit 1; }
echo "   refusé, base inchangée"
docker rm -f "$id-db" >/dev/null

echo "== 2. Même volume relu par $new_db (avant la migration de Gedeon)"
start_db "$new_db"
corrupt=$(corrupt_indexes)
echo "   index incohérents avec la collation glibc : $corrupt"

echo "== 3. Migration par $new_image"
gedeon "$new_image" migrate >/dev/null
after=$(psql -c "SELECT count(*) FROM categories")
vector=$(psql -c "SELECT extversion FROM pg_extension WHERE extname = 'vector'")
corrupt=$(corrupt_indexes)
collversion=$(psql -c "SELECT coalesce(datcollversion, '-') FROM pg_database WHERE datname = 'gedeon'")
echo "   $after catégories, vector $vector, version de collation $collversion, index incohérents : $corrupt"

[ "$after" = "$before" ] || { echo "ÉCHEC : données modifiées" >&2; exit 1; }
[ -n "$vector" ] || { echo "ÉCHEC : extension vector absente" >&2; exit 1; }
[ "$corrupt" = 0 ] || { echo "ÉCHEC : index incohérents après migration" >&2; exit 1; }
# Un nom en double (même casse ignorée) doit toujours être refusé.
if psql -c "INSERT INTO categories (id, name) VALUES (gen_random_uuid(), 'ÉLECTRICITÉ 7')" >/dev/null 2>&1; then
    echo "ÉCHEC : l'index unique ne détecte plus les doublons" >&2
    exit 1
fi
echo "OK : mise à jour depuis la 0.0.1 vérifiée."

echo "== 4. Base créée avec $old_vector, puis image $new_db"
docker rm -f "$id-db" >/dev/null
docker volume rm "$vol" >/dev/null
docker volume create "$vol" >/dev/null
start_db "$old_vector"
gedeon "$new_image" migrate >/dev/null
psql -c "INSERT INTO categories (id, name) VALUES (gen_random_uuid(), 'Avant pgvector')" >/dev/null
old_version=$(psql -c "SELECT extversion FROM pg_extension WHERE extname = 'vector'")
docker rm -f "$id-db" >/dev/null
start_db "$new_db"
stale=$(psql -c "SELECT extversion FROM pg_extension WHERE extname = 'vector'")
gedeon "$new_image" migrate >/dev/null
vector=$(psql -c "SELECT e.extversion || ' ' || a.default_version FROM pg_extension e
                  JOIN pg_available_extensions a ON a.name = e.extname WHERE e.extname = 'vector'")
distance=$(psql -c "SELECT round(('[1,0]'::halfvec <=> '[0,1]'::halfvec)::numeric, 3)")
echo "   vector $old_version, inchangé par la nouvelle image ($stale), puis $vector ; distance $distance"
[ "$old_version" = "$stale" ] || { echo "ÉCHEC : version inattendue" >&2; exit 1; }
# shellcheck disable=SC2086 # two words: installed and available versions
set -- $vector
[ "$1" = "$2" ] || { echo "ÉCHEC : extension vector non mise à jour ($1, attendu $2)" >&2; exit 1; }
[ "$old_version" != "$1" ] || echo "   (même version de pgvector des deux côtés : rien à mettre à jour)"
[ "$distance" = "1.000" ] || { echo "ÉCHEC : opérateur de distance" >&2; exit 1; }
[ "$(psql -c "SELECT count(*) FROM categories WHERE name = 'Avant pgvector'")" = 1 ] ||
    { echo "ÉCHEC : données modifiées" >&2; exit 1; }
echo "OK : mise à jour de l'extension vector vérifiée."
