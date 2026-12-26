import { vi } from 'vitest';
import type { DocumentSummary } from '../src/lib/api';

/** A stored document, with the values that matter to a test. */
export function summary(values: Partial<DocumentSummary> = {}): DocumentSummary {
	return {
		id: 'd1',
		title: 'Invoice',
		category_id: null,
		correspondent_id: null,
		document_date: null,
		status: 'unconfirmed',
		created_at: '2026-03-10T08:00:00Z',
		updated_at: '2026-03-10T08:00:00Z',
		deleted_at: null,
		file_count: 1,
		tag_ids: [],
		thumbnail_file_id: null,
		processing_pending: false,
		...values
	};
}

/** Replaces `fetch` by one that always gives this answer. */
export function answer(status: number, body?: unknown) {
	const mock = vi.fn<typeof fetch>(
		async () => new Response(body === undefined ? null : JSON.stringify(body), { status, statusText: 'Status text' })
	);
	vi.stubGlobal('fetch', mock);
	return mock;
}

/** Storage refused by the browser (private mode, strict settings). */
export function refuseStorage() {
	for (const method of ['getItem', 'setItem', 'removeItem'] as const) {
		vi.spyOn(Storage.prototype, method).mockImplementation(() => {
			throw new DOMException('refused', 'SecurityError');
		});
	}
}

/** Languages asked for by the browser, then a fresh copy of the module: it reads them once. */
export async function withLanguages<T>(languages: string[], load: () => Promise<T>): Promise<T> {
	vi.spyOn(navigator, 'languages', 'get').mockReturnValue(languages);
	vi.resetModules();
	return load();
}
