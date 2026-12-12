<script lang="ts">
	import { api, session, type Version } from '#lib';

	const version = api.get<Version>('/version');
</script>

<svelte:head>
	<title>Gedeon</title>
</svelte:head>

<h1>Bonjour {session.user?.display_name}</h1>
<div class="card">
	<p>La gestion des documents arrive avec les prochains jalons.</p>
	{#await version then v}
		<p class="muted">Gedeon {v.version}</p>
	{/await}
</div>
