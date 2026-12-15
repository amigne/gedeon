// Parcours principaux dans un vrai navigateur, contre une instance complète
// (serveur, worker avec OCR, PostgreSQL). Données entièrement fictives.

import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { dayInZone, textPdf, unique } from './fixtures';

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
	// Sans session, l'application renvoie vers la page de connexion.
	await page.goto('/documents');
	await expect(page).toHaveURL(/\/connexion$/);

	await page.getByLabel('Identifiant').fill(ADMIN);
	await page.getByLabel('Mot de passe').fill('mauvais mot de passe');
	await page.getByRole('button', { name: 'Se connecter' }).click();
	await expect(page.getByRole('alert')).toContainText('identifiants invalides');

	await login(page, ADMIN, PASSWORD);
	await expect(page.getByRole('heading', { level: 1 })).toContainText('Bonjour');

	await page.getByRole('button', { name: 'Déconnexion' }).click();
	await expect(page).toHaveURL(/\/connexion$/);
	// La session est bien fermée côté serveur.
	const me = await page.request.get('/api/v1/auth/me');
	expect(me.status()).toBe(401);
});

test('dépôt, traitement, classement, recherche, téléchargement et corbeille', async ({ page }) => {
	const word = unique('Zorglub');
	const title = `facture ${word}`;
	await login(page, ADMIN, PASSWORD);

	// Dépôt depuis l'accueil.
	await page.goto('/');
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
	await page.getByLabel('STARTTLS obligatoire (port 587)').check();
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
	await page.getByRole('button', { name: 'Enregistrer' }).click();
	await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
	const saved = await (await page.request.get('/api/v1/settings/classification')).json();
	expect(saved.guard_errors).toBe(6);
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const back = await page.request.put('/api/v1/settings/classification', {
		data: { ...saved, guard_errors: 5 },
		headers: { 'x-csrf-token': me.csrf_token }
	});
	expect(back.status()).toBe(200);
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

test('IA : relecture des pages choisies et reprise du fonds migré par lots (faux fournisseur)', async ({ page }) => {
	test.setTimeout(330_000);
	const word = unique('Vorlix');
	await login(page, ADMIN, PASSWORD);

	// Réglages : relecture et reprise désactivées par défaut, activées séparément.
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	const reread = page.getByRole('checkbox', { name: /^Relecture des pages par l’IA/ });
	const backfill = page.getByRole('checkbox', { name: /^Reprise du fonds migré par lots/ });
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

	// Reprise : le document devient « migré » ; sa catégorie, proposée par l'IA à
	// l'arrivée, est retirée à la main pour créer un écart.
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const headers = { 'x-csrf-token': me.csrf_token };
	const tag = await page.request.post('/api/v1/tags', { data: { name: 'from:mayan' }, headers });
	expect(tag.status()).toBe(201);
	const tagId = (await tag.json()).id;
	const patched = await page.request.patch(`/api/v1/documents/${docId}`, {
		data: { tag_ids: [tagId], category_id: null },
		headers
	});
	expect(patched.status()).toBe(200);

	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	await expect(page.getByRole('heading', { name: 'Reprise du fonds migré' })).toBeVisible();
	await page.getByLabel('Reprendre aussi les documents déjà proposés').check();
	await page.getByRole('button', { name: 'Estimer' }).click();
	await expect(page.getByText(/^1 document\(s\), 1 lot\(s\)/)).toBeVisible();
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
	expect(done.progress.done).toBe(1);
	expect(done.gaps).toBe(1);

	// Écart : rien n'a été appliqué ; examen depuis la liste filtrée.
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.category_id).toBeNull();
	expect(detail.ai_gap).toBe(true);
	await page.goto('/documents?ai_gap=true');
	await page.getByRole('link', { name: new RegExp(word) }).first().click();
	await expect(page.getByRole('heading', { name: 'Écart avec la proposition de l’IA' })).toBeVisible();
	// Catégorie retirée à la main (valeur humaine, finale) : la proposition s'applique
	// depuis le tableau des écarts.
	await expect(page.getByLabel(/^Catégorie/).locator('option:checked')).toHaveText(/^—|^$/);
	await page.getByRole('row', { name: /Catégorie/ }).getByRole('button', { name: 'Appliquer' }).click();
	await expect(page.getByLabel(/^Catégorie/).locator('option:checked')).toHaveText('Facture');
	// Sans enregistrer : « Marquer comme examiné » enregistre la proposition appliquée (issue #6).
	await page.getByRole('button', { name: 'Marquer comme examiné' }).click();
	await expect(page.getByText('Modifications enregistrées, écart examiné.')).toBeVisible();
	await expect(page.getByRole('heading', { name: 'Écart avec la proposition de l’IA' })).toHaveCount(0);
	await expect(page.getByLabel(/^Catégorie/).locator('option:checked')).toHaveText('Facture');
	detail = await (await page.request.get(`/api/v1/documents/${docId}`)).json();
	expect(detail.ai_gap).toBe(false);
	expect(detail.category_id).toBeTruthy();
});
