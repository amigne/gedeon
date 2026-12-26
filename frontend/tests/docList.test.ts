import { describe, expect, it } from 'vitest';
import { matches, narrows, type ListFilters } from '../src/lib/docList';
import { summary } from './helpers';

describe('narrows', () => {
	it.each([
		['nothing changes', { status: 'auto' }, { status: 'auto' }],
		['an empty filter is an absent one', {}, { status: '', q: '' }],
		['a category is added', {}, { category_id: 'c1' }],
		['a tag is added', { tags: 'a' }, { tags: 'b,a' }],
		['a period is set', {}, { date_from: '2026-01-01', date_to: '2026-12-31' }],
		['a period is tightened', { date_from: '2026-01-01' }, { date_from: '2026-02-01' }],
		['an upload period is tightened', { added_to: '2026-12-31' }, { added_to: '2026-11-30' }]
	])('accepts: %s', (_, prev, next) => {
		expect(narrows(prev, next)).toBe(true);
	});

	it.each([
		['a category is replaced', { category_id: 'c1' }, { category_id: 'c2' }],
		['a category is removed', { category_id: 'c1' }, {}],
		['a tag is removed', { tags: 'a,b' }, { tags: 'a' }],
		['a period is widened', { date_from: '2026-02-01' }, { date_from: '2026-01-01' }],
		['the end of a period is removed', { date_to: '2026-02-01' }, {}],
		['the search changes', {}, { q: 'invoice' }],
		['the sort order changes', { sort: 'added_asc' }, { sort: 'added_desc' }],
		['only one of two changes narrows', { status: 'auto' }, { status: '', category_id: 'c1' }]
	])('refuses: %s', (_, prev, next) => {
		expect(narrows(prev, next)).toBe(false);
	});
});

describe('matches', () => {
	const doc = summary({
		category_id: 'c1',
		correspondent_id: 'p1',
		document_date: '2026-03-05',
		status: 'auto',
		tag_ids: ['a', 'b']
	});

	it('accepts a document that meets every filter', () => {
		expect(
			matches(doc, {
				status: 'auto',
				category_id: 'c1',
				correspondent_id: 'p1',
				tag_id: 'a',
				tags: 'a,b',
				date_from: '2026-03-05',
				date_to: '2026-03-05',
				added_from: '2026-03-10',
				added_to: '2026-03-10'
			})
		).toBe(true);
		expect(matches(doc, {})).toBe(true);
	});

	it.each([
		{ status: 'confirmed' },
		{ category_id: 'c2' },
		{ correspondent_id: 'p2' },
		{ tag_id: 'z' },
		{ tags: 'a,z' },
		{ date_from: '2026-03-06' },
		{ date_to: '2026-03-04' },
		{ added_from: '2026-03-11' },
		{ added_to: '2026-03-09' }
	] as ListFilters[])('refuses a document that does not meet %o', (filters) => {
		expect(matches(doc, filters)).toBe(false);
	});

	it('leaves an undated document out of any period', () => {
		expect(matches(summary(), { date_from: '2000-01-01' })).toBe(false);
		expect(matches(summary(), { date_to: '2100-01-01' })).toBe(false);
	});
});
