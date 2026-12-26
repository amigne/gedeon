import { beforeEach, describe, expect, it, vi } from 'vitest';
import { refuseStorage, withLanguages } from './helpers';

const load = (...languages: string[]) => withLanguages(languages, () => import('../src/lib/i18n'));

// Intl separates numbers with various non-breaking spaces and apostrophes.
const plain = (s: string) => s.replace(/[\u00a0\u202f]/g, ' ').replace(/\u2019/g, "'");

beforeEach(() => localStorage.clear());

describe('locale', () => {
	it('is the first language of the browser that Gedeon speaks', async () => {
		expect((await load('de-CH', 'en-GB', 'fr')).locale).toBe('en');
		expect(document.documentElement.lang).toBe('en');
		expect((await load('fr-CH', 'en')).locale).toBe('fr');
	});

	it('is French when the browser asks for none of them', async () => {
		expect((await load('de')).locale).toBe('fr');
	});

	it('is the language of the account when there is one', async () => {
		localStorage.setItem('gedeon.language', 'en');
		const { locale, region, m } = await load('fr');
		expect([locale, region, m.status_confirmed()]).toEqual(['en', 'en-CH', 'Confirmed']);
	});

	it('is the language of the browser without storage', async () => {
		refuseStorage();
		expect((await load('en')).locale).toBe('en');
	});
});

describe('applyLanguage', () => {
	const reload = vi.fn();
	beforeEach(() => {
		reload.mockClear();
		vi.stubGlobal('location', { reload });
	});

	it('reloads the page only when the language changes', async () => {
		const { applyLanguage } = await load('fr');
		applyLanguage('fr');
		applyLanguage(null);
		expect(reload).not.toHaveBeenCalled();
		applyLanguage('en');
		expect(reload).toHaveBeenCalledOnce();
		expect(localStorage.getItem('gedeon.language')).toBe('en');
	});

	it('forgets the preference of an account that has none', async () => {
		localStorage.setItem('gedeon.language', 'en');
		const { applyLanguage } = await load('fr');
		applyLanguage(null);
		expect(localStorage.getItem('gedeon.language')).toBeNull();
		expect(reload).toHaveBeenCalledOnce();
	});

	it('does not reload endlessly without storage', async () => {
		const { applyLanguage } = await load('fr');
		refuseStorage();
		applyLanguage('en');
		expect(reload).not.toHaveBeenCalled();
	});
});

describe('formats', () => {
	it('writes a day without shifting it to another time zone', async () => {
		const { formatDay } = await load('fr');
		expect(formatDay('2026-03-05')).toBe('05.03.2026');
		expect(formatDay(null)).toBe('');
	});

	it('gives small amounts four decimals', async () => {
		const { formatDollars } = await load('fr');
		expect(plain(formatDollars(1_234_567))).toMatch(/1[.,]23/);
		expect(plain(formatDollars(1_234))).toMatch(/0[.,]0012/);
		expect(plain(formatDollars(0))).toMatch(/0[.,]00(?!\d)/);
	});

	it('writes sizes in the unit that suits them', async () => {
		const { formatSize } = await load('en');
		expect(formatSize(1023)).toMatch(/^1.?023 B$/);
		expect(formatSize(1024)).toBe('1 KB');
		expect(formatSize(1.5 * 1024 * 1024)).toBe('1.5 MB');
	});
});
