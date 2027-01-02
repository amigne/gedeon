import { m } from './i18n';
import { texts } from './texts';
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
	/** Langue de l'interface ; `null` : celle du navigateur. */
	language: string | null;
	/** Period of the upcoming deadlines on the home page, in days; `null`: never chosen. */
	deadline_days: number | null;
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
	/** Ce que recouvre la catégorie (une ligne, 300 caractères au plus), transmis à l’IA. */
	description: string | null;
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
	/** Étiquette technique (provenance d'un import) : ignorée par le garde-fou. */
	technical: boolean;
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
	/** Contenu exact du QR-code, pour le QR de paiement (absent des lectures avant 0.0.4). */
	payload?: string;
	/** Code lu mais non conforme : pas de QR de paiement (issue #110). */
	payload_rejected?: boolean;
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
		options: {
			value: unknown;
			new_correspondent?: { name: string; aliases: string[] };
			score: number;
			sources: Candidate['source'][];
		}[];
		retained: boolean;
		confirmable: boolean;
		human: boolean;
	}[];
	/** Champs du minimum qui empêchent l'auto-confirmation. */
	blocking: { field: Candidate['field']; field_id?: string }[];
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
	/** `qr_unread` : section de paiement repérée, mais aucun QR-code lu (issue #136). */
	extracted: { qr_bill?: QrBill | null; qr_unread?: boolean; dates?: string[] };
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
	/** Qualité de lecture estimée, de 0 à 1. */
	read_quality: number | null;
	/** Identifiants d'origine (document importé d'un autre logiciel). */
	external_refs: { system: string; external_id: string }[];
	/** Origine du titre : nom du fichier, modèle, saisi par un humain, importé. */
	title_source: 'file' | 'generated' | 'user' | 'import';
	/** Titre que donnerait le modèle, s'il diffère du titre en place. */
	title_proposal: string | null;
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
		message: string,
		/** Whole answer, for the errors that say more than a message. */
		public data: Record<string, unknown> = {}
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

/** An error without a message comes from a proxy: HTTP/2 gives no text with the status (#402). */
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- body of any error
function apiError(status: number, data: any): ApiError {
	return new ApiError(status, data.error ?? 'unknown', data.message || m.common_error_status({ status }), data);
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
		throw apiError(res.status, data);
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
		throw apiError(res.status, data);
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

export const statusLabels: Record<Status, string> = texts.status;

export const fieldKindLabels: Record<FieldKind, string> = {
	text: m.field_kind_text(),
	number: m.field_kind_number(),
	monetary: m.field_kind_monetary(),
	date: m.field_kind_date(),
	select: m.field_kind_select(),
	boolean: m.field_kind_boolean()
};

export const ruleKindLabels: Record<RuleKind, string> = {
	keyword: m.rule_kind_keyword(),
	regex: m.rule_kind_regex(),
	iban: m.rule_kind_iban()
};

/** IBAN groupé par 4 caractères. */
export function formatIban(iban: string): string {
	return iban.replace(/(.{4})/g, '$1 ').trim();
}

export function errorMessage(e: unknown): string {
	return e instanceof ApiError ? e.message : m.common_error_generic();
}

export const roleLabels: Record<Role, string> = {
	admin: m.role_admin(),
	editor: m.role_editor(),
	reader: m.role_reader()
};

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
	if (n === 0) return m.due_today();
	if (n === 1) return m.due_tomorrow();
	if (n > 1) return m.due_in({ n });
	if (n === -1) return m.due_yesterday();
	return m.due_overdue({ n: -n });
}
