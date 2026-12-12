<script lang="ts">
	import { getJson, type Health, type Version } from '#lib';

	const version = getJson<Version>('/api/v1/version');
	const health = getJson<Health>('/health').catch(() => null);
</script>

<main>
	<h1>Gedeon</h1>
	<p>GED personnelle — socle en place.</p>
	{#await version then v}
		<p>Version {v.version}</p>
	{:catch}
		<p class="err">API injoignable</p>
	{/await}
	{#await health then h}
		<p>Base de données : {h?.database === 'ok' ? 'connectée' : 'indisponible'}</p>
	{/await}
</main>

<style>
	main {
		font-family: system-ui, sans-serif;
		max-width: 40rem;
		margin: 4rem auto;
		padding: 0 1rem;
	}
	.err {
		color: #b00020;
	}
</style>
