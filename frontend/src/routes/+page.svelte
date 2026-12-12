<script lang="ts">
	import { api, formatDate, session, statusLabels, type DocumentPage, type Version } from '#lib';

	const version = api.get<Version>('/version');
	const inbox = api.get<DocumentPage>('/documents?status=inbox&limit=1');
	const review = api.get<DocumentPage>('/documents?status=review&limit=1');
	const recent = api.get<DocumentPage>('/documents?limit=8');
</script>

<svelte:head>
	<title>Gedeon</title>
</svelte:head>

<h1>Bonjour {session.user?.display_name}</h1>

<div class="grid2">
	<a class="card stat" href="/documents?status=inbox">
		{#await inbox then p}<strong>{p.total}</strong>{/await}
		<span>{statusLabels.inbox}</span>
	</a>
	<a class="card stat" href="/documents?status=review">
		{#await review then p}<strong>{p.total}</strong>{/await}
		<span>{statusLabels.review}</span>
	</a>
</div>

<div class="card">
	<h2>Derniers documents ajoutés</h2>
	{#await recent then p}
		{#if p.items.length === 0}
			<p class="muted">Aucun document. <a href="/documents">Déposer des fichiers</a></p>
		{:else}
			<table>
				<tbody>
					{#each p.items as d (d.id)}
						<tr>
							<td><a href="/documents/{d.id}">{d.title}</a></td>
							<td class="muted">{statusLabels[d.status]}</td>
							<td class="muted">{formatDate(d.created_at)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	{/await}
</div>

{#await version then v}
	<p class="muted small">Gedeon {v.version}</p>
{/await}

<style>
	.stat {
		display: flex;
		align-items: baseline;
		gap: 0.6rem;
		text-decoration: none;
		color: var(--text);
	}
	.stat strong {
		font-size: 1.8rem;
		color: var(--accent);
	}
	.small {
		font-size: 0.85rem;
	}
</style>
