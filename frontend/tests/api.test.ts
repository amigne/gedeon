import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { answer, withLanguages } from './helpers';

type Api = typeof import('../src/lib/api');
let mod: Api;

// A fresh copy for each test: the module keeps the CSRF token and the 401 handler.
beforeEach(async () => {
	mod = await withLanguages(['en'], () => import('../src/lib/api'));
});

const headers = (mock: ReturnType<typeof answer>) => mock.mock.calls[0][1]!.headers as Record<string, string>;

describe('request', () => {
	it('sends the CSRF token with changes only', async () => {
		mod.setCsrfToken('token');
		let fetch = answer(200, {});
		await mod.api.get('/tags');
		expect(headers(fetch)).not.toHaveProperty('X-CSRF-Token');
		fetch = answer(200, {});
		await mod.api.post('/tags', { name: 'a' });
		expect(headers(fetch)).toMatchObject({ 'X-CSRF-Token': 'token', 'Content-Type': 'application/json' });
		expect(fetch.mock.calls[0][1]!.body).toBe('{"name":"a"}');
	});

	it('returns nothing for an empty answer', async () => {
		answer(204);
		expect(await mod.api.delete('/tags/1')).toBeUndefined();
	});

	it('gives the code and the message of an error', async () => {
		answer(409, { error: 'conflict', message: 'Already there' });
		await expect(mod.api.put('/tags/1', {})).rejects.toMatchObject({
			status: 409,
			code: 'conflict',
			message: 'Already there'
		});
	});

	it('gives the status of an error that is not JSON', async () => {
		// HTTP/2 has no text with the status (#402).
		vi.stubGlobal('fetch', async () => new Response('<html>', { status: 502 }));
		const error = { code: 'unknown', status: 502, message: 'Something went wrong (error 502).' };
		await expect(mod.api.get('/tags')).rejects.toMatchObject(error);
		await expect(mod.api.upload('/documents', new FormData())).rejects.toMatchObject(error);
	});

	it('reports an expired session, but not a refused login', async () => {
		const expired = vi.fn();
		mod.setUnauthorizedHandler(expired);
		answer(401, { error: 'invalid_credentials' });
		await expect(mod.api.post('/auth/login', {})).rejects.toBeInstanceOf(mod.ApiError);
		expect(expired).not.toHaveBeenCalled();
		await expect(mod.api.get('/tags')).rejects.toBeInstanceOf(mod.ApiError);
		await expect(mod.api.upload('/documents', new FormData())).rejects.toBeInstanceOf(mod.ApiError);
		expect(expired).toHaveBeenCalledTimes(2);
	});

	it('lets the browser set the type of an upload', async () => {
		mod.setCsrfToken('token');
		const fetch = answer(200, { documents: [] });
		await mod.api.upload('/documents', new FormData());
		expect(headers(fetch)).toEqual({ Accept: 'application/json', 'X-CSRF-Token': 'token' });
	});
});

it('leaves empty values out of a query', () => {
	expect(mod.query({ a: '', b: null, c: undefined, d: false })).toBe('');
	expect(mod.query({ q: 'a&b', n: 0, on: true })).toBe('?q=a%26b&n=0&on=true');
});

it('groups an IBAN by four characters', () => {
	expect(mod.formatIban('CH9300762011623852957')).toBe('CH93 0076 2011 6238 5295 7');
});

it('hides the technical message of an unexpected error', () => {
	expect(mod.errorMessage(new mod.ApiError(409, 'conflict', 'Already there'))).toBe('Already there');
	expect(mod.errorMessage(new TypeError('x is undefined'))).toBe('Something went wrong.');
});

describe('deadlines', () => {
	beforeEach(() => {
		vi.useFakeTimers();
		vi.setSystemTime(new Date(2026, 2, 28, 23, 30));
	});
	afterEach(() => {
		vi.useRealTimers();
	});

	// The clocks change on 29 March 2026 in Europe: a day of 23 hours is still a day.
	it.each([
		['2026-03-27', -1, 'yesterday'],
		['2026-03-28', 0, 'today'],
		['2026-03-29', 1, 'tomorrow'],
		['2026-03-30', 2, 'in 2 days'],
		['2026-03-25', -3, '3 days overdue']
	])('%s is %i day(s) away', (day, days, label) => {
		expect(mod.daysUntil(day)).toBe(days);
		expect(mod.dueLabel(day)).toBe(label);
	});
});
