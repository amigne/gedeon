import { expect, it } from 'vitest';
import { withLanguages } from './helpers';

const load = (language: string) => withLanguages([language], () => import('../src/lib/texts'));

it('gives the labels in the active language', async () => {
	const fr = (await load('fr')).texts;
	const en = (await load('en')).texts;
	expect([fr.status.confirmed, en.status.confirmed]).toEqual(['Confirmé', 'Confirmed']);
	expect(en.candidates.newCorrespondent('Acme')).toBe('“Acme” (new)');
	expect(en.candidates.historyHead).toHaveLength(6);
});

it('agrees with the number of documents', async () => {
	const { texts } = await load('en');
	expect(texts.list.toCheck(1)).toContain('1 randomly picked document is');
	expect(texts.list.toCheck(2)).toContain('2 randomly picked documents are');
});
