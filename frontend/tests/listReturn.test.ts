import { beforeEach, expect, it } from 'vitest';
import { listUrl, rememberList } from '../src/lib/listReturn';
import { refuseStorage } from './helpers';

beforeEach(() => sessionStorage.clear());

it('goes back to the list as it was left', () => {
	expect(listUrl()).toBe('/documents');
	rememberList('?status=sample&q=rent');
	expect(listUrl()).toBe('/documents?status=sample&q=rent');
	rememberList('');
	expect(listUrl()).toBe('/documents');
});

it('ignores a stored value that is not a query', () => {
	rememberList('//elsewhere.example');
	expect(listUrl()).toBe('/documents');
});

it('falls back to the default list without storage', () => {
	refuseStorage();
	rememberList('?q=rent');
	expect(listUrl()).toBe('/documents');
});
