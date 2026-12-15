/** Client de l'API Gedeon. */

export type Role = 'admin' | 'editor' | 'reader';

export interface User {
	id: string;
	username: string;
	display_name: string;
	email: string | null;
	role: Role;
	totp_enabled: boolean;
	disabled: boolean;
	locked: boolean;
	created_at: string;
}

export interface Me {
	user: User;
	csrf_token: string;
}

export interface SessionInfo {
	id: string;
	ip: string | null;
	user_agent: string | null;
	created_at: string;
	last_seen_at: string;
	expires_at: string;
	current: boolean;
}

export interface AuditEntry {
	id: number;
	at: string;
	username: string | null;
	action: string;
	target: string | null;
	ip: string | null;
	details: Record<string, unknown>;
}

export interface TotpSetup {
	uri: string;
	secret: string;
	qr_svg: string;
}

export type Status = 'unconfirmed' | 'auto' | 'sample' | 'confirmed';
export type FieldKind = 'text' | 'number' | 'monetary' | 'date' | 'select' | 'boolean';

export interface Field {
	id: string;
	name: string;
	kind: FieldKind;
	options: { choices?: string[]; currency?: string; deadline?: boolean; remind_days?: number };
}

export interface CategoryField {
	field_id: string;
	required: boolean;
	/** Délai de rappel propre à la catégorie (champ « échéance »). */
	remind_days?: number | null;
}

export interface Category {
	id: string;
	name: string;
	fields: CategoryField[];
	document_count: number;
}

export interface Correspondent {
	id: string;
	name: string;
	notes: string;
	aliases: string[];
	document_count: number;
	/** Créé par Gedeon (QR-facture, IA), pas encore revu. */
	auto_created: boolean;
}

export interface Tag {
	id: string;
	name: string;
	color: string | null;
	family: string | null;
	document_count: number;
}

export interface DocumentSummary {
	id: string;
	title: string;
	category_id: string | null;
	correspondent_id: string | null;
	document_date: string | null;
	status: Status;
	created_at: string;
	updated_at: string;
	deleted_at: string | null;
	file_count: number;
	tag_ids: string[];
	thumbnail_file_id: string | null;
	processing_pending: boolean;
	/** Recherche : pertinence et extrait (termes trouvés entre U+2063 et U+2064). */
	rank?: number;
	snippet?: string;
}

export interface DocumentFile {
	id: string;
	position: number;
	original_name: string;
	stored_name: string;
	mime_type: string;
	size: number;
	sha256: string;
	created_at: string;
	ocr_name: string | null;
	page_count: number | null;
	has_thumbnail: boolean;
	processed_at: string | null;
	process_error: string | null;
}

export interface QrBillParty {
	name: string;
	address: string[];
	country: string;
}

export interface QrBill {
	iban: string;
	creditor: QrBillParty;
	amount: string | null;
	currency: string;
	debtor: QrBillParty | null;
	reference_type: string;
	reference: string | null;
	message: string | null;
	billing_info: string | null;
}

/** Valeur candidate d'un champ (F-64). */
export interface Candidate {
	id: string;
	field: 'category' | 'correspondent' | 'date' | 'tag' | 'custom';
	/** Étiquette ou champ personnalisé concerné. */
	field_id?: string;
	/** Identifiant, date, booléen (étiquette) ou valeur ; `null` : « aucune valeur ». */
	value: unknown;
	new_correspondent?: { name: string; aliases: string[] };
	source: 'human' | 'import' | 'gedeon' | 'ai';
	method: string;
	reason: string;
	confidence: number;
	created_at: string;
	stale_at: string | null;
}

/** Candidats d'un document et évaluation de chaque champ. */
export interface CandidatesView {
	candidates: Candidate[];
	fields: {
		field: Candidate['field'];
		field_id?: string;
		options: { value: unknown; score: number; sources: Candidate['source'][] }[];
		retained: boolean;
		confirmable: boolean;
		human: boolean;
	}[];
	/** Champs du minimum qui empêchent l'auto-confirmation. */
	blocking: { field: Candidate['field']; field_id?: string }[];
}

/** Propositions les plus sûres des champs sans valeur humaine : en attendant
 * l'affichage complet des candidats sur la fiche. */
export function suggestionsOf(d: DocumentDetail | null): Suggestions {
	const s: Suggestions = { reasons: {} };
	if (!d) return s;
	const key = (c: Candidate) => `${c.field}:${c.field_id ?? ''}`;
	// Une valeur humaine est finale : rien à suggérer pour ce champ.
	const human = new Set(d.candidates.candidates.filter((c) => c.source === 'human' && !c.stale_at).map(key));
	const best = new Map<string, Candidate>();
	for (const c of d.candidates.candidates) {
		if (c.source === 'human' || c.stale_at || human.has(key(c))) continue;
		const k = key(c);
		const b = best.get(k);
		if (!b || c.confidence > b.confidence) best.set(k, c);
	}
	const why = (key: string, c: Candidate) => (s.reasons![key] = c.reason || 'suggestion');
	for (const c of best.values()) {
		if (c.field === 'category' && typeof c.value === 'string') {
			s.category_id = c.value;
			why('category_id', c);
		} else if (c.field === 'correspondent') {
			if (typeof c.value === 'string') {
				s.correspondent_id = c.value;
				why('correspondent_id', c);
			} else if (c.new_correspondent) {
				s.new_correspondent = c.new_correspondent;
				why('new_correspondent', c);
			}
		} else if (c.field === 'date' && typeof c.value === 'string') {
			s.document_date = c.value;
			why('document_date', c);
		} else if (c.field === 'tag' && c.value === true && c.field_id) {
			s.tag_ids = [...(s.tag_ids ?? []), c.field_id];
			why('tag_ids', c);
		} else if (c.field === 'custom' && c.field_id && c.value !== null) {
			s.fields = { ...s.fields, [c.field_id]: c.value };
			why(`field:${c.field_id}`, c);
		}
	}
	if (d.split_after.length) s.split_after = d.split_after;
	return s;
}

export interface Suggestions {
	category_id?: string;
	correspondent_id?: string;
	document_date?: string;
	tag_ids?: string[];
	amount?: string;
	/** Valeurs de champs proposées par l'IA, par identifiant de champ. */
	fields?: Record<string, unknown>;
	/** Correspondant absent du catalogue, proposé par l'IA. */
	new_correspondent?: { name: string; aliases: string[] };
	/** Pages après lesquelles découper le document (IA). */
	split_after?: number[];
	reasons?: Record<string, string>;
}

export interface AiStatus {
	enabled: boolean;
	/** Relecture des pages par l'IA (F-63) disponible. */
	reread: boolean;
	provider: string;
	model: string;
}

/** Proposition de l'IA enregistrée (références résolues). */
export interface AiProposal {
	category_id?: string;
	correspondent_id?: string;
	new_correspondent?: { name: string; aliases: string[] };
	document_date?: string;
	fields?: Record<string, unknown>;
	tag_ids?: string[];
	split_after?: number[];
	discarded?: number;
}

export interface RereadPageInfo {
	number: number;
	file_id: string;
	page: number;
	quality: number | null;
	reread: boolean;
	renderable: boolean;
}

export interface RereadPage {
	number: number;
	file_id: string;
	page: number;
	text?: string;
	previous?: string;
}

export interface Reread {
	id: string;
	status: 'queued' | 'ready' | 'failed' | 'applied' | 'discarded';
	created_at: string;
	finished_at: string | null;
	pages: RereadPage[];
	result: RereadPage[] | null;
	error: string | null;
	cost_micros: number;
}

export interface RereadState {
	pages: RereadPageInfo[];
	latest: Reread | null;
	max_pages: number;
}

export interface RereadPreview {
	pages: number[];
	bytes: number;
	max_cost_micros: number;
	estimated_cost_micros: number;
	provider: string;
	model: string;
	/** Préparation des pages (recadrage, contraste) et risques d'échec. */
	notes: { number: number; notes: string[]; warnings: string[] }[];
}

/** En dessous : lecture douteuse (même seuil que le serveur). */
export const DOUBTFUL_BELOW = 0.7;

export type RuleKind = 'keyword' | 'regex' | 'iban';

export interface Rule {
	id: string;
	name: string;
	kind: RuleKind;
	pattern: string;
	category_id: string | null;
	correspondent_id: string | null;
	tag_ids: string[];
	enabled: boolean;
	position: number;
	/** Confiance des candidats de la règle, en pour cent (50 à 100). */
	confidence: number;
}

export interface JobStats {
	queued: number;
	running: number;
	failed: number;
}

export interface FailedJob {
	id: number;
	kind: string;
	document_id: string | null;
	title: string | null;
	attempts: number;
	last_error: string | null;
	finished_at: string | null;
}

export interface DocumentDetail extends DocumentSummary {
	notes: string;
	source: string;
	created_by: string | null;
	files: DocumentFile[];
	fields: { field_id: string; value: unknown }[];
	folders: { id: string; title: string }[];
	links: { document_id: string; title: string; note: string }[];
	/** Envoi (documents reçus ou expédiés ensemble) et ses autres documents. */
	shipment_id: string | null;
	shipment: { id: string; title: string; document_date: string | null }[];
	content: string;
	extracted: { qr_bill?: QrBill | null; dates?: string[] };
	candidates: CandidatesView;
	/** Confirmation humaine (F-64). */
	confirmed_at: string | null;
	confirmed_by: string | null;
	/** Renvoyé à classer : pas d'auto-confirmation avant la prochaine validation. */
	returned: boolean;
	/** Pages après lesquelles l'IA propose de découper le document. */
	split_after: number[];
	/** Proposition de l'IA attendue : l'état est calculé après sa réponse. */
	ai_pending: boolean;
	processing: 'idle' | 'pending' | 'failed';
	ai_suggested_at: string | null;
	ai_error: string | null;
	ai_proposal: AiProposal | null;
	/** La reprise du fonds migré a trouvé un écart avec le classement. */
	ai_gap: boolean;
	/** Qualité de lecture estimée, de 0 à 1. */
	read_quality: number | null;
	/** Identifiants d'origine (document importé d'un autre logiciel). */
	external_refs: { system: string; external_id: string }[];
}

export interface SplitResult {
	documents: string[];
}

export interface BulkResult {
	updated: number;
	errors: { id: string; title: string; message: string }[];
}

export interface DocumentPage {
	total: number;
	items: DocumentSummary[];
	/** Recherche par le sens : utilisée (true), écartée (false), absente sans modèle. */
	semantic?: boolean;
}

/** Recherche par le sens : avancement (administrateurs). */
export interface SemanticProgress {
	enabled: boolean;
	model: string;
	state: 'missing' | 'downloading' | 'ready' | 'error' | null;
	message: string | null;
	state_at: string | null;
	documents: number;
	done: number;
	failed: number;
	chunks: number;
}

export interface UploadResult {
	documents: DocumentDetail[];
	duplicates: { name: string; document_id: string; title: string; in_trash: boolean }[];
	rejected: { name: string; reason: string }[];
}

export interface Folder {
	id: string;
	title: string;
	folder_date: string | null;
	notes: string;
	created_at: string;
	updated_at: string;
	document_count: number;
}

export interface FolderDetail extends Folder {
	documents: DocumentSummary[];
}

export interface Version {
	name: string;
	version: string;
}

/** Erreur renvoyée par l'API (`{ error, message }`). */
export class ApiError extends Error {
	constructor(
		public status: number,
		public code: string,
		message: string
	) {
		super(message);
	}
}

let csrfToken: string | null = null;

export function setCsrfToken(token: string | null) {
	csrfToken = token;
}

/** Appelé quand la session a expiré (réponse 401 hors connexion). */
let onUnauthorized: () => void = () => {};
export function setUnauthorizedHandler(handler: () => void) {
	onUnauthorized = handler;
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
	const headers: Record<string, string> = { Accept: 'application/json' };
	if (body !== undefined) headers['Content-Type'] = 'application/json';
	if (method !== 'GET' && csrfToken) headers['X-CSRF-Token'] = csrfToken;

	const res = await fetch(`/api/v1${path}`, {
		method,
		headers,
		credentials: 'same-origin',
		body: body === undefined ? undefined : JSON.stringify(body)
	});
	if (res.status === 204) return undefined as T;
	const data = await res.json().catch(() => ({}));
	if (!res.ok) {
		if (res.status === 401 && !path.startsWith('/auth/login')) onUnauthorized();
		throw new ApiError(res.status, data.error ?? 'unknown', data.message ?? res.statusText);
	}
	return data as T;
}

/** Envoi de fichiers (multipart). */
async function upload<T>(path: string, form: FormData): Promise<T> {
	const headers: Record<string, string> = { Accept: 'application/json' };
	if (csrfToken) headers['X-CSRF-Token'] = csrfToken;
	const res = await fetch(`/api/v1${path}`, {
		method: 'POST',
		headers,
		credentials: 'same-origin',
		body: form
	});
	const data = await res.json().catch(() => ({}));
	if (!res.ok) {
		if (res.status === 401) onUnauthorized();
		throw new ApiError(res.status, data.error ?? 'unknown', data.message ?? res.statusText);
	}
	return data as T;
}

export const api = {
	get: <T>(path: string) => request<T>('GET', path),
	post: <T>(path: string, body?: unknown) => request<T>('POST', path, body ?? {}),
	put: <T>(path: string, body: unknown) => request<T>('PUT', path, body),
	patch: <T>(path: string, body: unknown) => request<T>('PATCH', path, body),
	delete: <T>(path: string) => request<T>('DELETE', path),
	upload
};

/** Construit une chaîne de requête en ignorant les valeurs vides. */
export function query(params: Record<string, string | number | boolean | null | undefined>): string {
	const q = new URLSearchParams();
	for (const [k, v] of Object.entries(params)) {
		if (v !== null && v !== undefined && v !== '' && v !== false) q.set(k, String(v));
	}
	const s = q.toString();
	return s ? `?${s}` : '';
}

export const statusLabels: Record<Status, string> = {
	unconfirmed: 'Non confirmé',
	auto: 'Auto-confirmé',
	sample: 'À contrôler',
	confirmed: 'Confirmé'
};

export const fieldKindLabels: Record<FieldKind, string> = {
	text: 'Texte',
	number: 'Nombre',
	monetary: 'Montant',
	date: 'Date',
	select: 'Liste de choix',
	boolean: 'Oui / non'
};

export const ruleKindLabels: Record<RuleKind, string> = {
	keyword: 'Mot-clé',
	regex: 'Expression régulière',
	iban: 'IBAN'
};

/** IBAN groupé par 4 caractères. */
export function formatIban(iban: string): string {
	return iban.replace(/(.{4})/g, '$1 ').trim();
}

export function formatDay(iso: string | null): string {
	if (!iso) return '';
	const [y, m, d] = iso.split('-');
	return `${d}.${m}.${y}`;
}

export function formatSize(bytes: number): string {
	if (bytes < 1024) return `${bytes} o`;
	if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} Ko`;
	return `${(bytes / 1024 / 1024).toFixed(1)} Mo`;
}

export function errorMessage(e: unknown): string {
	return e instanceof ApiError ? e.message : 'Une erreur est survenue.';
}

export const roleLabels: Record<Role, string> = {
	admin: 'Administrateur',
	editor: 'Éditeur',
	reader: 'Lecteur'
};

export function formatDate(iso: string): string {
	return new Date(iso).toLocaleString('fr-CH', { dateStyle: 'short', timeStyle: 'short' });
}

/** Échéance d'un document (F-50). */
export interface Deadline {
	document_id: string;
	title: string;
	field_id: string;
	field_name: string;
	due_date: string;
	effective_date: string;
	postponed_to: string | null;
	done_at: string | null;
	remind_days: number;
}

/** Jours entre aujourd'hui (local) et une date AAAA-MM-JJ. */
export function daysUntil(day: string): number {
	const [y, m, d] = day.split('-').map(Number);
	const target = Date.UTC(y, m - 1, d);
	const now = new Date();
	const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
	return Math.round((target - today) / 86400_000);
}

export function dueLabel(day: string): string {
	const n = daysUntil(day);
	if (n === 0) return 'aujourd’hui';
	if (n === 1) return 'demain';
	if (n > 1) return `dans ${n} jours`;
	if (n === -1) return 'hier';
	return `dépassée de ${-n} jours`;
}
