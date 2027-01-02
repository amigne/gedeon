// Parcours principaux dans un vrai navigateur, contre une instance complète
// (serveur, worker avec OCR, PostgreSQL). Données entièrement fictives.

import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { crawlWithoutCspViolation, watchCsp } from './csp';
import { dayInZone, qrBillModules, qrBillPdf, textPdf, unique } from './fixtures';

const ADMIN = process.env.GEDEON_E2E_USER ?? 'e2e';
const PASSWORD = process.env.GEDEON_E2E_PASSWORD ?? '';

test.beforeAll(() => {
	if (!PASSWORD) throw new Error('GEDEON_E2E_PASSWORD manquant (lancer via scripts/e2e.sh)');
});

async function login(page: Page, username: string, password: string) {
	await page.goto('/connexion');
	await page.getByLabel('Identifiant').fill(username);
	await page.getByLabel('Mot de passe').fill(password);
	await page.getByRole('button', { name: 'Se connecter' }).click();
	await expect(page.getByRole('button', { name: 'Déconnexion' })).toBeVisible();
}

test('connexion : refus, puis accès et déconnexion', async ({ page }) => {
	const violations = watchCsp(page);
	// Sans session, l'application renvoie vers la page de connexion.
	await page.goto('/documents');
	await expect(page).toHaveURL(/\/connexion$/);

	// Pas de pied de page (donc pas de version) avant la connexion.
	await expect(page.getByRole('contentinfo')).toHaveCount(0);

	await page.getByLabel('Identifiant').fill(ADMIN);
	await page.getByLabel('Mot de passe').fill('mauvais mot de passe');
	await page.getByRole('button', { name: 'Se connecter' }).click();
	await expect(page.getByRole('alert')).toContainText('identifiants invalides');

	await login(page, ADMIN, PASSWORD);
	await expect(page.getByRole('heading', { level: 1 })).toContainText('Bonjour');

	// Pied de page commun (issue #117) : version du serveur, code source, licence ; en bas
	// de la fenêtre sur une page courte.
	const { version } = await (await page.request.get('/api/v1/version')).json();
	const footer = page.getByRole('contentinfo');
	for (const path of ['/', '/dossiers', '/compte']) {
		await page.goto(path);
		await expect(footer.getByRole('link', { name: `Gedeon ${version}` })).toBeVisible();
	}
	await expect(footer.getByRole('link', { name: 'Code source' })).toHaveAttribute('href', /github\.com/);
	await expect(footer.getByRole('link', { name: 'AGPL-3.0' })).toBeVisible();
	await page.goto('/dossiers');
	await expect(footer).toBeVisible();
	const box = await footer.boundingBox();
	expect(box!.y + box!.height).toBeGreaterThanOrEqual(page.viewportSize()!.height - 1);
	// Version illisible : « Gedeon » sans numéro ni erreur.
	await page.route('**/api/v1/version', (r) => r.abort());
	await page.goto('/compte');
	await expect(footer.getByRole('link', { name: 'Gedeon', exact: true })).toBeVisible();
	await expect(page.getByRole('alert')).toHaveCount(0);
	await page.unroute('**/api/v1/version');
	await page.setViewportSize({ width: 390, height: 800 });
	await page.goto('/');
	await expect(footer.getByRole('link', { name: `Gedeon ${version}` })).toBeVisible();
	await page.setViewportSize({ width: 1280, height: 720 });
	await page.goto('/dossiers');
	await expect(footer.getByRole('link', { name: `Gedeon ${version}` })).toBeVisible();

	// Pages principales sans violation de la CSP (même session : la limitation des
	// tentatives compte aussi les connexions réussies).
	await crawlWithoutCspViolation(page, violations);

	await page.goto('/');
	await page.getByRole('button', { name: 'Déconnexion' }).click();
	await expect(page).toHaveURL(/\/connexion$/);
	// La session est bien fermée côté serveur.
	const me = await page.request.get('/api/v1/auth/me');
	expect(me.status()).toBe(401);
});

test('dépôt, traitement, classement, recherche, téléchargement, corbeille et fichier texte', async ({ page }) => {
	const word = unique('Zorglub');
	const title = `facture ${word}`;
	await login(page, ADMIN, PASSWORD);

	// Dépôt depuis l'accueil : le sélecteur natif est caché, le bouton l'ouvre.
	await page.goto('/');
	await expect(page.getByRole('button', { name: 'choisissez-les' })).toBeVisible();
	await expect(page.locator('input[type="file"]')).toBeHidden();
	const chooser = page.waitForEvent('filechooser');
	await page.getByRole('button', { name: 'choisissez-les' }).click();
	await chooser;
	await page.locator('input[type="file"]').setInputFiles({
		name: `${title}.pdf`,
		mimeType: 'application/pdf',
		buffer: textPdf([
			'Garage Fictif SA, Rue des Essais 1, 1000 Lausanne',
			`Facture ${word}`,
			'Date : 14.03.2025',
			'Total CHF 123.45'
		])
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();
	await page.getByRole('link', { name: 'Classer maintenant' }).click();

	// Fin du traitement : texte extrait affiché et date proposée.
	await expect(page.getByText(/Texte extrait \(/)).toBeVisible({ timeout: 90_000 });
	await page.getByText(/Texte extrait \(/).click();
	await expect(page.locator('pre')).toContainText(word);
	await expect(page.getByLabel(/Date du document/)).toHaveValue('2025-03-14');

	// Classement.
	await page.getByLabel('Titre').fill(`Facture garage ${word}`);
	await page.getByLabel(/^Catégorie/).selectOption({ label: 'Facture' });
	const saved = page.waitForResponse((r) => r.request().method() === 'POST' && r.url().endsWith('/confirm'));
	await page.getByRole('button', { name: 'Valider et suivant' }).click();
	expect((await saved).status()).toBe(200);

	// Recherche plein texte depuis la liste.
	await page.goto('/documents');
	await page.getByPlaceholder(/^Rechercher/).fill(word);
	await page.getByRole('button', { name: 'Rechercher' }).click();
	const link = page.getByRole('link', { name: `Facture garage ${word}` });
	await expect(link).toBeVisible();
	await link.click();
	await page.waitForURL(/\/documents\/[0-9a-f-]{36}/);

	// Téléchargement de l'original : contenu identique, servi en pièce jointe.
	const docId = page.url().split('/documents/')[1].split('?')[0];
	const detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.status).toBe('confirmed');
	expect(detail.confirmed_by).toBeTruthy();
	expect(detail.document_date).toBe('2025-03-14');
	const fileId = detail.files[0].id;
	const res = await page.request.get(`/api/v1/documents/${docId}/files/${fileId}/content?download=true`);
	expect(res.status()).toBe(200);
	expect(res.headers()['content-disposition']).toMatch(/^attachment;/);
	expect(res.headers()['x-content-type-options']).toBe('nosniff');
	expect((await res.body()).subarray(0, 5).toString()).toBe('%PDF-');

	// Renvoyer à classer, puis Valider depuis la fiche (F-64).
	await expect(page.locator('.state .badge').first()).toHaveText('Confirmé');
	await page.getByRole('button', { name: 'Renvoyer à classer' }).click();
	await expect(page.getByText('Document renvoyé à classer.')).toBeVisible();
	await expect(page.locator('.state .badge').first()).toHaveText('Non confirmé');
	let state = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(state.status).toBe('unconfirmed');
	expect(state.returned).toBe(true);
	// Propositions remplacées par la validation : historique replié.
	await expect(page.getByText(/^Historique des propositions \(\d+\)/)).toBeVisible();
	const confirmed = page.waitForResponse((r) => r.request().method() === 'POST' && r.url().endsWith('/confirm'));
	await page.getByRole('button', { name: 'Valider', exact: true }).click();
	expect((await confirmed).status()).toBe(200);
	await expect(page.locator('.state .badge').first()).toHaveText('Confirmé');

	// Valider en lot depuis la liste.
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const back = await page.request.post(`/api/v1/documents/${docId}/unconfirm`, {
		headers: { 'x-csrf-token': me.csrf_token }
	});
	expect(back.status()).toBe(200);
	await page.goto(`/documents?q=${word}`);
	await page.getByLabel(`Sélectionner Facture garage ${word}`).check();
	await page.getByLabel('État', { exact: true }).selectOption('confirm');
	await page.getByRole('button', { name: 'Appliquer' }).click();
	await expect
		.poll(async () => (await (await page.request.get(`/api/v1/documents/${docId}`)).json()).status)
		.toBe('confirmed');
	state = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(state.returned).toBe(false);
	await page.goto(`/documents/${docId}`);

	// Corbeille puis restauration.
	await page.getByRole('button', { name: 'Mettre à la corbeille' }).click();
	await page.getByRole('dialog').getByRole('button', { name: 'Mettre à la corbeille' }).click();
	await expect(page.getByRole('button', { name: 'Restaurer' })).toBeVisible();
	await page.getByRole('button', { name: 'Restaurer' }).click();
	await expect(page.getByRole('button', { name: 'Mettre à la corbeille' })).toBeVisible();

	await latin1Text(page);
});

test('compte lecteur : consultation seule', async ({ page, browser }) => {
	const username = unique('lecteur');
	const password = 'une phrase de passe e2e assez longue';
	await login(page, ADMIN, PASSWORD);

	// Un document à consulter.
	const word = unique('Lecture');
	await page.goto('/');
	await page.locator('input[type="file"]').setInputFiles({
		name: `note ${word}.txt`,
		mimeType: 'text/plain',
		buffer: Buffer.from(`Note fictive ${word}`)
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();

	// Création du compte par l'administrateur.
	await page.goto('/admin/utilisateurs');
	await page.getByRole('button', { name: 'Nouveau compte' }).click();
	const form = page.locator('form').filter({ has: page.getByRole('button', { name: 'Créer' }) });
	await form.getByLabel('Identifiant').fill(username);
	await form.getByLabel('Nom affiché').fill('Lecteur de test');
	await form.getByLabel('Rôle').selectOption('reader');
	await form.getByLabel('Mot de passe initial').fill(password);
	await form.getByRole('button', { name: 'Créer' }).click();
	await expect(page.getByRole('cell', { name: username })).toBeVisible();

	// Le lecteur voit les documents mais ne peut rien modifier.
	const ctx = await browser.newContext();
	const reader = await ctx.newPage();
	await login(reader, username, password);
	await expect(reader.getByRole('link', { name: 'Utilisateurs' })).toHaveCount(0);
	await reader.goto('/documents');
	await reader.getByPlaceholder(/^Rechercher/).fill(word);
	await reader.getByRole('button', { name: 'Rechercher' }).click();
	await reader.getByRole('link', { name: `note ${word}` }).click();
	await expect(reader.getByLabel('Titre')).toBeDisabled();
	await expect(reader.getByRole('button', { name: 'Mettre à la corbeille' })).toHaveCount(0);

	// L'API refuse aussi : rôle insuffisant, et requête sans jeton CSRF.
	const users = await reader.request.get('/api/v1/users');
	expect(users.status()).toBe(403);
	const noCsrf = await reader.request.post('/api/v1/tags', { data: { name: 'x' } });
	expect(noCsrf.status()).toBe(403);
	await ctx.close();
});

test('en-têtes de sécurité et API protégée', async ({ request }) => {
	const res = await request.get('/connexion');
	expect(res.status()).toBe(200);
	const h = res.headers();
	expect(h['content-security-policy']).toContain("frame-ancestors 'none'");
	// Aucun script en ligne autorisé hors empreintes connues.
	const scriptSrc = h['content-security-policy'].split(';').find((d) => d.trim().startsWith('script-src')) ?? '';
	expect(scriptSrc).not.toContain('unsafe');
	expect(h['x-frame-options']).toBe('DENY');
	expect(h['referrer-policy']).toBe('no-referrer');

	for (const path of ['/api/v1/documents', '/api/v1/users', '/api/v1/backups', '/api/v1/audit']) {
		const r = await request.get(path);
		expect(r.status(), path).toBe(401);
	}
	const health = await request.get('/health');
	expect(health.status()).toBe(200);
});

test('envoi par e-mail : réglages SMTP et boîte d’envoi', async ({ page }) => {
	await login(page, ADMIN, PASSWORD);

	// Réglages : un port local fermé (aucun accès au réseau pendant les tests).
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'E-mail', exact: true }).click();
	await page.getByLabel('Serveur', { exact: true }).fill('127.0.0.1');
	await page.getByLabel('Port', { exact: true }).fill('9');
	const starttls = page.getByLabel('STARTTLS obligatoire (port 587)');
	await starttls.check();
	// Bouton radio à côté de son texte, pas étiré sur toute la largeur.
	expect((await starttls.boundingBox())!.width).toBeLessThan(30);
	await expect(page.getByLabel('Port', { exact: true })).toHaveValue('9');
	await page.getByLabel('Adresse de l’expéditeur').fill('ged@example.org');
	await page.getByRole('button', { name: 'Enregistrer' }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
	const settings = await (await page.request.get('/api/v1/settings/smtp')).json();
	expect(settings).toMatchObject({ configured: true, tls: 'starttls', port: 9, has_password: false });

	// Un document, puis l'envoi depuis sa fiche : l'erreur du serveur est affichée.
	const word = unique('Courriel');
	await page.goto('/');
	await page.locator('input[type="file"]').setInputFiles({
		name: `note ${word}.txt`,
		mimeType: 'text/plain',
		buffer: Buffer.from(`Note fictive ${word}`)
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();
	await page.goto('/documents');
	await page.getByPlaceholder(/^Rechercher/).fill(word);
	await page.getByRole('button', { name: 'Rechercher' }).click();
	await page.getByRole('link', { name: `note ${word}` }).click();
	await page.getByRole('button', { name: 'Envoyer par e-mail…' }).click();
	const dialog = page.getByRole('dialog');
	await expect(dialog.getByLabel('Objet')).toHaveValue(`note ${word}`);
	await dialog.getByLabel(/^Destinataires/).fill('alice@example.org, bob@example.org');
	const sent = page.waitForResponse((r) => r.url().endsWith('/api/v1/email'));
	await dialog.getByRole('button', { name: 'Envoyer', exact: true }).click();
	expect((await sent).status()).toBe(502);
	await expect(dialog.getByText(/envoi de l’e-mail impossible|envoi de l'e-mail impossible/)).toBeVisible();
	await dialog.getByRole('button', { name: 'Annuler' }).click();
	await expect(dialog).toHaveCount(0);

	// L'échec est journalisé avec les destinataires.
	const audit = await (await page.request.get('/api/v1/audit')).json();
	const entry = audit.find((e: { action: string }) => e.action === 'documents.email_failed');
	expect(entry?.details.to).toEqual(['alice@example.org', 'bob@example.org']);

	// Faux serveur SMTP local (e2e/fake-smtp.py) : STARTTLS avec un certificat
	// de test, authentification, puis envoi réussi.
	const maildir = process.env.GEDEON_E2E_MAILDIR;
	test.skip(!maildir, 'GEDEON_E2E_MAILDIR absent (lancer via scripts/e2e.sh)');
	const before = readdirSync(maildir!).filter((f) => f.endsWith('.json')).length;
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'E-mail', exact: true }).click();
	await page.getByLabel('Port', { exact: true }).fill('2525');
	await page.getByLabel('Nom affiché').fill('GED fictive');
	await page.getByLabel(/^Identifiant/).fill('ged-e2e');
	await page.getByLabel(/^Mot de passe/).fill('mot-de-passe-fictif');
	await page.getByRole('button', { name: 'Enregistrer' }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
	await page.getByLabel('Destinataire de l’e-mail de test').fill('admin@example.org');
	await page.getByRole('button', { name: 'Envoyer un e-mail de test' }).click();
	await expect(page.getByText('E-mail de test envoyé à admin@example.org.')).toBeVisible();

	await page.goto(`/documents?q=${word}`);
	await page.getByRole('link', { name: `note ${word}` }).click();
	await page.getByRole('button', { name: 'Envoyer par e-mail…' }).click();
	await dialog.getByLabel(/^Destinataires/).fill('carol@example.org');
	await dialog.getByLabel('Message').fill('Bonjour,\nvoici la note fictive.');
	await dialog.getByRole('button', { name: 'Envoyer', exact: true }).click();
	await expect(dialog.getByRole('heading', { name: 'E-mail envoyé' })).toBeVisible();
	await expect(dialog).toContainText('carol@example.org');
	await dialog.getByRole('button', { name: 'Fermer' }).click();

	const names = readdirSync(maildir!)
		.filter((f) => f.endsWith('.json'))
		.sort();
	expect(names.length).toBe(before + 2);
	const read = (n: string) => ({
		env: JSON.parse(readFileSync(join(maildir!, n), 'utf8')),
		eml: readFileSync(join(maildir!, n.replace('.json', '.eml')), 'utf8')
	});
	const testMail = read(names[before]);
	expect(testMail.env).toMatchObject({ from: 'ged@example.org', to: ['admin@example.org'], user: 'ged-e2e', tls: true });
	const docMail = read(names[before + 1]);
	expect(docMail.env).toMatchObject({ from: 'ged@example.org', to: ['carol@example.org'], user: 'ged-e2e', tls: true });
	expect(docMail.eml).toMatch(/^From: .*GED fictive.*<ged@example\.org>/m);
	expect(docMail.eml).toMatch(/^To: .*carol@example\.org/m);
	expect(docMail.eml).toMatch(/^Subject: .*/m);
	expect(docMail.eml).not.toMatch(/^Bcc:/im);
	expect(docMail.eml).toContain(`note ${word}`);
	expect(docMail.eml).toMatch(/Content-Disposition: attachment/i);
	const ok = (await (await page.request.get('/api/v1/audit')).json()).find(
		(e: { action: string }) => e.action === 'documents.email'
	);
	expect(ok?.details.to).toEqual(['carol@example.org']);
});

test('échéances : accueil, fiche, filtre et réglage des rappels', async ({ page }) => {
	await login(page, ADMIN, PASSWORD);
	const word = unique('Bail');
	await page.goto('/');
	await page.locator('input[type="file"]').setInputFiles({
		name: `bail ${word}.txt`,
		mimeType: 'text/plain',
		buffer: Buffer.from(`Contrat de bail fictif ${word}`)
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();

	// Échéance dans 10 jours, posée par l'API (champ « Échéance » d'origine).
	const list = await (await page.request.get(`/api/v1/documents?q=${word}`)).json();
	const id = list.items[0].id;
	const iso = dayInZone(10, test.info().project.use.timezoneId ?? 'UTC');
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const patched = await page.request.patch(`/api/v1/documents/${id}`, {
		data: { fields: { '00000000-0000-7000-8000-000000000205': iso } },
		headers: { 'x-csrf-token': me.csrf_token }
	});
	expect(patched.status()).toBe(200);

	// Accueil : l'échéance apparaît.
	await page.goto('/');
	const card = page.locator('.card').filter({ has: page.getByRole('heading', { name: 'Échéances à venir' }) });
	await expect(card.getByRole('link', { name: `bail ${word}` })).toBeVisible();
	await expect(card).toContainText('dans 10 jours');

	// Filtre de la liste.
	await page.goto(`/documents?deadline_before=${iso}&q=${word}`);
	await expect(page.getByRole('link', { name: `bail ${word}` })).toBeVisible();
	await expect(page.getByLabel('Échéance avant le')).toHaveValue(iso);
	// « ← Documents » ramène à la liste telle qu'on l'a quittée (issue #89).
	await page.getByRole('link', { name: `bail ${word}` }).click();
	await page.getByRole('link', { name: '← Documents' }).click();
	await expect(page).toHaveURL(new RegExp(`deadline_before=${iso}`));
	await expect(page.getByLabel('Échéance avant le')).toHaveValue(iso);

	// Fiche : marquer traitée, puis rouvrir.
	await page.goto(`/documents/${id}`);
	const section = page.locator('section.deadlines');
	await section.getByRole('button', { name: 'Marquer traitée' }).click();
	await expect(section).toContainText('traitée le');
	await page.goto('/');
	await expect(card.getByRole('link', { name: `bail ${word}` })).toHaveCount(0);
	await page.goto(`/documents/${id}`);
	await section.getByRole('button', { name: 'Rouvrir' }).click();
	await expect(section.getByRole('button', { name: 'Marquer traitée' })).toBeVisible();

	// Mon compte : fréquence du récapitulatif.
	await page.goto('/compte');
	await page.getByLabel('Fréquence').selectOption('daily');
	await expect(page.getByText('Réglage enregistré.')).toBeVisible();
	const r = await (await page.request.get('/api/v1/account/reminders')).json();
	expect(r.digest).toBe('daily');
});

test('recherche par le sens désactivée par défaut ; réglages du classement automatique', async ({ page }) => {
	await login(page, ADMIN, PASSWORD);
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Recherche par le sens' }).click();
	await expect(page.getByText('Désactivée.')).toBeVisible();
	const progress = await (await page.request.get('/api/v1/semantic')).json();
	expect(progress.enabled).toBe(false);
	// Sans modèle : recherche plein texte seule, sans la case « Par le sens ».
	await page.goto('/documents?q=facture');
	await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
	await expect(page.getByLabel('Par le sens')).toHaveCount(0);
	const list = await (await page.request.get('/api/v1/documents?q=facture')).json();
	expect(list.semantic).toBeUndefined();

	// Classement automatique : réglages, échantillon et mesures.
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classement automatique' }).click();
	await expect(page.getByRole('heading', { name: 'Mesures' })).toBeVisible();
	await expect(page.getByText(/Palier en cours : tous les documents/)).toBeVisible();
	const field = page.getByLabel('Garde-fou : erreurs tolérées (%)');
	await expect(field).toHaveValue('5');
	await field.fill('6');
	await page.getByRole('button', { name: 'Enregistrer', exact: true }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
	const saved = await (await page.request.get('/api/v1/settings/classification')).json();
	expect(saved.guard_errors).toBe(6);
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const back = await page.request.put('/api/v1/settings/classification', {
		data: { ...saved, guard_errors: 5 },
		headers: { 'x-csrf-token': me.csrf_token }
	});
	expect(back.status()).toBe(200);

	// Titre automatique (issue #91) : désactivé par défaut, modèle proposé puis enregistré.
	await expect(page.getByRole('heading', { name: 'Titre automatique' })).toBeVisible();
	const model = page.getByLabel('Modèle', { exact: true });
	await expect(model).toHaveValue('');
	await page.getByRole('button', { name: 'Proposer un modèle' }).click();
	await expect(model).toHaveValue('{correspondant} : {catégorie} {date}');
	await page.getByRole('button', { name: 'Enregistrer le modèle' }).click();
	await expect(page.getByText('Modèle enregistré.')).toBeVisible();
	await expect(page.getByRole('button', { name: /Appliquer aux documents existants/ })).toBeVisible();
	const title = await (await page.request.get('/api/v1/settings/title')).json();
	expect(title.template).toBe('{correspondant} : {catégorie} {date}');
	// Remis à vide : les autres parcours gardent les titres tirés des fichiers.
	const off = await page.request.put('/api/v1/settings/title', {
		data: { template: '', date_format: 'JJ.MM.AAAA' },
		headers: { 'x-csrf-token': me.csrf_token }
	});
	expect(off.status()).toBe(200);

	// Format des pages générées (issue #56) : A4 par défaut, puis Letter, puis remis en A4.
	await page.getByRole('button', { name: 'Pages générées' }).click();
	const format = page.getByRole('combobox', { name: 'Format', exact: true });
	await expect(format).toHaveValue('a4');
	for (const value of ['letter', 'a4']) {
		await format.selectOption(value);
		await page.getByRole('button', { name: 'Enregistrer', exact: true }).click();
		await expect(page.getByRole('button', { name: 'Enregistrer', exact: true })).toBeDisabled();
		await expect(page.getByText('Format enregistré.')).toBeVisible();
		const rendering = await (await page.request.get('/api/v1/settings/rendering')).json();
		expect(rendering.page_format).toBe(value);
	}
});

test('classification par l’IA : réglages, proposition automatique et manuelle (faux fournisseur)', async ({
	page
}) => {
	const word = unique('Quarkon');
	await login(page, ADMIN, PASSWORD);

	// Réglages : désactivée par défaut ; clé enregistrée, test de connexion.
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	const enable = page.getByLabel('Proposer un classement par l’IA pour les nouveaux documents');
	await expect(enable).not.toBeChecked();
	await page.getByLabel(/^Clé d’API/).fill('sk-ant-e2e-cle-fictive');
	await enable.check();
	await page.getByLabel(/^Plafond de dépense mensuel/).fill('2');
	await page.getByRole('button', { name: 'Enregistrer' }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
	await page.getByRole('button', { name: 'Tester la connexion' }).click();
	await expect(page.getByText(/Connexion réussie/)).toBeVisible();
	// La clé n'est jamais renvoyée.
	const settings = await (await page.request.get('/api/v1/settings/ai')).text();
	expect(settings).not.toContain('sk-ant-e2e');
	expect(JSON.parse(settings).has_key).toBe(true);

	// Nouveau document : la proposition arrive après l'OCR ; à 50 %, elle est retenue
	// sans que le document soit confirmé.
	await page.goto('/');
	await page.locator('input[type="file"]').setInputFiles({
		name: `scan ${word}.pdf`,
		mimeType: 'application/pdf',
		buffer: textPdf(['Electricite du Lac SA, Rue Fictive 2, 1000 Lausanne', `Facture ${word}`, 'Date 2026-11-03', 'Montant : 84.20'])
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();
	await page.getByRole('link', { name: 'Classer maintenant' }).click();
	await expect(page.getByLabel(/^Catégorie/).locator('option:checked')).toHaveText('Facture', { timeout: 90_000 });
	await expect(page.getByLabel(/^Montant/)).toHaveValue('84.20');
	const docId = page.url().split('/documents/')[1].split('?')[0];
	let detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.category_id).not.toBeNull();
	expect(detail.status).toBe('unconfirmed');
	expect(
		detail.candidates.candidates.some((c: { source: string; field: string }) => c.source === 'ai' && c.field === 'category')
	).toBe(true);

	// Correspondant absent du catalogue, proposé au niveau moyen et retenu : créé
	// automatiquement, avec sa marque.
	await expect(page.getByLabel(/^Correspondant/).locator('option:checked')).toHaveText('Électricité du Lac');
	const corrs: { name: string; auto_created: boolean }[] = await (await page.request.get('/api/v1/correspondents')).json();
	expect(corrs.find((c) => c.name === 'Électricité du Lac')?.auto_created).toBe(true);

	// Action manuelle : nouvelle proposition, coût affiché.
	await page.getByRole('button', { name: 'Proposer un classement par l’IA' }).click();
	await expect(page.getByText(/Proposition de l’IA reçue/)).toBeVisible();
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.ai_error).toBeNull();
	expect(
		detail.candidates.candidates.some(
			(c: { source: string; field: string; value: unknown; stale_at: string | null }) =>
				c.source === 'ai' && c.field === 'correspondent' && typeof c.value === 'string' && !c.stale_at
		)
	).toBe(true);

	// Suivi de la consommation.
	const usage = await (await page.request.get('/api/v1/settings/ai/usage')).json();
	expect(usage.months[0].calls).toBeGreaterThanOrEqual(2);
	expect(usage.spent_micros).toBeGreaterThan(0);
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	await expect(page.getByRole('heading', { name: 'Consommation' })).toBeVisible();
	await expect(page.getByText(/^Ce mois-ci :/)).toBeVisible();

	// Désactivation : plus d'action manuelle sur la fiche.
	await page.getByLabel('Proposer un classement par l’IA pour les nouveaux documents').uncheck();
	await page.getByRole('button', { name: 'Enregistrer' }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
	await page.goto(`/documents/${docId}`);
	await expect(page.getByLabel('Titre')).toBeVisible();
	await expect(page.getByRole('button', { name: 'Proposer un classement par l’IA' })).toHaveCount(0);
});

test('IA : relecture des pages choisies et propositions par lots (faux fournisseur)', async ({ page }) => {
	test.setTimeout(330_000);
	const word = unique('Vorlix');
	await login(page, ADMIN, PASSWORD);

	// Réglages : relecture et reprise désactivées par défaut, activées séparément.
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	const reread = page.getByRole('checkbox', { name: /^Relecture des pages par l’IA/ });
	const backfill = page.getByRole('checkbox', { name: /^Reproposer par lots/ });
	await expect(reread).not.toBeChecked();
	await expect(backfill).not.toBeChecked();
	await page.getByLabel(/^Clé d’API/).fill('sk-ant-e2e-cle-fictive');
	await reread.check();
	await backfill.check();
	await page.getByRole('button', { name: 'Enregistrer' }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();

	// Document de deux pages.
	await page.goto('/');
	await page.locator('input[type="file"]').setInputFiles({
		name: `ticket ${word}.pdf`,
		mimeType: 'application/pdf',
		buffer: textPdf([`Ticket de caisse ${word}`, 'Date 2026-10-05', 'Montant : 12.90'])
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();
	await page.getByRole('link', { name: 'Classer maintenant' }).click();
	await expect(page.getByText(/Texte extrait \(/)).toBeVisible({ timeout: 90_000 });
	const docId = page.url().split('/documents/')[1].split('?')[0];

	// Relecture : choix de la page, aperçu de ce qui part, puis envoi confirmé.
	await page.getByText('Faire relire par l’IA…').click();
	await page.getByRole('checkbox', { name: /^Page 1\b/ }).check();
	await page.getByRole('button', { name: /^Faire relire 1 page\(s\) par l’IA/ }).click();
	await expect(page.getByText(/Les images de 1 page\(s\) vont quitter votre instance/)).toBeVisible();
	await page.getByRole('button', { name: 'Envoyer pour relecture' }).click();
	await expect(page.getByRole('heading', { name: 'Texte relu, à valider' })).toBeVisible({ timeout: 60_000 });
	await expect(page.getByText("Texte relu par l'IA, page 1")).toBeVisible();
	let detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.content).not.toContain("Texte relu par l'IA");
	await page.getByRole('button', { name: 'Appliquer le texte relu' }).click();
	await expect(page.getByText(/Texte relu appliqué/)).toBeVisible();
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.content).toContain("Texte relu par l'IA, page 1");
	// Retour au texte lu par l'OCR.
	await page.getByRole('button', { name: 'Revenir au texte de Tesseract' }).click();
	await expect(page.getByText('Texte de Tesseract rétabli.')).toBeVisible();
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.content).toContain(word);
	expect(detail.content).not.toContain("Texte relu par l'IA");
	// Journal : pages et taille, jamais le contenu.
	const entries: { action: string; details: unknown }[] = await (await page.request.get('/api/v1/audit')).json();
	const rereads = entries.filter((e) => e.action === 'ai.reread');
	expect(rereads.length).toBeGreaterThan(0);
	for (const e of rereads) expect(JSON.stringify(e.details)).not.toContain(word);

	// Propositions par lots : la catégorie, proposée par l'IA à l'arrivée, est
	// retirée à la main (valeur humaine, finale) ; le lot ajoute un candidat de l'IA,
	// que l'on choisit d'un clic sur la fiche.
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const headers = { 'x-csrf-token': me.csrf_token };
	const patched = await page.request.patch(`/api/v1/documents/${docId}`, {
		data: { category_id: null },
		headers
	});
	expect(patched.status()).toBe(200);
	const before = new Date().toISOString();

	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	await expect(page.getByRole('heading', { name: 'Reproposer par lots' })).toBeVisible();
	await page.getByLabel('Reprendre aussi les documents déjà proposés').check();
	await page.getByRole('button', { name: 'Estimer' }).click();
	await expect(page.getByText(/^\d+ document\(s\), \d+ lot\(s\)/)).toBeVisible();
	await page.getByRole('button', { name: 'Lancer la reprise' }).click();
	await expect(page.getByText(/Dernière reprise : en cours/)).toBeVisible();
	// Envoi puis relevé par le worker (interrogation toutes les minutes).
	await expect
		.poll(async () => (await (await page.request.get('/api/v1/ai/backfill')).json()).status, {
			timeout: 240_000,
			intervals: [5_000]
		})
		.toBe('done');
	const done = await (await page.request.get('/api/v1/ai/backfill')).json();
	expect(done.progress.done).toBeGreaterThanOrEqual(1);

	// Proposition du lot reçue (un candidat identique au précédent est conservé tel
	// quel) ; la valeur humaine reste retenue.
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(new Date(detail.ai_suggested_at).getTime()).toBeGreaterThan(new Date(before).getTime());
	expect(detail.category_id).toBeNull();
	expect(
		detail.candidates.candidates.some(
			(c: { source: string; field: string; stale_at: string | null }) =>
				c.source === 'ai' && c.field === 'category' && !c.stale_at
		)
	).toBe(true);
	await page.goto(`/documents/${docId}`);
	await expect(page.getByLabel(/^Catégorie/).locator('option:checked')).toHaveText(/^—|^$/);
	await page.getByRole('button', { name: /^Facture · IA · \d+ %$/ }).click();
	await expect(page.getByLabel(/^Catégorie/).locator('option:checked')).toHaveText('Facture');
	// The category brings the amount suggested by the AI: shown first, then confirmed (#338).
	const confirm = async () => {
		const answered = page.waitForResponse((r) => r.request().method() === 'POST' && r.url().endsWith('/confirm'));
		await page.getByRole('button', { name: 'Valider', exact: true }).click();
		return (await answered).status();
	};
	expect(await confirm()).toBe(409);
	await expect(page.getByText('Des valeurs ont changé ou se sont ajoutées')).toBeVisible();
	await expect(page.getByLabel(/^Montant/)).not.toHaveValue('');
	expect(await confirm()).toBe(200);
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.status).toBe('confirmed');
	expect(detail.category_id).toBeTruthy();
});

// Fichier texte en Latin-1 (issue #2) : texte converti, rendu PDF, vignette et aperçu.
// Appelé depuis un parcours déjà connecté : le serveur limite les connexions (10 par
// 5 minutes), que les autres parcours consomment déjà.
async function latin1Text(page: Page) {
	const word = unique('Texlor');

	// « Reçu le 3 août : 12 € » en Windows-1252, comme un ancien corps de courriel.
	const latin1 = Buffer.concat([
		Buffer.from(`Re\xe7u ${word} le 3 ao\xfbt 2025 : 12 `, 'latin1'),
		Buffer.from([0x80]),
		Buffer.from('\r\nMerci.\r\n', 'latin1')
	]);
	await page.goto('/');
	await page.locator('input[type="file"]').setInputFiles({
		name: `message ${word}.txt`,
		mimeType: 'text/plain',
		buffer: latin1
	});
	await expect(page.getByText('1 document ajouté')).toBeVisible();
	await page.getByRole('link', { name: 'Classer maintenant' }).click();
	await expect(page.getByText(/Texte extrait \(/)).toBeVisible({ timeout: 90_000 });
	await page.getByText(/Texte extrait \(/).click();
	await expect(page.locator('pre')).toContainText(`Reçu ${word} le 3 août 2025 : 12 €`);

	// Aperçu par le rendu PDF, version PDF téléchargeable, vignette produite.
	const docId = page.url().split('/documents/')[1].split('?')[0];
	const detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	const file = detail.files[0];
	expect(file.mime_type).toBe('text/plain');
	expect(file.process_error).toBeNull();
	expect(file.ocr_name).toMatch(/\.ocr\.pdf$/);
	expect(file.page_count).toBe(1);
	expect(file.has_thumbnail).toBe(true);
	await expect(page.getByRole('link', { name: 'Télécharger la version PDF' })).toBeVisible();
	const base = `/api/v1/documents/${docId}/files/${file.id}`;
	const pdf = await page.request.get(`${base}/content?version=ocr`);
	expect(pdf.headers()['content-type']).toBe('application/pdf');
	expect((await pdf.body()).subarray(0, 8).toString()).toBe('%PDF-1.4');
	const thumb = await page.request.get(`${base}/thumbnail`);
	expect(thumb.status()).toBe(200);
	// L'original est servi tel quel, avec son encodage.
	const original = await page.request.get(`${base}/content`);
	expect(original.headers()['content-type']).toBe('text/plain; charset=windows-1252');
	expect(Buffer.compare(await original.body(), latin1)).toBe(0);
}

test('liste sans fin et filtre appliqué à la liste chargée (issue #101)', async ({ page }) => {
	await login(page, ADMIN, PASSWORD);
	const word = unique('Lot');
	await page.goto('/documents');
	await page.locator('input[type="file"]').setInputFiles(
		Array.from({ length: 55 }, (_, i) => ({
			name: `piece ${word} ${i}.txt`,
			mimeType: 'text/plain',
			buffer: Buffer.from(`Pièce fictive numéro ${i} du lot ${word}`)
		}))
	);
	await expect(page.getByText('55 documents ajoutés')).toBeVisible();

	// Par lots de 50 : la suite se charge au défilement, sans pagination.
	await page.goto(`/documents?q=${word}`);
	await expect(page.getByText('55 documents')).toBeVisible();
	await expect(page.getByRole('button', { name: 'Suivants' })).toHaveCount(0);
	const rows = page.locator('tbody tr');
	await expect(rows.first()).toBeVisible();
	await page.mouse.wheel(0, 100000);
	await expect(rows).toHaveCount(55);

	// Trois documents classés « Facture » : le filtre restreint la liste chargée.
	const list = await (await page.request.get(`/api/v1/documents?q=${word}&semantic=false&limit=3`)).json();
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	for (const d of list.items) {
		const r = await page.request.patch(`/api/v1/documents/${d.id}`, {
			data: { category_id: '00000000-0000-7000-8000-000000000101' },
			headers: { 'x-csrf-token': me.csrf_token }
		});
		expect(r.status()).toBe(200);
	}
	await page.reload();
	await expect(page.getByText('55 documents')).toBeVisible();
	await page.getByLabel('Catégorie').first().selectOption({ label: 'Facture' });
	await expect(rows).toHaveCount(3);
	await expect(page.getByText('3 documents')).toBeVisible();
	// Filtre retiré : nouvelle requête, la liste complète revient.
	await page.getByLabel('Catégorie').first().selectOption({ label: 'Toutes les catégories' });
	await expect(page.getByText('55 documents')).toBeVisible();
});

test('QR-facture : code de paiement identique, sous l’aperçu (issues #115 et #116)', async ({ page }) => {
	await login(page, ADMIN, PASSWORD);
	await page.goto('/documents');
	const word = unique('Qrfacture');
	await page.locator('input[type="file"]').setInputFiles([
		{
			name: `${word}.pdf`,
			mimeType: 'application/pdf',
			buffer: qrBillPdf([`Facture fictive ${word}`, 'Section paiement', 'Compte / Payable à', 'Robert Schneider AG'])
		},
		{
			name: `lettre ${word}.pdf`,
			mimeType: 'application/pdf',
			buffer: textPdf([`Lettre fictive ${word}, sans paiement`])
		},
		{
			name: `illisible ${word}.pdf`,
			mimeType: 'application/pdf',
			buffer: textPdf([`Facture fictive ${word}`, 'Section paiement', 'Compte / Payable à', 'Robert Schneider AG'])
		}
	]);
	await expect(page.getByText('3 documents ajoutés')).toBeVisible();
	const { items } = await (await page.request.get(`/api/v1/documents?q=${word}&semantic=false`)).json();
	const id = (prefix: string) =>
		items.find((d: { id: string; title: string }) => d.title.startsWith(prefix)).id;

	// Le bouton suit directement la carte d'aperçu.
	const pay = page.getByRole('button', { name: 'Afficher le QR de paiement' });
	await page.goto(`/documents/${id(word)}`);
	await expect(pay).toBeVisible({ timeout: 90_000 });
	await expect(pay).toHaveCount(1);
	await expect(page.locator('.card + button', { hasText: 'Afficher le QR de paiement' })).toBeVisible();

	await pay.click();
	const dialog = page.getByRole('dialog');
	await expect(dialog.getByText('Gedeon n’a pas vérifié le compte du créancier.')).toBeVisible();
	const code = dialog.getByRole('img', { name: 'QR-code de paiement de la facture' });
	await expect.poll(() => code.evaluate((i: HTMLImageElement) => i.complete && i.naturalWidth > 0)).toBe(true);
	// Mêmes modules que sur la facture (marge de 4 modules).
	const svg = await (await page.request.get(`/api/v1/documents/${id(word)}/qr-bill`)).text();
	const drawn = [...svg.matchAll(/M(\d+) (\d+)h1v1h-1z/g)].map((m) => `${+m[1] - 4} ${+m[2] - 4}`);
	expect(drawn).toEqual(qrBillModules);
	await dialog.getByRole('button', { name: 'Fermer' }).click();
	await expect(dialog).toBeHidden();

	// Sans QR-facture : pas de bouton.
	await page.goto(`/documents/${id('lettre')}`);
	await expect(page.getByText('Texte extrait')).toBeVisible({ timeout: 90_000 });
	await expect(pay).toHaveCount(0);
	const unread = page.getByText('Section de paiement repérée, mais son QR-code n’a pas pu être lu');
	await expect(unread).toHaveCount(0);

	// Section de paiement sans code lisible : signalée sur la fiche (issue #136).
	await page.goto(`/documents/${id('illisible')}`);
	await expect(unread).toBeVisible({ timeout: 90_000 });
	await expect(pay).toHaveCount(0);
});

test('langue : navigateur, préférence du compte et formats (issue #138)', async ({ page, browser }) => {
	// Navigateur en anglais, sans préférence : écran de connexion et interface en anglais.
	const context = await browser.newContext({ locale: 'en-GB', timezoneId: 'Europe/Zurich' });
	const en = await context.newPage();
	await en.goto('/connexion');
	await expect(en.locator('html')).toHaveAttribute('lang', 'en');
	await en.getByLabel('Username').fill(ADMIN);
	await en.getByLabel('Password').fill(PASSWORD);
	await en.getByRole('button', { name: 'Sign in' }).click();
	await expect(en.getByRole('button', { name: 'Sign out' })).toBeVisible();
	for (const path of ['/', '/documents', '/dossiers', '/parametres', '/admin/utilisateurs', '/admin/journal', '/compte']) {
		await en.goto(path);
		await expect(en.getByRole('heading', { level: 1 })).toBeVisible();
		// Mots français qu'aucune traduction ne contient.
		expect(await en.locator('body').innerText()).not.toMatch(
			/Enregistrer|Supprimer|Rechercher|Étiquette|Catégorie|Dossiers|Déconnexion|Aucun/
		);
	}

	// La préférence du compte l'emporte sur le navigateur, et survit au rechargement.
	const language = en.getByLabel(/^(Language|Langue)/);
	await language.selectOption('fr');
	await expect(en.locator('html')).toHaveAttribute('lang', 'fr');
	await expect(en.getByRole('heading', { level: 1 })).toHaveText('Mon compte');
	await en.reload();
	await expect(en.getByRole('heading', { level: 1 })).toHaveText('Mon compte');

	// Appliquée aussi sur un autre appareil du même compte.
	await language.selectOption('en');
	await expect(en.locator('html')).toHaveAttribute('lang', 'en');
	await page.goto('/connexion');
	await page.getByLabel('Identifiant').fill(ADMIN);
	await page.getByLabel('Mot de passe').fill(PASSWORD);
	await page.getByRole('button', { name: 'Se connecter' }).click();
	await expect(page.getByRole('button', { name: 'Sign out' })).toBeVisible();

	// Without a preference: back to the language of each browser, once it is saved.
	const saved = en.waitForResponse((r) => r.url().endsWith('/api/v1/auth/language'));
	await language.selectOption('');
	expect((await saved).ok()).toBe(true);
	await expect(language).toHaveValue('');
	await expect(en.locator('html')).toHaveAttribute('lang', 'en');
	await page.reload();
	await expect(page.getByRole('button', { name: 'Déconnexion' })).toBeVisible();
	await context.close();
});
