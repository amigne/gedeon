// Foyer fictif de la documentation : personnes, entreprises et documents inventés.
import { expect, type Page } from '@playwright/test';
import { qrBillPdf } from '../tests/fixtures';

const FIELD = (n: number) => `00000000-0000-7000-8000-0000000002${String(n).padStart(2, '0')}`;
export const AMOUNT = FIELD(1);
export const INVOICE_NO = FIELD(2);
export const CONTRACT_NO = FIELD(3);
export const DUE = FIELD(5);

/** PDF de plusieurs pages, chacune donnée par son en-tête, son titre et ses lignes. */
export function letterPdf(pages: { from: string[]; title: string; lines: string[] }[]): Buffer {
	const esc = (s: string) => s.replace(/[\\()]/g, (c) => `\\${c}`);
	const objects: string[] = [];
	const kids = pages.map((_, i) => `${5 + 2 * i} 0 R`).join(' ');
	objects.push('<< /Type /Catalog /Pages 2 0 R >>');
	objects.push(`<< /Type /Pages /Kids [${kids}] /Count ${pages.length} >>`);
	for (const font of ['Helvetica', 'Helvetica-Bold']) {
		objects.push(`<< /Type /Font /Subtype /Type1 /BaseFont /${font} /Encoding /WinAnsiEncoding >>`);
	}
	pages.forEach((p, i) => {
		const text = (font: string, size: number, x: number, y: number, s: string) =>
			`BT /${font} ${size} Tf ${x} ${y} Td (${esc(s)}) Tj ET`;
		const stream = [
			'0.18 0.36 0.55 rg 60 792 475 4 re f 0 g',
			...p.from.map((l, k) => text(k ? 'F1' : 'F2', k ? 10 : 14, 60, 765 - 15 * k, l)),
			...['Famille Exemple', 'Chemin des Essais 12', '1000 Lausanne'].map((l, k) => text('F1', 11, 350, 690 - 15 * k, l)),
			text('F2', 16, 60, 600, p.title),
			...p.lines.map((l, k) => text('F1', 11, 60, 565 - 19 * k, l)),
			text('F1', 8, 60, 40, `Document fictif, page ${i + 1} sur ${pages.length}`)
		].join('\n');
		objects.push(
			`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents ${6 + 2 * i} 0 R >>`,
			`<< /Length ${Buffer.byteLength(stream, 'latin1')} >>\nstream\n${stream}\nendstream`
		);
	});
	let body = '%PDF-1.4\n';
	const offsets = objects.map((o, i) => {
		const at = Buffer.byteLength(body, 'latin1');
		body += `${i + 1} 0 obj\n${o}\nendobj\n`;
		return at;
	});
	const xref = Buffer.byteLength(body, 'latin1');
	body += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
	for (const at of offsets) body += `${String(at).padStart(10, '0')} 00000 n \n`;
	body += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
	return Buffer.from(body, 'latin1');
}

const ELECTRICITY = ['Électricité du Lac SA', 'Quai Fictif 2, 1000 Lausanne'];
const INSURANCE = ['Assurances Alpines SA', 'Avenue du Modèle 8, 3000 Berne'];
const SCHOOL = ['École des Tilleuls', 'Place de l’Exemple 1, 1000 Lausanne'.replace('’', "'")];

export interface Home {
	ids: Record<string, string>;
	folder: string;
	categories: Record<string, string>;
}

/** Client de l'API avec la session de la page. */
export async function client(page: Page) {
	const { csrf_token } = await (await page.request.get('/api/v1/auth/me')).json();
	const headers = { 'x-csrf-token': csrf_token };
	const check = async (r: Awaited<ReturnType<typeof page.request.get>>, what: string) => {
		expect(r.ok(), `${what} : ${r.status()} ${await r.text()}`).toBe(true);
		const body = await r.text();
		return body ? JSON.parse(body) : null;
	};
	return {
		get: async (path: string) => check(await page.request.get(`/api/v1${path}`), path),
		send: async (method: string, path: string, data: unknown = {}) =>
			check(await page.request.fetch(`/api/v1${path}`, { method, data, headers }), `${method} ${path}`),
		upload: async (name: string, mimeType: string, buffer: Buffer) => {
			const r = await page.request.post('/api/v1/documents', {
				headers,
				multipart: { files: { name, mimeType, buffer } }
			});
			return (await check(r, name)).documents[0].id as string;
		}
	};
}

export const inDays = (n: number) => new Date(Date.now() + n * 86_400_000).toISOString().slice(0, 10);

export async function furnish(page: Page): Promise<Home> {
	const api = await client(page);
	const categories = Object.fromEntries(
		(await api.get('/categories')).map((c: { id: string; name: string }) => [c.name, c.id])
	);
	const due = (await api.get('/fields')).find((f: { id: string }) => f.id === DUE);
	await api.send('PUT', `/fields/${DUE}`, { name: due.name, kind: 'date', options: { deadline: true, remind_days: 7 } });

	const tag = async (name: string, color: string) => (await api.send('POST', '/tags', { name, color })).id as string;
	const tax = await tag('Impôts:2026', '#b45309');
	const marie = await tag('Personne:Marie', '#7c3aed');
	const home = await tag('Logement', '#0f766e');
	await tag('Personne:Paul', '#2563eb');

	const corr = async (name: string, aliases: string[] = []) =>
		(await api.send('POST', '/correspondents', { name, aliases })).id as string;
	const lac = await corr('Électricité du Lac SA', ['EDL SA', 'Electricité du Lac']);
	const alpes = await corr('Assurances Alpines SA', ['Assurances Alpines']);
	const school = await corr('École des Tilleuls');
	const garage = await corr('Garage Fictif SA');

	await api.send('POST', '/rules', {
		name: 'Factures d’électricité',
		kind: 'keyword',
		pattern: 'consommation électrique',
		category_id: categories['Facture'],
		correspondent_id: lac,
		tag_ids: [home],
		confidence: 90
	});
	await api.send('POST', '/rules', {
		name: 'Primes d’assurance',
		kind: 'keyword',
		pattern: 'prime annuelle',
		category_id: categories['Contrat'],
		correspondent_id: alpes,
		tag_ids: [],
		confidence: 75
	});

	const pdf = 'application/pdf';
	const ids: Record<string, string> = {};
	ids.contract = await api.upload('contrat-menage.pdf', pdf, letterPdf([{
		from: INSURANCE,
		title: 'Contrat d’assurance ménage'.replace('’', "'"),
		lines: ['Date : 02.02.2026', 'Police no RC-2026-0417', '', 'Prime annuelle : CHF 312.00', 'Résiliation possible trois mois avant la fin du contrat.']
	}]));
	// Photo d'une facture : lue par OCR, donc avec une version PDF au texte sélectionnable.
	const photo = await page.context().newPage();
	await photo.setViewportSize({ width: 1240, height: 1754 });
	await photo.setContent(`<body style="margin:110px;font:30px sans-serif;line-height:1.6">
		<b>Garage Fictif SA</b><br>Rue des Essais 1, 1000 Lausanne
		<h1 style="margin-top:260px;font-size:44px">Facture 2026-118</h1>
		<p>Date : 14.09.2026</p><p>Service annuel et changement des pneus</p><p>Total CHF 684.50</p>`);
	ids.garage = await api.upload('facture-garage.png', 'image/png', await photo.screenshot());
	await photo.close();
	ids.letter = await api.upload('courrier-ecole.pdf', pdf, letterPdf([{
		from: SCHOOL,
		title: 'Camp de ski',
		lines: ['Date : 20.11.2026', '', 'Chers parents,', 'Le camp de ski de la classe de Marie aura lieu en février.', 'Le formulaire est à rendre avant la fin du mois.']
	}]));
	ids.electricity = await api.upload('scan-electricite.pdf', pdf, letterPdf([{
		from: ELECTRICITY,
		title: 'Facture 88213',
		lines: ['Date : 03.12.2026', '', 'Consommation électrique, septembre à novembre', 'Montant : 84.20', 'Payable à 30 jours']
	}]));
	ids.bill = await api.upload('qr-facture.pdf', pdf, qrBillPdf([
		'Robert Schneider AG', 'Facture 10201409', 'Date : 15.12.2026', '', 'Section paiement', 'Compte / Payable à', 'Montant CHF 1949.75'
	]));
	ids.scan = await api.upload('scan-plusieurs-documents.pdf', pdf, letterPdf([
		{ from: ELECTRICITY, title: 'Rappel de paiement', lines: ['Date : 05.10.2026', 'Montant : 61.00'] },
		{ from: SCHOOL, title: 'Attestation de scolarité', lines: ['Date : 01.09.2026', 'Élève : Marie Exemple'] },
		{ from: SCHOOL, title: 'Attestation de scolarité (suite)', lines: ['Horaire de la classe'] },
		{ from: INSURANCE, title: 'Décompte de sinistre', lines: ['Date : 11.10.2026', 'Dégât d\'eau, cuisine'] }
	]));
	ids.trashed = await api.upload('brouillon.txt', 'text/plain', Buffer.from('Brouillon fictif, à jeter.'));
	ids.note = await api.upload('mode-emploi-chaudiere.txt', 'text/plain', Buffer.from('Mode d’emploi fictif de la chaudière.\n\nPurger une fois par an.'));

	// Traitement de tous les documents (OCR, texte, propositions).
	await expect
		.poll(async () => {
			const s = await api.get('/jobs/stats');
			return s.queued + s.running;
		}, { timeout: 240_000, intervals: [1000] })
		.toBe(0);

	const file = (id: string, data: object) => api.send('PATCH', `/documents/${id}`, data);
	await file(ids.contract, {
		title: 'Assurance ménage', category_id: categories['Contrat'], correspondent_id: alpes, document_date: '2026-02-02',
		tag_ids: [home], fields: { [CONTRACT_NO]: 'RC-2026-0417', [DUE]: inDays(12) }
	});
	await file(ids.garage, {
		title: 'Service annuel de la voiture', category_id: categories['Facture'], correspondent_id: garage, document_date: '2026-09-14',
		tag_ids: [tax], fields: { [AMOUNT]: '684.50', [INVOICE_NO]: '2026-118', [DUE]: inDays(3) }
	});
	await file(ids.letter, {
		title: 'Camp de ski de Marie', category_id: categories['Courrier'], correspondent_id: school, document_date: '2026-11-20', tag_ids: [marie]
	});
	await file(ids.note, { title: 'Mode d’emploi de la chaudière', category_id: categories['Divers'], document_date: '2026-01-10', tag_ids: [home] });
	for (const id of [ids.contract, ids.garage, ids.letter, ids.note]) await api.send('POST', `/documents/${id}/confirm`);
	await api.send('DELETE', `/documents/${ids.trashed}`);
	await api.send('POST', `/documents/${ids.contract}/links`, { document_id: ids.note, note: 'Appareil assuré' });

	const folder = (await api.send('POST', '/folders', {
		title: 'Dégât d’eau dans la cuisine', folder_date: '2026-10-11', notes: 'Sinistre annoncé le 11 octobre ; expert attendu en janvier.'
	})).id;
	await api.send('POST', '/folders', { title: 'Déclaration d’impôts 2026', folder_date: '2026-12-31', notes: '' });
	await api.send('POST', `/folders/${folder}/documents`, { document_ids: [ids.contract, ids.note] });
	await api.send('POST', '/saved-searches', { name: 'Impôts 2026', query: `tags=${tax}`, pinned: true });

	await api.send('POST', '/users', { username: 'marie', display_name: 'Marie Exemple', email: 'marie@example.org', role: 'editor', password: 'une phrase de passe fictive' });
	await api.send('POST', '/users', { username: 'paul', display_name: 'Paul Exemple', email: null, role: 'reader', password: 'une phrase de passe fictive' });
	await api.send('PUT', '/settings/smtp', {
		host: 'smtp.example.org', port: 465, tls: 'implicit', from_address: 'ged@example.org', from_name: 'Gedeon', username: 'ged', password: 'fictif', max_total_mb: 15
	});
	// Sauvegarde vers la clé publique d'exemple de scripts/captures.sh.
	await api.send('POST', '/backups/run');
	await expect
		.poll(async () => JSON.stringify(await api.get('/backups')), { timeout: 180_000, intervals: [2000] })
		.toMatch(/\.tar\.zst\.age/);
	return { ids, folder, categories };
}
