import { beforeEach, describe, expect, it } from 'vitest';
import { isQueueMode, next, queueUrl, resetQueue, skip } from '../src/lib/queue';
import { answer, summary } from './helpers';

beforeEach(() => sessionStorage.clear());

const page = (total: number, ...ids: string[]) => ({ total, items: ids.map((id) => summary({ id })) });

describe('next', () => {
	it('asks for the oldest documents of the queue', async () => {
		const fetch = answer(200, page(2, 'a', 'b'));
		expect(await next('sample')).toEqual({ id: 'a', remaining: 2 });
		expect(fetch.mock.calls[0][0]).toBe('/api/v1/documents?status=sample&sort=added_asc&limit=200');
	});

	it('leaves out the current document and those skipped', async () => {
		answer(200, page(300, 'a', 'b', 'c'));
		skip('unconfirmed', 'b');
		expect(await next('unconfirmed', 'a')).toEqual({ id: 'c', remaining: 298 });
	});

	it('ends when nothing is left', async () => {
		answer(200, page(1, 'a'));
		expect(await next('unconfirmed', 'a')).toEqual({ id: null, remaining: 0 });
	});
});

describe('skip', () => {
	it('keeps the two queues apart, until they are reset', async () => {
		answer(200, page(1, 'a'));
		skip('unconfirmed', 'a');
		expect((await next('unconfirmed')).id).toBeNull();
		expect((await next('sample')).id).toBe('a');
		resetQueue('unconfirmed');
		expect((await next('unconfirmed')).id).toBe('a');
	});

	it('keeps the last 500 documents, once each', () => {
		for (let i = 0; i < 501; i++) skip('sample', `d${i}`);
		skip('sample', 'd500');
		const kept: string[] = JSON.parse(sessionStorage.getItem('gedeon.skipped.sample')!);
		expect(kept).toHaveLength(500);
		expect(kept[0]).toBe('d1');
		expect(kept.at(-1)).toBe('d500');
	});

	it('survives a damaged stored list', async () => {
		answer(200, page(1, 'a'));
		sessionStorage.setItem('gedeon.skipped.sample', '{');
		expect((await next('sample')).id).toBe('a');
	});
});

it('recognises the queues of an address', () => {
	expect([isQueueMode('unconfirmed'), isQueueMode('sample')]).toEqual([true, true]);
	expect([isQueueMode('auto'), isQueueMode(null)]).toEqual([false, false]);
	expect(queueUrl('sample', 'a')).toBe('/documents/a?file=sample');
});
