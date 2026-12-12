/** Client minimal de l'API Gedeon. */
export async function getJson<T>(path: string): Promise<T> {
	const res = await fetch(path, { credentials: 'same-origin', headers: { Accept: 'application/json' } });
	if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
	return (await res.json()) as T;
}

export interface Version {
	name: string;
	version: string;
}

export interface Health {
	status: 'ok' | 'degraded';
	database: string;
}
