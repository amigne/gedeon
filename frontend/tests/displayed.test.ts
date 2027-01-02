import { describe, expect, it } from 'vitest';
import { displayedValues } from '../src/lib/displayed';

const base = {
	category_id: 'c1',
	correspondent_id: '',
	document_date: '2026-03-01',
	tag_ids: ['t1'],
	fields: { amount: '10.00', note: 'a' } as Record<string, unknown>
};

describe('displayedValues', () => {
	it('keeps what was displayed, not what the document has become', () => {
		const saved = { ...base, category_id: 'c2', correspondent_id: 'p1', tag_ids: ['t2'], fields: { amount: '99.00' } };
		expect(displayedValues(base, base, saved)).toEqual({
			category_id: 'c1',
			correspondent_id: null,
			document_date: '2026-03-01',
			tag_ids: ['t1'],
			fields: { amount: '10.00', note: 'a' }
		});
	});

	it('takes the input as the server recorded it', () => {
		const mine = {
			...base,
			correspondent_id: 'p1',
			document_date: '',
			tag_ids: ['t1', 't2'],
			fields: { amount: '100', note: '', quantity: '5' }
		};
		const saved = {
			category_id: 'c2',
			correspondent_id: 'p1',
			document_date: null,
			tag_ids: ['t1', 't2'],
			fields: { amount: '100.00', quantity: 5, other: 'x' }
		};
		expect(displayedValues(base, mine, saved)).toEqual({
			category_id: 'c1',
			correspondent_id: 'p1',
			document_date: null,
			tag_ids: ['t1', 't2'],
			fields: { amount: '100.00', quantity: 5 }
		});
	});
});
