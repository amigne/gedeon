# Sécurité

## Signaler une vulnérabilité

Ne publiez pas de ticket public. Utilisez le **signalement privé** de GitHub : onglet
**Security** du dépôt, puis **Report a vulnerability**. Décrivez la version concernée, les
étapes pour reproduire et l'impact. Vous recevrez une réponse sous quatorze jours.

Seule la dernière version publiée reçoit des correctifs.

## Modèle de menace

Gedeon est conçu pour un foyer, sur un réseau local, derrière HTTPS. Il protège contre :

- un appareil du réseau local, ou un visiteur du Wi-Fi, qui tente de se connecter ou
  d'exploiter l'interface ;
- un membre du foyer qui dépasse son rôle : un lecteur qui modifie, un éditeur qui
  administre ;
- un document piégé : HTML, script ou exécutable déguisé, nom de fichier hostile ;
- un courriel falsifié envoyé à une boîte surveillée ;
- le vol d'une sauvegarde ou du disque de sauvegarde.

Il ne protège pas contre :

- un administrateur de la machine hôte, ou toute personne ayant accès à Docker ;
- la compromission de la VM : les documents sont stockés en clair sur le disque, pour
  rester lisibles sans Gedeon. Chiffrez le disque de la VM au niveau de l'hyperviseur si
  nécessaire.

## Mesures en place

**Authentification et sessions**

- Mots de passe hachés avec Argon2id. 12 caractères au minimum, identifiant interdit dans
  le mot de passe.
- Double authentification TOTP facultative. La désactiver demande le mot de passe et un
  code valide. En cas de perte du téléphone, un administrateur de la machine la désactive
  en ligne de commande. Un code ne sert qu'une fois.
- Limitation des essais **échoués** : 10 par adresse IP et 100 par préfixe /64 en IPv6,
  sur 5 minutes. Les connexions réussies ne comptent pas, et un navigateur qui présente
  un cookie d'appareil connu du compte n'est pas limité. La limitation couvre aussi la
  vérification du mot de passe actuel et la confirmation de la double authentification.
- Verrouillage temporaire après 5 échecs (1 minute, puis le double à chaque échec, une
  heure au plus), oublié 24 h après le dernier échec. Il porte sur le couple (compte,
  adresse d'origine) : adresse IPv4, ou préfixe /64 en IPv6. Un inconnu qui essaie des
  mots de passe ne bloque que sa propre adresse, pas l'utilisateur légitime.
- Appareils connus : un navigateur qui s'est déjà connecté avec succès à un compte garde
  un cookie (un an), avec son propre compteur d'échecs, indépendant de son adresse. Un
  jeton présenté mais inconnu du compte n'est jamais adopté : un nouveau est émis. Un
  changement ou une réinitialisation du mot de passe oublie tous les appareils connus du
  compte. Chaque verrouillage est inscrit au journal d'audit, avec l'adresse d'origine.
- Après 5 mots de passe actuels ou codes faux (changement de mot de passe, double
  authentification), la session est fermée : une session volée ne permet pas de
  chercher le mot de passe, ni le code qui désactive la double authentification.
- Au plus 4 vérifications de mot de passe (Argon2id) simultanées : une rafale de
  connexions ne peut pas épuiser la mémoire.
- Activation de la double authentification : la confirmation expire après 10 minutes et
  est abandonnée après 5 codes faux.
- Cookie de session `HttpOnly`, `Secure`, `SameSite=Strict`. Expiration après inactivité
  et durée maximale. Sessions révocables depuis **Mon compte**. Une reconnexion ferme
  l'ancienne session du navigateur ; un changement de mot de passe ou de double
  authentification renouvelle le jeton de la session courante.
- Derrière un reverse proxy de confiance (`trust_forwarded_for`), l'adresse du client
  est la dernière valeur du dernier en-tête `X-Forwarded-For`.
- Jeton anti-CSRF exigé sur toute requête qui modifie des données, envoi d'e-mail compris.

**Autorisations**

- Rôles lecteur, éditeur et administrateur, vérifiés côté serveur avant toute lecture de
  la requête.
- Un test automatique vérifie chaque route qui modifie des données ; il échoue si une route
  du code manque à sa liste.
- Un administrateur ne réinitialise ni son propre mot de passe ni sa propre double
  authentification par l'administration des comptes : il passe par **Mon compte**, qui
  demande le mot de passe actuel. Réinitialiser le mot de passe ou retirer la double
  authentification d'un compte ferme toutes ses sessions.

**Documents**

- Type de chaque fichier détecté par son contenu. Les exécutables et le HTML sont refusés.
- Noms de fichiers assainis.
- Téléchargements servis avec `Content-Disposition`, `X-Content-Type-Options: nosniff` et
  une CSP `sandbox`. Chaque chemin de fichier, version OCR comprise, est construit à
  partir d'un nom validé (ni `/`, ni `\`, ni point initial), même lu en base.
- Un fichier retiré d'un document part dans la corbeille comme un document à part
  (restaurable pendant le délai de la corbeille) ; le journal d'audit garde son nom et
  son empreinte.

**Interface**

- CSP stricte, sans script ni style en ligne (ni élément `<style>`, ni attribut
  `style=`) et sans `unsafe-*` ; les scripts de démarrage de SvelteKit sont autorisés
  par leur empreinte SHA-256. Un test de bout en bout échoue à toute violation de la CSP
  sur les pages principales.
- HSTS (`Strict-Transport-Security: max-age=31536000`, sans `includeSubDomains`) dès que
  le cookie de session est réservé à HTTPS (`session.cookie_secure`, par défaut) ; un
  en-tête posé par le reverse proxy reste prioritaire.
- `frame-ancestors 'none'`, `X-Frame-Options: DENY` et `Referrer-Policy: no-referrer`.

**Sources automatiques**

- IMAP en TLS uniquement, liste d'expéditeurs autorisés. Mot de passe chiffré, jamais
  réaffiché ; il doit être ressaisi si le serveur, le port ou l'identifiant change : un
  administrateur (ou une session volée) ne peut pas l'envoyer vers un autre serveur.
- Authentification de l'expéditeur : seul l'en-tête `Authentication-Results` du serveur
  de réception compte, analysé selon la RFC 8601 (commentaires et guillemets compris).
  C'est celui du **serveur de confiance** réglé sur la source (le premier dont
  l'identifiant, l'authserv-id, correspond), ou à défaut le plus haut du message. Les
  autres, que l'expéditeur peut écrire lui-même, sont ignorés ; un en-tête illisible
  rencontré avant celui du serveur de confiance fait refuser le message (on ne passe pas
  à un en-tête plus bas). Un message à plusieurs en-têtes `From`, ou à plusieurs
  adresses dans son `From`, est refusé.
- Par défaut (réglage « Exiger un expéditeur authentifié » de chaque boîte, activé à la
  création et modifiable par un administrateur, changement journalisé), un message n'est importé
  que si cet en-tête l'authentifie pour le domaine de son `From` : `dmarc=pass` dont
  `header.from` est ce domaine, ou `spf=pass` dont `smtp.mailfrom` est aligné, ou
  `dkim=pass` dont `header.d` est aligné (même domaine ou sous-domaine l'un de l'autre).
  Un `From` falsifié envoyé depuis un domaine dont le SPF est valide est donc refusé,
  de même qu'un message sans verdict du serveur de réception. Dans tous les cas, un
  message est refusé si l'en-tête indique `dmarc=fail`, `dmarc=pass` pour un autre
  domaine que celui du `From`, ou `spf=fail`/`softfail` sans signature DKIM alignée.
- Limites : réglage désactivé (expéditeurs légitimes sans
  signature DKIM ni SPF aligné), un message sans verdict, ou authentifié pour un autre
  domaine sans politique DMARC, est accepté : la liste des expéditeurs autorisés reste
  alors la seule protection contre un `From` falsifié. Sans serveur de confiance réglé,
  le premier en-tête n'est fiable que si le serveur de réception en ajoute toujours un ;
  et un serveur de confiance qui ne retire pas les en-têtes portant son propre
  identifiant (RFC 8601, § 5) peut laisser passer un faux en-tête quand il n'en ajoute
  pas. L'alignement ne consulte pas la liste des suffixes publics.
- Dossiers surveillés : aucun lien symbolique suivi. Le sous-dossier (et chacun de ses
  composants sous la racine) ne doit pas être un lien : il est ouvert composant par
  composant, chacun relativement au précédent et sans suivre de lien, ce qui ne laisse
  aucune fenêtre entre contrôle et ouverture ; les fichiers sont ouverts avec
  `O_NOFOLLOW` puis contrôlés sur le descripteur ouvert (fichier régulier, taille et dates
  inchangées depuis le contrôle, puis de nouveau avant son retrait) ; `erreurs/` et `doublons/` sont refusés s'ils sont des
  liens ; la mise de côté n'écrase jamais un fichier (`renameat2(RENAME_NOREPLACE)`).

**Envoi d'e-mails**

- SMTP en TLS uniquement : TLS implicite ou STARTTLS obligatoire. Sans STARTTLS proposé
  par le serveur, rien n'est envoyé, identifiants compris.
- Objet, nom de l'expéditeur et adresses refusés s'ils contiennent un retour à la ligne
  ou un caractère de contrôle ; noms de pièces jointes assainis. Pas d'injection
  d'en-tête.
- 10 destinataires, 50 documents et une taille totale configurable au plus par envoi ;
  20 envois par heure et par compte, un seul à la fois par compte et deux en tout (des
  requêtes simultanées ne contournent pas la limite). Chaque envoi est journalisé
  (destinataires, documents, taille).
- Mot de passe SMTP chiffré, jamais réaffiché ; il doit être ressaisi si le serveur, le
  port ou l'identifiant change : un administrateur (ou une session volée) ne peut pas
  l'envoyer vers un autre serveur.
- Rappels d'échéances envoyés seulement à l'adresse du compte concerné ; alertes aux
  seuls administrateurs actifs. Un seul worker envoie à la fois (verrou en base).

**Recherche par le sens** (désactivée par défaut)

- Modèle exécuté localement : aucun texte de document ni question ne sort de la machine.
- Fichiers du modèle téléchargés une fois en HTTPS (redirections vers HTTPS seulement ;
  HTTP accepté uniquement vers la machine locale), à une révision figée, puis vérifiés
  par leur taille et leur empreinte SHA-256 inscrites dans le code. Un fichier différent
  (miroir compromis, copie altérée) est refusé et supprimé, quelle que soit sa source.
- ONNX Runtime est lié statiquement au binaire ; ses binaires officiels sont vérifiés
  par empreinte à la compilation.

**Classification par l'IA** (désactivée par défaut) : nouvelle sortie de données

- Seule fonction qui envoie du contenu de document hors de la machine : le texte lu
  (OCR), tronqué à un plafond réglable, le titre et les noms du catalogue (catégories,
  champs, correspondants et alias, étiquettes) partent chez le fournisseur (Anthropic).
  Jamais le fichier ni ses images, sauf relecture des pages (ci-dessous).
- **Relecture des pages par l'IA** (réglage distinct, désactivé par défaut) : l'image des
  pages choisies (JPEG regénéré, 1568 pixels au plus, sans métadonnées) part chez le
  fournisseur, seulement sur action d'un éditeur, document par document, après un
  aperçu qui l'annonce ; 20 pages et 20 relectures par heure et par compte au plus.
- **Reprise par lots** (réglage distinct, désactivé par défaut, administrateurs) : le
  texte des documents **non confirmés** choisis par les filtres de l'aperçu (tous, quelle
  que soit leur origine, pas seulement le fonds migré `from:mayan`), dont l'aperçu donne
  le nombre, part par lots (API Message Batches) ; résultats
  relevés par identifiant de lot et de document, gardés 29 jours chez le fournisseur ;
  ils deviennent des candidats de l'IA (documents non confirmés seulement), écrits dans
  la fiche. Un document migré n'est auto-confirmé que si sa catégorie et son
  correspondant sont appuyés par une valeur de Mayan concordante (ou une autre preuve
  indépendante du texte), jamais par l'IA seule.
- Activée seulement par un administrateur, avec sa propre clé d'API ; proposition
  automatique limitée aux documents arrivés depuis l'activation, documents migrés après
  celle-ci compris (le fonds déjà présent est exclu) ; proposition manuelle réservée aux
  éditeurs, 60 par heure et par compte.
- HTTPS obligatoire vers le fournisseur (HTTP refusé, sauf vers la machine locale pour
  les essais ; l'adresse est analysée, une partie « utilisateur:mot de passe » est
  refusée) ; racines de confiance intégrées ; aucune redirection suivie (la clé ne
  peut pas être renvoyée vers un autre hôte).
- Clé d'API chiffrée en base par la clé maîtresse ; jamais renvoyée par l'API, ni écrite
  dans les journaux ou les messages d'erreur.
- Plafond de dépense mensuel (coût maximal réservé avant chaque appel, majoré d'un token
  par octet du texte envoyé). Une requête restée sans réponse (délai dépassé) n'est pas
  renvoyée automatiquement : elle a pu être facturée, son coût maximal est compté. Une
  réservation jamais régularisée (arrêt pendant l'appel) est comptée comme dépensée. Un
  lot dont la création n'est pas confirmée est retrouvé chez le fournisseur plutôt que
  renvoyé ; un lot introuvable est compté à son coût réservé.
- Un appel à la fois par compte pour les propositions et les relectures manuelles ;
  refus d'une proposition sur un document classé ou en cours de traitement.
- Chaque envoi est journalisé (document, fournisseur, modèle, tokens, coût), sans le
  texte envoyé ni la réponse.
- Le texte du document et son titre sont encadrés et signalés au modèle comme une donnée,
  jamais une instruction ; normalisés en NFKC, sans caractères de format invisibles, toute
  balise fermante qu'ils contiendraient est neutralisée (pleine chasse, chevrons
  voisins comme « ‹ » ou « « », sosies de « / » comme « ∕ » ou « ⁄ », et marques
  invisibles intercalées compris). Les noms du catalogue le sont de même (`<catalogue>`) : un
  correspondant créé d'après un document ne reçoit pas les alias proposés par l'IA,
  aucun alias ne peut reprendre le nom ou l'alias d'un autre correspondant, ni
  aucun nom l'alias d'un autre (comparaison sans accents, casse ni espaces), et un correspondant
  créé automatiquement n'est recherché par son nom dans le texte qu'une fois revu par
  un humain. La réponse est validée strictement (schéma JSON, références au catalogue
  existant, valeurs des champs). Elle devient un candidat de l'IA, écrit dans la fiche
  du document (sauf document confirmé), qui peut contribuer à l'**auto-confirmation**
  (ci-dessous) : un document piégé peut fausser un classement, jamais supprimer, découper
  ni déclencher une autre action.
- **Auto-confirmation** (activée par défaut, réglable et désactivable par un
  administrateur) : un document passe `auto-confirmé` sans validation humaine quand la
  catégorie, le correspondant, la date et les champs obligatoires atteignent le seuil
  (85 % par défaut, 30 points d'avance). L'IA seule (75 % au niveau élevé) n'y suffit pas
  avec les réglages par défaut (un administrateur qui fixe le niveau élevé de l'IA au
  seuil ou au-dessus, 85 % par défaut, lui permet d'auto-confirmer seule un document :
  ce réglage, réservé aux administrateurs et inscrit au journal, lève la garantie qui
  suit),
  ni son accord avec une méthode de Gedeon qui lit le même texte (nom reconnu, catégorie
  habituelle, documents semblables) : la catégorie et le correspondant doivent aussi être
  appuyés par une preuve indépendante du texte lu par l'IA — règle de l'utilisateur,
  QR-facture, import (Mayan) ou humain. La source d'arrivée (dossier surveillé, boîte
  e-mail) ne fixe que des étiquettes : elle n'appuie ni la catégorie ni le correspondant. Exception : la date, toujours
  lue dans le texte, est acceptée sur l'accord de l'IA et de l'extraction. Risque résiduel
  assumé : un document piégé qui déclenche une règle (texte maîtrisé par l'expéditeur) et
  oriente l'IA, ou qui porte une fausse date chez le bon correspondant, peut être classé
  sans passer sous les yeux de l'utilisateur. Le tirage « à contrôler » (100 % des
  premiers documents, puis 10 %, puis 2 %) et le garde-fou (auto-confirmation suspendue
  au-delà de 5 % d'erreurs) en limitent la portée ; les documents auto-confirmés restent
  distingués des documents confirmés. La QR-facture fait l'objet d'un risque accepté,
  décrit dans **Limites connues**.

**Secrets**

- Clé d'API du fournisseur d'IA, secrets TOTP et mots de passe IMAP et SMTP chiffrés en base (ChaCha20-Poly1305) par une clé
  maîtresse hors de la base.
- Chaque secret chiffré est lié à son emplacement (table, colonne et ligne, en donnée
  associée) : recopié ailleurs dans la base, il ne se déchiffre plus. Les secrets écrits
  par une version antérieure sont rechiffrés une fois, au démarrage.
- Mots de passe, clé d'API et secrets masqués dans l'affichage de débogage : ils
  n'apparaissent pas dans les journaux, même en cas de panique.

**Sauvegardes**

- Chiffrées avec age par clé publique, post-quantique recommandée. La clé privée ne
  réside jamais sur le serveur.
- age n'authentifie pas l'émetteur d'une archive : quiconque connaît la clé publique peut
  en fabriquer une. Avant d'importer, la restauration affiche la date et la version
  déclarées par l'archive (débarrassées des caractères de contrôle), le nombre de
  documents réellement importés, ses comptes administrateurs et l'**empreinte SHA-256**
  de l'archive, et demande confirmation. Le worker journalise cette empreinte à la
  création de chaque archive (« sauvegarde terminée ») : notée sur un autre support, elle
  permet de reconnaître une archive substituée, ce que la date et les identifiants
  (reproductibles par l'auteur d'une archive forgée) ne permettent pas. N'en restaurez
  qu'une venue d'un emplacement de confiance. Avant la confirmation, rien n'est écrit hors
  de la cible : la clé maîtresse (`--key-out`) et la configuration (`--config-out`, 1 Mio
  au plus) sont écrites après ; le volume extrait est borné par la place libre. La reconstruction (`gedeon rebuild`) redétecte le type de
  chaque fichier d'après son contenu au lieu de croire `metadata.json`.
- L'export en clair de la base, le temps de la sauvegarde ou de la restauration, est
  écrit dans un dossier de travail en 0700 (fichiers en 0600), supprimé ensuite ou, après
  un arrêt brutal, au démarrage suivant du worker.

**Conteneurs**

- Utilisateur non privilégié, système de fichiers en lecture seule.
- Toutes les capacités retirées, `no-new-privileges`.
- Base de données sur un réseau interne, sans accès extérieur. Son image est fixée par
  sa version et son empreinte SHA-256 dans `compose.yaml` et la CI : une étiquette
  republiée (image compromise) n'est jamais récupérée en silence.
- Image de Gedeon construite sur des images de base (Node.js, Rust, Debian) fixées par
  leur empreinte dans `docker/Dockerfile`, mises à jour par Dependabot. pnpm est installé
  par Corepack et vérifié par l'empreinte SHA-512 du champ `packageManager`.
- Écoute par défaut sur `127.0.0.1` seulement.
- Mémoire plafonnée (`mem_limit` : 1 Go pour le serveur web, 4 Go pour le worker) et
  512 processus au plus par conteneur (`pids_limit`).
- Outils externes (OCR, rendu PDF, HEIC) lancés sous `prlimit` : 2 Gio de mémoire par
  processus (RLIMIT_DATA) et temps de calcul égal au délai. Images de plus de 100 Mpx
  refusées d'après leur en-tête, avant tout décodage (pour un TIFF, chaque page est
  mesurée, et une page aux dimensions illisibles fait refuser le fichier) ; rendu des
  pages pour la QR-facture limité à 16 Mpx quelle que soit la taille déclarée de la page
  (la boîte rendue est celle qui est mesurée, la `CropBox`), et décodage de ce rendu
  borné à 64 Mio.
- Fichiers texte jugés sur leur contenu entier : un octet nul ou un caractère de
  contrôle, n'importe où dans le fichier, le fait refuser.

**Traçabilité**

- Journal d'audit : connexions, échecs, comptes, droits, suppressions, sauvegardes et
  restaurations.

**Développement**

- `unsafe` interdit dans le code Rust.
- Dépendances auditées à chaque modification (`cargo audit`, en version fixée, et
  `pnpm audit`). Exceptions et avis « non maintenu » justifiés dans `.cargo/audit.toml`.
- Actions GitHub épinglées par empreinte de commit, mises à jour par Dependabot.
- Tests de bout en bout dans un navigateur.

## Limites connues

- **Analyse des fichiers déposés.** Gedeon ne fait pas d'antivirus. Les PDF sont analysés
  par des outils externes : `ocrmypdf`, Tesseract, Poppler. Ils s'exécutent dans le
  conteneur du worker, sans droits particuliers, avec un délai maximal et une taille de
  fichier plafonnée. Leur mémoire et leur temps de calcul sont bornés (voir
  **Conteneurs**) : un fichier piégé fait échouer son traitement, pas l'hôte.
- **Aperçu des PDF.** L'aperçu passe par le lecteur PDF intégré du navigateur. Il est
  autorisé dans les pages de Gedeon uniquement (`frame-ancestors 'self'`).
- **Envoi par les lecteurs.** Le cahier des charges autorise les lecteurs à envoyer des
  documents par e-mail, à n'importe quelle adresse. Un compte compromis peut donc faire
  sortir des documents, dans la limite du débit autorisé ; le journal d'audit en garde la
  trace. Réservez les comptes aux personnes de confiance.
- **Données envoyées au fournisseur d'IA.** Une fois la classification activée, le texte
  des nouveaux documents (données personnelles comprises : nom, adresse, numéro
  d'assuré, IBAN…) est traité par le fournisseur selon ses propres conditions. Lisez-les
  avant d'activer ; Gedeon ne peut pas les garantir. Désactivez la fonction pour arrêter
  tout envoi. La relecture des pages envoie en plus des images : tout ce qui est visible
  sur la page (signature, photo, numéros) part, y compris ce que l'OCR n'avait pas lu.
- **Authentification des courriels.** Le contrôle de l'expéditeur dépend des en-têtes
  `Authentication-Results` du serveur de réception. Sans ces en-têtes, seule l'adresse
  `From`, falsifiable, est vérifiée. Réservez la boîte surveillée à Gedeon et gardez sa
  liste d'expéditeurs courte.

- **QR-facture, preuve à 100 % (risque accepté).** La QR-facture est lue sans OCR : son
  contenu (créancier, IBAN, montant) est exact, mais il est choisi par celui qui l'émet.
  Gedeon la compte comme une preuve sûre (100 %, réglable) : le correspondant dont le nom
  ou un alias est identique au créancier est retenu, sans vérifier que l'IBAN lui est déjà
  connu, et le document peut être auto-confirmé avec ce seul appui pour le
  correspondant. Une règle IBAN se déclenche sur n'importe quel IBAN du texte, même si la
  QR-facture désigne un autre compte. Un document piégé peut donc être classé chez un
  correspondant connu, avec un rappel d'échéance, alors que sa QR-facture désigne le
  compte d'un tiers. La fiche peut aussi réafficher le code à scanner (« Afficher le QR
  de paiement ») : une fausse facture classée chez un correspondant connu paraît alors
  plus crédible. La fenêtre avertit donc que Gedeon n'a pas vérifié le compte du
  créancier, et le code n'est proposé que si son contenu est strictement conforme et
  correspond aux données montrées. Ce risque est accepté : Gedeon n'exécute aucun
  paiement, et vérifier le bénéficiaire reste l'affaire de la personne qui paie, dans
  son application bancaire. Pour le réduire : baissez la confiance de la QR-facture dans les
  réglages du classement, ou gardez une liste d'expéditeurs courte (voir
  **Authentification des courriels**).

## Recommandations de déploiement

Voir [Installation](docs/users/fr/installation.md) :

- HTTPS obligatoire ;
- pas d'exposition sur Internet, utilisez un VPN ;
- double authentification pour les administrateurs ;
- sauvegardes copiées hors du serveur ;
- mises à jour régulières de Gedeon, de l'image et de la VM.
