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

export const api = {
	get: <T>(path: string) => request<T>('GET', path),
	post: <T>(path: string, body?: unknown) => request<T>('POST', path, body ?? {}),
	patch: <T>(path: string, body: unknown) => request<T>('PATCH', path, body),
	delete: <T>(path: string) => request<T>('DELETE', path)
};

export const roleLabels: Record<Role, string> = {
	admin: 'Administrateur',
	editor: 'Éditeur',
	reader: 'Lecteur'
};

export function formatDate(iso: string): string {
	return new Date(iso).toLocaleString('fr-CH', { dateStyle: 'short', timeStyle: 'short' });
}
