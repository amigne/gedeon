/**
 * Langue de l'interface et formats qui en dépendent (issue #138).
 *
 * Ordre : préférence du compte (gardée dans le navigateur pour l'écran de connexion),
 * puis langues du navigateur (les mêmes que l'en-tête Accept-Language), puis français.
 * La langue ne change pas en cours de route : un changement recharge la page.
 *
 * Importer `m` d'ici, jamais de `./paraglide` : la langue est ainsi fixée avant l'appel
 * du premier message.
 */
import * as m from './paraglide/messages.js';
import { baseLocale, locales, overwriteGetLocale } from './paraglide/runtime.js';

export { m };
export type Locale = (typeof locales)[number];

const KEY = 'gedeon.language';

function supported(tag: string | null | undefined): Locale | undefined {
	const base = tag?.toLowerCase().split('-')[0];
	return locales.find((l) => l === base);
}

function stored(): Locale | undefined {
	try {
		return supported(localStorage.getItem(KEY));
	} catch {
		return undefined;
	}
}

function resolve(preference: Locale | undefined): Locale {
	return preference ?? navigator.languages.map(supported).find((l) => l) ?? baseLocale;
}

/** Langue active. */
export const locale: Locale = resolve(stored());
/** Langue et région des formats : la Suisse, quelle que soit la langue. */
export const region = `${locale}-CH`;

overwriteGetLocale(() => locale);
document.documentElement.lang = locale;

/** Applique la préférence du compte (`null` : langue du navigateur). */
export function applyLanguage(preference: string | null) {
	const wanted = supported(preference);
	try {
		if (wanted) localStorage.setItem(KEY, wanted);
		else localStorage.removeItem(KEY);
	} catch {
		// Stockage refusé : la préférence ne peut pas s'appliquer. Ne pas recharger sans fin.
		return;
	}
	if (resolve(wanted) !== locale) location.reload();
}

export function formatNumber(n: number, options?: Intl.NumberFormatOptions): string {
	return n.toLocaleString(region, options);
}

/** Montant en millionièmes de dollar : 4 décimales sous un centime, 2 sinon. */
export function formatDollars(micros: number, digits = micros > 0 && micros < 10_000 ? 4 : 2): string {
	return formatNumber(micros / 1e6, {
		style: 'currency',
		currency: 'USD',
		currencyDisplay: 'narrowSymbol',
		minimumFractionDigits: digits,
		maximumFractionDigits: digits,
		useGrouping: false
	});
}

export function formatDate(iso: string): string {
	return new Date(iso).toLocaleString(region, { dateStyle: 'short', timeStyle: 'short' });
}

/** Date seule (sans l'heure) d'un horodatage. */
export function formatDateOnly(iso: string): string {
	return new Date(iso).toLocaleDateString(region, { dateStyle: 'short' });
}

/** Jour AAAA-MM-JJ, sans fuseau horaire. */
export function formatDay(iso: string | null): string {
	if (!iso) return '';
	return new Date(`${iso}T00:00:00Z`).toLocaleDateString(region, {
		day: '2-digit',
		month: '2-digit',
		year: 'numeric',
		timeZone: 'UTC'
	});
}

export function formatSize(bytes: number): string {
	const digits = (n: number, d: number) =>
		formatNumber(n, { minimumFractionDigits: d, maximumFractionDigits: d });
	if (bytes < 1024) return m.size_bytes({ n: digits(bytes, 0) });
	if (bytes < 1024 * 1024) return m.size_kilobytes({ n: digits(bytes / 1024, 0) });
	return m.size_megabytes({ n: digits(bytes / 1024 / 1024, 1) });
}
